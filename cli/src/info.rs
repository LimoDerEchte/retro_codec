// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::container::{Error, Record};
use crate::encode::name;
use crate::failure::{Failure, INCOMPLETE};
use crate::pixels::Fill;
use crate::stored;
use std::ffi::OsStr;
use std::fmt::Write;

/// Version numbers in the keyframes of the 3D mode.
const VERSIONS_3D: [u8; 2] = [3, 4];

pub fn run(path: &OsStr) -> Result<u8, Failure> {
    let mut file = stored::open(path)?;
    let header = *file.header();
    let (mut frames, mut keyframes, mut largest) = (0u64, 0u64, 0);
    let mut fills = Vec::new();
    let mut reduced = None;
    let mut three_d = false;
    let damage = loop {
        match file.next() {
            Ok(Record::Packet(packet)) => {
                frames += 1;
                if retro_codec::is_keyframe(packet) {
                    keyframes += 1;
                    three_d |= packet
                        .get(1)
                        .is_some_and(|b| VERSIONS_3D.contains(&(b >> 3)));
                }
                largest = largest.max(packet.len());
            }
            Ok(Record::Fill(fill)) => {
                if !fills.contains(&fill) {
                    fills.push(fill);
                }
            }
            Ok(Record::Reduced) => {
                reduced.get_or_insert(frames);
            }
            Ok(Record::End) => break None,
            Err(Error::Io(e)) => return Err(format!("cannot read {path:?}: {e}").into()),
            Err(e) => break Some(e),
        }
    };
    let seconds = frames as f64 / header.rate.as_f64();
    let size = file.size();
    let mut text = String::new();
    let mut line = |key: &str, value: String| {
        let _ = writeln!(text, "{key:<17}{value}");
    };
    line("Size", format!("{}x{}", header.width, header.height));
    line("Pixel format", name(header.format).into());
    line("3D mode", if three_d { "yes" } else { "no" }.into());
    line("Frame rate", header.rate.to_string());
    line("Frames", frames.to_string());
    line("Duration", format!("{seconds:.3} s"));
    line("Keyframes", keyframes.to_string());
    if frames > 0 {
        line(
            "Bytes per frame",
            format!(
                "{:.1} on average, {largest} at most",
                size as f64 / frames as f64
            ),
        );
        line(
            "Bit rate",
            format!("{:.1} kbit/s", size as f64 * 8.0 / seconds / 1000.0),
        );
    }
    line(
        "8 bit source",
        match fills[..] {
            [] => "no, or not known",
            [Fill::Zeros] => "lower bits were zero",
            [Fill::Repeat] => "lower bits repeated the upper ones",
            _ => "lower bits were zero in some frames and repeated the upper ones in others",
        }
        .into(),
    );
    line(
        "Exact",
        match reduced {
            None => "yes".into(),
            Some(first) => format!("no, reduced with --allow-loss from frame {first} on"),
        },
    );
    line(
        "Complete",
        match &damage {
            None => "yes".into(),
            Some(what) => format!("no, {what}"),
        },
    );
    crate::print(&text)?;
    Ok(if damage.is_some() { INCOMPLETE } else { 0 })
}
