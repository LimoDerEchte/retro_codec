// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Exact conversion between the bytes of raw frames and the pixels of the codec.

use retro_codec::PixelFormat;
use std::fmt;

/// Layout of raw frames, without gaps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Rgb555le,
    Rgb565le,
    Rgb24,
    Rgba,
    Bgra,
}

impl Layout {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "rgb555le" => Self::Rgb555le,
            "rgb565le" => Self::Rgb565le,
            "rgb24" => Self::Rgb24,
            "rgba" => Self::Rgba,
            "bgra" => Self::Bgra,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rgb555le => "rgb555le",
            Self::Rgb565le => "rgb565le",
            Self::Rgb24 => "rgb24",
            Self::Rgba => "rgba",
            Self::Bgra => "bgra",
        }
    }

    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb555le | Self::Rgb565le => 2,
            Self::Rgb24 => 3,
            Self::Rgba | Self::Bgra => 4,
        }
    }

    /// The format of the codec that has the same pixels, `None` for 8 bit layouts.
    pub fn stored_as(self) -> Option<PixelFormat> {
        match self {
            Self::Rgb555le => Some(PixelFormat::Rgb555),
            Self::Rgb565le => Some(PixelFormat::Rgb565),
            _ => None,
        }
    }

    /// Positions of red, green and blue.
    fn channels(self) -> [usize; 3] {
        if self == Self::Bgra {
            [2, 1, 0]
        } else {
            [0, 1, 2]
        }
    }
}

/// How the lower bits of an 8 bit channel follow from the 5 or 6 stored ones.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fill {
    Zeros,
    #[default]
    Repeat,
}

impl Fill {
    fn expand(self, v: u8, bits: u32) -> u8 {
        let high = v << (8 - bits);
        match self {
            Self::Zeros => high,
            Self::Repeat => high | high >> bits,
        }
    }
}

/// What is known about one frame after its import.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Import {
    /// All 8 bit values follow from the stored bits with this fill.
    pub zeros: bool,
    pub repeat: bool,
    pub alpha: Alpha,
    /// Bit 15 of an RGB555 pixel is set.
    pub unused_bit: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Alpha {
    /// No alpha, or 255 everywhere.
    Opaque,
    /// 0 everywhere, so the byte is not used.
    Unused,
    /// The picture is partly transparent.
    Used,
}

impl Import {
    pub fn exact(&self) -> bool {
        (self.zeros || self.repeat) && self.alpha != Alpha::Used && !self.unused_bit
    }
}

/// Converts a frame. `src` has `layout.bytes_per_pixel()` bytes for each pixel of `dst`.
pub fn import(layout: Layout, format: PixelFormat, src: &[u8], dst: &mut [u16]) -> Import {
    let mut result = Import {
        zeros: true,
        repeat: true,
        alpha: Alpha::Opaque,
        unused_bit: false,
    };
    if layout.stored_as().is_some() {
        let mask = if format == PixelFormat::Rgb555 {
            0x7fff
        } else {
            0xffff
        };
        let mut all = 0;
        for (d, s) in dst.iter_mut().zip(src.chunks_exact(2)) {
            let v = u16::from_le_bytes([s[0], s[1]]);
            all |= v;
            *d = v & mask;
        }
        result.unused_bit = all & !mask != 0;
        return result;
    }
    let [r, g, b] = layout.channels();
    let (shift, green) = shifts(format);
    let (mut zeros, mut repeat) = (0, 0);
    let (mut and, mut or) = (255, 0);
    let n = layout.bytes_per_pixel();
    for (d, s) in dst.iter_mut().zip(src.chunks_exact(n)) {
        let (r, g, b) = (s[r], s[g], s[b]);
        *d = u16::from(r >> 3) << shift | u16::from(g >> (8 - green)) << 5 | u16::from(b >> 3);
        for (v, bits) in [(r, 5), (g, green), (b, 5)] {
            let stored = v >> (8 - bits);
            zeros |= v ^ Fill::Zeros.expand(stored, bits);
            repeat |= v ^ Fill::Repeat.expand(stored, bits);
        }
        if n == 4 {
            and &= s[3];
            or |= s[3];
        }
    }
    result.zeros = zeros == 0;
    result.repeat = repeat == 0;
    if n == 4 {
        result.alpha = match (and, or) {
            (255, _) => Alpha::Opaque,
            (_, 0) => Alpha::Unused,
            _ => Alpha::Used,
        };
    }
    result
}

/// Shift of red and number of green bits.
fn shifts(format: PixelFormat) -> (u32, u32) {
    if format == PixelFormat::Rgb555 {
        (10, 5)
    } else {
        (11, 6)
    }
}

/// Appends pixels as bytes. A 16 bit layout has to be the one of `format`.
pub fn export(layout: Layout, format: PixelFormat, fill: Fill, src: &[u16], dst: &mut Vec<u8>) {
    if layout.stored_as().is_some() {
        dst.extend(src.iter().flat_map(|v| v.to_le_bytes()));
        return;
    }
    let (shift, green) = shifts(format);
    let color = |v: u16| {
        let red = (v >> shift) as u8 & 31;
        let g = (v >> 5) as u8 & (0xff >> (8 - green));
        [
            fill.expand(red, 5),
            fill.expand(g, green),
            fill.expand(v as u8 & 31, 5),
        ]
    };
    match layout {
        Layout::Rgba => dst.extend(src.iter().flat_map(|&v| {
            let [r, g, b] = color(v);
            [r, g, b, 255]
        })),
        Layout::Bgra => dst.extend(src.iter().flat_map(|&v| {
            let [r, g, b] = color(v);
            [b, g, r, 255]
        })),
        _ => dst.extend(src.iter().flat_map(|&v| color(v))),
    }
}

/// The value of one pixel for messages, without alpha.
pub struct Value(pub Layout, pub [u8; 4]);

impl Value {
    pub fn at(layout: Layout, bytes: &[u8], pixel: usize) -> Self {
        let n = layout.bytes_per_pixel();
        let mut value = [0; 4];
        value[..n].copy_from_slice(&bytes[pixel * n..][..n]);
        Self(layout, value)
    }

    /// Whether the colours are equal. Alpha is not compared.
    pub fn same(&self, other: &Self) -> bool {
        let n = self.0.bytes_per_pixel().min(3);
        self.1[..n] == other.1[..n]
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.stored_as().is_some() {
            return write!(f, "0x{:04x}", u16::from_le_bytes([self.1[0], self.1[1]]));
        }
        let [r, g, b] = self.0.channels().map(|i| self.1[i]);
        write!(f, "({r}, {g}, {b})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EIGHT_BIT: [Layout; 3] = [Layout::Rgb24, Layout::Rgba, Layout::Bgra];
    const FORMATS: [PixelFormat; 2] = [PixelFormat::Rgb555, PixelFormat::Rgb565];

    fn all(format: PixelFormat) -> Vec<u16> {
        let last = if format == PixelFormat::Rgb555 {
            0x7fff
        } else {
            0xffff
        };
        (0..=last).collect()
    }

    #[test]
    fn every_pixel_comes_back() {
        for format in FORMATS {
            let pixels = all(format);
            for layout in EIGHT_BIT {
                for fill in [Fill::Zeros, Fill::Repeat] {
                    let mut bytes = Vec::new();
                    export(layout, format, fill, &pixels, &mut bytes);
                    let mut back = vec![0; pixels.len()];
                    let import = import(layout, format, &bytes, &mut back);
                    assert_eq!(back, pixels);
                    assert_eq!(import.zeros, fill == Fill::Zeros);
                    assert_eq!(import.repeat, fill == Fill::Repeat);
                    assert!(import.exact());
                }
            }
        }
    }

    #[test]
    fn repeat_is_the_conversion_of_the_library() {
        for format in FORMATS {
            let pixels = all(format);
            let mut expected = vec![0; pixels.len() * 4];
            retro_codec::convert::to_rgba8(format, &pixels, &mut expected).unwrap();
            let mut bytes = Vec::new();
            export(Layout::Rgba, format, Fill::Repeat, &pixels, &mut bytes);
            assert_eq!(bytes, expected);
        }
    }

    #[test]
    fn every_value_is_judged_correctly() {
        for format in FORMATS {
            for channel in 0..3 {
                let bits = if channel == 1 { shifts(format).1 } else { 5 };
                for v in 0..=255u8 {
                    let mut bytes = [0; 3];
                    bytes[channel] = v;
                    let import = import(Layout::Rgb24, format, &bytes, &mut [0]);
                    let low = v & (0xff >> bits);
                    assert_eq!(import.zeros, low == 0);
                    assert_eq!(import.repeat, low == v >> bits);
                }
            }
        }
    }

    #[test]
    fn unused_bits_and_alpha() {
        let mut out = [0; 2];
        let i = import(
            Layout::Rgb555le,
            PixelFormat::Rgb555,
            &[1, 0, 0, 0x80],
            &mut out,
        );
        assert!(i.unused_bit && !i.exact());
        assert_eq!(out, [1, 0]);
        let i = import(
            Layout::Rgb565le,
            PixelFormat::Rgb565,
            &[1, 0, 0, 0x80],
            &mut out,
        );
        assert!(i.exact());
        for (a, b, expected) in [
            (255, 255, Alpha::Opaque),
            (0, 0, Alpha::Unused),
            (0, 255, Alpha::Used),
            (7, 7, Alpha::Used),
        ] {
            let bytes = [0, 0, 0, a, 0, 0, 0, b];
            let i = import(Layout::Rgba, PixelFormat::Rgb555, &bytes, &mut out);
            assert_eq!(i.alpha, expected);
        }
    }
}
