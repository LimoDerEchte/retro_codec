// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D mode: round trips, sizes, packet hashes and errors.

mod common;

use common::{FORMATS, LEVELS, Rng, fade, game, mask, moving_noise, noise};
use retro_codec::{Config, Decoder, Encoder, Error, PixelFormat, is_keyframe};

fn encode(frames: &[Vec<u16>], config: Config) -> Vec<Vec<u8>> {
    let mut encoder = Encoder::new(config).unwrap();
    let mut decoder = Decoder::new();
    let mut packets = Vec::new();
    for (i, pixels) in frames.iter().enumerate() {
        let packet = encoder.encode(pixels).unwrap().to_vec();
        let frame = decoder.decode(&packet).unwrap();
        assert!(frame.rows().flatten().eq(pixels), "{config:?} frame {i}");
        packets.push(packet);
    }
    packets
}

fn bytes(packets: &[Vec<u8>]) -> usize {
    packets.iter().map(Vec::len).sum()
}

/// A textured floor seen at an angle by a camera that moves, without texture filter.
fn floor(w: usize, h: usize, n: usize, format: PixelFormat) -> Vec<Vec<u16>> {
    let mut rng = Rng(21);
    let green = if format == PixelFormat::Rgb555 { 1 } else { 2 };
    let texture: Vec<u16> = (0..64 * 64)
        .map(|i| {
            let shade = (i / 64 / 8 + i / 16 + rng.below(4)) as u16 % 10;
            (6 + shade / 2) << (9 + green) | ((12 + shade) * green) << 5 | (2 + shade / 3)
        })
        .collect();
    (0..n)
        .map(|t| {
            (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let depth = 400 * 64 / (y + 160);
                    let u = (x * depth / 160 + t * 77 / 64) & 63;
                    let v = (depth + t) & 63;
                    texture[v * 64 + u]
                })
                .collect()
        })
        .collect()
}

#[test]
fn round_trip() {
    for (w, h) in [(1, 1), (2, 3), (7, 5), (8, 8), (9, 17), (241, 159), (1, 60)] {
        for level in LEVELS {
            for format in FORMATS {
                let config = Config::new(w, h)
                    .level(level)
                    .format(format)
                    .keyframe_interval(9)
                    .enable_3d();
                let mut frames = game(w, h, 20, format, 5);
                frames.extend(fade(w, h, 6, format, 6));
                frames.extend(floor(w, h, 6, format));
                frames.extend(noise(w, h, 3, format, 7));
                frames.extend([0, mask(format), 1, 1].map(|c| vec![c; w * h]));
                for (i, p) in encode(&frames, config).iter().enumerate() {
                    assert_eq!(is_keyframe(p), i % 9 == 0);
                }
            }
        }
    }
}

#[test]
fn largest_size() {
    for level in LEVELS {
        let config = Config::new(1024, 1024).level(level).enable_3d();
        encode(&floor(1024, 1024, 2, PixelFormat::Rgb555), config);
    }
}

#[test]
fn textures_need_smaller_packets() {
    let frames = floor(256, 192, 20, PixelFormat::Rgb565);
    for level in LEVELS {
        let config = Config::new(256, 192)
            .level(level)
            .format(PixelFormat::Rgb565);
        let normal = bytes(&encode(&frames, config));
        let three_d = bytes(&encode(&frames, config.enable_3d()));
        assert!(
            three_d * 10 < normal * 9,
            "{level:?} {three_d} instead of {normal}"
        );
    }
}

#[test]
fn exact_motions_and_fades_are_still_found() {
    for level in LEVELS {
        let config = Config::new(160, 144)
            .level(level)
            .keyframe_interval(0)
            .enable_3d();
        for frames in [
            moving_noise(160, 144, 6, PixelFormat::Rgb555, 3),
            fade(160, 144, 6, PixelFormat::Rgb555, 6),
        ] {
            let packets = encode(&frames, config);
            for p in &packets[2..] {
                assert!(p.len() < packets[0].len() / 5, "{level:?} {}", p.len());
            }
        }
    }
}

#[test]
fn a_stream_can_change_its_mode_at_a_keyframe() {
    let frames = game(64, 48, 5, PixelFormat::Rgb555, 3);
    let mut decoder = Decoder::new();
    for enable_3d in [false, true, false, true] {
        for level in LEVELS {
            let mut config = Config::new(64, 48).level(level);
            config.enable_3d = enable_3d;
            let mut encoder = Encoder::new(config).unwrap();
            for f in &frames {
                let frame = decoder.decode(encoder.encode(f).unwrap()).unwrap();
                assert!(frame.rows().flatten().eq(f));
            }
        }
    }
}

#[test]
fn only_the_keyframe_header_names_the_mode() {
    let config = Config::new(16, 16);
    assert!(!config.enable_3d);
    let mut normal = Encoder::new(config).unwrap();
    let mut three_d = Encoder::new(config.enable_3d()).unwrap();
    let normal = normal.encode(&[5; 256]).unwrap();
    let three_d = three_d.encode(&[5; 256]).unwrap();
    assert_eq!((normal[1] >> 3, three_d[1] >> 3), (2, 3));
    assert_eq!(normal[1] & 7, three_d[1] & 7);
}

#[test]
fn join_and_loss() {
    for level in LEVELS {
        let frames = floor(80, 64, 24, PixelFormat::Rgb555);
        let config = Config::new(80, 64)
            .level(level)
            .keyframe_interval(12)
            .enable_3d();
        let packets = encode(&frames, config);
        let mut decoder = Decoder::new();
        assert_eq!(
            decoder.decode(&packets[3]).unwrap_err(),
            Error::MissingReference
        );
        for (i, (f, p)) in frames.iter().zip(&packets).enumerate() {
            if i == 5 {
                continue;
            }
            match decoder.decode(p) {
                Ok(frame) => assert!(frame.rows().flatten().eq(f)),
                Err(_) => assert!((6..12).contains(&i), "{level:?} {i}"),
            }
        }
        for (i, p) in packets.iter().enumerate() {
            let mut damaged = p.clone();
            let at = i * 31 % p.len();
            damaged[at] ^= 0x10;
            let mut decoder = Decoder::new();
            for p in &packets[i / 12 * 12..i] {
                decoder.decode(p).unwrap();
            }
            assert!(decoder.decode(&damaged).is_err(), "{level:?} {i}");
        }
    }
}

#[test]
fn packets_never_change() {
    let actual = LEVELS.map(|level| {
        FORMATS.map(|format| {
            let mut frames = floor(120, 88, 12, format);
            frames.extend(game(120, 88, 12, format, 1));
            let config = Config::new(120, 88)
                .level(level)
                .format(format)
                .keyframe_interval(10)
                .enable_3d();
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for p in encode(&frames, config) {
                for b in (p.len() as u32).to_le_bytes().iter().chain(&p) {
                    h = (h ^ *b as u64).wrapping_mul(0x100_0000_01b3);
                }
            }
            h
        })
    });
    let expected = [
        [0xe7ef_2629_2189_8e95, 0xf5a5_da18_5305_945e],
        [0xe811_091e_e831_86cc, 0xc0f0_fa47_5de8_5f0f],
        [0x1aaa_4373_d76f_0deb, 0xbacd_8885_94c6_360c],
    ];
    assert_eq!(actual, expected, "actual values: {actual:#018x?}");
}
