// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pixel conversions, over all 65536 pixel values where possible.

use retro_codec::convert::*;
use retro_codec::{Error, PixelFormat};

const RGB555: PixelFormat = PixelFormat::Rgb555;
const RGB565: PixelFormat = PixelFormat::Rgb565;

fn all(format: PixelFormat) -> Vec<u16> {
    let last = if format == RGB555 { 0x7fff } else { 0xffff };
    (0..=last).collect()
}

#[test]
fn eight_bit_and_back_is_exact() {
    for format in [RGB555, RGB565] {
        let src = all(format);
        let mut back = vec![0; src.len()];
        let mut bytes = vec![0; src.len() * 4];
        let mut words = vec![0; src.len()];

        to_rgba8(format, &src, &mut bytes).unwrap();
        from_rgba8(format, &bytes, &mut back).unwrap();
        assert_eq!(src, back);

        to_xrgb8888(format, &src, &mut words).unwrap();
        for (w, b) in words.iter().zip(bytes.chunks(4)) {
            assert_eq!(*w, u32::from_be_bytes([b[3], b[0], b[1], b[2]]));
        }
        back.fill(0);
        from_xrgb8888(format, &words, &mut back).unwrap();
        assert_eq!(src, back);

        to_bgra8(format, &src, &mut bytes).unwrap();
        for (w, b) in words.iter().zip(bytes.chunks(4)) {
            assert_eq!(*w, u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        }
        back.fill(0);
        from_bgra8(format, &bytes, &mut back).unwrap();
        assert_eq!(src, back);

        // Emulators that leave the lower bits at zero.
        let low = if format == RGB555 { 0xf8f8f8 } else { 0xf8fcf8 };
        for w in &mut words {
            *w &= low;
        }
        from_xrgb8888(format, &words, &mut back).unwrap();
        assert_eq!(src, back);
    }
}

#[test]
fn channel_positions() {
    let src = [0xff, 0, 0, 0, 0, 0xff, 0, 9, 0, 0, 0xff, 0];
    let mut out = [0; 3];
    from_rgba8(RGB555, &src, &mut out).unwrap();
    assert_eq!(out, [0x7c00, 0x03e0, 0x001f]);
    from_rgba8(RGB565, &src, &mut out).unwrap();
    assert_eq!(out, [0xf800, 0x07e0, 0x001f]);
    from_bgra8(RGB565, &src, &mut out).unwrap();
    assert_eq!(out, [0x001f, 0x07e0, 0xf800]);
    from_xrgb8888(RGB555, &[0xff0000, 0xff00, 0xff00_00ff], &mut out).unwrap();
    assert_eq!(out, [0x7c00, 0x03e0, 0x001f]);
}

#[test]
fn full_range() {
    for (format, white) in [(RGB555, 0x7fff), (RGB565, 0xffff)] {
        let mut out = [0; 2];
        to_xrgb8888(format, &[0, white], &mut out).unwrap();
        assert_eq!(out, [0xff00_0000, 0xffff_ffff]);
    }
}

#[test]
fn zero_rgb_1555() {
    let src: Vec<u16> = (0..=0xffff).collect();
    let clean: Vec<u16> = src.iter().map(|v| v & 0x7fff).collect();
    let mut wide = vec![0; src.len()];
    let mut back = vec![0; src.len()];
    for format in [RGB555, RGB565] {
        from_0rgb1555(format, &src, &mut wide).unwrap();
        to_0rgb1555(format, &wide, &mut back).unwrap();
        assert_eq!(back, clean);
        // The way over 8 bit gives the same picture.
        let mut a = vec![0; src.len()];
        let mut b = vec![0; src.len()];
        to_xrgb8888(format, &wide, &mut a).unwrap();
        to_xrgb8888(RGB555, &src, &mut b).unwrap();
        from_xrgb8888(RGB555, &a, &mut back).unwrap();
        assert_eq!(back, clean);
        from_xrgb8888(RGB555, &b, &mut back).unwrap();
        assert_eq!(back, clean);
    }
    let green: Vec<u16> = (0..64).map(|g| g << 5).collect();
    let mut out = vec![0; 64];
    to_0rgb1555(RGB565, &green, &mut out).unwrap();
    assert!(out.iter().zip(0..).all(|(v, g)| *v == g / 2 * 32));
}

#[test]
fn lengths() {
    let e = Err(Error::InvalidBuffer);
    assert_eq!(from_rgba8(RGB555, &[0; 7], &mut [0; 1]), e);
    assert_eq!(from_bgra8(RGB555, &[0; 8], &mut [0; 1]), e);
    assert_eq!(from_xrgb8888(RGB555, &[0; 2], &mut [0; 1]), e);
    assert_eq!(from_0rgb1555(RGB555, &[0; 1], &mut [0; 2]), e);
    assert_eq!(to_rgba8(RGB555, &[0; 1], &mut [0; 5]), e);
    assert_eq!(to_bgra8(RGB555, &[0; 2], &mut [0; 4]), e);
    assert_eq!(to_xrgb8888(RGB555, &[0; 2], &mut [0; 1]), e);
    assert_eq!(to_0rgb1555(RGB555, &[0; 2], &mut [0; 1]), e);
    assert_eq!(to_rgba8(RGB555, &[], &mut []), Ok(()));
}
