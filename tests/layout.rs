// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Colour formats against values calculated in another way.

use retro_codec::layout::{Bytes, Layout, Packed16, Packed32};
use retro_codec::{Config, Decoder, Encoder, Error, PixelFormat};
use std::fmt::Debug;

const FORMATS: [PixelFormat; 2] = [PixelFormat::Rgb555, PixelFormat::Rgb565];

fn pass<L: Layout>(
    layout: L,
    format: PixelFormat,
    width: usize,
    pixels: &[L::Element],
    n: usize,
    blank: L::Element,
) -> (Vec<u16>, Vec<L::Element>)
where
    L::Element: PartialEq + Debug,
{
    let (row, height) = (width * n, pixels.len() / n / width);
    let stride = row + 5;
    let mut padded = Vec::new();
    for r in pixels.chunks(row) {
        padded.extend_from_slice(r);
        padded.extend([blank; 5]);
    }
    let mut e = Encoder::new(Config::new(width, height).format(format)).unwrap();
    let packet = e.encode_from(layout, &padded, stride).unwrap().to_vec();
    let mut d = Decoder::new();
    let frame = d.decode(&packet).unwrap();
    let mut out = vec![blank; padded.len()];
    frame.write_to(layout, &mut out, stride).unwrap();
    for r in out.chunks(stride) {
        assert_eq!(r[row..], [blank; 5]);
    }
    let out = out.chunks(stride).flat_map(|r| r[..row].to_vec()).collect();
    (frame.rows().flatten().copied().collect(), out)
}

fn stored(format: PixelFormat, [r, g, b]: [u8; 3]) -> u16 {
    let (r, g, b) = (r as u16, g as u16, b as u16);
    match format {
        PixelFormat::Rgb555 => r / 8 * 1024 + g / 8 * 32 + b / 8,
        _ => r / 8 * 2048 + g / 4 * 32 + b / 8,
    }
}

fn shown(format: PixelFormat, [r, g, b]: [u8; 3]) -> [u8; 3] {
    let five = |v: u8| v / 8 * 8 + v / 32;
    let g = match format {
        PixelFormat::Rgb555 => five(g),
        _ => g / 4 * 4 + g / 64,
    };
    [five(r), g, five(b)]
}

fn colours() -> Vec<[u8; 3]> {
    (0..64 * 48u32)
        .map(|i| {
            let v = i.wrapping_mul(2_654_435_761);
            [(v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]
        })
        .collect()
}

#[test]
fn bytes() {
    let colours = colours();
    let orders: [(Bytes, &str); 6] = [
        (Bytes::Rgba, "rgba"),
        (Bytes::Bgra, "bgra"),
        (Bytes::Argb, "argb"),
        (Bytes::Abgr, "abgr"),
        (Bytes::Rgb, "rgb"),
        (Bytes::Bgr, "bgr"),
    ];
    for format in FORMATS {
        for (layout, order) in orders {
            let lay = |c: [u8; 3], alpha: u8| {
                order.chars().map(move |o| match o {
                    'r' => c[0],
                    'g' => c[1],
                    'b' => c[2],
                    _ => alpha,
                })
            };
            let input: Vec<u8> = colours.iter().flat_map(|&c| lay(c, 77)).collect();
            let (pixels, out) = pass(layout, format, 64, &input, order.len(), 9);
            assert!(
                pixels
                    .iter()
                    .copied()
                    .eq(colours.iter().map(|&c| stored(format, c)))
            );
            let want: Vec<u8> = colours
                .iter()
                .flat_map(|&c| lay(shown(format, c), 255))
                .collect();
            assert_eq!(out, want, "{layout:?} {format:?}");
        }
    }
}

#[test]
fn packed_32() {
    let colours = colours();
    let orders = [
        (Packed32::Argb8888, "argb"),
        (Packed32::Abgr8888, "abgr"),
        (Packed32::Rgba8888, "rgba"),
        (Packed32::Bgra8888, "bgra"),
        (Packed32::Xrgb8888, "xrgb"),
        (Packed32::Xbgr8888, "xbgr"),
    ];
    for format in FORMATS {
        for (layout, order) in orders {
            let lay = |c: [u8; 3], alpha: u32| {
                order.chars().fold(0, |v, o| {
                    v * 256
                        + match o {
                            'r' => c[0] as u32,
                            'g' => c[1] as u32,
                            'b' => c[2] as u32,
                            _ => alpha,
                        }
                })
            };
            let input: Vec<u32> = colours.iter().map(|&c| lay(c, 77)).collect();
            let (pixels, out) = pass(layout, format, 64, &input, 1, 9);
            assert!(
                pixels
                    .iter()
                    .copied()
                    .eq(colours.iter().map(|&c| stored(format, c)))
            );
            let want: Vec<u32> = colours
                .iter()
                .map(|&c| lay(shown(format, c), if order.contains('x') { 0 } else { 255 }))
                .collect();
            assert_eq!(out, want, "{layout:?} {format:?}");
        }
    }
}

#[test]
fn packed_16() {
    let layouts = [
        Packed16::Argb1555,
        Packed16::Abgr1555,
        Packed16::Xrgb1555,
        Packed16::Xbgr1555,
        Packed16::Rgba5551,
        Packed16::Rgb565,
        Packed16::Bgr565,
    ];
    let fields = |layout, v: u16| {
        let v = v as u32;
        let (r, g, b, green_bits) = match layout {
            Packed16::Argb1555 | Packed16::Xrgb1555 => (v / 1024 % 32, v / 32 % 32, v % 32, 5),
            Packed16::Abgr1555 | Packed16::Xbgr1555 => (v % 32, v / 32 % 32, v / 1024 % 32, 5),
            Packed16::Rgba5551 => (v / 2048, v / 64 % 32, v / 2 % 32, 5),
            Packed16::Rgb565 => (v / 2048, v / 32 % 64, v % 32, 6),
            _ => (v % 32, v / 32 % 64, v / 2048, 6),
        };
        (r, g, b, green_bits)
    };
    let input: Vec<u16> = (0..=u16::MAX).collect();
    for format in FORMATS {
        for layout in layouts {
            let (pixels, out) = pass(layout, format, 256, &input, 1, 9);
            for (i, (&p, &o)) in pixels.iter().zip(&out).enumerate() {
                let (r, g, b, bits) = fields(layout, i as u16);
                let six = if bits == 5 { g * 2 + g / 16 } else { g };
                let want = match format {
                    PixelFormat::Rgb555 => r * 1024 + six / 2 * 32 + b,
                    _ => r * 2048 + six * 32 + b,
                };
                assert_eq!(p as u32, want, "{layout:?} {format:?} {i:04x}");
                let (r2, g2, b2, _) = fields(layout, o);
                let exact = bits == 5 || format == PixelFormat::Rgb565;
                let kept = if exact { g } else { g / 2 * 2 + g / 32 };
                assert_eq!((r2, g2, b2), (r, kept, b), "{layout:?} {format:?} {i:04x}");
                match layout {
                    Packed16::Argb1555 | Packed16::Abgr1555 => assert_eq!(o >> 15, 1),
                    Packed16::Xrgb1555 | Packed16::Xbgr1555 => assert_eq!(o >> 15, 0),
                    Packed16::Rgba5551 => assert_eq!(o & 1, 1),
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn buffers_that_do_not_fit() {
    let mut e = Encoder::new(Config::new(10, 4)).unwrap();
    let bad = Err(Error::InvalidBuffer);
    let buffer = [0u8; 200];
    assert_eq!(e.encode_from(Bytes::Rgba, &buffer[..159], 40), bad);
    assert_eq!(e.encode_from(Bytes::Rgba, &buffer, 39), bad);
    assert_eq!(e.encode_from(Bytes::Rgb, &buffer[..119], 30), bad);
    assert_eq!(e.encode_from(Bytes::Rgba, &[], 40), bad);
    assert_eq!(e.encode_from(Bytes::Rgba, &buffer, usize::MAX), bad);
    assert_eq!(e.encode_from(Packed32::Argb8888, &[0; 40], 9), bad);
    let packet = e.encode_from(Bytes::Rgba, &buffer[..160], 40).unwrap();
    let mut d = Decoder::new();
    let f = d.decode(packet).unwrap();
    let mut out = [7u8; 200];
    let bad = Err(Error::InvalidBuffer);
    assert_eq!(f.write_to(Bytes::Rgba, &mut out[..159], 40), bad);
    assert_eq!(f.write_to(Bytes::Rgb, &mut out, 29), bad);
    assert_eq!(out, [7; 200]);
    f.write_to(Bytes::Rgb, &mut out[..120], 30).unwrap();
}
