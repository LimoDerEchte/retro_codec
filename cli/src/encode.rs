// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::args::Encode;
use crate::container::{Header, Writer};
use crate::failure::Failure;
use crate::input::{self, Input};
use crate::output::Output;
use crate::pixels::{self, Alpha, Fill, Import, Layout, Value};
use crate::progress::{Progress, say};
use retro_codec::{Config, Encoder, PixelFormat};
use std::io::BufWriter;
use std::time::Instant;

enum Attempt {
    Done,
    /// RGB565 keeps the colours which RGB555 does not.
    NeedsRgb565,
}

pub fn run(o: &Encode) -> Result<u8, Failure> {
    let start = Instant::now();
    let input = open(o)?;
    let mut output = Output::create(&o.output, &o.input, o.force)?;
    for note in &input.notes {
        say(format_args!("note: {note}"));
    }
    let own = input.layout.stored_as();
    if let (Some(own), Some(format)) = (own, o.format) {
        if own != format {
            return Err(format!(
                "--format cannot differ from the 16 bit pixels of the video, which are {}",
                name(own)
            )
            .into());
        }
    }
    let format = own.or(o.format);
    let restart = format.is_none() && input::can_reopen(&o.input) && output.can_restart();
    let first = format.unwrap_or_default();
    if let Attempt::NeedsRgb565 = attempt(o, input, &mut output, first, restart, start)? {
        let input = open(o)?;
        attempt(o, input, &mut output, PixelFormat::Rgb565, false, start)?;
    }
    output.finish()?;
    Ok(0)
}

fn open(o: &Encode) -> Result<Input, Failure> {
    match o.raw {
        Some(raw) => Input::raw(&o.input, raw, o.allow_loss),
        None => Input::video(&o.input, o.fps, true, o.allow_loss),
    }
}

fn attempt(
    o: &Encode,
    mut input: Input,
    output: &mut Output,
    format: PixelFormat,
    restart: bool,
    start: Instant,
) -> Result<Attempt, Failure> {
    let (width, height, layout) = (input.width, input.height, input.layout);
    let mut config = Config::new(width, height)
        .level(o.level)
        .format(format)
        .keyframe_interval(o.keyframes);
    config.enable_3d = o.enable_3d;
    let mut encoder = Encoder::new(config).map_err(|e| format!("{width}x{height} pixels: {e}"))?;
    #[cfg(feature = "gpu")]
    if o.gpu {
        use retro_codec::gpu::{Backend, GpuContext, Policy};
        match GpuContext::new(Backend::Auto) {
            Ok(context) => encoder.attach_gpu(&context, Policy::Auto),
            Err(e) => say(format_args!(
                "warning: no graphics card can be used, continuing without: {e}"
            )),
        }
    }
    #[cfg(not(feature = "gpu"))]
    if o.gpu {
        return Err(
            "this program was built without graphics card support. Install it with \
                    'cargo install retro_codec_cli --features gpu'"
                .into(),
        );
    }

    let header = Header {
        width,
        height,
        format,
        rate: input.rate.ok_or("the frame rate is not known")?,
    };
    let mut bytes = vec![0; input.frame_bytes()];
    let mut frame = vec![0; width * height];
    let mut writer = None;
    let mut state = Exactness::default();
    let mut progress = Progress::new(o.quiet);
    while input.read(&mut bytes)? {
        let n = progress.frames;
        let import = pixels::import(layout, format, &bytes, &mut frame);
        if !import.exact() {
            let rgb565 = format == PixelFormat::Rgb555
                && layout.stored_as().is_none()
                && pixels::import(layout, PixelFormat::Rgb565, &bytes, &mut frame.clone()).exact();
            if rgb565 && restart {
                return Ok(Attempt::NeedsRgb565);
            }
            if !o.allow_loss {
                let reason = explain(layout, format, &bytes, width, &import);
                let hint = if rgb565 {
                    "--format rgb565 keeps this picture exactly"
                } else {
                    "--allow-loss drops what cannot be stored"
                };
                return Err(format!("frame {n} cannot be stored exactly: {reason}. {hint}").into());
            }
        }
        let writer = match &mut writer {
            Some(writer) => writer,
            None => {
                let out = BufWriter::with_capacity(1 << 16, output.writer()?);
                writer.insert(Writer::new(out, &header).map_err(|e| output.error(e))?)
            }
        };
        let packet = encoder
            .encode(&frame)
            .map_err(|e| format!("frame {n}: {e}"))?;
        state
            .update(&import, input.exact, writer)
            .and_then(|()| writer.packet(packet))
            // A reader gets each frame at once, and a killed program loses none.
            .and_then(|()| writer.flush())
            .map_err(|e| output.error(e))?;
        progress.frame();
    }
    progress.clear();
    let Some(writer) = writer else {
        return Err("the input has no frames".into());
    };
    let (out, size) = writer.finish().map_err(|e| output.error(e))?;
    drop(out);
    let frames = progress.frames;
    if state.unused_alpha {
        say(format_args!(
            "note: the fourth byte of the pixels is 0 and is not stored, decode writes 255"
        ));
    }
    if state.reduced > 0 {
        say(format_args!(
            "warning: {} of {frames} frames are not stored exactly",
            state.reduced
        ));
    }
    if !o.quiet {
        say(format_args!(
            "{frames} frames, {width}x{height}, {}, {size} bytes, {:.1} per frame, {:.1} s",
            name(format),
            size as f64 / frames as f64,
            start.elapsed().as_secs_f64()
        ));
        #[cfg(feature = "gpu")]
        if o.gpu {
            say(format_args!(
                "{} searches on the graphics card",
                encoder.gpu_searches()
            ));
        }
    }
    Ok(Attempt::Done)
}

/// Follows what the file has to say about the lower bits of the source.
#[derive(Default)]
struct Exactness {
    fill: Option<Fill>,
    /// Frames that differ from the source.
    reduced: u64,
    /// The colours were reduced, so there is no right fill any more.
    colours: bool,
    unused_alpha: bool,
}

impl Exactness {
    fn update<W: std::io::Write>(
        &mut self,
        import: &Import,
        exact_source: bool,
        writer: &mut Writer<W>,
    ) -> std::io::Result<()> {
        self.unused_alpha |= import.alpha == Alpha::Unused;
        if !import.exact() || !exact_source {
            if self.reduced == 0 {
                writer.reduced()?;
            }
            self.reduced += 1;
        }
        self.colours |= !exact_source || !(import.zeros || import.repeat);
        let needed = match (import.zeros, import.repeat) {
            _ if self.colours => Some(Fill::Repeat),
            (true, false) => Some(Fill::Zeros),
            (false, true) => Some(Fill::Repeat),
            _ => None,
        };
        if needed.is_some() && needed != self.fill {
            self.fill = needed;
            writer.fill(needed.unwrap_or_default())?;
        }
        Ok(())
    }
}

pub fn name(format: PixelFormat) -> &'static str {
    if format == PixelFormat::Rgb555 {
        "rgb555"
    } else {
        "rgb565"
    }
}

fn explain(
    layout: Layout,
    format: PixelFormat,
    bytes: &[u8],
    width: usize,
    import: &Import,
) -> String {
    let n = layout.bytes_per_pixel();
    if import.unused_bit {
        return "the highest bit of a pixel is set, which RGB555 does not use".into();
    }
    if import.zeros || import.repeat {
        return "the picture is partly transparent, and transparency is not stored".into();
    }
    let (mut zeros, mut repeat) = (true, true);
    let position = bytes
        .chunks_exact(n)
        .position(|pixel| {
            let one = pixels::import(layout, format, pixel, &mut [0]);
            zeros &= one.zeros;
            repeat &= one.repeat;
            !zeros && !repeat
        })
        .unwrap_or(0);
    format!(
        "the colour {} at x {}, y {} does not follow from {} bits per channel, neither with \
         zeros in the lower bits nor with a repetition of the upper bits",
        Value::at(layout, bytes, position),
        position % width,
        position / width,
        if format == PixelFormat::Rgb555 {
            "5"
        } else {
            "5, 6 and 5"
        }
    )
}
