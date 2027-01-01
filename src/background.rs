// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::frame::check_buffer;
use crate::layout::Layout;
use crate::split::Parts;
use crate::{Area, Config, Decoder, Encoder, Error, PixelFormat};
use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::AbortHandle;

trait Work: Send + 'static {
    type Input: Send + 'static;
    type Output: Send + 'static;
    fn work(&mut self, input: Self::Input) -> Self::Output;
}

struct Lanes<W: Work> {
    /// Missing while a thread works.
    idle: Option<W>,
    input: VecDeque<W::Input>,
    output: VecDeque<W::Output>,
    pending: usize,
    stopped: bool,
}

struct Queue<W: Work> {
    lanes: Mutex<Lanes<W>>,
    ready: Notify,
    runtime: Handle,
}

impl<W: Work> Queue<W> {
    fn new(work: W, runtime: &Handle) -> Self {
        Self {
            lanes: Mutex::new(Lanes {
                idle: Some(work),
                input: VecDeque::new(),
                output: VecDeque::new(),
                pending: 0,
                stopped: false,
            }),
            ready: Notify::new(),
            runtime: runtime.clone(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Lanes<W>> {
        self.lanes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn submit(self: &Arc<Self>, input: W::Input) -> Result<(), Error> {
        let work = {
            let mut lanes = self.lock();
            if lanes.stopped {
                return Err(Error::Stopped);
            }
            lanes.input.push_back(input);
            lanes.pending += 1;
            lanes.idle.take()
        };
        if work.is_some() {
            let worker = Worker {
                queue: self.clone(),
                work,
            };
            self.runtime.spawn_blocking(move || worker.run());
        }
        Ok(())
    }

    fn retrieve(&self) -> Option<W::Output> {
        let mut lanes = self.lock();
        let output = lanes.output.pop_front()?;
        lanes.pending -= 1;
        Some(output)
    }

    async fn next(&self) -> Option<W::Output> {
        loop {
            let ready = self.ready.notified();
            {
                let mut lanes = self.lock();
                if let Some(output) = lanes.output.pop_front() {
                    lanes.pending -= 1;
                    let more = !lanes.output.is_empty();
                    drop(lanes);
                    if more {
                        self.ready.notify_one();
                    }
                    return Some(output);
                }
                if lanes.stopped {
                    return None;
                }
            }
            ready.await;
        }
    }

    /// Discards everything that is not finished, also the output of a running worker.
    fn stop(&self) {
        let mut lanes = self.lock();
        lanes.stopped = true;
        lanes.input.clear();
        lanes.pending = lanes.output.len();
        drop(lanes);
        self.ready.notify_waiters();
    }
}

/// Stops the queue when the runtime drops the task that owns this.
struct Watch<W: Work>(Weak<Queue<W>>);

impl<W: Work> Drop for Watch<W> {
    fn drop(&mut self) {
        if let Some(queue) = self.0.upgrade() {
            queue.stop();
        }
    }
}

/// The side of the application. Dropping it ends the work.
struct Background<W: Work> {
    queue: Arc<Queue<W>>,
    watch: AbortHandle,
}

impl<W: Work> Background<W> {
    fn new(work: W, runtime: &Handle) -> Self {
        let queue = Arc::new(Queue::new(work, runtime));
        let watch = Watch(Arc::downgrade(&queue));
        let task = runtime.spawn(async move {
            let _watch = watch;
            core::future::pending::<()>().await;
        });
        Self {
            queue,
            watch: task.abort_handle(),
        }
    }
}

impl<W: Work> Drop for Background<W> {
    fn drop(&mut self) {
        self.queue.stop();
        self.watch.abort();
    }
}

/// Has the codec while a thread works, and stops the queue if it cannot give it back.
struct Worker<W: Work> {
    queue: Arc<Queue<W>>,
    work: Option<W>,
}

impl<W: Work> Worker<W> {
    fn run(mut self) {
        while let Some(work) = &mut self.work {
            let input = {
                let mut lanes = self.queue.lock();
                let Some(input) = lanes.input.pop_front() else {
                    lanes.idle = self.work.take();
                    return;
                };
                input
            };
            let output = work.work(input);
            let mut lanes = self.queue.lock();
            if !lanes.stopped {
                lanes.output.push_back(output);
                drop(lanes);
                self.queue.ready.notify_one();
            }
        }
    }
}

impl<W: Work> Drop for Worker<W> {
    fn drop(&mut self) {
        if self.work.is_some() {
            self.queue.stop();
        }
    }
}

/// Lets another thread of the runtime do the second part of a picture.
///
/// This cannot block forever: the other thread is only waited for after it has started,
/// and then it waits for nothing itself. If it has not started in time, this thread does
/// both parts.
struct Together {
    runtime: Handle,
    /// A task of an earlier picture has not started yet, so all threads are busy.
    waiting: Arc<AtomicBool>,
}

enum Slot<T> {
    Waiting(T),
    Running,
    Done(T),
    Panicked,
}

struct Desk<T> {
    slot: Mutex<Slot<T>>,
    done: Condvar,
}

impl<T> Desk<T> {
    fn swap(&self, new: Slot<T>) -> Slot<T> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        core::mem::replace(&mut slot, new)
    }

    /// Takes the part if nobody has started with it.
    fn claim(&self) -> Option<T> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match core::mem::replace(&mut *slot, Slot::Running) {
            Slot::Waiting(part) => Some(part),
            other => {
                *slot = other;
                None
            }
        }
    }

    fn wait(&self) -> T {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match core::mem::replace(&mut *slot, Slot::Running) {
                Slot::Done(part) => return part,
                Slot::Waiting(_) => unreachable!("only waits for a part that was claimed"),
                Slot::Panicked => panic!("the thread with the second part panicked"),
                Slot::Running => {
                    slot = self.done.wait(slot).unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }
}

/// Wakes the waiting thread, also after a panic.
struct Report<'a, T> {
    desk: &'a Desk<T>,
    part: Option<T>,
}

impl<T> Drop for Report<'_, T> {
    fn drop(&mut self) {
        self.desk
            .swap(self.part.take().map_or(Slot::Panicked, Slot::Done));
        self.desk.done.notify_one();
    }
}

impl Together {
    fn new(runtime: &Handle) -> Self {
        Self {
            runtime: runtime.clone(),
            waiting: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Parts for Together {
    fn run<T: Send + 'static>(&self, parts: &mut Vec<T>, worth: bool, work: fn(&mut T)) {
        let alone = !worth || parts.len() != 2 || self.waiting.swap(true, Ordering::Relaxed);
        let second = if alone { None } else { parts.pop() };
        let Some(second) = second else {
            parts.iter_mut().for_each(work);
            return;
        };
        let desk = Arc::new(Desk {
            slot: Mutex::new(Slot::Waiting(second)),
            done: Condvar::new(),
        });
        let (other, waiting) = (desk.clone(), self.waiting.clone());
        self.runtime.spawn_blocking(move || {
            waiting.store(false, Ordering::Relaxed);
            if let Some(mut part) = other.claim() {
                let mut report = Report {
                    desk: &other,
                    part: None,
                };
                work(&mut part);
                report.part = Some(part);
            }
        });
        parts.iter_mut().for_each(work);
        let second = match desk.claim() {
            Some(mut part) => {
                work(&mut part);
                part
            }
            None => desk.wait(),
        };
        parts.push(second);
    }
}

struct Encoding {
    encoder: Encoder,
    together: Together,
    key_wanted: Arc<AtomicBool>,
}

impl Work for Encoding {
    type Input = Vec<u16>;
    type Output = Vec<u8>;

    fn work(&mut self, frame: Vec<u16>) -> Vec<u8> {
        if self.key_wanted.swap(false, Ordering::Relaxed) {
            self.encoder.request_keyframe();
        }
        // The size was checked before.
        self.encoder.encode_by(&frame, &self.together).to_vec()
    }
}

/// An [`Encoder`] that works in the background. Only with the feature `async`.
///
/// Every submitted frame gives exactly one packet, in the same order and with the
/// same content as from the [`Encoder`]. [`submit`](Self::submit) never waits for the
/// encoder. The packets are fetched with [`retrieve`](Self::retrieve), which returns at
/// once, or with [`next`](Self::next), which waits.
///
/// All methods take `&self` and can be called from every thread, also from outside of
/// the runtime. To submit in one place and retrieve in another, put it in an `Arc`.
/// Dropping it discards the frames that are still waiting.
///
/// The encoder runs on the threads that tokio has for blocking work, and only while
/// there are frames. In the 3D mode it uses a second one for the lower half of a picture if
/// that is worth it and a thread is free. When the runtime is shut down, waiting frames and a frame that is
/// being encoded give no packet, and [`submit`](Self::submit) returns
/// [`Error::Stopped`]. Finished packets can still be retrieved.
///
/// ```
/// use retro_codec::layout::{Bytes, Packed32};
/// use retro_codec::{AsyncDecoder, AsyncEncoder, Config, Decoder, Encoder};
///
/// let runtime = tokio::runtime::Runtime::new().unwrap();
/// let encoder = Encoder::new(Config::new(240, 160))?;
/// let encoder = AsyncEncoder::new(encoder, runtime.handle());
/// let decoder = AsyncDecoder::new(Decoder::new(), Bytes::Rgba, runtime.handle());
///
/// let screen = vec![0x00ff_8000_u32; 240 * 160];
/// encoder.submit_from(Packed32::Xrgb8888, &screen, 240)?;
///
/// runtime.block_on(async {
///     let packet = encoder.next().await.unwrap();
///     decoder.submit(packet)?;
///     let frame = decoder.next().await.unwrap()?;
///     assert_eq!(frame.data[..4], [255, 132, 0, 255]);
///     Ok::<(), retro_codec::Error>(())
/// })?;
/// # Ok::<(), retro_codec::Error>(())
/// ```
pub struct AsyncEncoder {
    background: Background<Encoding>,
    key_wanted: Arc<AtomicBool>,
    config: Config,
}

impl AsyncEncoder {
    /// Moves an encoder to the background of a runtime.
    pub fn new(encoder: Encoder, runtime: &Handle) -> Self {
        let config = *encoder.config();
        let key_wanted = Arc::new(AtomicBool::new(false));
        let work = Encoding {
            encoder,
            together: Together::new(runtime),
            key_wanted: key_wanted.clone(),
        };
        Self {
            background: Background::new(work, runtime),
            key_wanted,
            config,
        }
    }

    /// The settings of the encoder.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Copies a frame of `width * height` pixels and returns without waiting.
    ///
    /// After an error there will be no packet for this frame.
    ///
    /// Frames wait if they arrive faster than they are encoded, and there is no limit.
    /// An application that must not fall behind leaves out frames while
    /// [`pending`](Self::pending) is high. This never harms the stream, in contrast to
    /// leaving out packets.
    pub fn submit(&self, frame: &[u16]) -> Result<(), Error> {
        if frame.len() != self.config.width * self.config.height {
            return Err(Error::InvalidBuffer);
        }
        self.background.queue.submit(frame.to_vec())
    }

    /// Like [`submit`](Self::submit) for another colour format and rows that start
    /// every `stride` elements, see [`Encoder::encode_from`].
    pub fn submit_from<L: Layout>(
        &self,
        layout: L,
        frame: &[L::Element],
        stride: usize,
    ) -> Result<(), Error> {
        let (w, h) = (self.config.width, self.config.height);
        let n = w * layout.elements_per_pixel();
        check_buffer(frame.len(), n, h, stride)?;
        let mut pixels = vec![0; w * h];
        for (src, dst) in frame.chunks(stride).zip(pixels.chunks_exact_mut(w)) {
            layout.load(self.config.format, &src[..n], dst);
        }
        self.background.queue.submit(pixels)
    }

    /// Makes the packet of the next frame that is not yet being encoded a keyframe.
    pub fn request_keyframe(&self) {
        self.key_wanted.store(true, Ordering::Relaxed);
    }

    /// The next packet, or `None` if there is no finished one at the moment.
    pub fn retrieve(&self) -> Option<Vec<u8>> {
        self.background.queue.retrieve()
    }

    /// Waits for the next packet, also if its frame was not submitted yet.
    ///
    /// `None` means that the runtime was shut down and no more packets will come. No packet is
    /// lost if the future is dropped, for example by `tokio::select!`.
    pub async fn next(&self) -> Option<Vec<u8>> {
        self.background.queue.next().await
    }

    /// Number of submitted frames whose packets were not retrieved yet.
    pub fn pending(&self) -> usize {
        self.background.queue.lock().pending
    }
}

impl fmt::Debug for AsyncEncoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncEncoder")
            .field("config", &self.config)
            .field("pending", &self.pending())
            .finish_non_exhaustive()
    }
}

struct Decoding<L> {
    decoder: Decoder,
    together: Together,
    layout: L,
}

impl<L: Layout> Work for Decoding<L> {
    type Input = Vec<u8>;
    type Output = Result<DecodedFrame<L::Element>, Error>;

    fn work(&mut self, packet: Vec<u8>) -> Self::Output {
        let frame = self.decoder.decode_by(&packet, &self.together)?;
        let (width, height) = (frame.width(), frame.height());
        let stride = width * self.layout.elements_per_pixel();
        let mut data = vec![L::Element::default(); stride * height];
        frame.write_to(self.layout, &mut data, stride)?;
        Ok(DecodedFrame {
            width,
            height,
            format: frame.format(),
            data,
            changes: frame.changes().collect(),
        })
    }
}

/// A picture from an [`AsyncDecoder`]. Only with the feature `async`.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct DecodedFrame<E> {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Format in which the stream stores the pixels.
    pub format: PixelFormat,
    /// The picture in the layout of the decoder, without gaps between the rows.
    pub data: Vec<E>,
    /// The parts that differ from the previous picture, see
    /// [`Frame::changes`](crate::Frame::changes).
    pub changes: Vec<Area>,
}

/// A [`Decoder`] that works in the background. Only with the feature `async`.
///
/// Every submitted packet gives exactly one result, in the same order as from the
/// [`Decoder`]: a picture in the chosen [`layout`](crate::layout), or an error. After an
/// error request a keyframe from the sender, as with [`Decoder::decode`].
///
/// Threads, the runtime and waiting work as described at [`AsyncEncoder`], which also has
/// an example.
pub struct AsyncDecoder<L: Layout> {
    background: Background<Decoding<L>>,
}

impl<L: Layout> AsyncDecoder<L> {
    /// Moves a decoder to the background of a runtime. Its pictures get the colour
    /// format `layout`.
    pub fn new(decoder: Decoder, layout: L, runtime: &Handle) -> Self {
        let work = Decoding {
            decoder,
            together: Together::new(runtime),
            layout,
        };
        Self {
            background: Background::new(work, runtime),
        }
    }

    /// Submits the next packet and returns without waiting.
    ///
    /// Packets wait if they arrive faster than they are decoded, and there is no limit.
    /// The only error is [`Error::Stopped`]. Errors of the packet come from
    /// [`retrieve`](Self::retrieve) and [`next`](Self::next).
    pub fn submit(&self, packet: Vec<u8>) -> Result<(), Error> {
        self.background.queue.submit(packet)
    }

    /// The next result, or `None` if there is no finished one at the moment.
    pub fn retrieve(&self) -> Option<Result<DecodedFrame<L::Element>, Error>> {
        self.background.queue.retrieve()
    }

    /// Waits for the next result, also if its packet was not submitted yet.
    ///
    /// `None` means that the runtime was shut down and no more results will come. No result is
    /// lost if the future is dropped, for example by `tokio::select!`.
    pub async fn next(&self) -> Option<Result<DecodedFrame<L::Element>, Error>> {
        self.background.queue.next().await
    }

    /// Number of submitted packets whose results were not retrieved yet.
    pub fn pending(&self) -> usize {
        self.background.queue.lock().pending
    }
}

impl<L: Layout> fmt::Debug for AsyncDecoder<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncDecoder")
            .field("pending", &self.pending())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Fragile;

    impl Work for Fragile {
        type Input = u32;
        type Output = u32;

        fn work(&mut self, input: u32) -> u32 {
            assert!(input != 3, "expected panic of this test");
            input
        }
    }

    #[test]
    fn a_panic_stops_the_queue() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let background = Background::new(Fragile, runtime.handle());
        let queue = &background.queue;
        for i in 1..=5 {
            let _ = queue.submit(i);
        }
        let results = runtime.block_on(async {
            let all = async { [queue.next().await, queue.next().await, queue.next().await] };
            tokio::time::timeout(Duration::from_secs(20), all).await
        });
        assert_eq!(results.unwrap(), [Some(1), Some(2), None]);
        assert_eq!(queue.submit(6), Err(Error::Stopped));
        assert_eq!(queue.lock().pending, 0);
    }

    fn count_up(part: &mut u32) {
        assert!(*part != 7, "expected panic of this test");
        *part += 1;
    }

    #[test]
    fn two_parts_together() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let together = Together::new(runtime.handle());
        for worth in [true, false] {
            for mut parts in [vec![5], vec![5, 15]] {
                for _ in 0..1000 {
                    together.run(&mut parts, worth, |p| *p += 1);
                }
                assert!(parts == [1005] || parts == [1005, 1015]);
            }
        }
    }

    /// A task that never starts must not be waited for, and there is never more than one.
    #[test]
    fn busy_threads_are_not_waited_for() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let (end, wait) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || wait.recv());
        let together = Together::new(runtime.handle());
        let mut parts = vec![10, 20];
        for _ in 0..100 {
            together.run(&mut parts, true, count_up);
        }
        assert_eq!(parts, [110, 120]);
        assert_eq!(Arc::strong_count(&together.waiting), 2);
        drop(end);
    }

    #[test]
    fn a_panic_in_either_part_arrives() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for parts in [[7, 1], [1, 7]] {
            for _ in 0..50 {
                let together = Together::new(runtime.handle());
                let mut parts = parts.to_vec();
                let work = || together.run(&mut parts, true, count_up);
                std::panic::catch_unwind(core::panic::AssertUnwindSafe(work)).unwrap_err();
            }
        }
    }
}
