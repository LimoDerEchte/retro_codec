// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::args::{Raw, Verify};
use crate::encode::name;
use crate::failure::{Failure, INCOMPLETE};
use crate::input::Input;
use crate::pixels::{self, Value};
use crate::progress::{Progress, say};
use crate::stored::{Next, Stored};

pub fn run(o: &Verify) -> Result<u8, Failure> {
    let mut stored = Stored::open(&o.file)?;
    let mut original = match &o.original {
        Some(path) => Some(Original::open(o, path, &stored)?),
        None => None,
    };
    let mut progress = Progress::new(o.quiet);
    loop {
        let n = progress.frames;
        let (frame, fill) = match stored.next()? {
            Next::Frame(frame, fill) => (frame, fill),
            Next::End => break,
            Next::Damaged(what) => {
                return Err(Failure {
                    code: INCOMPLETE,
                    message: format!("only the first {n} frames are good: {what}"),
                });
            }
        };
        if let Some(original) = &mut original {
            original.compare(n, &frame, fill)?;
        }
        progress.frame();
    }
    let frames = progress.frames;
    if let Some(original) = &mut original {
        if original.input.read(&mut original.bytes)? {
            return Err(format!("the original has more than {frames} frames").into());
        }
        if original.alpha_differs {
            say(format_args!(
                "note: the alpha channel of the original is not stored and was not compared"
            ));
        }
    }
    progress.clear();
    if o.quiet {
        return Ok(0);
    }
    let result = match (&original, o.allow_loss) {
        (None, _) => "can be decoded, no damage found",
        (Some(_), false) => "are identical to the original",
        (Some(_), true) => "are identical to the original after its reduction",
    };
    say(format_args!("all {frames} frames {result}"));
    if let (Some(first), None) = (stored.reduced, &original) {
        say(format_args!(
            "note: from frame {first} on the pictures can differ from the source, because the \
             file was made with --allow-loss"
        ));
    }
    Ok(0)
}

struct Original {
    input: Input,
    format: retro_codec::PixelFormat,
    allow_loss: bool,
    alpha_differs: bool,
    bytes: Vec<u8>,
    decoded: Vec<u8>,
    pixels: Vec<u16>,
}

impl Original {
    fn open(o: &Verify, path: &std::ffi::OsStr, stored: &Stored) -> Result<Self, Failure> {
        let header = stored.header();
        let input = match o.raw {
            Some(layout) => {
                let raw = Raw {
                    layout,
                    width: header.width,
                    height: header.height,
                    rate: header.rate,
                };
                Input::raw(path, raw, false)?
            }
            None => Input::video(path, None, false, o.allow_loss)?,
        };
        if (input.width, input.height) != (header.width, header.height) {
            return Err(format!(
                "the original has {}x{} pixels, the .rcv file {}x{}",
                input.width, input.height, header.width, header.height
            )
            .into());
        }
        if input.layout.stored_as().is_some_and(|f| f != header.format) {
            return Err(format!(
                "the original has {} pixels, the .rcv file {}",
                input.layout.name(),
                name(header.format)
            )
            .into());
        }
        if let Some(rate) = input.rate {
            if (rate.as_f64() / header.rate.as_f64() - 1.0).abs() > 1e-5 {
                say(format_args!(
                    "note: the frame rates differ, original {rate}, .rcv file {}",
                    header.rate
                ));
            }
        }
        Ok(Self {
            bytes: vec![0; input.frame_bytes()],
            decoded: Vec::with_capacity(input.frame_bytes()),
            pixels: vec![0; header.width * header.height],
            format: header.format,
            allow_loss: o.allow_loss,
            alpha_differs: false,
            input,
        })
    }

    fn compare(
        &mut self,
        n: u64,
        frame: &retro_codec::Frame<'_>,
        fill: pixels::Fill,
    ) -> Result<(), Failure> {
        if !self.input.read(&mut self.bytes)? {
            return Err(format!("the original has only {n} frames, the .rcv file has more").into());
        }
        let layout = self.input.layout;
        if self.allow_loss {
            pixels::import(layout, self.format, &self.bytes, &mut self.pixels);
            if frame.rows().flatten().eq(&self.pixels) {
                return Ok(());
            }
            self.bytes.clear();
            pixels::export(layout, self.format, fill, &self.pixels, &mut self.bytes);
        }
        self.decoded.clear();
        for row in frame.rows() {
            pixels::export(layout, self.format, fill, row, &mut self.decoded);
        }
        if self.decoded == self.bytes {
            return Ok(());
        }
        let different = (0..self.pixels.len()).find_map(|i| {
            let decoded = Value::at(layout, &self.decoded, i);
            let original = Value::at(layout, &self.bytes, i);
            (!decoded.same(&original)).then_some((i, decoded, original))
        });
        let Some((i, decoded, original)) = different else {
            self.alpha_differs = true;
            return Ok(());
        };
        let hint = if self.allow_loss {
            ""
        } else {
            ". If the file was made with --allow-loss, use verify --allow-loss"
        };
        let width = frame.width();
        Err(format!(
            "frame {n} differs at x {}, y {}: original {original}, .rcv file {decoded}{hint}",
            i % width,
            i / width
        )
        .into())
    }
}
