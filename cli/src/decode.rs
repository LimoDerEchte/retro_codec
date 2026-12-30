// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::args::{Decode, VideoCodec};
use crate::encode::name;
use crate::failure::{Failure, INCOMPLETE};
use crate::ffmpeg::{self, FileType};
use crate::output::Output;
use crate::pixels::{self, Layout};
use crate::progress::{Progress, say};
use crate::stored::{Next, Stored};
use std::io::{BufWriter, Write};
use std::time::Instant;

enum Sink {
    Raw(BufWriter<Box<dyn Write>>),
    Video(ffmpeg::Writer),
}

pub fn run(o: &Decode) -> Result<u8, Failure> {
    let start = Instant::now();
    let file_type = FileType::of(&o.output);
    if o.raw.is_none() && file_type.is_none() {
        return Err(Failure::usage(
            "the name of the output has to end with .mkv or .mp4. For raw frames use --raw",
        ));
    }
    let mut stored = Stored::open(&o.input)?;
    let header = stored.header();
    if let Some(format) = o.raw.and_then(Layout::stored_as) {
        if format != header.format {
            return Err(format!(
                "the file has {} pixels. Use --raw {}le or an 8 bit layout",
                name(header.format),
                name(header.format)
            )
            .into());
        }
    }
    let mut output = Output::create(&o.output, &o.input, o.force)?;
    let layout = o.raw.unwrap_or(ffmpeg::Writer::LAYOUT);
    let live = output.is_stdout();
    let mut sink = None;
    let mut bytes = Vec::new();
    let mut progress = Progress::new(o.quiet);
    let damage = loop {
        let (frame, fill) = match stored.next()? {
            Next::Frame(frame, fill) => (frame, fill),
            Next::End => break None,
            Next::Damaged(what) => break Some(what),
        };
        bytes.clear();
        for row in frame.rows() {
            pixels::export(layout, header.format, fill, row, &mut bytes);
        }
        // Without a frame there is no output, and ffmpeg need not be started.
        let sink = match &mut sink {
            Some(sink) => sink,
            None => sink.insert(match (o.raw, file_type, output.path()) {
                (None, Some(file_type), Some(path)) => Sink::Video(ffmpeg::Writer::create(
                    path,
                    &header,
                    file_type,
                    o.codec.unwrap_or(VideoCodec::H264),
                )?),
                _ => Sink::Raw(BufWriter::with_capacity(1 << 18, output.writer()?)),
            }),
        };
        match sink {
            Sink::Video(video) => video.write(&bytes)?,
            Sink::Raw(raw) => raw
                .write_all(&bytes)
                .and_then(|()| if live { raw.flush() } else { Ok(()) })
                .map_err(|e| output.error(e))?,
        }
        progress.frame();
    };
    progress.clear();
    let frames = progress.frames;
    match sink {
        None => {
            let what = damage.unwrap_or("the file has no frames".into());
            return Err(format!("cannot decode {:?}: {what}", o.input).into());
        }
        Some(Sink::Video(video)) => video.finish()?,
        Some(Sink::Raw(mut raw)) => raw.flush().map_err(|e| output.error(e))?,
    }
    output.finish()?;
    if let Some(first) = stored.reduced {
        say(format_args!(
            "note: from frame {first} on the pictures can differ from the source, because the \
             file was made with --allow-loss"
        ));
    }
    if !o.quiet {
        say(format_args!(
            "{frames} frames, {}x{}, {:.1} s",
            header.width,
            header.height,
            start.elapsed().as_secs_f64()
        ));
    }
    match damage {
        None => Ok(0),
        Some(what) => {
            say(format_args!(
                "warning: only the first {frames} frames could be decoded: {what}"
            ));
            Ok(INCOMPLETE)
        }
    }
}
