// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Synthetic pictures for tests and benchmarks.
#![allow(dead_code)]

use retro_codec::{Level, PixelFormat};

pub const LEVELS: [Level; 3] = [Level::Fast, Level::Default, Level::Max];
pub const FORMATS: [PixelFormat; 2] = [PixelFormat::Rgb555, PixelFormat::Rgb565];

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u32) as usize
    }
}

pub fn mask(format: PixelFormat) -> u16 {
    if format == PixelFormat::Rgb555 {
        0x7fff
    } else {
        0xffff
    }
}

/// An endless map made of 16 random tiles.
fn tile_map(rng: &mut Rng, format: PixelFormat) -> impl Fn(i32, i32) -> u16 + use<> {
    let tiles: Vec<u16> = (0..16 * 64)
        .map(|_| rng.next() as u16 & mask(format) & 0xC71C)
        .collect();
    move |x, y| {
        let tile = ((x >> 3).wrapping_mul(7) ^ (y >> 3).wrapping_mul(13)) as usize & 15;
        tiles[tile * 64 + ((y & 7) * 8 + (x & 7)) as usize]
    }
}

/// A scrolling map with a status line and moving sprites. Frames 12 to 19 are
/// darker.
pub fn game(w: usize, h: usize, n: usize, format: PixelFormat, seed: u64) -> Vec<Vec<u16>> {
    let mut rng = Rng(seed);
    let background = tile_map(&mut rng, format);
    let sprite = tile_map(&mut rng, format);
    (0..n as i32)
        .map(|t| {
            let mut v = Vec::with_capacity(w * h);
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let mut c = if y < 8 {
                        sprite(x, y)
                    } else {
                        background(x + t * 2, y + t / 3)
                    };
                    if (x - t * 3).rem_euclid(97) < 16 && (y - t).rem_euclid(61) < 16 {
                        c = sprite(x - t * 3, y - t);
                    }
                    if (12..20).contains(&t) {
                        c = (c >> 1) & 0x3def & mask(format);
                    }
                    v.push(c);
                }
            }
            v
        })
        .collect()
}

/// A still picture that gets darker with every frame.
pub fn fade(w: usize, h: usize, n: usize, format: PixelFormat, seed: u64) -> Vec<Vec<u16>> {
    let map = tile_map(&mut Rng(seed), format);
    let (red, green) = match format {
        PixelFormat::Rgb555 => (10, 31),
        _ => (11, 63),
    };
    (0..n as u16)
        .map(|t| {
            (0..(w * h) as i32)
                .map(|i| {
                    let c = map(i % w as i32, i / w as i32);
                    let r = (c >> red & 31).saturating_sub(t);
                    let g = (c >> 5 & green).saturating_sub(t);
                    let b = (c & 31).saturating_sub(t);
                    r << red | g << 5 | b
                })
                .collect()
        })
        .collect()
}

pub fn noise(w: usize, h: usize, n: usize, format: PixelFormat, seed: u64) -> Vec<Vec<u16>> {
    let mut rng = Rng(seed);
    (0..n)
        .map(|_| {
            (0..w * h)
                .map(|_| rng.next() as u16 & mask(format))
                .collect()
        })
        .collect()
}

/// A window that moves over a noise picture.
pub fn moving_noise(w: usize, h: usize, n: usize, format: PixelFormat, seed: u64) -> Vec<Vec<u16>> {
    let (mw, mh) = (w + 3 * n, h + n);
    let map = &noise(mw, mh, 1, format, seed)[0];
    (0..n)
        .map(|t| {
            (0..h)
                .flat_map(|y| &map[(y + t) * mw + 3 * t..][..w])
                .copied()
                .collect()
        })
        .collect()
}
