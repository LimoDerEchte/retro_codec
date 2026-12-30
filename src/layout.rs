// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Colour formats of applications, for
//! [`Encoder::encode_from`](crate::Encoder::encode_from) and
//! [`Frame::write_to`](crate::Frame::write_to).
//!
//! Choose the type by the elements of your buffer: [`Bytes`] for `u8`,
//! [`Packed16`] for `u16` and [`Packed32`] for `u32`. The names of [`Bytes`] tell
//! the order in memory. The names of the other two start at the highest bit of
//! the number, so they mean the same on every platform.
//!
//! | Source or target | Layout |
//! |---|---|
//! | libretro `XRGB8888`, as `u32` | [`Packed32::Xrgb8888`] |
//! | libretro `RGB565`, as `u16` | [`Packed16::Rgb565`] |
//! | libretro `0RGB1555`, as `u16` | [`Packed16::Xrgb1555`] |
//! | Video memory of Game Boy Color, SNES, GBA and DS, as `u16` | [`Packed16::Xbgr1555`] |
//! | OpenGL `GL_RGBA`, Vulkan `R8G8B8A8`, HTML canvas, crate `image` | [`Bytes::Rgba`] |
//! | OpenGL `GL_BGRA`, Vulkan and Direct3D `B8G8R8A8` | [`Bytes::Bgra`] |
//! | Java `TYPE_INT_ARGB`, as `u32` | [`Packed32::Argb8888`] |
//! | Java `TYPE_INT_RGB`, crates `minifb` and `softbuffer`, as `u32` | [`Packed32::Xrgb8888`] |
//!
//! # Loss
//!
//! The codec stores 5 bits per channel, or 6 for green in
//! [`PixelFormat::Rgb565`]. Lower bits of the input are cut off, and alpha is not
//! stored. Nothing visible is lost if the picture only has the colours of the
//! console. Output with 8 bits repeats the upper bits of a channel in the lower
//! ones, so that black is 0 and white is 255. Alpha (`A`) is always opaque. Unused
//! bits (`X`) are written as 0.
//!
//! ```
//! use retro_codec::layout::{Bytes, Packed32};
//! use retro_codec::{Config, Decoder, Encoder};
//!
//! let screen = vec![0x00ff_8000_u32; 240 * 160];
//! let mut encoder = Encoder::new(Config::new(240, 160))?;
//! let packet = encoder.encode_from(Packed32::Xrgb8888, &screen, 240)?;
//!
//! let mut decoder = Decoder::new();
//! let mut texture = vec![0u8; 240 * 160 * 4];
//! decoder.decode(packet)?.write_to(Bytes::Rgba, &mut texture, 240 * 4)?;
//! assert_eq!(texture[..4], [255, 132, 0, 255]);
//! # Ok::<(), retro_codec::Error>(())
//! ```

use crate::PixelFormat;
use crate::convert::{pack, unpack};

/// A colour format, together with the type of the buffer elements.
///
/// Implemented by [`Bytes`], [`Packed16`] and [`Packed32`]. Other types cannot
/// implement it.
pub trait Layout: rows::Rows {}

impl Layout for Bytes {}
impl Layout for Packed16 {}
impl Layout for Packed32 {}

/// Pixels as separate bytes, named after their order in memory.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Bytes {
    /// Red, green, blue, alpha.
    Rgba,
    /// Blue, green, red, alpha.
    Bgra,
    /// Alpha, red, green, blue.
    Argb,
    /// Alpha, blue, green, red.
    Abgr,
    /// Red, green, blue. Three bytes per pixel.
    Rgb,
    /// Blue, green, red. Three bytes per pixel.
    Bgr,
}

/// Pixels as `u16` numbers, named from the highest to the lowest bit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Packed16 {
    /// `ARRRRRGG GGGBBBBB`.
    Argb1555,
    /// `ABBBBBGG GGGRRRRR`.
    Abgr1555,
    /// `0RRRRRGG GGGBBBBB`.
    Xrgb1555,
    /// `0BBBBBGG GGGRRRRR`, the format of many consoles.
    Xbgr1555,
    /// `RRRRRGGG GGBBBBBA`.
    Rgba5551,
    /// `RRRRRGGG GGGBBBBB`.
    Rgb565,
    /// `BBBBBGGG GGGRRRRR`.
    Bgr565,
}

/// Pixels as `u32` numbers, named from the highest to the lowest byte.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Packed32 {
    /// `0xAARRGGBB`.
    Argb8888,
    /// `0xAABBGGRR`.
    Abgr8888,
    /// `0xRRGGBBAA`.
    Rgba8888,
    /// `0xBBGGRRAA`.
    Bgra8888,
    /// `0x00RRGGBB`.
    Xrgb8888,
    /// `0x00BBGGRR`.
    Xbgr8888,
}

pub(crate) mod rows {
    use crate::PixelFormat;

    pub trait Rows: Copy + Send + Sync + 'static {
        /// Type of the buffer elements.
        type Element: Copy + Default + Send + Sync + 'static;
        #[doc(hidden)]
        fn elements_per_pixel(self) -> usize;
        #[doc(hidden)]
        fn load(self, format: PixelFormat, src: &[Self::Element], dst: &mut [u16]);
        #[doc(hidden)]
        fn store(self, format: PixelFormat, src: &[u16], dst: &mut [Self::Element]);
    }
}

#[inline(always)]
fn convert<S: Copy, D>(src: &[S], dst: &mut [D], f: impl Fn(S) -> D) {
    for (d, &s) in dst.iter_mut().zip(src) {
        *d = f(s);
    }
}

#[inline(always)]
fn load_bytes<const N: usize>(src: &[u8], dst: &mut [u16], f: impl Fn(&[u8; N]) -> u16) {
    for (d, s) in dst.iter_mut().zip(src.chunks_exact(N)) {
        if let Ok(s) = s.try_into() {
            *d = f(s);
        }
    }
}

#[inline(always)]
fn store_bytes<const N: usize>(src: &[u16], dst: &mut [u8], f: impl Fn(u16) -> [u8; N]) {
    for (d, &s) in dst.chunks_exact_mut(N).zip(src) {
        d.copy_from_slice(&f(s));
    }
}

impl rows::Rows for Bytes {
    type Element = u8;

    fn elements_per_pixel(self) -> usize {
        match self {
            Self::Rgb | Self::Bgr => 3,
            _ => 4,
        }
    }

    fn load(self, format: PixelFormat, src: &[u8], dst: &mut [u16]) {
        match self {
            Self::Rgba => load_bytes(src, dst, |&[r, g, b, _]| pack(format, r, g, b)),
            Self::Bgra => load_bytes(src, dst, |&[b, g, r, _]| pack(format, r, g, b)),
            Self::Argb => load_bytes(src, dst, |&[_, r, g, b]| pack(format, r, g, b)),
            Self::Abgr => load_bytes(src, dst, |&[_, b, g, r]| pack(format, r, g, b)),
            Self::Rgb => load_bytes(src, dst, |&[r, g, b]| pack(format, r, g, b)),
            Self::Bgr => load_bytes(src, dst, |&[b, g, r]| pack(format, r, g, b)),
        }
    }

    fn store(self, format: PixelFormat, src: &[u16], dst: &mut [u8]) {
        let rgb = |v| unpack(format, v);
        match self {
            Self::Rgba => store_bytes(src, dst, |v| {
                let [r, g, b] = rgb(v);
                [r, g, b, 255]
            }),
            Self::Bgra => store_bytes(src, dst, |v| {
                let [r, g, b] = rgb(v);
                [b, g, r, 255]
            }),
            Self::Argb => store_bytes(src, dst, |v| {
                let [r, g, b] = rgb(v);
                [255, r, g, b]
            }),
            Self::Abgr => store_bytes(src, dst, |v| {
                let [r, g, b] = rgb(v);
                [255, b, g, r]
            }),
            Self::Rgb => store_bytes(src, dst, rgb),
            Self::Bgr => store_bytes(src, dst, |v| {
                let [r, g, b] = rgb(v);
                [b, g, r]
            }),
        }
    }
}

fn join(format: PixelFormat, r: u16, g6: u16, b: u16) -> u16 {
    match format {
        PixelFormat::Rgb555 => r << 10 | g6 >> 1 << 5 | b,
        PixelFormat::Rgb565 => r << 11 | g6 << 5 | b,
    }
}

fn split(format: PixelFormat, v: u16) -> (u16, u16, u16) {
    match format {
        PixelFormat::Rgb555 => {
            let g = v >> 5 & 31;
            (v >> 10 & 31, g << 1 | g >> 4, v & 31)
        }
        PixelFormat::Rgb565 => (v >> 11, v >> 5 & 63, v & 31),
    }
}

impl rows::Rows for Packed16 {
    type Element = u16;

    fn elements_per_pixel(self) -> usize {
        1
    }

    fn load(self, format: PixelFormat, src: &[u16], dst: &mut [u16]) {
        let six = |g: u16| (g & 31) << 1 | g >> 4 & 1;
        match self {
            Self::Argb1555 | Self::Xrgb1555 => convert(src, dst, |v| {
                join(format, v >> 10 & 31, six(v >> 5), v & 31)
            }),
            Self::Abgr1555 | Self::Xbgr1555 => convert(src, dst, |v| {
                join(format, v & 31, six(v >> 5), v >> 10 & 31)
            }),
            Self::Rgba5551 => convert(src, dst, |v| {
                join(format, v >> 11, six(v >> 6), v >> 1 & 31)
            }),
            Self::Rgb565 => convert(src, dst, |v| join(format, v >> 11, v >> 5 & 63, v & 31)),
            Self::Bgr565 => convert(src, dst, |v| join(format, v & 31, v >> 5 & 63, v >> 11)),
        }
    }

    fn store(self, format: PixelFormat, src: &[u16], dst: &mut [u16]) {
        let rgb = |v| split(format, v);
        match self {
            Self::Argb1555 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                1 << 15 | r << 10 | g >> 1 << 5 | b
            }),
            Self::Abgr1555 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                1 << 15 | b << 10 | g >> 1 << 5 | r
            }),
            Self::Xrgb1555 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                r << 10 | g >> 1 << 5 | b
            }),
            Self::Xbgr1555 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                b << 10 | g >> 1 << 5 | r
            }),
            Self::Rgba5551 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                r << 11 | g >> 1 << 6 | b << 1 | 1
            }),
            Self::Rgb565 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                r << 11 | g << 5 | b
            }),
            Self::Bgr565 => convert(src, dst, |v| {
                let (r, g, b) = rgb(v);
                b << 11 | g << 5 | r
            }),
        }
    }
}

impl rows::Rows for Packed32 {
    type Element = u32;

    fn elements_per_pixel(self) -> usize {
        1
    }

    fn load(self, format: PixelFormat, src: &[u32], dst: &mut [u16]) {
        let at = |v: u32, shift: u32| (v >> shift) as u8;
        match self {
            Self::Argb8888 | Self::Xrgb8888 => {
                convert(src, dst, |v| pack(format, at(v, 16), at(v, 8), at(v, 0)))
            }
            Self::Abgr8888 | Self::Xbgr8888 => {
                convert(src, dst, |v| pack(format, at(v, 0), at(v, 8), at(v, 16)))
            }
            Self::Rgba8888 => convert(src, dst, |v| pack(format, at(v, 24), at(v, 16), at(v, 8))),
            Self::Bgra8888 => convert(src, dst, |v| pack(format, at(v, 8), at(v, 16), at(v, 24))),
        }
    }

    fn store(self, format: PixelFormat, src: &[u16], dst: &mut [u32]) {
        let rgb = |v| unpack(format, v);
        match self {
            Self::Argb8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([255, r, g, b])
            }),
            Self::Abgr8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([255, b, g, r])
            }),
            Self::Rgba8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([r, g, b, 255])
            }),
            Self::Bgra8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([b, g, r, 255])
            }),
            Self::Xrgb8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([0, r, g, b])
            }),
            Self::Xbgr8888 => convert(src, dst, |v| {
                let [r, g, b] = rgb(v);
                u32::from_be_bytes([0, b, g, r])
            }),
        }
    }
}
