// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::frame::check_buffer;
use crate::layout::Layout;
use crate::packet::{self, KEY_HEADER, SEQUENCE_MASK, SHORT_HEADER};
use crate::part::EncoderPart;
use crate::split::{self, InTurn, Parts};
use crate::{Config, Error};
use alloc::vec::Vec;
use core::fmt;

/// Value of `since_key` that forces a keyframe.
const KEY_WANTED: u32 = u32::MAX;

/// Turns frames into packets.
///
/// ```
/// use retro_codec::{Config, Encoder, Level};
///
/// let mut encoder = Encoder::new(Config::new(160, 144).level(Level::Max))?;
/// let packet = encoder.encode(&[0; 160 * 144])?;
/// assert!(!packet.is_empty());
/// # Ok::<(), retro_codec::Error>(())
/// ```
pub struct Encoder {
    config: Config,
    /// From top to bottom, together they are the picture.
    parts: Vec<EncoderPart>,
    chain: u32,
    sequence: u8,
    since_key: u32,
    out: Vec<u8>,
}

impl Encoder {
    /// Creates an encoder. Its first packet is a keyframe.
    ///
    /// Returns [`Error::InvalidDimensions`] if width or height is not
    /// supported.
    pub fn new(config: Config) -> Result<Self, Error> {
        config.validate()?;
        let heights = split::heights(config.height, split::preferred(&config));
        Ok(Self {
            config,
            parts: heights
                .map(|height| EncoderPart::new(Config { height, ..config }))
                .collect(),
            chain: 0,
            sequence: 0,
            since_key: KEY_WANTED,
            out: Vec::new(),
        })
    }

    /// The settings of this encoder.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Makes the next packet a keyframe.
    ///
    /// Call this when a receiver joins or reports a decoder error.
    pub fn request_keyframe(&mut self) {
        self.since_key = KEY_WANTED;
    }

    /// Lets a graphics card do the motion search. Only with the feature `gpu`.
    ///
    /// The packets stay the same. If the graphics card fails, the processor
    /// takes over, see [`GpuContext::failure`](crate::gpu::GpuContext::failure).
    /// This is slower for usual console pictures, see the [module](crate::gpu).
    #[cfg(feature = "gpu")]
    pub fn attach_gpu(&mut self, context: &crate::gpu::GpuContext, policy: crate::gpu::Policy) {
        for part in &mut self.parts {
            part.search.gpu = Some(crate::gpu::GpuSearch::new(context.clone(), policy));
        }
    }

    /// Ends the use of the graphics card. Only with the feature `gpu`.
    #[cfg(feature = "gpu")]
    pub fn detach_gpu(&mut self) {
        for part in &mut self.parts {
            part.search.gpu = None;
        }
    }

    /// Number of motion searches done by the attached graphics card. Only with
    /// the feature `gpu`.
    ///
    /// Many frames need no search. The number stays 0 if
    /// [`Policy::Auto`](crate::gpu::Policy::Auto) decides against the graphics card.
    #[cfg(feature = "gpu")]
    pub fn gpu_searches(&self) -> u64 {
        let links = self.parts.iter().filter_map(|p| p.search.gpu.as_ref());
        links.map(|g| g.searches).sum()
    }

    /// Encodes a frame of `width * height` pixels without gaps between rows.
    ///
    /// The packet is complete, nothing is held back. A frame equal to the
    /// previous one gives a packet of three bytes, unless a keyframe is due. After an error, which can only
    /// be [`Error::InvalidBuffer`], the encoder continues as if the call had
    /// not happened.
    pub fn encode(&mut self, frame: &[u16]) -> Result<&[u8], Error> {
        let (w, h) = (self.config.width, self.config.height);
        if frame.len() != w * h {
            return Err(Error::InvalidBuffer);
        }
        self.encode_with_stride(frame, w)
    }

    /// Like [`encode`](Self::encode) for a buffer in which rows start every
    /// `stride` pixels.
    ///
    /// The buffer has to reach at least to the end of the last row. Everything
    /// between and after the rows is ignored.
    pub fn encode_with_stride(&mut self, frame: &[u16], stride: usize) -> Result<&[u8], Error> {
        let (w, h) = (self.config.width, self.config.height);
        check_buffer(frame.len(), w, h, stride)?;
        self.load(frame, stride);
        Ok(self.encode_current(&InTurn))
    }

    /// Encodes a frame in another colour format.
    ///
    /// Rows start every `stride` elements of `frame`. **Elements are not pixels:** for
    /// [`Bytes::Rgba`](crate::layout::Bytes::Rgba) without gaps `stride` is
    /// `width * 4`, for formats with one number per pixel it is `width`. A value that is
    /// too small gives [`Error::InvalidBuffer`]. The module [`layout`](crate::layout) lists the formats.
    ///
    /// Bits that [`Config::format`] cannot store are cut off, so for 8 bit input
    /// the codec is only lossless if they carry no information. Otherwise this is
    /// the same as [`encode_with_stride`](Self::encode_with_stride).
    pub fn encode_from<L: Layout>(
        &mut self,
        layout: L,
        frame: &[L::Element],
        stride: usize,
    ) -> Result<&[u8], Error> {
        let (w, h) = (self.config.width, self.config.height);
        let n = w * layout.elements_per_pixel();
        check_buffer(frame.len(), n, h, stride)?;
        let format = self.config.format;
        for (src, dst) in frame.chunks(stride).zip(rows(&mut self.parts)) {
            layout.load(format, &src[..n], dst);
        }
        Ok(self.encode_current(&InTurn))
    }

    /// Like [`encode`](Self::encode) for a frame with the right size, with a choice who
    /// does the parts. The packet does not depend on it.
    #[cfg(feature = "async")]
    pub(crate) fn encode_by(&mut self, frame: &[u16], workers: &impl Parts) -> &[u8] {
        self.load(frame, self.config.width);
        self.encode_current(workers)
    }

    fn load(&mut self, frame: &[u16], stride: usize) {
        let mask = self.config.format.mask();
        for (src, dst) in frame.chunks(stride).zip(rows(&mut self.parts)) {
            for (d, s) in dst.iter_mut().zip(src) {
                *d = s & mask;
            }
        }
    }

    fn encode_current(&mut self, workers: &impl Parts) -> &[u8] {
        self.out.clear();
        self.sequence = self.sequence.wrapping_add(1) & SEQUENCE_MASK;
        let interval = self.config.keyframe_interval;
        if self.since_key == KEY_WANTED || interval != 0 && self.since_key + 1 >= interval {
            self.since_key = 0;
            self.key(workers);
        } else {
            self.since_key = (self.since_key + 1).min(KEY_WANTED - 1);
            if self.parts.iter().any(EncoderPart::is_changed) {
                self.inter(workers);
            } else {
                self.repeat();
            }
        }
        &self.out
    }

    fn repeat(&mut self) {
        self.out
            .extend_from_slice(&[packet::REPEAT << 6 | self.sequence, 0, 0]);
        let crc = packet::crc16(self.chain, &self.out, SHORT_HEADER);
        self.out[SHORT_HEADER - 2..].copy_from_slice(&crc);
    }

    fn key(&mut self, workers: &impl Parts) {
        workers.run(&mut self.parts, true, EncoderPart::key);
        self.chain = 0;
        self.out.push(packet::KEY << 6 | self.sequence);
        self.out.push(packet::pack_settings(&self.config));
        self.out
            .extend_from_slice(&(self.config.width as u16).to_le_bytes());
        self.out
            .extend_from_slice(&(self.config.height as u16).to_le_bytes());
        self.out.extend_from_slice(&[0; 2]);
        if self.config.is_3d() {
            self.out.push(self.parts.len() as u8);
        }
        self.seal(KEY_HEADER);
    }

    fn inter(&mut self, workers: &impl Parts) {
        let worth = self.parts.iter().all(is_much_work);
        workers.run(&mut self.parts, worth, EncoderPart::inter);
        self.out
            .extend_from_slice(&[packet::INTER << 6 | self.sequence, 0, 0]);
        self.seal(SHORT_HEADER);
    }

    /// Appends the payloads and fills in the checksum in the last two bytes of the header.
    fn seal(&mut self, header: usize) {
        if let [first, rest @ ..] = &self.parts[..] {
            if !rest.is_empty() {
                split::push_length(&mut self.out, first.payload.len());
            }
        }
        for part in &self.parts {
            self.out.extend_from_slice(&part.payload);
        }
        let crc = packet::crc16(self.chain, &self.out, header);
        self.chain = packet::next_chain(self.chain, &self.out, header);
        self.out[header - 2..header].copy_from_slice(&crc);
    }
}

/// The rows of the picture that is encoded next.
fn rows(parts: &mut [EncoderPart]) -> impl Iterator<Item = &mut [u16]> {
    parts.iter_mut().flat_map(|p| p.state.cur.rows_mut())
}

/// Tells whether enough rows changed to be worth another thread.
fn is_much_work(part: &EncoderPart) -> bool {
    const ROWS: usize = 8;
    let (cur, old) = (&part.state.cur, &part.state.refs[0]);
    let changed = (0..cur.h).filter(|&y| cur.row(y) != old.row(y));
    changed.take(ROWS).count() == ROWS
}

impl fmt::Debug for Encoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encoder")
            .field("config", self.config())
            .finish_non_exhaustive()
    }
}
