// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::config::dimensions_are_valid;
use crate::frame::Change;
use crate::motion::Motion;
use crate::packet::{self, KEY_HEADER, SEQUENCE_MASK, SHORT_HEADER};
use crate::range::RangeDecoder;
use crate::split::{self, InTurn, Parts};
use crate::state::State;
use crate::{Config, Error, Frame, MAX_DIMENSION};
use alloc::vec::Vec;
use core::fmt;

/// Shorter payloads are not worth another thread.
const MUCH_WORK: usize = 200;

/// Turns packets back into frames.
///
/// Size, level and pixel format come from the stream and may change with every
/// keyframe.
pub struct Decoder {
    picture: Option<Picture>,
    ready: bool,
    max_width: usize,
    max_height: usize,
}

struct Picture {
    config: Config,
    /// From top to bottom.
    parts: Vec<DecoderPart>,
    chain: u32,
    sequence: u8,
}

/// The decoder of one part of the picture.
pub(crate) struct DecoderPart {
    pub state: State,
    pub change: Change,
    /// An empty payload means that nothing changed. Only in divided pictures.
    can_rest: bool,
    payload: Vec<u8>,
    result: Result<(), Error>,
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
    /// depends only on its size, level and mode. In addition there is a copy of the packet
    /// while it is decoded. For 1024x1024 pixels this is up to
    /// 43 MB, or 62 MB in the 3D mode.
    pub fn with_max_size(width: usize, height: usize) -> Self {
        Self {
            picture: None,
            ready: false,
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
        self.decode_by(packet, &InTurn)
    }

    /// Like [`decode`](Self::decode), with a choice who does the parts. The picture does
    /// not depend on it.
    pub(crate) fn decode_by(
        &mut self,
        packet: &[u8],
        workers: &impl Parts,
    ) -> Result<Frame<'_>, Error> {
        self.apply(packet, workers)?;
        self.frame().ok_or(Error::MissingReference)
    }

    /// The last decoded picture.
    ///
    /// `None` before the first keyframe and after [`Error::Corrupt`].
    pub fn frame(&self) -> Option<Frame<'_>> {
        let p = self.picture.as_ref().filter(|_| self.ready)?;
        Some(Frame::new(&p.config, &p.parts))
    }

    fn apply(&mut self, data: &[u8], workers: &impl Parts) -> Result<(), Error> {
        let first = *data.first().ok_or(Error::Truncated)?;
        let sequence = first & SEQUENCE_MASK;
        let kind = first >> 6;
        if kind == packet::KEY {
            return self.key(data, sequence, workers);
        }
        if kind != packet::REPEAT && kind != packet::INTER {
            return Err(Error::InvalidHeader);
        }
        let p = self
            .picture
            .as_mut()
            .filter(|_| self.ready)
            .ok_or(Error::MissingReference)?;
        if sequence != (p.sequence + 1) & SEQUENCE_MASK {
            return Err(Error::MissingReference);
        }
        if data.len() < SHORT_HEADER {
            return Err(Error::Truncated);
        }
        if kind == packet::REPEAT && data.len() != SHORT_HEADER {
            return Err(Error::InvalidHeader);
        }
        if packet::crc16(p.chain, data, SHORT_HEADER) != data[1..3] {
            return Err(Error::ChecksumMismatch);
        }
        if kind == packet::REPEAT {
            p.sequence = sequence;
            p.parts
                .iter_mut()
                .for_each(|part| part.change = Change::Nothing);
            return Ok(());
        }
        self.ready = false;
        p.decode(&data[SHORT_HEADER..], workers, DecoderPart::inter)?;
        p.sequence = sequence;
        p.chain = packet::next_chain(p.chain, data, SHORT_HEADER);
        self.ready = true;
        Ok(())
    }

    fn key(&mut self, data: &[u8], sequence: u8, workers: &impl Parts) -> Result<(), Error> {
        if data.len() < KEY_HEADER {
            return Err(Error::Truncated);
        }
        let width = u16::from_le_bytes([data[2], data[3]]) as usize;
        let height = u16::from_le_bytes([data[4], data[5]]) as usize;
        let (config, divided) =
            packet::unpack_settings(data[1], width, height).ok_or(Error::InvalidHeader)?;
        if !dimensions_are_valid(width, height) {
            return Err(Error::InvalidHeader);
        }
        if packet::crc16(0, data, KEY_HEADER) != data[6..8] {
            return Err(Error::ChecksumMismatch);
        }
        let (count, payload) = match data[KEY_HEADER..].split_first() {
            _ if !divided => (1, &data[KEY_HEADER..]),
            Some((&count, payload)) => (count as usize, payload),
            None => return Err(Error::Truncated),
        };
        if !split::is_valid(height, count) {
            return Err(Error::InvalidHeader);
        }
        if width > self.max_width || height > self.max_height {
            return Err(Error::SizeLimitExceeded);
        }
        self.ready = false;
        let fits = |p: &Picture| p.config == config && p.parts.len() == count;
        if !self.picture.as_ref().is_some_and(fits) {
            // Frees the old state before the new one is allocated.
            self.picture = None;
        }
        let p = self
            .picture
            .get_or_insert_with(|| Picture::new(config, count));
        p.decode(payload, workers, DecoderPart::key)?;
        p.chain = packet::next_chain(0, data, KEY_HEADER);
        p.sequence = sequence;
        self.ready = true;
        Ok(())
    }
}

impl Picture {
    fn new(config: Config, parts: usize) -> Self {
        Self {
            config,
            parts: split::heights(config.height, parts)
                .map(|height| DecoderPart {
                    state: State::new(Config { height, ..config }),
                    change: Change::Nothing,
                    can_rest: parts > 1,
                    payload: Vec::new(),
                    result: Ok(()),
                })
                .collect(),
            chain: 0,
            sequence: 0,
        }
    }

    /// Gives every part its payload and lets it work. If one is damaged, all are invalid.
    fn decode(
        &mut self,
        payload: &[u8],
        workers: &impl Parts,
        work: fn(&mut DecoderPart),
    ) -> Result<(), Error> {
        let payloads = if self.parts.len() == 1 {
            [payload, &[]]
        } else {
            split::divide(payload).ok_or(Error::Corrupt)?.into()
        };
        for (part, payload) in self.parts.iter_mut().zip(payloads) {
            part.payload.clear();
            part.payload.extend_from_slice(payload);
        }
        let worth = self.parts.iter().all(|p| p.payload.len() >= MUCH_WORK);
        workers.run(&mut self.parts, worth, work);
        // The memory for a packet of senseless length is not kept.
        let usual = 2 * self.config.width * self.config.height;
        for part in &mut self.parts {
            if part.payload.capacity() > usual {
                part.payload = Vec::new();
            }
        }
        self.parts.iter().try_for_each(|p| p.result)
    }
}

impl DecoderPart {
    fn key(&mut self) {
        self.state.reset();
        let mut rc = RangeDecoder::new(&self.payload);
        self.result = self.state.code_pixels(&mut rc, false);
        self.state.push_reference();
        self.change = Change::Everything;
    }

    fn inter(&mut self) {
        (self.change, self.result) = if self.can_rest && self.payload.is_empty() {
            (Change::Nothing, Ok(()))
        } else {
            (Change::Blocks, inter(&mut self.state, &self.payload))
        };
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
        let w = 75;
        let configs = [Level::Fast, Level::Default, Level::Max].map(|level| {
            [PixelFormat::Rgb555, PixelFormat::Rgb565].map(|format| {
                Config::new(w, 53)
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
                // High enough for two parts.
                #[cfg(feature = "3d")]
                Config {
                    height: 70,
                    ..config.enable_3d()
                },
            ] {
                let h = config.height;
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
                    reseal(&mut p, d.picture.as_ref().map_or(0, |p| p.chain));
                    match d.decode(&p) {
                        Ok(_) => {
                            ok += 1;
                            for p in &packets[victim + 1..] {
                                let _ = d.decode(p);
                            }
                        }
                        Err(e) => {
                            bad += 1;
                            let parts = [1, 2].contains(&p[KEY_HEADER]);
                            if victim == 0 && config.is_3d() && !parts {
                                assert_eq!(e, Error::InvalidHeader);
                            } else {
                                assert_eq!(e, Error::Corrupt);
                            }
                            assert!(d.frame().is_none());
                            d.decode(&packets[0]).unwrap();
                        }
                    }
                }
                assert!(ok > 0 && bad > 0, "{ok} {bad}");
            }
        }
    }
    /// Damage that the checksum does not notice, in packets with two parts.
    #[cfg(feature = "3d")]
    #[test]
    fn damaged_parts() {
        let (w, h) = (40, 72);
        let config = Config::new(w, h).enable_3d();
        let mut e = Encoder::new(config).unwrap();
        let mut picture: Vec<u16> = (0..w * h).map(|i| (i * i * 31) as u16 & 0x7fff).collect();
        let key = e.encode(&picture).unwrap().to_vec();
        picture.iter_mut().step_by(3).for_each(|p| *p ^= 0x1234);
        let inter = e.encode(&picture).unwrap().to_vec();
        let check = |packet: &[u8], expected: Error| {
            let mut d = Decoder::new();
            if !packet::is_keyframe(packet) {
                d.decode(&key).unwrap();
            }
            let mut p = packet.to_vec();
            reseal(&mut p, d.picture.as_ref().map_or(0, |p| p.chain));
            assert_eq!(d.decode(&p).unwrap_err(), expected);
            assert_eq!(d.decode(&inter).unwrap_err(), Error::MissingReference);
            d.decode(&key).unwrap();
            assert!(d.decode(&inter).unwrap().rows().flatten().eq(&picture));
        };
        for (packet, start) in [(&key, KEY_HEADER + 1), (&inter, SHORT_HEADER)] {
            let (first, second) = split::divide(&packet[start..]).unwrap();
            let body = packet.len() - first.len() - second.len();
            let build =
                |length: &[u8], body: &[&[u8]]| [&packet[..start], length, &body.concat()].concat();
            // The first part would be longer than the packet.
            check(
                &build(&[255, 255, 255, 127], &[first, second]),
                Error::Corrupt,
            );
            check(&packet[..body + first.len() - 1], Error::Corrupt);
            // The length does not end.
            check(&build(&[128; 5], &[first, second]), Error::Corrupt);
            check(&packet[..start], Error::Corrupt);
            check(&packet[..start + 1], Error::Corrupt);
            // One part is fine, the other one ends too early.
            check(&packet[..body + first.len() + 9], Error::Corrupt);
            check(&build(&[9], &[&first[..9], second]), Error::Corrupt);
        }
        for parts in [0, 3, 4, 255] {
            let mut p = key.clone();
            p[KEY_HEADER] = parts;
            reseal(&mut p, 0);
            assert_eq!(Decoder::new().decode(&p).unwrap_err(), Error::InvalidHeader);
        }
        let mut p = key[..KEY_HEADER].to_vec();
        reseal(&mut p, 0);
        assert_eq!(Decoder::new().decode(&p).unwrap_err(), Error::Truncated);
    }

    /// Only a part of a divided picture can have an empty payload.
    #[test]
    fn empty_payloads() {
        for config in [
            Config::new(16, 16),
            #[cfg(feature = "3d")]
            Config::new(16, 16).enable_3d(),
        ] {
            let mut d = Decoder::new();
            let mut e = Encoder::new(config).unwrap();
            d.decode(e.encode(&[3; 256]).unwrap()).unwrap();
            let mut p = [packet::INTER << 6 | 2, 0, 0];
            reseal(&mut p, d.picture.as_ref().unwrap().chain);
            assert_eq!(d.decode(&p).unwrap_err(), Error::Corrupt);
        }
    }

    #[test]
    fn memory_for_long_packets_is_not_kept() {
        let mut e = Encoder::new(Config::new(8, 8)).unwrap();
        let mut p = e.encode(&[3; 64]).unwrap().to_vec();
        p.resize(1 << 20, 0);
        reseal(&mut p, 0);
        let mut d = Decoder::new();
        d.decode(&p).unwrap();
        assert!(d.picture.unwrap().parts[0].payload.capacity() <= 128);
    }
}
