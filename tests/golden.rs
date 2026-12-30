// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Fixed hashes of packets. They prove that another platform or a changed
//! encoder writes the same bytes. The values come from the first version of
//! this format.

mod common;

use common::{FORMATS, LEVELS, fade, game, moving_noise, noise};
use retro_codec::{Config, Decoder, Encoder, Level};

/// FNV-1a over the length (little endian, 32 bit) and the bytes of each packet.
fn hash(frames: &[Vec<u16>], config: Config) -> u64 {
    let mut encoder = Encoder::new(config).unwrap();
    let mut decoder = Decoder::new();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for f in frames {
        let p = encoder.encode(f).unwrap();
        for b in (p.len() as u32).to_le_bytes().iter().chain(p) {
            h = (h ^ *b as u64).wrapping_mul(0x100_0000_01b3);
        }
        assert!(decoder.decode(p).unwrap().rows().flatten().eq(f));
    }
    h
}

/// One row per level, each with the hashes for RGB555 and RGB565.
fn check(
    make: impl Fn(retro_codec::PixelFormat) -> Vec<Vec<u16>>,
    w: usize,
    h: usize,
    interval: u32,
    expected: [[u64; 2]; 3],
) {
    let actual = LEVELS.map(|level| {
        FORMATS.map(|format| {
            let config = Config::new(w, h)
                .level(level)
                .format(format)
                .keyframe_interval(interval);
            hash(&make(format), config)
        })
    });
    assert_eq!(actual, expected, "actual values: {actual:#018x?}");
}

#[test]
fn small_scene() {
    check(
        |f| game(61, 43, 24, f, 1),
        61,
        43,
        21,
        [
            [0x7464_bca5_e816_1019, 0x25f0_3556_8aed_6805],
            [0xc521_a3ef_7839_0c2e, 0x7ceb_d333_238d_6b26],
            [0x4071_19be_e284_fca4, 0x2cf3_f0c6_6062_9074],
        ],
    );
}

#[test]
fn small_fade() {
    check(
        |f| fade(50, 45, 12, f, 6),
        50,
        45,
        0,
        [
            [0xf2b7_018f_4200_2229, 0xafaf_2d03_8cb6_b797],
            [0xc214_8a39_bd8b_c63c, 0xd656_4e87_2536_2bd6],
            [0x1277_7d54_5630_828d, 0xa239_abcf_6ea6_f08e],
        ],
    );
}

#[test]
fn small_noise() {
    check(
        |f| moving_noise(48, 40, 6, f, 2),
        48,
        40,
        0,
        [
            [0x96d9_9f86_2b9e_4802, 0x5276_f79f_a189_1356],
            [0x055b_b19b_3fbe_1a83, 0xa3cb_c9c6_61ac_71bb],
            [0x59a3_2696_7dba_0e57, 0x02b5_389a_7c02_fd10],
        ],
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn large_scene() {
    check(
        |f| game(240, 160, 60, f, 3),
        240,
        160,
        50,
        [
            [0x26b6_4fda_9ffa_6281, 0x9e68_57bf_4c56_308f],
            [0x7986_9739_fd50_790a, 0x9ee8_81c5_4c35_f738],
            [0xbb63_3338_ade3_23ff, 0x778a_2798_0808_eec1],
        ],
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn large_noise() {
    let make = |f| {
        let mut v = moving_noise(160, 144, 8, f, 4);
        v.extend(noise(160, 144, 4, f, 5));
        v
    };
    check(
        make,
        160,
        144,
        0,
        [
            [0x9b6a_dac2_f74b_e1be, 0x0f13_93e3_fcde_7cca],
            [0x3793_de77_3f73_7fc5, 0xc0ca_3dce_3e0d_06b5],
            [0x2914_d5c4_2413_dbaf, 0x4bde_5ca6_f84b_dde2],
        ],
    );
}

/// The example of FORMAT.md.
#[test]
fn documented_packets() {
    let first: Vec<u16> = (0..64)
        .map(|i| if i % 8 < 4 { 0x001f } else { 0x7c00 })
        .collect();
    let mut second = first.clone();
    second[27] = 0x03e0;
    let config = Config::new(8, 8).level(Level::Fast);
    let mut encoder = Encoder::new(config).unwrap();
    let packets = [&first, &second, &second, &first].map(|f| encoder.encode(f).unwrap().to_vec());
    let expected: [&[u8]; 4] = [
        &[
            0x81, 0x10, 0x08, 0x00, 0x08, 0x00, 0xb3, 0xab, 0xff, 0xdb, 0x6d, 0xa3, 0xb2, 0xaa,
            0x64, 0x57,
        ],
        &[
            0x42, 0x8f, 0x31, 0xff, 0xbf, 0xbf, 0x96, 0xee, 0xe7, 0x34, 0x3e,
        ],
        &[0x03, 0x18, 0xea],
        &[
            0x44, 0xd9, 0x6a, 0x6f, 0x8f, 0x7f, 0xb5, 0x3a, 0x84, 0x08, 0x20, 0x00, 0x61, 0xb3,
            0x14, 0x00, 0xe3, 0xf7, 0x6f, 0x00, 0x29,
        ],
    ];
    assert_eq!(packets, expected, "actual values: {packets:02x?}");
}
