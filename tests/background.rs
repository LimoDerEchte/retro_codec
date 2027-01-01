// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The background encoder and decoder against the direct ones.

mod common;

use common::{LEVELS, game};
use retro_codec::layout::{Bytes, Packed16, Packed32};
use retro_codec::{
    AsyncDecoder, AsyncEncoder, Config, Decoder, Encoder, Error, Level, PixelFormat, is_keyframe,
};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::{Builder, Runtime};

const LIMIT: Duration = Duration::from_secs(60);
const W: usize = 75;
const H: usize = 53;

fn runtime() -> Runtime {
    Builder::new_multi_thread().enable_all().build().unwrap()
}

fn run<T>(runtime: &Runtime, work: impl Future<Output = T>) -> T {
    runtime
        .block_on(async { tokio::time::timeout(LIMIT, work).await })
        .expect("the test hangs")
}

fn poll<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < LIMIT, "the test hangs");
        std::thread::sleep(Duration::from_micros(100));
    }
}

fn encoder(config: Config, runtime: &Runtime) -> AsyncEncoder {
    AsyncEncoder::new(Encoder::new(config).unwrap(), runtime.handle())
}

#[test]
fn packets_and_pictures_are_equal() {
    let single = Builder::new_current_thread().enable_all().build().unwrap();
    for runtime in [runtime(), single] {
        for level in LEVELS {
            let config = Config::new(W, H).level(level).keyframe_interval(9);
            let frames = game(W, H, 40, config.format, 1);
            let background = encoder(config, &runtime);
            assert_eq!(*background.config(), config);
            let decoder = AsyncDecoder::new(Decoder::new(), Bytes::Rgba, runtime.handle());
            for f in &frames {
                background.submit(f).unwrap();
            }
            assert_eq!(background.pending(), frames.len());
            let mut direct = Encoder::new(config).unwrap();
            let mut check = Decoder::new();
            let mut packets = Vec::new();
            run(&runtime, async {
                for f in &frames {
                    let packet = background.next().await.unwrap();
                    assert_eq!(packet, direct.encode(f).unwrap());
                    decoder.submit(packet.clone()).unwrap();
                    packets.push(packet);
                }
            });
            assert_eq!((background.pending(), background.retrieve()), (0, None));
            for packet in &packets {
                let got = poll(|| decoder.retrieve()).unwrap();
                let want = check.decode(packet).unwrap();
                let mut rgba = vec![0; W * H * 4];
                want.write_to(Bytes::Rgba, &mut rgba, W * 4).unwrap();
                assert_eq!((got.width, got.height, got.format), (W, H, config.format));
                assert!(got.data == rgba);
                assert_eq!(got.changes, want.changes().collect::<Vec<_>>());
            }
            assert_eq!(decoder.pending(), 0);
        }
    }
}

#[test]
fn colour_formats_and_wrong_buffers() {
    let runtime = runtime();
    let config = Config::new(W, H).format(PixelFormat::Rgb565);
    let frame = game(W, H, 1, config.format, 2).remove(0);
    let e = encoder(config, &runtime);
    let bad = Err(Error::InvalidBuffer);
    assert_eq!(e.submit(&frame[1..]), bad);
    assert_eq!(e.submit_from(Packed16::Rgb565, &frame, W - 1), bad);
    assert_eq!(e.submit_from(Bytes::Bgra, &[0; W * H * 4], W), bad);
    assert_eq!(e.pending(), 0);

    let padded: Vec<u32> = frame
        .chunks(W)
        .flat_map(|row| {
            let wide = |&p: &u16| {
                let [r, g, b] = [p >> 11 << 3, (p >> 5 & 63) << 2, (p & 31) << 3];
                u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
            };
            row.iter().map(wide).chain([0xffff_ffff; 5])
        })
        .collect();
    let short = &padded[..padded.len() - 5];
    e.submit_from(Packed32::Xrgb8888, short, W + 5).unwrap();
    let d = AsyncDecoder::new(Decoder::new(), Packed16::Rgb565, runtime.handle());
    let out = run(&runtime, async {
        d.submit(e.next().await.unwrap()).unwrap();
        d.next().await.unwrap().unwrap()
    });
    assert_eq!(out.data, frame);
}

#[test]
fn losses_give_errors_until_a_requested_keyframe() {
    let runtime = runtime();
    let config = Config::new(W, H).keyframe_interval(0);
    let frames = game(W, H, 8, config.format, 3);
    let e = encoder(config, &runtime);
    let d = AsyncDecoder::new(Decoder::new(), Bytes::Rgb, runtime.handle());
    run(&runtime, async {
        for (i, f) in frames.iter().enumerate() {
            if i == 5 {
                e.request_keyframe();
            }
            e.submit(f).unwrap();
            let packet = e.next().await.unwrap();
            assert_eq!(is_keyframe(&packet), i == 0 || i == 5);
            if i != 2 {
                d.submit(packet).unwrap();
            }
        }
        for i in [0, 1, 3, 4, 5, 6, 7] {
            let result = d.next().await.unwrap();
            assert_eq!(result.is_ok(), i != 3 && i != 4, "{i}");
        }
    });
}

#[test]
fn threads_share_an_encoder() {
    let runtime = runtime();
    let config = Config::new(W, H);
    let e = Arc::new(encoder(config, &runtime));
    let frames = game(W, H, 50, config.format, 4);
    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let e = e.clone();
            runtime.spawn(async move {
                let mut n = 0;
                while n < 50 {
                    e.next().await.unwrap();
                    n += 1;
                }
            })
        })
        .collect();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for f in &frames {
                    e.submit(f).unwrap();
                }
            });
        }
    });
    run(&runtime, async {
        for t in tasks {
            t.await.unwrap();
        }
    });
    assert_eq!(e.pending(), 0);
}

#[test]
fn cancelled_waiting_loses_nothing() {
    let runtime = runtime();
    let config = Config::new(W, H);
    let e = encoder(config, &runtime);
    let frames = game(W, H, 200, config.format, 5);
    let mut direct = Encoder::new(config).unwrap();
    run(&runtime, async {
        for f in &frames {
            e.submit(f).unwrap();
            let packet = loop {
                tokio::select! {
                    biased;
                    p = e.next() => break p.unwrap(),
                    () = tokio::task::yield_now() => {}
                }
            };
            assert_eq!(packet, direct.encode(f).unwrap());
        }
    });
}

#[test]
fn the_end_of_an_idle_runtime_ends_the_waiting() {
    let config = Config::new(W, H);
    let second = runtime();
    for single in [false, true] {
        for background in [false, true] {
            let first = if single {
                Builder::new_current_thread().build().unwrap()
            } else {
                runtime()
            };
            let e = Arc::new(encoder(config, &first));
            let d = AsyncDecoder::new(Decoder::new(), Bytes::Rgba, first.handle());
            e.submit(&[5; W * H]).unwrap();
            let packet = poll(|| e.retrieve());
            let waiting = e.clone();
            let waiting = second.spawn(async move { waiting.next().await });
            std::thread::sleep(Duration::from_millis(20));
            if background {
                first.shutdown_background();
            } else {
                drop(first);
            }
            assert_eq!(run(&second, waiting).unwrap(), None);
            assert_eq!(run(&second, e.next()), None);
            assert_eq!(run(&second, d.next()), None);
            assert_eq!(e.submit(&[5; W * H]), Err(Error::Stopped));
            assert_eq!(d.submit(packet), Err(Error::Stopped));
            assert_eq!((e.pending(), d.pending()), (0, 0));
        }
    }
}

#[test]
fn a_runtime_that_is_gone_is_noticed() {
    let runtime = runtime();
    let handle = runtime.handle().clone();
    drop(runtime);
    let e = AsyncEncoder::new(Encoder::new(Config::new(W, H)).unwrap(), &handle);
    assert_eq!(e.submit(&[5; W * H]), Err(Error::Stopped));
    assert_eq!(e.retrieve(), None);
}

#[test]
fn the_end_does_not_wait_for_the_backlog() {
    let config = Config::new(256, 224).level(Level::Max);
    let frames = game(256, 224, 100, config.format, 6);
    for encoder_first in [true, false] {
        let runtime = runtime();
        let e = encoder(config, &runtime);
        for f in frames.iter().cycle().take(2000) {
            e.submit(f).unwrap();
        }
        let first = poll(|| e.retrieve());
        assert!(is_keyframe(&first));
        let start = Instant::now();
        if encoder_first {
            drop(e);
            drop(runtime);
        } else {
            drop(runtime);
            let mut left = 0;
            while e.retrieve().is_some() {
                left += 1;
            }
            assert!(left < 1500 && e.pending() == 0);
        }
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

/// Both halves of a picture at the same time give the packets and pictures of the direct
/// types, also if no thread is left for the second half.
#[cfg(feature = "3d")]
#[test]
fn halves_at_the_same_time() {
    const STREAMS: usize = 6;
    let (w, h) = (96, 120);
    for threads in [1, 2, 64] {
        let runtime = Builder::new_multi_thread()
            .max_blocking_threads(threads)
            .enable_all()
            .build()
            .unwrap();
        for level in LEVELS {
            let config = Config::new(w, h)
                .level(level)
                .keyframe_interval(9)
                .enable_3d();
            let mut frames = game(w, h, 20, config.format, 7);
            frames.extend(common::noise(w, h, 3, config.format, 7));
            let streams: Vec<_> = (0..STREAMS)
                .map(|_| {
                    let d = AsyncDecoder::new(Decoder::new(), Packed16::Xrgb1555, runtime.handle());
                    (encoder(config, &runtime), d)
                })
                .collect();
            for f in &frames {
                for (e, _) in &streams {
                    e.submit(f).unwrap();
                }
            }
            let mut direct = Encoder::new(config).unwrap();
            let mut check = Decoder::new();
            run(&runtime, async {
                for f in &frames {
                    let want = direct.encode(f).unwrap();
                    let areas: Vec<_> = check.decode(want).unwrap().changes().collect();
                    for (e, d) in &streams {
                        let packet = e.next().await.unwrap();
                        assert_eq!(packet, want);
                        d.submit(packet).unwrap();
                        let frame = d.next().await.unwrap().unwrap();
                        assert!(frame.data == *f && frame.changes == areas);
                    }
                }
            });
        }
    }
}
