// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Conversion between console pixels and the formats of applications.
//!
//! [`Encoder::encode_from`](crate::Encoder::encode_from) and
//! [`Frame::write_to`](crate::Frame::write_to) convert more formats without a
//! second buffer, see [`layout`](crate::layout).
//!
//! All functions convert one buffer or one row. They return
//! [`Error::InvalidBuffer`] and write nothing if source and destination do not
//! have the same number of pixels.
//!
//! # Loss
//!
//! | Conversion | Loss |
//! |---|---|
//! | RGB555 or RGB565 to 8 bit | none, converting back gives the same pixels |
//! | 0RGB1555 to RGB555 and back | none, apart from the unused bit 15 |
//! | 0RGB1555 to RGB565 and back | none, apart from the unused bit 15 |
//! | RGB565 to 0RGB1555 | the lowest bit of green |
//! | 8 bit to RGB555 | the lower 3 bits of each channel, and alpha |
//! | 8 bit to RGB565 | the lower 3 bits of red and blue, 2 of green, and alpha |
//!
//! The lower bits only carry information if the picture has more colours than
//! the console, for example after a colour correction or a filter. Emulators
//! fill them in different ways. Conversion to 8 bit repeats the upper bits of
//! a channel in the lower ones, so that black stays 0 and white becomes 255.
//! An emulator that leaves the lower bits at zero gives the same console pixels,
//! but not the same 8 bit values.
//!
//! ```
//! use retro_codec::{PixelFormat, convert};
//!
//! let screen = [0x00ff_ffff, 0x0000_00ff];
//! let mut pixels = [0; 2];
//! convert::from_xrgb8888(PixelFormat::Rgb555, &screen, &mut pixels)?;
//! assert_eq!(pixels, [0x7fff, 0x001f]);
//! # Ok::<(), retro_codec::Error>(())
//! ```

use crate::{Error, PixelFormat};

/// Converts bytes in the order red, green, blue, alpha.
pub fn from_rgba8(format: PixelFormat, src: &[u8], dst: &mut [u16]) -> Result<(), Error> {
    from_bytes(src, dst, |[r, g, b, _]| pack(format, r, g, b))
}

/// Converts bytes in the order blue, green, red, alpha.
pub fn from_bgra8(format: PixelFormat, src: &[u8], dst: &mut [u16]) -> Result<(), Error> {
    from_bytes(src, dst, |[b, g, r, _]| pack(format, r, g, b))
}

/// Converts `0xXXRRGGBB` values, the libretro format `XRGB8888`.
pub fn from_xrgb8888(format: PixelFormat, src: &[u32], dst: &mut [u16]) -> Result<(), Error> {
    each(src, dst, |v| {
        let [_, r, g, b] = v.to_be_bytes();
        pack(format, r, g, b)
    })
}

/// Converts `0RRRRRGG GGGBBBBB` values, the libretro format `0RGB1555`.
///
/// For [`PixelFormat::Rgb555`] this only clears bit 15.
pub fn from_0rgb1555(format: PixelFormat, src: &[u16], dst: &mut [u16]) -> Result<(), Error> {
    each(src, dst, |v| match format {
        PixelFormat::Rgb555 => v & 0x7fff,
        PixelFormat::Rgb565 => v << 1 & 0xffc0 | v >> 4 & 0x20 | v & 0x1f,
    })
}

/// Converts to bytes in the order red, green, blue, alpha. Alpha is 255.
pub fn to_rgba8(format: PixelFormat, src: &[u16], dst: &mut [u8]) -> Result<(), Error> {
    to_bytes(src, dst, |v| {
        let [r, g, b] = unpack(format, v);
        [r, g, b, 255]
    })
}

/// Converts to bytes in the order blue, green, red, alpha. Alpha is 255.
pub fn to_bgra8(format: PixelFormat, src: &[u16], dst: &mut [u8]) -> Result<(), Error> {
    to_bytes(src, dst, |v| {
        let [r, g, b] = unpack(format, v);
        [b, g, r, 255]
    })
}

/// Converts to `0xFFRRGGBB` values, the libretro format `XRGB8888`.
pub fn to_xrgb8888(format: PixelFormat, src: &[u16], dst: &mut [u32]) -> Result<(), Error> {
    each(src, dst, |v| {
        let [r, g, b] = unpack(format, v);
        u32::from_be_bytes([255, r, g, b])
    })
}

/// Converts to `0RRRRRGG GGGBBBBB` values, the libretro format `0RGB1555`.
pub fn to_0rgb1555(format: PixelFormat, src: &[u16], dst: &mut [u16]) -> Result<(), Error> {
    each(src, dst, |v| match format {
        PixelFormat::Rgb555 => v & 0x7fff,
        PixelFormat::Rgb565 => v >> 1 & 0x7fe0 | v & 0x1f,
    })
}

#[inline(always)]
pub(crate) fn pack(format: PixelFormat, r: u8, g: u8, b: u8) -> u16 {
    let (r, g, b) = (r as u16, g as u16, b as u16);
    match format {
        PixelFormat::Rgb555 => (r >> 3) << 10 | (g >> 3) << 5 | b >> 3,
        PixelFormat::Rgb565 => (r >> 3) << 11 | (g >> 2) << 5 | b >> 3,
    }
}

#[inline(always)]
pub(crate) fn unpack(format: PixelFormat, v: u16) -> [u8; 3] {
    let five = |v: u16| {
        let v = v & 31;
        (v << 3 | v >> 2) as u8
    };
    match format {
        PixelFormat::Rgb555 => [five(v >> 10), five(v >> 5), five(v)],
        PixelFormat::Rgb565 => {
            let g = v >> 5 & 63;
            [five(v >> 11), (g << 2 | g >> 4) as u8, five(v)]
        }
    }
}

#[inline(always)]
fn each<S: Copy, D>(src: &[S], dst: &mut [D], f: impl Fn(S) -> D) -> Result<(), Error> {
    if src.len() != dst.len() {
        return Err(Error::InvalidBuffer);
    }
    for (d, &s) in dst.iter_mut().zip(src) {
        *d = f(s);
    }
    Ok(())
}

#[inline(always)]
fn from_bytes(src: &[u8], dst: &mut [u16], f: impl Fn([u8; 4]) -> u16) -> Result<(), Error> {
    if src.len() % 4 != 0 || src.len() / 4 != dst.len() {
        return Err(Error::InvalidBuffer);
    }
    for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
        *d = f([s[0], s[1], s[2], s[3]]);
    }
    Ok(())
}

#[inline(always)]
fn to_bytes(src: &[u16], dst: &mut [u8], f: impl Fn(u16) -> [u8; 4]) -> Result<(), Error> {
    if dst.len() % 4 != 0 || dst.len() / 4 != src.len() {
        return Err(Error::InvalidBuffer);
    }
    for (d, &s) in dst.chunks_exact_mut(4).zip(src) {
        d.copy_from_slice(&f(s));
    }
    Ok(())
}
