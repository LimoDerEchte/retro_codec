// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::config::dimensions_are_valid;
use crate::frame::Change;
use crate::motion::Motion;
use crate::packet::{self, KEY_HEADER, SEQUENCE_MASK, SHORT_HEADER};
use crate::range::RangeDecoder;
use crate::state::State;
use crate::{Error, Frame, MAX_DIMENSION};
use core::fmt;

/// Turns packets back into frames.
///
/// Size, level and pixel format come from the stream and may change with every
/// keyframe.
pub struct Decoder {
    state: Option<State>,
    ready: bool,
    change: Change,
    max_width: usize,
    max_height: usize,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// Creates a decoder that accepts pictures up to [`MAX_DIMENSION`] in both
    /// directions.
    pub fn new() -> Self {
        Self::with_max_size(MAX_DIMENSION, MAX_DIMENSION)
    }

    /// Creates a decoder that rejects keyframes with a larger width or height
    /// with [`Error::SizeLimitExceeded`].
    ///
    /// Memory is allocated when a keyframe with a correct checksum arrives, and
    /// depends only on its size, level and mode. For 1024x1024 pixels this is up to
    /// 43 MB, or 51 MB in the 3D mode.
    pub fn with_max_size(width: usize, height: usize) -> Self {
        Self {
            state: None,
            ready: false,
            change: Change::Nothing,
            max_width: width,
            max_height: height,
        }
    }

    /// Decodes the next packet and returns its picture.
    ///
    /// Arbitrary input is safe: it never panics, and memory is limited as
    /// described at [`with_max_size`](Self::with_max_size).
    ///
    /// # Errors
    ///
    /// After [`Error::Corrupt`] the decoder needs a keyframe. All other errors
    /// keep its picture, and it still accepts the packet that follows the last
    /// decoded one. If that packet is lost, the next keyframe ends the errors. As
    /// the decoder cannot know what is still on its way, the simple rule is to
    /// request a keyframe after any error.
    ///
    /// # Lost, late and damaged packets
    ///
    /// Every packet has a checksum of 16 bits that also depends on all changes of
    /// the picture since the last keyframe and on that keyframe itself. So a
    /// missing packet gives an error, also if it was the keyframe of another
    /// encoder. About one of 65536 damaged packets can pass by chance. After a loss
    /// the chance is the same each time the sequence number of 6 bits fits again,
    /// which is once per 64 packets until the next keyframe.
    ///
    /// A loss of 64 packets that all repeat the same picture is not noticed. The
    /// picture is still correct then.
    ///
    /// A keyframe is always accepted, even an old one that arrives late, and
    /// takes the decoder back to that point. The application avoids this if it
    /// numbers the packets and drops those that are not newer than the last one.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.apply(packet)?;
        self.frame().ok_or(Error::MissingReference)
    }

    /// The last decoded picture.
    ///
    /// `None` before the first keyframe and after [`Error::Corrupt`].
    pub fn frame(&self) -> Option<Frame<'_>> {
        let s = self.state.as_ref().filter(|_| self.ready)?;
        Some(Frame {
            plane: &s.refs[0],
            format: s.config.format,
            state: s,
            change: self.change,
        })
    }

    fn apply(&mut self, data: &[u8]) -> Result<(), Error> {
        let first = *data.first().ok_or(Error::Truncated)?;
        let sequence = first & SEQUENCE_MASK;
        let kind = first >> 6;
        if kind == packet::KEY {
            return self.key(data, sequence);
        }
        if kind != packet::REPEAT && kind != packet::INTER {
            return Err(Error::InvalidHeader);
        }
        let s = self
            .state
            .as_mut()
            .filter(|_| self.ready)
            .ok_or(Error::MissingReference)?;
        if sequence != (s.sequence + 1) & SEQUENCE_MASK {
            return Err(Error::MissingReference);
        }
        if data.len() < SHORT_HEADER {
            return Err(Error::Truncated);
        }
        if kind == packet::REPEAT && data.len() != SHORT_HEADER {
            return Err(Error::InvalidHeader);
        }
        if packet::crc16(s.chain, data, SHORT_HEADER) != data[1..3] {
            return Err(Error::ChecksumMismatch);
        }
        if kind == packet::REPEAT {
            s.sequence = sequence;
            self.change = Change::Nothing;
            return Ok(());
        }
        let chain = packet::next_chain(s.chain, data, SHORT_HEADER);
        self.ready = false;
        inter(s, &data[SHORT_HEADER..])?;
        s.sequence = sequence;
        s.chain = chain;
        self.change = Change::Blocks;
        self.ready = true;
        Ok(())
    }

    fn key(&mut self, data: &[u8], sequence: u8) -> Result<(), Error> {
        if data.len() < KEY_HEADER {
            return Err(Error::Truncated);
        }
        let width = u16::from_le_bytes([data[2], data[3]]) as usize;
        let height = u16::from_le_bytes([data[4], data[5]]) as usize;
        let config = packet::unpack_settings(data[1], width, height).ok_or(Error::InvalidHeader)?;
        if !dimensions_are_valid(width, height) {
            return Err(Error::InvalidHeader);
        }
        if packet::crc16(0, data, KEY_HEADER) != data[6..8] {
            return Err(Error::ChecksumMismatch);
        }
        if width > self.max_width || height > self.max_height {
            return Err(Error::SizeLimitExceeded);
        }
        self.ready = false;
        if self.state.as_ref().is_some_and(|s| s.config != config) {
            // Frees the old state before the new one is allocated.
            self.state = None;
        }
        let s = self.state.get_or_insert_with(|| State::new(config));
        let payload = &data[KEY_HEADER..];
        s.reset();
        s.code_pixels(&mut RangeDecoder::new(payload), false)?;
        s.push_reference();
        s.chain = packet::next_chain(0, data, KEY_HEADER);
        s.sequence = sequence;
        self.change = Change::Everything;
        self.ready = true;
        Ok(())
    }
}

fn inter(s: &mut State, payload: &[u8]) -> Result<(), Error> {
    let mut rc = RangeDecoder::new(payload);
    s.entries.clear();
    s.entries.push(Motion::default());
    s.code_entries(&mut rc)?;
    if s.has_map() {
        s.code_map(&mut rc, None);
    }
    s.code_modes(&mut rc)?;
    s.build_prediction();
    s.start_from_prediction();
    s.code_pixels(&mut rc, true)?;
    s.finish_modes();
    s.push_reference();
    Ok(())
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("frame", &self.frame())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Encoder, Level, PixelFormat};
    use alloc::vec::Vec;

    fn reseal(p: &mut [u8], chain: u32) {
        let (header, seed) = if packet::is_keyframe(p) {
            (KEY_HEADER, 0)
        } else {
            (SHORT_HEADER, chain)
        };
        let crc = packet::crc16(seed, p, header);
        p[header - 2..header].copy_from_slice(&crc);
    }

    #[test]
    fn garbage_with_valid_checksum_never_panics() {
        let mut r = 0x1234_5678_9ABC_DEF1u64;
        let mut next = || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r >> 20) as usize & 0xff_ffff
        };
        let (w, h) = (75, 53);
        let configs = [Level::Fast, Level::Default, Level::Max].map(|level| {
            [PixelFormat::Rgb555, PixelFormat::Rgb565].map(|format| {
                Config::new(w, h)
                    .level(level)
                    .format(format)
                    .keyframe_interval(0)
            })
        });
        for config in configs.into_iter().flatten() {
            for config in [
                config,
                #[cfg(feature = "3d")]
                config.enable_3d(),
            ] {
                let mut e = Encoder::new(config).unwrap();
                let packets: Vec<Vec<u8>> = (0..6)
                    .map(|t| {
                        let f: Vec<u16> = (0..w * h)
                            .map(|i| ((i % w + t * 2) / 3 * 977 + i / w / 5 * 31) as u16 & 0x7fff)
                            .collect();
                        e.encode(&f).unwrap().to_vec()
                    })
                    .collect();
                let (mut ok, mut bad) = (0, 0);
                for round in 0..400 {
                    let mut d = Decoder::new();
                    let victim = round % packets.len();
                    for p in &packets[..victim] {
                        d.decode(p).unwrap();
                    }
                    let mut p = packets[victim].clone();
                    let head = if victim == 0 {
                        KEY_HEADER
                    } else {
                        SHORT_HEADER
                    };
                    if round % 3 == 0 {
                        p.truncate(head + next() % 40);
                        p.extend((0..next() % 300).map(|_| next() as u8));
                    } else {
                        for _ in 0..1 + next() % 4 {
                            if p.len() > head {
                                let at = head + next() % (p.len() - head);
                                p[at] = next() as u8;
                            }
                        }
                    }
                    reseal(&mut p, d.state.as_ref().map_or(0, |s| s.chain));
                    match d.decode(&p) {
                        Ok(_) => {
                            ok += 1;
                            for p in &packets[victim + 1..] {
                                let _ = d.decode(p);
                            }
                        }
                        Err(e) => {
                            bad += 1;
                            assert_eq!(e, Error::Corrupt);
                            assert!(d.frame().is_none());
                            d.decode(&packets[0]).unwrap();
                        }
                    }
                }
                assert!(ok > 0 && bad > 0, "{ok} {bad}");
            }
        }
    }
}
