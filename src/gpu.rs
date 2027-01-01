// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Motion search of the encoder on a graphics card, through Vulkan or OpenGL.
//!
//! **For usual console pictures this is slower than the processor.** The way to
//! the graphics card and back takes longer than the search itself. On the
//! computer used for measurements both were about equal at 400x300 pixels, and
//! at 512x512 the gain was still small. [`Policy::Auto`] uses the graphics card
//! from 512x512 pixels on. The README contains the numbers.
//!
//! Only the search for moved picture parts runs on the graphics card. The
//! packets are the same as without it, and the decoder does not use it.
//!
//! ```no_run
//! use retro_codec::gpu::{Backend, GpuContext, Policy};
//! use retro_codec::{Config, Encoder};
//!
//! let mut encoder = Encoder::new(Config::new(1024, 768))?;
//! match GpuContext::new(Backend::Auto) {
//!     Ok(context) => encoder.attach_gpu(&context, Policy::Auto),
//!     Err(reason) => eprintln!("encoding without graphics card: {reason}"),
//! }
//! let packet = encoder.encode(&vec![0; 1024 * 768])?;
//! # Ok::<(), retro_codec::Error>(())
//! ```
//!
//! # Failures
//!
//! After any failure, for example a lost device or no answer within two seconds,
//! the encoder repeats the search on the processor and does not use this
//! [`GpuContext`] again. The call to [`Encoder::encode`](crate::Encoder::encode)
//! succeeds. The time limit is not exact: a driver that blocks can hold up this
//! call for some more seconds.
//!
//! The library `wgpu` and drivers can panic when a device is lost. These panics
//! are caught, but the panic hook of the program still runs and prints its
//! message. With `panic = "abort"` they cannot be caught and end the program.
//! The memory of a failed context is not freed, because this could block.
//!
//! # Programs that use OpenGL
//!
//! All OpenGL calls of this module are made on short-lived threads of its own, so
//! an OpenGL context that is current on the calling thread stays current.
//!
//! # Platforms
//!
//! Vulkan and OpenGL are available on Linux, Android and Windows. On other
//! platforms, such as macOS and WebAssembly, the module compiles, but
//! [`GpuContext::new`] returns an error.

use crate::plane::Plane;
use crate::search::{BUCKETS, BlockTable, Entry, SPAN, Votes, X_FACTOR};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::pin::pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::{Context, Poll, Waker};
use core::time::Duration;
use std::panic::{AssertUnwindSafe, RefUnwindSafe, UnwindSafe, catch_unwind};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::Instant;

/// After this time the graphics card counts as failed.
const TIMEOUT: Duration = Duration::from_secs(2);
const WORKGROUP: u32 = 8;
/// Words before the pixels in the job buffer, see gpu.wgsl.
const JOB_HEADER: usize = 4 + 3 * BUCKETS;
/// Smallest picture for which [`Policy::Auto`] uses the graphics card.
const AUTO_PIXELS: usize = 512 * 512;
const VOTE_BYTES: u64 = (SPAN * SPAN + 1) as u64 * 4;
const LARGEST_BUFFER: u64 = 8 << 20;

/// Graphics interface.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Backend {
    /// Vulkan, or OpenGL if there is no Vulkan. Never a software renderer.
    #[default]
    Auto,
    /// Vulkan. Takes a software renderer if there is nothing else.
    Vulkan,
    /// OpenGL or OpenGL ES. Takes a software renderer if there is nothing else.
    Gl,
}

/// When an [`Encoder`](crate::Encoder) uses the graphics card.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Policy {
    /// Only where it was faster than the processor in measurements: for
    /// pictures of at least 512x512 pixels, and never with a software renderer.
    ///
    /// The limit comes from one integrated graphics card. Usual console
    /// pictures are far below it.
    /// In the 3D mode the upper and the lower half are searched separately, and the
    /// limit counts for each of them.
    #[default]
    Auto,
    /// For every motion search.
    Always,
}

/// The reason why a graphics card cannot be used.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GpuError(String);

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for GpuError {}

impl GpuError {
    fn new(reason: impl fmt::Display) -> Self {
        Self(reason.to_string())
    }
}

/// The first error of a context. Once set, the context is never used again.
type Failure = Arc<OnceLock<GpuError>>;

/// A graphics card that is ready to use.
///
/// Clones share the same card, so one context is enough for all encoders of a
/// program, also in different threads.
#[derive(Clone)]
pub struct GpuContext {
    shared: Arc<Shared>,
}

struct Shared {
    device: Option<Device>,
    failure: Failure,
    jobs: AtomicU32,
    name: String,
    backend: Backend,
    software: bool,
}

struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    hash_rows: wgpu::ComputePipeline,
    vote: wgpu::ComputePipeline,
}

// Types of wgpu do not have these traits. A panic inside of them ends the use of
// the context, and without these lines the feature would take the traits away
// from `Encoder`.
impl UnwindSafe for Shared {}
impl RefUnwindSafe for Shared {}
impl UnwindSafe for Buffers {}
impl RefUnwindSafe for Buffers {}

impl GpuContext {
    /// Opens a graphics card and compiles the shaders.
    ///
    /// Do this once at the start and not for every encoder, it takes much longer
    /// than encoding a frame. An error is the normal result on a computer without
    /// a suitable graphics card or driver.
    pub fn new(backend: Backend) -> Result<Self, GpuError> {
        let open = |b| contain(b, || Self::open(b, backend == Backend::Auto));
        match backend {
            Backend::Auto => open(Backend::Vulkan).or_else(|vulkan| {
                open(Backend::Gl)
                    .map_err(|gl| GpuError::new(format_args!("Vulkan: {vulkan}; OpenGL: {gl}")))
            }),
            _ => open(backend),
        }
    }

    /// The name of the graphics card, as reported by its driver.
    pub fn adapter_name(&self) -> &str {
        &self.shared.name
    }

    /// The interface in use, either [`Backend::Vulkan`] or [`Backend::Gl`].
    pub fn backend(&self) -> Backend {
        self.shared.backend
    }

    /// Whether the driver calculates on the processor, like Mesa llvmpipe.
    pub fn is_software(&self) -> bool {
        self.shared.software
    }

    /// The error that ended the use of this context, if there was one.
    ///
    /// The encoders continue without the graphics card. A new context is needed
    /// to use it again.
    pub fn failure(&self) -> Option<&GpuError> {
        self.shared.failure.get()
    }

    fn open(backend: Backend, hardware_only: bool) -> Result<Self, GpuError> {
        let backends = match backend {
            Backend::Gl => wgpu::Backends::GL,
            _ => wgpu::Backends::VULKAN,
        };
        // Creating an instance without any backend panics.
        if !wgpu::Instance::enabled_backend_features().contains(backends) {
            return Err(GpuError::new("not available on this platform"));
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::empty(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = finished(instance.enumerate_adapters(backends))?
            .into_iter()
            .filter(|a| {
                let flags = a.get_downlevel_capabilities().flags;
                flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
            })
            .min_by_key(|a| rank(a.get_info().device_type))
            .ok_or_else(|| GpuError::new("no adapter with compute shaders"))?;
        let info = adapter.get_info();
        let software = info.device_type == wgpu::DeviceType::Cpu;
        if software && hardware_only {
            return Err(GpuError::new(format_args!(
                "{} is a software renderer",
                info.name
            )));
        }
        let (device, queue) = finished(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits(),
            ..Default::default()
        }))?
        .map_err(GpuError::new)?;

        let failure = Failure::default();
        let f = failure.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            let _ = f.set(GpuError::new(e));
        }));
        let f = failure.clone();
        device.set_device_lost_callback(move |_, message| {
            let _ = f.set(GpuError::new(format_args!("device lost: {message}")));
        });
        let context = Self {
            shared: Arc::new(Shared {
                device: Some(Device::new(device, queue)),
                failure,
                jobs: AtomicU32::new(0),
                name: info.name,
                backend,
                software,
            }),
        };
        match context.failure() {
            Some(e) => Err(e.clone()),
            None => Ok(context),
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        release(self.backend, self.device.take(), &self.failure);
    }
}

impl fmt::Debug for GpuContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuContext")
            .field("adapter_name", &self.adapter_name())
            .field("backend", &self.backend())
            .field("is_software", &self.is_software())
            .field("failure", &self.failure())
            .finish()
    }
}

/// Runs everything that calls wgpu, because drivers and wgpu can panic when a
/// device is lost.
///
/// For OpenGL this happens on another thread: wgpu leaves the thread without a
/// current OpenGL context, but the caller may have one of its own.
fn contain<T: Send>(
    backend: Backend,
    f: impl FnOnce() -> Result<T, GpuError> + Send,
) -> Result<T, GpuError> {
    let result = if backend == Backend::Gl {
        thread::scope(|scope| {
            let thread = thread::Builder::new().spawn_scoped(scope, f)?;
            Ok(thread.join())
        })
        .map_err(|e: std::io::Error| GpuError::new(e))?
    } else {
        catch_unwind(AssertUnwindSafe(f))
    };
    result.unwrap_or_else(|e| {
        let text = e.downcast_ref::<String>().map(String::as_str);
        let text = text.or_else(|| e.downcast_ref::<&str>().copied());
        Err(GpuError::new(
            text.unwrap_or("panic in the graphics driver"),
        ))
    })
}

/// Objects of a failed device are leaked, because dropping them waits for the
/// device and wgpu ends the process if this fails in an unexpected way.
fn release<T: Send>(backend: Backend, objects: T, failure: &Failure) {
    if failure.get().is_some() {
        core::mem::forget(objects);
    } else {
        let _ = contain(backend, move || {
            drop(objects);
            Ok(())
        });
    }
}

/// The futures of the native backends are always ready.
fn finished<T>(future: impl Future<Output = T>) -> Result<T, GpuError> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => Ok(v),
        Poll::Pending => Err(GpuError::new("the graphics driver did not answer")),
    }
}

/// The result has to travel back every time, so a short way is preferred.
fn rank(kind: wgpu::DeviceType) -> u8 {
    match kind {
        wgpu::DeviceType::IntegratedGpu => 0,
        wgpu::DeviceType::DiscreteGpu => 1,
        wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => 2,
        wgpu::DeviceType::Cpu => 3,
    }
}

/// Only what the shaders need, because OpenGL ES 3.1 guarantees very little.
fn limits() -> wgpu::Limits {
    wgpu::Limits {
        max_storage_buffers_per_shader_stage: 3,
        max_storage_buffer_binding_size: LARGEST_BUFFER,
        max_buffer_size: LARGEST_BUFFER,
        max_compute_invocations_per_workgroup: WORKGROUP * WORKGROUP,
        max_compute_workgroup_size_x: WORKGROUP,
        max_compute_workgroup_size_y: WORKGROUP,
        max_compute_workgroup_size_z: 1,
        max_compute_workgroups_per_dimension: crate::MAX_DIMENSION as u32 / WORKGROUP,
        ..wgpu::Limits::downlevel_webgl2_defaults()
    }
}

impl Device {
    fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu.wgsl").into()),
        });
        let entry = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, true), entry(1, false), entry(2, false)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |name| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (hash_rows, vote) = (pipeline("hash_rows"), pipeline("vote"));
        Self {
            device,
            queue,
            layout,
            hash_rows,
            vote,
        }
    }
}

struct Buffers {
    job: wgpu::Buffer,
    votes: wgpu::Buffer,
    readback: wgpu::Buffer,
    bindings: wgpu::BindGroup,
}

impl Buffers {
    /// Every encoder has its own, because the size of its pictures is fixed.
    fn new(gpu: &Device, w: usize, h: usize) -> Self {
        let buffer = |size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as Usage;
        let words = JOB_HEADER + (w * h).div_ceil(2) + (w / 8) * (h / 8) * 3;
        let job = buffer(words as u64 * 4, Usage::STORAGE | Usage::COPY_DST);
        let hashes = buffer(((w - 7) * h) as u64 * 4, Usage::STORAGE);
        let votes = buffer(
            VOTE_BYTES,
            Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST,
        );
        let readback = buffer(VOTE_BYTES, Usage::MAP_READ | Usage::COPY_DST);
        let bindings = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &gpu.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: job.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: hashes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: votes.as_entire_binding(),
                },
            ],
        });
        Self {
            job,
            votes,
            readback,
            bindings,
        }
    }
}

/// The link of one encoder to a graphics card.
pub(crate) struct GpuSearch {
    context: GpuContext,
    policy: Policy,
    buffers: Option<Buffers>,
    job: Vec<u8>,
    /// Number of searches done by the graphics card.
    pub searches: u64,
}

impl GpuSearch {
    pub fn new(context: GpuContext, policy: Policy) -> Self {
        Self {
            context,
            policy,
            buffers: None,
            job: Vec::new(),
            searches: 0,
        }
    }

    /// Does the same as `count_votes` in the module `search`.
    ///
    /// Returns false without a change of `votes` if the processor has to do it.
    pub fn count_votes(&mut self, table: &BlockTable, prev: &Plane, votes: &mut Votes) -> bool {
        let shared = self.context.shared.clone();
        if shared.failure.get().is_some() || !self.is_worthwhile(prev) {
            return false;
        }
        let Some(gpu) = &shared.device else {
            return false;
        };
        let result = contain(shared.backend, || self.run(gpu, table, prev, votes));
        if let Err(e) = result {
            let _ = shared.failure.set(e);
            votes.clear();
            return false;
        }
        self.searches += 1;
        true
    }

    fn is_worthwhile(&self, prev: &Plane) -> bool {
        match self.policy {
            Policy::Always => true,
            Policy::Auto => !self.context.is_software() && prev.w * prev.h >= AUTO_PIXELS,
        }
    }

    fn run(
        &mut self,
        gpu: &Device,
        table: &BlockTable,
        prev: &Plane,
        votes: &mut Votes,
    ) -> Result<(), GpuError> {
        let shared = self.context.shared.clone();
        let number = shared.jobs.fetch_add(1, Ordering::Relaxed);
        let buffers = self
            .buffers
            .get_or_insert_with(|| Buffers::new(gpu, prev.w, prev.h));
        write_job(&mut self.job, number, table, prev);
        gpu.queue.write_buffer(&buffers.job, 0, &self.job);

        let mut commands = gpu.device.create_command_encoder(&Default::default());
        commands.clear_buffer(&buffers.votes, 0, None);
        {
            let mut pass = commands.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &buffers.bindings, &[]);
            let (n, h) = (prev.w as u32 - 7, prev.h as u32);
            pass.set_pipeline(&gpu.hash_rows);
            pass.dispatch_workgroups(n.div_ceil(WORKGROUP), h.div_ceil(WORKGROUP), 1);
            pass.set_pipeline(&gpu.vote);
            pass.dispatch_workgroups(n.div_ceil(WORKGROUP), (h - 7).div_ceil(WORKGROUP), 1);
        }
        commands.copy_buffer_to_buffer(&buffers.votes, 0, &buffers.readback, 0, VOTE_BYTES);
        let submission = gpu.queue.submit([commands.finish()]);
        if submission.is_none() {
            return Err(GpuError::new("the graphics card did not accept the work"));
        }

        let deadline = Instant::now() + TIMEOUT;
        let (sender, mapped) = mpsc::channel();
        buffers
            .readback
            .map_async(wgpu::MapMode::Read, .., move |r| {
                let _ = sender.send(r);
            });
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: submission,
                timeout: Some(TIMEOUT),
            })
            .map_err(GpuError::new)?;
        // Another thread that polls the same device may still be about to call.
        mapped
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(GpuError::new)?
            .map_err(GpuError::new)?;
        if let Some(e) = shared.failure.get() {
            return Err(e.clone());
        }
        let view = buffers
            .readback
            .get_mapped_range(..)
            .map_err(GpuError::new)?;
        let (counts, receipt) = view.split_at(VOTE_BYTES as usize - 4);
        if receipt != receipt_for(number).to_ne_bytes() {
            return Err(GpuError::new("the graphics card returned a wrong result"));
        }
        for (i, (count, bytes)) in votes
            .counts
            .iter_mut()
            .zip(counts.chunks_exact(4))
            .enumerate()
        {
            if bytes != [0; 4] {
                *count = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u16;
                votes.touched.push(i as u32);
            }
        }
        drop(view);
        buffers.readback.unmap();
        Ok(())
    }
}

impl Drop for GpuSearch {
    fn drop(&mut self) {
        let shared = &self.context.shared;
        release(shared.backend, self.buffers.take(), &shared.failure);
    }
}

/// The vote shader writes this value for the job number.
fn receipt_for(number: u32) -> u32 {
    (number | 1 << 31).wrapping_mul(X_FACTOR)
}

fn pair(a: u16, b: u16) -> u32 {
    a as u32 | (b as u32) << 16
}

fn write_job(job: &mut Vec<u8>, number: u32, table: &BlockTable, prev: &Plane) {
    let entries_at = JOB_HEADER + (prev.w * prev.h).div_ceil(2);
    let header = [
        prev.w as u32,
        prev.h as u32,
        entries_at as u32,
        number | 1 << 31,
    ];
    job.clear();
    job.reserve((entries_at + table.entries.len() * 3) * 4);
    let mut put = |word: u32| job.extend_from_slice(&word.to_ne_bytes());
    header.into_iter().for_each(&mut put);
    for (&filter, &head) in table.filter.iter().zip(&table.heads) {
        put(filter as u32);
        put((filter >> 32) as u32);
        put(head as u32);
    }
    let mut half = None;
    for y in 0..prev.h {
        let mut row = prev.row(y);
        if let (Some(a), [b, rest @ ..]) = (half, row) {
            put(pair(a, *b));
            row = rest;
        }
        let pairs = row.chunks_exact(2);
        half = pairs.remainder().first().copied();
        pairs.for_each(|p| put(pair(p[0], p[1])));
    }
    if let Some(a) = half {
        put(a as u32);
    }
    for &Entry { hash, x, y, next } in &table.entries {
        put(hash);
        put(x as u32 | (y as u32) << 16);
        put(next as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane::Rect;
    use crate::search::{Search, count_votes};
    use crate::{Config, Encoder, Level};
    use std::{env, eprintln, vec};

    /// With the environment variable `RETRO_CODEC_REQUIRE_GPU` a missing
    /// graphics card is an error, otherwise its tests are skipped.
    fn contexts() -> Vec<GpuContext> {
        [Backend::Vulkan, Backend::Gl]
            .into_iter()
            .filter_map(|backend| match GpuContext::new(backend) {
                Ok(c) => {
                    assert_eq!(c.backend(), backend);
                    eprintln!("tested on {backend:?}: {}", c.adapter_name());
                    Some(c)
                }
                Err(e) if env::var_os("RETRO_CODEC_REQUIRE_GPU").is_none() => {
                    eprintln!("SKIPPED {backend:?}: {e}");
                    None
                }
                Err(e) => panic!("{backend:?}: {e}"),
            })
            .collect()
    }

    /// Two pictures, the second one moved. Few `colours` give many equal blocks.
    fn pictures(w: usize, h: usize, colours: u32) -> [Plane; 2] {
        let mut r = colours;
        let map: Vec<u16> = (0..(w + 16) * (h + 16))
            .map(|i| {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if colours == 3 {
                    (i % 5 * 9 + i / (w + 16) % 3) as u16
                } else {
                    ((r >> 13) % colours) as u16
                }
            })
            .collect();
        [(3, 9), (10, 2)].map(|(dx, dy)| {
            let mut p = Plane::new(w, h);
            for y in 0..h {
                let from = (y + dy) * (w + 16) + dx;
                p.row_mut(y).copy_from_slice(&map[from..][..w]);
            }
            p
        })
    }

    fn blocks(w: usize, h: usize) -> Vec<Rect> {
        let all = (0..h.div_ceil(8)).flat_map(|y| (0..w.div_ceil(8)).map(move |x| (x * 8, y * 8)));
        all.map(|(x, y)| Rect {
            x,
            y,
            w: 8.min(w - x),
            h: 8.min(h - y),
        })
        .collect()
    }

    #[test]
    fn votes_are_equal() {
        for context in contexts() {
            for (w, h) in [
                (8, 8),
                (9, 8),
                (8, 23),
                (15, 9),
                (61, 43),
                (160, 144),
                (241, 159),
                (1023, 9),
                (1024, 1024),
            ] {
                for colours in [2, 3, 7, 0x1_0000] {
                    let [cur, prev] = pictures(w, h, colours);
                    let mut s = Search::new();
                    s.table.build(&cur, &blocks(w, h));
                    count_votes(&s.table, &prev, &mut s.hashes, &mut s.votes);
                    let mut gpu = GpuSearch::new(context.clone(), Policy::Always);
                    for _ in 0..2 {
                        let mut votes = Votes::new();
                        assert!(gpu.count_votes(&s.table, &prev, &mut votes));
                        assert!(votes.counts == s.votes.counts, "{w}x{h} {colours}");
                        votes.touched.sort_unstable();
                        s.votes.touched.sort_unstable();
                        assert_eq!(votes.touched, s.votes.touched);
                    }
                }
            }
        }
    }

    /// Breaks the context in the middle of a stream.
    fn check_failure(context: GpuContext, fail: impl Fn(&Device)) {
        let config = Config::new(64, 48).level(Level::Max).keyframe_interval(0);
        let [mut a, mut b] = [(); 2].map(|()| Encoder::new(config).unwrap());
        a.attach_gpu(&context, Policy::Always);
        let mut searches = 0;
        for t in 0..12 {
            if t == 6 {
                searches = a.gpu_searches();
                assert!(searches >= 5);
                assert_eq!(context.failure(), None);
                fail(context.shared.device.as_ref().unwrap());
            }
            let [_, p] = pictures(64 + t, 48, 0x8000);
            let frame: Vec<u16> = (0..48).flat_map(|y| p.row(y)[t..].to_vec()).collect();
            assert_eq!(a.encode(&frame).unwrap(), b.encode(&frame).unwrap(), "{t}");
        }
        assert_eq!(a.gpu_searches(), searches);
        eprintln!("  failure: {}", context.failure().unwrap());
        // Encoders attached later do not use it either.
        b.attach_gpu(&context, Policy::Always);
        b.encode(&vec![9; 64 * 48]).unwrap();
        assert_eq!(b.gpu_searches(), 0);
    }

    #[test]
    fn device_loss_falls_back() {
        for context in contexts() {
            check_failure(context, |gpu| gpu.device.destroy());
        }
    }

    #[test]
    fn driver_errors_fall_back() {
        for context in contexts() {
            check_failure(context, |gpu| {
                let _ = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: LARGEST_BUFFER * 2,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
            });
        }
    }

    #[test]
    fn panics_become_errors() {
        for backend in [Backend::Vulkan, Backend::Gl] {
            let e = contain::<()>(backend, || panic!("expected panic of this test"));
            assert_eq!(e, Err(GpuError::new("expected panic of this test")));
        }
    }

    #[test]
    fn opengl_never_runs_on_the_thread_of_the_caller() {
        let here = thread::current().id();
        let other = contain(Backend::Gl, || Ok(thread::current().id()));
        assert_ne!(other, Ok(here));
    }
}
