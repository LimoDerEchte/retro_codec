// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Speed and packet size with synthetic pictures.
//!
//! ```text
//! cargo bench
//! ```
//!
//! The pictures are not a model of a real game. The numbers are useful to
//! compare two versions of the crate or two machines, not to predict the size
//! of a real recording.

#[path = "../tests/common/mod.rs"]
mod common;

use common::{LEVELS, game, moving_noise, noise};
use retro_codec::{Config, Decoder, Encoder, PixelFormat};
use std::time::{Duration, Instant};

fn milliseconds(times: &mut [Duration]) -> (f64, f64) {
    times.sort_unstable();
    let average = times.iter().sum::<Duration>().as_secs_f64() / times.len() as f64;
    let p99 = times[(times.len() * 99 / 100).min(times.len() - 1)];
    (average * 1e3, p99.as_secs_f64() * 1e3)
}

fn main() {
    // `cargo test --benches` starts the program without this argument.
    let measure = std::env::args().any(|a| a == "--bench");
    let n = if measure { 300 } else { 3 };
    let f = PixelFormat::Rgb555;
    let scenes = [
        ("game 240x160", 240, 160, game(240, 160, n, f, 1)),
        ("game 256x224", 256, 224, game(256, 224, n, f, 1)),
        ("game 640x480", 640, 480, game(640, 480, n / 3, f, 1)),
        ("scroll 240x160", 240, 160, moving_noise(240, 160, n, f, 2)),
        ("noise 240x160", 240, 160, noise(240, 160, n / 3, f, 3)),
    ];
    println!(
        "{:<16}{:<9}{:>12}{:>10}{:>10}{:>10}{:>10}",
        "scene", "level", "bytes/frame", "enc ms", "enc p99", "dec ms", "dec p99"
    );
    for (name, w, h, frames) in &scenes {
        for level in LEVELS {
            let mut encoder = Encoder::new(Config::new(*w, *h).level(level)).unwrap();
            let mut decoder = Decoder::new();
            let (mut encode, mut decode, mut bytes) = (Vec::new(), Vec::new(), 0);
            for pixels in frames {
                let start = Instant::now();
                let packet = encoder.encode(pixels).unwrap();
                encode.push(start.elapsed());
                bytes += packet.len();
                let start = Instant::now();
                let frame = decoder.decode(packet).unwrap();
                decode.push(start.elapsed());
                assert!(frame.rows().flatten().eq(pixels));
            }
            let (e, e99) = milliseconds(&mut encode);
            let (d, d99) = milliseconds(&mut decode);
            println!(
                "{name:<16}{:<9}{:>12}{e:>10.3}{e99:>10.3}{d:>10.3}{d99:>10.3}",
                format!("{level:?}"),
                bytes / frames.len(),
            );
        }
    }
}
