// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Lost, damaged and hostile packets.

mod common;

use common::{FORMATS, LEVELS, Rng, game};
use retro_codec::{Config, Decoder, Encoder, Error, Level, PixelFormat, is_keyframe};

fn stream(w: usize, h: usize, n: usize, level: Level, interval: u32) -> Vec<(Vec<u16>, Vec<u8>)> {
    let config = Config::new(w, h).level(level).keyframe_interval(interval);
    let mut encoder = Encoder::new(config).unwrap();
    game(w, h, n, PixelFormat::Rgb555, 12)
        .into_iter()
        .map(|f| {
            let p = encoder.encode(&f).unwrap().to_vec();
            (f, p)
        })
        .collect()
}

#[test]
fn join_at_keyframe() {
    for level in LEVELS {
        let stream = stream(120, 90, 60, level, 20);
        for start in [20, 40] {
            let mut d = Decoder::new();
            assert!(d.frame().is_none());
            assert_eq!(
                d.decode(&stream[start - 1].1).unwrap_err(),
                Error::MissingReference
            );
            for (f, p) in &stream[start..] {
                assert!(d.decode(p).unwrap().rows().flatten().eq(f));
            }
        }
    }
}

#[test]
fn loss_is_detected_and_ends_at_keyframe() {
    let stream = stream(120, 90, 60, Level::Default, 30);
    let mut d = Decoder::new();
    for (i, (f, p)) in stream.iter().enumerate() {
        if i == 10 {
            continue;
        }
        let ok = !(10..30).contains(&i);
        assert_eq!(d.decode(p).is_ok(), ok, "{i}");
        // The last good picture stays available.
        let shown = if ok { f } else { &stream[9].0 };
        assert!(d.frame().unwrap().rows().flatten().eq(shown), "{i}");
    }
}

#[test]
fn loss_of_a_full_sequence_cycle_is_detected() {
    let stream = stream(64, 48, 80, Level::Fast, 0);
    let mut d = Decoder::new();
    for (_, p) in &stream[..5] {
        d.decode(p).unwrap();
    }
    assert_eq!(
        d.decode(&stream[5 + 64].1).unwrap_err(),
        Error::ChecksumMismatch
    );
    d.decode(&stream[5].1).unwrap();
}

#[test]
fn still_picture_after_a_loss_is_not_an_old_picture() {
    for level in LEVELS {
        for lost in [1, 2, 20, 63, 64, 128, 192] {
            let config = Config::new(16, 16).level(level).keyframe_interval(0);
            let mut e = Encoder::new(config).unwrap();
            let mut d = Decoder::new();
            d.decode(e.encode(&[1; 256]).unwrap()).unwrap();
            for _ in 0..lost {
                e.encode(&[2; 256]).unwrap();
            }
            for i in 0..1000 {
                let result = d.decode(e.encode(&[2; 256]).unwrap());
                assert!(result.is_err(), "{level:?} {lost} {i}");
            }
            // Neither the repeat packets nor the keyframe are blocked afterwards.
            e.request_keyframe();
            for _ in 0..3 {
                let frame = d.decode(e.encode(&[2; 256]).unwrap()).unwrap();
                assert!(frame.rows().flatten().all(|&p| p == 2));
            }
        }
    }
}

/// The payload of a black keyframe is the same for many sizes.
#[test]
fn lost_first_keyframe_of_another_encoder_is_detected() {
    let sizes = [(160, 144), (144, 160), (240, 160), (256, 224), (256, 240)];
    let mut configs = Vec::new();
    for (w, h) in sizes {
        for level in LEVELS {
            for format in FORMATS {
                configs.push(Config::new(w, h).level(level).format(format));
            }
        }
    }
    let streams: Vec<[Vec<u8>; 3]> = configs
        .iter()
        .map(|c| {
            let mut e = Encoder::new(*c).unwrap();
            let black = vec![0; c.width * c.height];
            let mut other = black.clone();
            other[5] = 1;
            let key = e.encode(&black).unwrap().to_vec();
            let mut changed = Encoder::new(*c).unwrap();
            changed.encode(&black).unwrap();
            [
                key,
                e.encode(&black).unwrap().to_vec(),
                changed.encode(&other).unwrap().to_vec(),
            ]
        })
        .collect();
    for (i, old) in streams.iter().enumerate() {
        for (k, new) in streams.iter().enumerate() {
            let mut d = Decoder::new();
            d.decode(&old[0]).unwrap();
            for p in &new[1..] {
                assert_eq!(
                    d.decode(p).is_ok(),
                    i == k,
                    "{:?} {:?}",
                    configs[i],
                    configs[k]
                );
                d.decode(&old[0]).unwrap();
            }
        }
    }
}

#[test]
fn delayed_repeat_is_accepted_after_errors() {
    let mut e = Encoder::new(Config::new(16, 16)).unwrap();
    let packets: Vec<Vec<u8>> = [1, 1, 2, 3, 4]
        .iter()
        .map(|&c| e.encode(&[c; 256]).unwrap().to_vec())
        .collect();
    let mut d = Decoder::new();
    d.decode(&packets[0]).unwrap();
    for p in &packets[2..] {
        assert_eq!(d.decode(p).unwrap_err(), Error::MissingReference);
    }
    for p in &packets[1..] {
        d.decode(p).unwrap();
    }
}

#[test]
fn repeat_packet_has_a_fixed_length() {
    let mut e = Encoder::new(Config::new(16, 16)).unwrap();
    let mut d = Decoder::new();
    d.decode(e.encode(&[1; 256]).unwrap()).unwrap();
    let packet = e.encode(&[1; 256]).unwrap().to_vec();
    let mut long = packet.clone();
    long.push(0);
    assert_eq!(d.decode(&long).unwrap_err(), Error::InvalidHeader);
    assert_eq!(d.decode(&packet[..2]).unwrap_err(), Error::Truncated);
    d.decode(&packet).unwrap();
}

#[test]
fn late_and_repeated_packets() {
    let stream = stream(64, 48, 8, Level::Default, 0);
    let mut d = Decoder::new();
    for i in [0, 1, 2] {
        d.decode(&stream[i].1).unwrap();
    }
    assert_eq!(d.decode(&stream[2].1).unwrap_err(), Error::MissingReference);
    assert_eq!(d.decode(&stream[4].1).unwrap_err(), Error::MissingReference);
    for i in [3, 4, 5] {
        d.decode(&stream[i].1).unwrap();
    }
}

#[test]
fn damaged_packets_are_rejected_and_harmless() {
    let mut rng = Rng(77);
    for level in LEVELS {
        let stream = stream(100, 75, 24, level, 12);
        let mut d = Decoder::new();
        for (i, (f, p)) in stream.iter().enumerate() {
            for cut in [0, 1, 2, 3, 7, 8, p.len() / 2, p.len() - 1] {
                if cut < p.len() {
                    assert!(d.decode(&p[..cut]).is_err(), "{level:?} {i} cut {cut}");
                }
            }
            for _ in 0..60 {
                let mut q = p.clone();
                let at = rng.below(q.len());
                q[at] ^= 1 << rng.below(8);
                assert!(d.decode(&q).is_err(), "{level:?} {i} byte {at}");
            }
            for _ in 0..20 {
                let q: Vec<u8> = (0..2 + rng.below(200)).map(|_| rng.next() as u8).collect();
                assert!(d.decode(&q).is_err(), "{level:?} {i} {q:?}");
            }
            assert!(d.decode(p).unwrap().rows().flatten().eq(f), "{level:?} {i}");
        }
    }
}

#[test]
fn size_limit() {
    let mut e = Encoder::new(Config::new(64, 48)).unwrap();
    let p = e.encode(&[7; 64 * 48]).unwrap().to_vec();
    for (w, h) in [(63, 48), (64, 47), (0, 0)] {
        let mut d = Decoder::with_max_size(w, h);
        assert_eq!(d.decode(&p).unwrap_err(), Error::SizeLimitExceeded);
        assert!(d.frame().is_none());
    }
    let mut d = Decoder::with_max_size(64, 48);
    d.decode(&p).unwrap();
    let mut big = Encoder::new(Config::new(65, 48)).unwrap();
    let q = big.encode(&[7; 65 * 48]).unwrap();
    assert_eq!(d.decode(q).unwrap_err(), Error::SizeLimitExceeded);
    d.decode(e.encode(&[8; 64 * 48]).unwrap()).unwrap();
}

#[test]
fn stream_may_change_its_settings_at_a_keyframe() {
    let mut d = Decoder::new();
    for (w, h, level, format) in [
        (16, 16, Level::Fast, PixelFormat::Rgb555),
        (40, 24, Level::Max, PixelFormat::Rgb565),
        (40, 24, Level::Default, PixelFormat::Rgb565),
        (8, 8, Level::Default, PixelFormat::Rgb555),
    ] {
        let mut e = Encoder::new(Config::new(w, h).level(level).format(format)).unwrap();
        for f in game(w, h, 4, format, 3) {
            let frame = d.decode(e.encode(&f).unwrap()).unwrap();
            assert_eq!((frame.width(), frame.format()), (w, format));
            assert!(frame.rows().flatten().eq(&f));
        }
    }
}

#[test]
fn application_loop_recovers_with_requests() {
    let frames = game(96, 64, 80, PixelFormat::Rgb555, 4);
    let mut e = Encoder::new(Config::new(96, 64).keyframe_interval(0)).unwrap();
    let mut d = Decoder::new();
    let (mut shown, mut keys) = (0, 0);
    for (i, f) in frames.iter().enumerate() {
        let p = e.encode(f).unwrap().to_vec();
        keys += is_keyframe(&p) as u32;
        if i % 20 == 13 {
            continue;
        }
        match d.decode(&p) {
            Ok(frame) => {
                assert!(frame.rows().flatten().eq(f));
                shown += 1;
            }
            Err(_) => e.request_keyframe(),
        }
    }
    // Each loss costs the lost frame and the one that reveals it.
    assert_eq!((shown, keys), (72, 5));
}

#[test]
#[cfg(not(feature = "3d"))]
fn three_d_mode_needs_its_feature() {
    let mut e = Encoder::new(Config::new(16, 16)).unwrap();
    let mut p = e.encode(&[1; 256]).unwrap().to_vec();
    for version in [3, 4] {
        p[1] = p[1] & 7 | version << 3;
        assert_eq!(Decoder::new().decode(&p).unwrap_err(), Error::InvalidHeader);
    }
}
