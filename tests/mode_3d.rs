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
    let sizes = [(1, 1), (2, 3), (7, 5), (8, 8), (9, 17), (241, 159), (1, 60)];
    // The picture is divided from a height of 64.
    let around_the_border = [(33, 63), (33, 64), (8, 65), (1, 71), (17, 72), (5, 73)];
    for (w, h) in sizes.into_iter().chain(around_the_border) {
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

/// Keyframes with version 2, 3 and 4 and the same size follow each other.
#[test]
fn a_stream_can_change_its_version_at_a_keyframe() {
    let old: &[u8] = include_bytes!("streams/v3-fast-rgb555.bin");
    let config = Config::new(75, 61);
    let tall = Config::new(75, 80);
    let configs = [config, config.enable_3d(), tall, tall.enable_3d()];
    let mut decoder = Decoder::new();
    for config in configs.into_iter().cycle().take(8) {
        let config = config.level(retro_codec::Level::Fast);
        let mut stream = old;
        for _ in 0..3 {
            let (length, rest) = stream.split_first_chunk().unwrap();
            let (packet, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
            stream = rest;
            decoder.decode(packet).unwrap();
        }
        let mut encoder = Encoder::new(config).unwrap();
        for f in game(config.width, config.height, 3, config.format, 3) {
            let frame = decoder.decode(encoder.encode(&f).unwrap()).unwrap();
            assert!(frame.rows().flatten().eq(&f));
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
    assert_eq!((normal[1] >> 3, three_d[1] >> 3), (2, 4));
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
        [0x1be8_81d3_682b_fd43, 0x084b_cf01_3e74_bb4b],
        [0x076c_1d4e_44f1_9a9a, 0x4624_ce6a_bbce_5062],
        [0xf45b_5470_3e18_52fe, 0x4660_4047_07a5_fa3e],
    ];
    assert_eq!(actual, expected, "actual values: {actual:#018x?}");
}

/// The parts of a divided packet, for a header of `header` bytes before the length.
fn divide(packet: &[u8], header: usize) -> [&[u8]; 2] {
    let (mut length, mut at) = (0, header);
    loop {
        length |= (packet[at] as usize & 127) << (7 * (at - header));
        at += 1;
        if packet[at - 1] < 128 {
            return packet[at..].split_at(length).into();
        }
    }
}

/// Frames in which sometimes only one half changes, or nothing.
fn halves(w: usize, border: usize, h: usize, format: PixelFormat) -> Vec<Vec<u16>> {
    let upper = floor(w, border, 30, format);
    let lower = game(w, h - border, 30, format, 8);
    let (mut a, mut b) = (0, 0);
    (0..30)
        .map(|i| {
            a += [1, 1, 0, 0, 1][i % 5];
            b += [1, 0, 1, 0, 1][i % 5];
            [&upper[a][..], &lower[b]].concat()
        })
        .collect()
}

/// A packet consists of what two encoders with half the picture each would write.
#[test]
fn the_halves_are_independent() {
    let (w, h, border) = (75, 101, 56);
    for level in LEVELS {
        for format in FORMATS {
            let config = |h| {
                Config::new(w, h)
                    .level(level)
                    .format(format)
                    .keyframe_interval(12)
                    .enable_3d()
            };
            let frames = halves(w, border, h, format);
            let packets = encode(&frames, config(h));
            let mut upper = Encoder::new(config(border)).unwrap();
            let mut lower = Encoder::new(config(h - border)).unwrap();
            for (i, (f, p)) in frames.iter().zip(&packets).enumerate() {
                let (a, b) = f.split_at(w * border);
                let single = [upper.encode(a).unwrap(), lower.encode(b).unwrap()];
                if is_keyframe(p) {
                    assert_eq!((p[8], single[0][8], single[1][8]), (2, 1, 1));
                    assert_eq!(divide(p, 9), single.map(|s| &s[9..]));
                } else if i % 5 == 3 {
                    assert_eq!(p.len(), 3);
                } else {
                    assert_eq!(divide(p, 3), single.map(|s| &s[3..]), "{level:?} {i}");
                }
            }
        }
    }
}

#[test]
fn changed_areas_of_both_halves() {
    let (w, h, border) = (75, 101, 56);
    for level in LEVELS {
        let config = Config::new(w, h)
            .level(level)
            .keyframe_interval(0)
            .enable_3d();
        let frames = halves(w, border, h, PixelFormat::Rgb555);
        let mut encoder = Encoder::new(config).unwrap();
        let mut decoder = Decoder::new();
        decoder.decode(encoder.encode(&frames[0]).unwrap()).unwrap();
        for (old, new) in frames.iter().zip(&frames[1..]) {
            let frame = decoder.decode(encoder.encode(new).unwrap()).unwrap();
            let mut reported = vec![false; w * h];
            let mut last = (0, 0);
            for a in frame.changes() {
                assert!((a.y, a.x) >= last && a.x % 8 == 0 && a.y % 8 == 0);
                last = (a.y, a.x + a.width);
                for y in a.y..a.y + a.height {
                    reported[y * w + a.x..][..a.width].fill(true);
                }
            }
            for by in (0..h).step_by(8) {
                for bx in (0..w).step_by(8) {
                    let block = || {
                        let rows = by..(by + 8).min(h);
                        rows.flat_map(|y| y * w + bx..y * w + (bx + 8).min(w))
                    };
                    let changed = block().any(|i| old[i] != new[i]);
                    assert!(block().all(|i| reported[i] == changed), "{bx} {by}");
                }
            }
        }
    }
}

/// Streams that version 0.2.0 wrote, as released on crates.io. They prove that packets
/// with version 3 stay readable, also if the encoder does not write them anymore, so
/// never create them again. Each packet follows its length (little endian, 32 bit).
#[test]
fn streams_of_0_2_0_stay_readable() {
    let streams: [[&[u8]; 2]; 3] = [
        [
            include_bytes!("streams/v3-fast-rgb555.bin"),
            include_bytes!("streams/v3-fast-rgb565.bin"),
        ],
        [
            include_bytes!("streams/v3-default-rgb555.bin"),
            include_bytes!("streams/v3-default-rgb565.bin"),
        ],
        [
            include_bytes!("streams/v3-max-rgb555.bin"),
            include_bytes!("streams/v3-max-rgb565.bin"),
        ],
    ];
    let pictures = [0x1164_c6b5_28b5_777c, 0x78a8_d01b_e7a7_afba];
    for (streams, level) in streams.into_iter().zip(LEVELS) {
        for ((mut stream, format), expected) in streams.into_iter().zip(FORMATS).zip(pictures) {
            let mut decoder = Decoder::new();
            let (mut frames, mut keys, mut h) = (0, 0, 0xcbf2_9ce4_8422_2325u64);
            while let Some((length, rest)) = stream.split_first_chunk() {
                let (packet, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
                stream = rest;
                if is_keyframe(packet) {
                    assert_eq!(packet[1] >> 3, 3);
                    keys += 1;
                }
                let frame = decoder.decode(packet).unwrap();
                assert_eq!((frame.width(), frame.height()), (75, 61));
                assert_eq!(frame.format(), format);
                for b in frame.rows().flatten().flat_map(|p| p.to_le_bytes()) {
                    h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
                }
                frames += 1;
            }
            assert_eq!((frames, keys), (46, 7), "{level:?} {format:?}");
            assert_eq!(h, expected, "{level:?} {format:?}");
        }
    }
}
