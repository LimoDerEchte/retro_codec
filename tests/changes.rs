// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changed areas against a comparison of all pixels.

mod common;

use common::{LEVELS, fade, game, moving_noise, noise};
use retro_codec::{Area, Config, Decoder, Encoder, PixelFormat};

fn expected(old: &[u16], new: &[u16], w: usize, h: usize) -> Vec<Area> {
    let mut areas: Vec<Area> = Vec::new();
    for y in (0..h).step_by(8) {
        let height = (h - y).min(8);
        for x in (0..w).step_by(8) {
            let width = (w - x).min(8);
            let differs = (y..y + height).any(|y| {
                let at = y * w + x;
                old[at..at + width] != new[at..at + width]
            });
            if !differs {
                continue;
            }
            match areas.last_mut() {
                Some(a) if a.y == y && a.x + a.width == x => a.width += width,
                _ => areas.push(Area {
                    x,
                    y,
                    width,
                    height,
                }),
            }
        }
    }
    areas
}

#[test]
fn changes_are_exact() {
    let format = PixelFormat::Rgb555;
    for (w, h) in [(75, 53), (160, 144), (3, 5), (8, 8)] {
        let mut frames = game(w, h, 12, format, 1);
        frames.push(frames[11].clone());
        frames.extend(fade(w, h, 6, format, 2));
        frames.extend(moving_noise(w, h, 4, format, 3));
        frames.extend(noise(w, h, 2, format, 4));
        let mut one = frames[frames.len() - 1].clone();
        one[w * h - 1] ^= 1;
        frames.push(one);
        for level in LEVELS {
            let config = Config::new(w, h).level(level).keyframe_interval(9);
            let mut e = Encoder::new(config).unwrap();
            let mut d = Decoder::new();
            let mut last: Option<&Vec<u16>> = None;
            for (i, f) in frames.iter().enumerate() {
                let packet = e.encode(f).unwrap();
                let key = retro_codec::is_keyframe(packet);
                let got: Vec<Area> = d.decode(packet).unwrap().changes().collect();
                let whole = vec![Area {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                }];
                let want = match last {
                    Some(last) if !key => expected(last, f, w, h),
                    _ => whole,
                };
                assert_eq!(got, want, "{w}x{h} {level:?} frame {i}");
                assert!(d.decode(&[0x40]).is_err());
                assert_eq!(d.frame().unwrap().changes().collect::<Vec<_>>(), want);
                last = Some(f);
            }
        }
    }
}
