// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every frame has to come back unchanged.

mod common;

use common::{FORMATS, LEVELS, fade, game, mask, moving_noise, noise};
use retro_codec::{Config, Decoder, Encoder, Level, PixelFormat, is_keyframe};

fn check(frames: &[Vec<u16>], config: Config) -> Vec<Vec<u8>> {
    let mut encoder = Encoder::new(config).unwrap();
    let mut decoder = Decoder::new();
    frames
        .iter()
        .enumerate()
        .map(|(i, pixels)| {
            let packet = encoder.encode(pixels).unwrap().to_vec();
            let frame = decoder.decode(&packet).unwrap();
            assert_eq!(
                (frame.width(), frame.height(), frame.format()),
                (config.width, config.height, config.format)
            );
            assert!(frame.rows().flatten().eq(pixels), "{config:?} frame {i}");
            packet
        })
        .collect()
}

#[test]
fn sizes_scroll_fade_sprites() {
    let sizes = [
        (1, 1),
        (2, 3),
        (7, 5),
        (8, 8),
        (9, 17),
        (160, 144),
        (241, 159),
        (256, 224),
        (1, 300),
        (300, 1),
    ];
    for (w, h) in sizes {
        for level in LEVELS {
            for format in FORMATS {
                let config = Config::new(w, h)
                    .level(level)
                    .format(format)
                    .keyframe_interval(17);
                let packets = check(&game(w, h, 24, format, 5), config);
                for (i, p) in packets.iter().enumerate() {
                    assert_eq!(is_keyframe(p), i % 17 == 0);
                }
            }
        }
    }
}

#[test]
fn largest_size() {
    for level in LEVELS {
        let frames = game(1024, 1024, 3, PixelFormat::Rgb555, 8);
        check(&frames, Config::new(1024, 1024).level(level));
    }
}

#[test]
fn noise_and_extremes() {
    for level in LEVELS {
        for format in FORMATS {
            let mut frames = noise(67, 45, 5, format, 9);
            for c in [0, mask(format), 0, 1, mask(format)] {
                frames.push(vec![c; 67 * 45]);
            }
            frames.push(frames[2].clone());
            let config = Config::new(67, 45)
                .level(level)
                .format(format)
                .keyframe_interval(0);
            let packets = check(&frames, config);
            assert!(packets[0].len() < 67 * 45 * 5 / 2, "{}", packets[0].len());
        }
    }
}

#[test]
fn repeated_picture_takes_three_bytes() {
    for level in LEVELS {
        let packets = check(
            &vec![vec![1234; 240 * 160]; 5],
            Config::new(240, 160).level(level),
        );
        assert!(packets[0].len() < 80, "{}", packets[0].len());
        assert!(packets[1..].iter().all(|p| p.len() == 3));
    }
}

#[test]
fn sequence_number_wraps() {
    let frames: Vec<_> = (0..200).map(|i| vec![i / 2; 64]).collect();
    let config = Config::new(8, 8).level(Level::Fast).keyframe_interval(0);
    check(&frames, config);
}

#[test]
fn scrolling_is_found() {
    for level in LEVELS {
        let frames = moving_noise(240, 160, 8, PixelFormat::Rgb555, 3);
        let config = Config::new(240, 160).level(level).keyframe_interval(0);
        let sizes: Vec<_> = check(&frames, config).iter().map(Vec::len).collect();
        assert!(sizes[2..].iter().all(|n| *n < sizes[0] / 15), "{sizes:?}");
    }
}

#[test]
fn fading_is_found() {
    for level in LEVELS {
        for format in FORMATS {
            let frames = fade(160, 144, 20, format, 6);
            let config = Config::new(160, 144).level(level).format(format);
            let sizes: Vec<_> = check(&frames, config).iter().map(Vec::len).collect();
            assert!(sizes[1..].iter().all(|n| *n < sizes[0] / 5), "{sizes:?}");
        }
    }
}

#[test]
fn fading_while_scrolling_is_found() {
    let (w, h) = (256, 224);
    let map = common::game(w + 64, h + 64, 1, PixelFormat::Rgb555, 5).remove(0);
    let frames: Vec<Vec<u16>> = (0..24)
        .map(|t| {
            let level = 24 - t as u16;
            (0..w * h)
                .map(|i| {
                    let p = map[(i / w + t) * (w + 64) + i % w + 2 * t];
                    let dim = |shift: u16| ((p >> shift & 31) * level / 24) << shift;
                    dim(10) | dim(5) | dim(0)
                })
                .collect()
        })
        .collect();
    for level in LEVELS {
        let packets = check(&frames, Config::new(w, h).level(level));
        let largest = packets[1..].iter().map(Vec::len).max().unwrap();
        assert!(largest < packets[0].len() / 2, "{level:?} {largest}");
    }
}
