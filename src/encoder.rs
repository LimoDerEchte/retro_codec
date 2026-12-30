// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::frame::check_buffer;
use crate::motion::{Motion, mismatches, same};
use crate::packet::{self, KEY_HEADER, SEQUENCE_MASK, SHORT_HEADER};
use crate::plane::Rect;
use crate::range::RangeEncoder;
use crate::search::Search;
use crate::state::{MAX_ENTRIES, Mode, State};
use crate::{Config, Error, Level};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

const SEARCH_RESULTS: usize = 24;
const RECENT_MOTIONS: usize = 6;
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
    state: State,
    search: Search,
    since_key: u32,
    /// Sum of the main motions since each reference picture.
    offsets: Vec<(i32, i32)>,
    changed: Vec<Rect>,
    candidates: Vec<Motion>,
    /// For each candidate one bit per changed block it predicts exactly.
    covers: Vec<u64>,
    recent: Vec<Motion>,
    /// Per old colour the most frequent new colour and above it a count.
    majority: Vec<u32>,
    out: Vec<u8>,
}

impl Encoder {
    /// Creates an encoder. Its first packet is a keyframe.
    ///
    /// Returns [`Error::InvalidDimensions`] if width or height is not
    /// supported.
    pub fn new(config: Config) -> Result<Self, Error> {
        config.validate()?;
        Ok(Self {
            state: State::new(config),
            search: Search::new(),
            since_key: KEY_WANTED,
            offsets: vec![(0, 0); config.level.references()],
            changed: Vec::new(),
            candidates: Vec::new(),
            covers: Vec::new(),
            recent: Vec::new(),
            majority: vec![0; 1 << 16],
            out: Vec::new(),
        })
    }

    /// The settings of this encoder.
    pub fn config(&self) -> &Config {
        &self.state.config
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
        self.search.gpu = Some(crate::gpu::GpuSearch::new(context.clone(), policy));
    }

    /// Ends the use of the graphics card. Only with the feature `gpu`.
    #[cfg(feature = "gpu")]
    pub fn detach_gpu(&mut self) {
        self.search.gpu = None;
    }

    /// Number of motion searches done by the attached graphics card. Only with
    /// the feature `gpu`.
    ///
    /// Many frames need no search. The number stays 0 if
    /// [`Policy::Auto`](crate::gpu::Policy::Auto) decides against the graphics card.
    #[cfg(feature = "gpu")]
    pub fn gpu_searches(&self) -> u64 {
        self.search.gpu.as_ref().map_or(0, |g| g.searches)
    }

    /// Encodes a frame of `width * height` pixels without gaps between rows.
    ///
    /// The packet is complete, nothing is held back. A frame equal to the
    /// previous one gives a packet of three bytes, unless a keyframe is due. After an error, which can only
    /// be [`Error::InvalidBuffer`], the encoder continues as if the call had
    /// not happened.
    pub fn encode(&mut self, frame: &[u16]) -> Result<&[u8], Error> {
        let (w, h) = (self.state.cur.w, self.state.cur.h);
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
        let (w, h) = (self.state.cur.w, self.state.cur.h);
        check_buffer(frame.len(), w, h, stride)?;
        let mask = self.state.config.format.mask();
        for (y, src) in frame.chunks(stride).take(h).enumerate() {
            for (d, s) in self.state.cur.row_mut(y).iter_mut().zip(src) {
                *d = s & mask;
            }
        }
        self.out.clear();
        self.state.sequence = self.state.sequence.wrapping_add(1) & SEQUENCE_MASK;
        let interval = self.state.config.keyframe_interval;
        if self.since_key == KEY_WANTED || interval != 0 && self.since_key + 1 >= interval {
            self.since_key = 0;
            self.key();
        } else {
            self.since_key = (self.since_key + 1).min(KEY_WANTED - 1);
            if self.state.cur.px == self.state.refs[0].px {
                self.repeat();
            } else {
                self.inter();
            }
        }
        Ok(&self.out)
    }

    fn repeat(&mut self) {
        let s = &self.state;
        self.out
            .extend_from_slice(&[packet::REPEAT << 6 | s.sequence, 0, 0]);
        let crc = packet::crc16(s.chain, &self.out, SHORT_HEADER);
        self.out[SHORT_HEADER - 2..].copy_from_slice(&crc);
    }

    fn key(&mut self) {
        let s = &mut self.state;
        s.reset();
        self.offsets.fill((0, 0));
        self.out.push(packet::KEY << 6 | s.sequence);
        self.out
            .push(packet::pack_settings(s.config.level, s.config.format));
        self.out
            .extend_from_slice(&(s.config.width as u16).to_le_bytes());
        self.out
            .extend_from_slice(&(s.config.height as u16).to_le_bytes());
        self.out.extend_from_slice(&[0; 2]);
        let mut rc = RangeEncoder::new(&mut self.out);
        // Coding only fails while decoding, here and in `inter`.
        let _ = s.code_pixels(&mut rc, false);
        rc.finish();
        self.seal(KEY_HEADER);
    }

    fn inter(&mut self) {
        self.choose_motions();
        let s = &mut self.state;
        self.out
            .extend_from_slice(&[packet::INTER << 6 | s.sequence, 0, 0]);
        let mut rc = RangeEncoder::new(&mut self.out);
        let _ = s.code_entries(&mut rc);
        if s.has_map() {
            s.code_map(&mut rc, Some(&self.majority));
        }
        choose_modes(s);
        let _ = s.code_modes(&mut rc);
        s.build_prediction();
        let _ = s.code_pixels(&mut rc, true);
        rc.finish();
        s.finish_modes();
        self.track_offsets();
        self.seal(SHORT_HEADER);
    }

    /// Fills in the checksum in the last two bytes of the header.
    fn seal(&mut self, header: usize) {
        let s = &mut self.state;
        let crc = packet::crc16(s.chain, &self.out, header);
        s.chain = packet::next_chain(s.chain, &self.out, header);
        self.out[header - 2..header].copy_from_slice(&crc);
        s.push_reference();
    }

    /// Fills the list of motions with those that predict most of the changed blocks.
    fn choose_motions(&mut self) {
        let s = &mut self.state;
        s.entries.clear();
        s.entries.push(Motion::default());
        self.changed.clear();
        for by in 0..s.rows {
            for bx in 0..s.cols {
                let r = s.rect(bx, by);
                if !same(&s.cur, &s.refs[0], r, Motion::default(), &s.map) {
                    self.changed.push(r);
                }
            }
        }
        self.candidates.clear();
        self.candidates.extend_from_slice(&self.recent);
        for (r, &(dx, dy)) in self.offsets.iter().enumerate().skip(1) {
            if dx.abs() <= 120 && dy.abs() <= 120 {
                self.candidates.push(Motion {
                    dx: dx as i16,
                    dy: dy as i16,
                    reference: r as u8,
                    mapped: false,
                });
            }
        }
        self.candidates.retain(|m| *m != Motion::default());
        self.covers.clear();
        self.cover(0);
        if self.search_is_worthwhile() {
            let known = self.candidates.len();
            self.search.run(
                &self.state.cur,
                &self.state.refs[0],
                &self.changed,
                SEARCH_RESULTS,
                &mut self.candidates,
            );
            self.cover(known);
        }
        let open = self.pick_candidates();
        let s = &self.state;
        for m in &s.entries {
            if m.reference == 0 && *m != Motion::default() {
                self.recent.retain(|r| r != m);
                self.recent.insert(0, *m);
            }
        }
        self.recent.truncate(RECENT_MOTIONS);
        if open * 5 > s.modes.len() {
            self.try_map(open);
        }
    }

    /// Number of words per candidate in `covers`.
    fn cover_words(&self) -> usize {
        self.changed.len().div_ceil(64)
    }

    /// Computes the covers of the candidates starting at `from`.
    fn cover(&mut self, from: usize) {
        let s = &self.state;
        for &m in &self.candidates[from..] {
            let reference = &s.refs[m.reference as usize];
            for part in self.changed.chunks(64) {
                let mut bits = 0u64;
                for (i, r) in part.iter().enumerate() {
                    bits |= u64::from(same(&s.cur, reference, *r, m, &s.map)) << i;
                }
                self.covers.push(bits);
            }
        }
    }

    /// The search is skipped if the known motions explain nearly everything.
    fn search_is_worthwhile(&self) -> bool {
        let words = self.cover_words();
        let mut left = self.changed.len();
        for w in 0..words {
            let covered = self.covers.chunks_exact(words).fold(0, |a, c| a | c[w]);
            left -= covered.count_ones() as usize;
        }
        match self.state.config.level {
            Level::Fast => left * 4 > self.state.modes.len(),
            Level::Default => left * 8 > self.state.modes.len(),
            Level::Max => left > 0,
        }
    }

    /// Moves the best candidates to the entries, one after the other. Returns
    /// the number of changed blocks that no entry predicts.
    fn pick_candidates(&mut self) -> usize {
        let words = self.cover_words();
        let entries = &mut self.state.entries;
        let mut open = self.changed.len();
        while open != 0 && entries.len() < MAX_ENTRIES {
            let mut best = (1, 0);
            for (i, c) in self.covers.chunks_exact(words).enumerate() {
                let n = c.iter().map(|b| b.count_ones() as usize).sum();
                if n > best.0 {
                    best = (n, i);
                }
            }
            let (n, chosen) = best;
            if n < 2 {
                break;
            }
            entries.push(self.candidates[chosen]);
            open -= n;
            for w in 0..words {
                let taken = self.covers[chosen * words + w];
                for c in self.covers.chunks_exact_mut(words) {
                    c[w] &= !taken;
                }
            }
        }
        open
    }

    /// Adds a colour map without motion if it explains a tenth of the open blocks.
    fn try_map(&mut self, open: usize) {
        let s = &mut self.state;
        self.majority.fill(0);
        for y in 0..s.cur.h {
            for (&p, &c) in s.refs[0].row(y).iter().zip(s.cur.row(y)) {
                let m = &mut self.majority[p as usize];
                if *m >> 16 == 0 {
                    *m = c as u32 | 1 << 16;
                } else if *m as u16 == c {
                    *m = m.saturating_add(1 << 16) & 0xffff_0000 | c as u32;
                } else {
                    *m -= 1 << 16;
                }
            }
        }
        for (m, c) in s.map.iter_mut().zip(&self.majority) {
            *m = *c as u16;
        }
        let m = Motion {
            mapped: true,
            ..Motion::default()
        };
        let wrong = |r: &&Rect| !same(&s.cur, &s.refs[0], **r, m, &s.map);
        let left = self.changed.iter().filter(wrong).count();
        if left * 10 < open * 9 {
            s.entries.insert(0, m);
            s.entries.truncate(MAX_ENTRIES);
        }
    }

    /// Follows the most used motion to know where older references are.
    fn track_offsets(&mut self) {
        let s = &self.state;
        let usage = s.usage();
        let top = (0..s.entries.len()).max_by_key(|&i| usage[i]).unwrap_or(0);
        let e = s.entries[top];
        let (dx, dy) = if e.reference == 0 {
            (e.dx as i32, e.dy as i32)
        } else {
            (0, 0)
        };
        self.offsets.rotate_right(1);
        self.offsets[0] = (0, 0);
        for o in self.offsets.iter_mut().skip(1) {
            *o = (o.0 + dx, o.1 + dy);
        }
    }
}

/// Picks the entry with the fewest wrong pixels for every block. The entries
/// of the left and the upper block are cheaper to code and are preferred.
fn choose_modes(s: &mut State) {
    for i in 0..s.modes.len() {
        let (bx, by) = (i % s.cols, i / s.cols);
        let r = s.rect(bx, by);
        let left = if bx > 0 { s.modes[i - 1].entry } else { 0 };
        let up = if by > 0 { s.modes[i - s.cols].entry } else { 0 };
        let mut best_cost = u32::MAX;
        let mut mode = Mode::default();
        let order = [left, up].into_iter().chain(0..s.entries.len() as u8);
        for (k, entry) in order.enumerate() {
            let m = s.entries[entry as usize];
            let price = k.min(2) as u32;
            if best_cost <= price {
                break;
            }
            let reference = &s.refs[m.reference as usize];
            let limit = (best_cost - price).div_ceil(2);
            let bad = mismatches(&s.cur, reference, r, m, &s.map, limit);
            let cost = bad * 2 + price;
            if cost < best_cost {
                best_cost = cost;
                mode = Mode {
                    entry,
                    coded: bad != 0,
                };
            }
        }
        s.modes[i] = mode;
    }
}

impl fmt::Debug for Encoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encoder")
            .field("config", self.config())
            .finish_non_exhaustive()
    }
}
