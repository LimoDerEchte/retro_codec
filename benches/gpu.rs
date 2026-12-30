// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Encoding time with the motion search on the processor and on the graphics card.
//!
//! ```text
//! cargo bench --features gpu --bench gpu
//! ```
//!
//! The picture jumps to another place in every frame, so that every frame needs
//! a search. The second pair of columns has a pause of 16 ms between frames,
//! like a game with 60 frames per second. Processor and graphics card save
//! power in the pauses and need longer.

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Rng, game, noise};
use retro_codec::gpu::{Backend, GpuContext, Policy};
use retro_codec::{Config, Encoder, Level, PixelFormat};
use std::time::{Duration, Instant};

const BORDER: usize = 48;

/// Median and 99th percentile in milliseconds.
fn measure(encoder: &mut Encoder, frames: &[Vec<u16>], pause: Duration) -> (f64, f64) {
    let mut times: Vec<_> = frames
        .iter()
        .map(|f| {
            std::thread::sleep(pause);
            let start = Instant::now();
            encoder.encode(f).unwrap();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_unstable_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() * 99 / 100])
}

fn main() {
    // `cargo test --benches` starts the program without this argument.
    let full = std::env::args().any(|a| a == "--bench");
    let n = if full { 120 } else { 4 };
    let mut users = vec![("CPU".to_string(), None)];
    for backend in [Backend::Vulkan, Backend::Gl] {
        match GpuContext::new(backend) {
            Ok(c) => {
                println!("{backend:?}: {}", c.adapter_name());
                users.push((format!("{backend:?}"), Some(c)));
            }
            Err(e) => println!("{backend:?} not available: {e}"),
        }
    }
    println!(
        "{:<11}{:<7}{:<8}{:>9}{:>9}{:>12}{:>9}",
        "size", "scene", "search", "ms", "p99", "16 ms pause", "p99"
    );
    for (w, h) in [
        (160, 144),
        (240, 160),
        (320, 240),
        (400, 300),
        (512, 384),
        (512, 512),
        (1024, 1024),
    ] {
        let (mw, mh) = (w + BORDER, h + BORDER);
        let format = PixelFormat::Rgb555;
        for (scene, map) in [
            ("noise", noise(mw, mh, 1, format, 1)),
            ("tiles", game(mw, mh, 1, format, 1)),
        ] {
            let mut rng = Rng(5);
            let frames: Vec<Vec<u16>> = (0..n)
                .map(|_| {
                    let at = rng.below(BORDER) * mw + rng.below(BORDER);
                    (0..h)
                        .flat_map(|y| &map[0][at + y * mw..][..w])
                        .copied()
                        .collect()
                })
                .collect();
            for (name, context) in &users {
                let config = Config::new(w, h).level(Level::Fast).keyframe_interval(0);
                let mut encoder = Encoder::new(config).unwrap();
                if let Some(c) = context {
                    encoder.attach_gpu(c, Policy::Always);
                }
                measure(&mut encoder, &frames[..n / 2], Duration::ZERO);
                let a = measure(&mut encoder, &frames, Duration::ZERO);
                let b = measure(&mut encoder, &frames[..n / 2], Duration::from_millis(16));
                println!(
                    "{:<11}{scene:<7}{name:<8}{:>9.3}{:>9.3}{:>12.3}{:>9.3}",
                    format!("{w}x{h}"),
                    a.0,
                    a.1,
                    b.0,
                    b.1
                );
                if context.is_some() && full {
                    assert!(encoder.gpu_searches() > n as u64, "search not triggered");
                }
            }
        }
    }
}
