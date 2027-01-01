// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::{Config, Level, PixelFormat};

pub(crate) const REPEAT: u8 = 0;
pub(crate) const INTER: u8 = 1;
pub(crate) const KEY: u8 = 2;
pub(crate) const SEQUENCE_MASK: u8 = 63;
pub(crate) const VERSION: u8 = 2;
/// The 3D mode of 0.2, in which the picture is never divided. Only the decoder knows it.
#[cfg(feature = "3d")]
const VERSION_3D_WHOLE: u8 = 3;
/// The 3D mode. The number of parts follows the header of a keyframe.
const VERSION_3D: u8 = 4;
pub(crate) const KEY_HEADER: usize = 8;
pub(crate) const SHORT_HEADER: usize = 3;

/// Tells whether a packet is a keyframe, from which a decoder can start.
///
/// Only the first byte is looked at, the packet can still be damaged.
///
/// ```
/// # use retro_codec::{Config, Encoder, is_keyframe};
/// let mut encoder = Encoder::new(Config::new(8, 8))?;
/// assert!(is_keyframe(encoder.encode(&[0; 64])?));
/// assert!(!is_keyframe(encoder.encode(&[1; 64])?));
/// # Ok::<(), retro_codec::Error>(())
/// ```
pub fn is_keyframe(packet: &[u8]) -> bool {
    packet.first().is_some_and(|b| b >> 6 == KEY)
}

pub(crate) fn pack_settings(config: &Config) -> u8 {
    let version = if config.is_3d() { VERSION_3D } else { VERSION };
    let format = match config.format {
        PixelFormat::Rgb555 => 0,
        PixelFormat::Rgb565 => 1,
    };
    let level = match config.level {
        Level::Fast => 0,
        Level::Default => 1,
        Level::Max => 2,
    };
    version << 3 | format << 2 | level
}

/// Returns the settings and whether the number of parts follows the header.
pub(crate) fn unpack_settings(byte: u8, width: usize, height: usize) -> Option<(Config, bool)> {
    let format = match byte >> 2 & 1 {
        0 => PixelFormat::Rgb555,
        _ => PixelFormat::Rgb565,
    };
    let level = match byte & 3 {
        0 => Level::Fast,
        1 => Level::Default,
        2 => Level::Max,
        _ => return None,
    };
    let config = Config::new(width, height).level(level).format(format);
    match byte >> 3 {
        VERSION => Some((config, false)),
        #[cfg(feature = "3d")]
        VERSION_3D_WHOLE => Some((config.enable_3d(), false)),
        #[cfg(feature = "3d")]
        VERSION_3D => Some((config.enable_3d(), true)),
        _ => None,
    }
}

const CRC: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000 != 0 {
                c << 1 ^ 0x1021
            } else {
                c << 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// CRC-16 with polynomial 0x1021 over the packet without its checksum field,
/// which are the two bytes before `header`.
pub(crate) fn crc16(chain: u32, packet: &[u8], header: usize) -> [u8; 2] {
    let parts = [&packet[..header - 2], &packet[header..]];
    parts
        .into_iter()
        .flatten()
        .fold(chain as u16, |c, &b| {
            c << 8 ^ CRC[(c >> 8) as usize ^ b as usize]
        })
        .to_le_bytes()
}

/// Hash that connects a packet with all packets since the last keyframe. For a
/// keyframe, `chain` is 0.
pub(crate) fn next_chain(chain: u32, packet: &[u8], header: usize) -> u32 {
    mix(&packet[header..], mix(&packet[..header - 2], chain))
}

fn mix(bytes: &[u8], seed: u32) -> u32 {
    const M: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut h = (seed as u64 ^ (bytes.len() as u64) << 32).wrapping_mul(M);
    let mut step = |v: u64| {
        h = (h ^ v).wrapping_mul(M);
        h ^= h >> 29;
    };
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        step(word.iter().rev().fold(0, |v, &b| v << 8 | b as u64));
    }
    for &b in words.remainder() {
        step(b as u64);
    }
    (h ^ h >> 32) as u32
}
