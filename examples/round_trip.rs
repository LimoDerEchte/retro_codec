// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sends an animation through a channel that loses packets.
//!
//! ```text
//! cargo run --release --example round_trip
//! ```

use retro_codec::{Config, Decoder, Encoder, Error, is_keyframe};

const WIDTH: usize = 240;
const HEIGHT: usize = 160;

/// A striped background that scrolls behind a moving square.
fn picture(t: usize) -> Vec<u16> {
    let mut pixels = Vec::with_capacity(WIDTH * HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let square = (t..t + 24).contains(&x) && (60..84).contains(&y);
            let stripe = (((x + 2 * t) / 5) ^ (y / 7)) % 8;
            pixels.push(if square {
                0x7fff
            } else {
                stripe as u16 * 0x0421
            });
        }
    }
    pixels
}

fn main() -> Result<(), Error> {
    let mut encoder = Encoder::new(Config::new(WIDTH, HEIGHT).keyframe_interval(0))?;
    let mut decoder = Decoder::new();
    let mut screen = vec![0u16; WIDTH * HEIGHT];
    let mut bytes = 0;

    for t in 0..120 {
        let source = picture(t);
        let packet = encoder.encode(&source)?;
        bytes += packet.len();
        if is_keyframe(packet) {
            println!("frame {t}: keyframe with {} bytes", packet.len());
        }
        if t == 50 {
            println!("frame {t}: lost");
            continue;
        }
        match decoder.decode(packet) {
            Ok(frame) => {
                frame.copy_to(&mut screen, WIDTH)?;
                assert_eq!(screen, source);
            }
            Err(error) => {
                println!("frame {t}: {error}, asking for a keyframe");
                encoder.request_keyframe();
            }
        }
    }
    println!("{} bytes per frame", bytes / 120);
    Ok(())
}
