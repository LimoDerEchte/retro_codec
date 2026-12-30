// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The packets have to be the same with and without a graphics card.
//!
//! Tests of a backend that is not available are skipped with a message, or fail
//! if the environment variable `RETRO_CODEC_REQUIRE_GPU` is set.

mod common;

use common::{FORMATS, LEVELS, game, moving_noise, noise};
use retro_codec::gpu::{Backend, GpuContext, Policy};
use retro_codec::{Config, Encoder, PixelFormat};

fn context(backend: Backend) -> Option<GpuContext> {
    match GpuContext::new(backend) {
        Ok(c) => {
            assert_eq!(c.backend(), backend);
            eprintln!(
                "tested on {backend:?}: {}, software: {}",
                c.adapter_name(),
                c.is_software()
            );
            Some(c)
        }
        Err(e) if std::env::var_os("RETRO_CODEC_REQUIRE_GPU").is_none() => {
            eprintln!("SKIPPED {backend:?}: {e}");
            None
        }
        Err(e) => panic!("{backend:?}: {e}"),
    }
}

/// Scrolling, unrelated noise, and a pattern that repeats every 16 pixels.
fn frames(w: usize, h: usize, format: PixelFormat) -> Vec<Vec<u16>> {
    let n = if w * h > 100_000 { 2 } else { 5 };
    let mut v = game(w, h, n * 2, format, 7);
    v.extend(moving_noise(w, h, n, format, 8));
    v.extend(noise(w, h, 2, format, 9));
    v.extend((0..n).map(|t| {
        (0..w * h)
            .map(|i| ((i % w + t * 5) % 16 * 33 + (i / w + t) % 8 * 1024) as u16 & 0x7fff)
            .collect()
    }));
    v
}

/// Compares the packets and returns the number of searches on the graphics card.
fn compare(context: &GpuContext, frames: &[Vec<u16>], config: Config) -> u64 {
    let mut cpu = Encoder::new(config).unwrap();
    let mut gpu = Encoder::new(config).unwrap();
    gpu.attach_gpu(context, Policy::Always);
    for (i, f) in frames.iter().enumerate() {
        let same = cpu.encode(f).unwrap() == gpu.encode(f).unwrap();
        assert!(same, "{:?} {config:?} frame {i}", context.backend());
    }
    assert_eq!(context.failure(), None);
    gpu.gpu_searches()
}

fn compare_all(backend: Backend) {
    let Some(context) = context(backend) else {
        return;
    };
    let mut total = 0;
    for (w, h) in [
        (8, 8),
        (9, 17),
        (31, 8),
        (160, 144),
        (241, 159),
        (256, 224),
        (513, 511),
        (1024, 1024),
    ] {
        for format in FORMATS {
            let frames = frames(w, h, format);
            for level in LEVELS {
                let config = Config::new(w, h).level(level).format(format);
                let searches = compare(&context, &frames, config);
                assert!(searches > 0, "{config:?}");
                total += searches;
            }
        }
    }
    eprintln!("{backend:?}: {total} searches on the graphics card, all packets equal");
}

#[test]
fn vulkan_packets_are_equal() {
    compare_all(Backend::Vulkan);
}

#[test]
fn gl_packets_are_equal() {
    compare_all(Backend::Gl);
}

#[test]
fn threads_share_a_context() {
    for backend in [Backend::Vulkan, Backend::Gl] {
        let Some(context) = context(backend) else {
            continue;
        };
        std::thread::scope(|s| {
            for (i, level) in LEVELS.into_iter().cycle().take(6).enumerate() {
                let context = context.clone();
                s.spawn(move || {
                    let (w, h) = (64 + i * 9, 80);
                    let frames = moving_noise(w, h, 40, PixelFormat::Rgb555, i as u64 + 1);
                    let config = Config::new(w, h).level(level);
                    assert!(compare(&context, &frames, config) > 0);
                });
            }
        });
    }
}

#[test]
fn small_pictures_and_policies() {
    for backend in [Backend::Vulkan, Backend::Gl] {
        let Some(context) = context(backend) else {
            continue;
        };
        for (w, h) in [(1, 1), (7, 300), (300, 7)] {
            let frames = frames(w, h, PixelFormat::Rgb565);
            let config = Config::new(w, h).format(PixelFormat::Rgb565);
            assert_eq!(compare(&context, &frames, config), 0);
        }
        // Automatic use leaves small pictures to the processor.
        let mut encoder = Encoder::new(Config::new(240, 160)).unwrap();
        encoder.attach_gpu(&context, Policy::Auto);
        for f in noise(240, 160, 3, PixelFormat::Rgb555, 1) {
            encoder.encode(&f).unwrap();
        }
        assert_eq!(encoder.gpu_searches(), 0);
        encoder.attach_gpu(&context, Policy::Always);
        encoder
            .encode(&noise(240, 160, 1, PixelFormat::Rgb555, 2)[0])
            .unwrap();
        assert_eq!(encoder.gpu_searches(), 1);
        encoder.detach_gpu();
        assert_eq!(encoder.gpu_searches(), 0);
    }
}

#[test]
fn automatic_choice_never_takes_a_software_renderer() {
    match GpuContext::new(Backend::Auto) {
        Ok(c) => assert!(!c.is_software() && c.backend() != Backend::Auto),
        Err(e) => eprintln!("no graphics card: {e}"),
    }
}
