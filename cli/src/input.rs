// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::args::Raw;
use crate::failure::Failure;
use crate::ffmpeg;
use crate::pixels::Layout;
use crate::progress::say;
use crate::rate::Rate;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufReader, IsTerminal, Read};
use std::path::Path;

/// Opens a file, or the standard input for `-`.
pub fn open(path: &OsStr) -> Result<Box<dyn Read>, Failure> {
    if path == "-" {
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            return Err("the standard input is a terminal, expected data from a pipe".into());
        }
        return Ok(Box::new(stdin.lock()));
    }
    let file = File::open(path).map_err(|e| format!("cannot open {path:?}: {e}"))?;
    if file.metadata().is_ok_and(|m| m.is_dir()) {
        return Err(format!("{path:?} is a directory").into());
    }
    Ok(Box::new(file))
}

/// Whether opening the file again starts at its beginning. This is not so for pipes, also
/// if they have a name such as /dev/stdin. Some systems continue behind /dev/fd at the old
/// position, even if a normal file is there.
pub fn can_reopen(path: &OsStr) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
        && !fs::canonicalize(path).is_ok_and(|p| p.starts_with("/dev/fd"))
}

/// Uncompressed frames from a video file or raw data.
pub struct Input {
    pub width: usize,
    pub height: usize,
    pub layout: Layout,
    pub rate: Option<Rate>,
    /// The pixels are those of the source, without a conversion with rounding.
    pub exact: bool,
    /// What the input has, but an .rcv file cannot store.
    pub notes: Vec<String>,
    source: Source,
    allow_loss: bool,
    frames: u64,
}

enum Source {
    Raw(BufReader<Box<dyn Read>>),
    Video(ffmpeg::Reader),
}

impl Input {
    pub fn raw(path: &OsStr, raw: Raw, allow_loss: bool) -> Result<Self, Failure> {
        Ok(Self {
            width: raw.width,
            height: raw.height,
            layout: raw.layout,
            rate: Some(raw.rate),
            exact: true,
            notes: Vec::new(),
            source: Source::Raw(BufReader::with_capacity(1 << 18, open(path)?)),
            allow_loss,
            frames: 0,
        })
    }

    /// Opens a video file. With `rate_matters` its frames need a constant rate, which
    /// `fps` replaces without a check.
    pub fn video(
        path: &OsStr,
        fps: Option<Rate>,
        rate_matters: bool,
        allow_loss: bool,
    ) -> Result<Self, Failure> {
        // Opening a named pipe would wait for its writer.
        if fs::metadata(path).is_ok_and(|m| !m.is_dir()) && !can_reopen(path) {
            return Err(format!(
                "{path:?} is not a normal file. A video is read more than once, only raw \
                 frames can come from a pipe"
            )
            .into());
        }
        // Without this check a missing file would be reported as a missing ffmpeg.
        drop(open(path)?);
        let path = Path::new(path);
        let probe = ffmpeg::probe(path)?;
        let rate = fps.or(probe.rate);
        if rate_matters && rate.is_none() {
            return Err("the video has no frame rate. Give it with --fps".into());
        }
        let exact = probe.exact();
        if !exact && !allow_loss {
            return Err(format!(
                "the video has the pixel format {}, which has to be converted to RGB with \
                 rounding. --allow-loss accepts this",
                probe.pix_fmt
            )
            .into());
        }
        let check = rate.filter(|_| rate_matters && fps.is_none());
        Ok(Self {
            width: probe.width,
            height: probe.height,
            layout: probe.layout(),
            rate,
            exact,
            notes: notes(&probe),
            source: Source::Video(ffmpeg::Reader::open(path, &probe, check, allow_loss)?),
            allow_loss,
            frames: 0,
        })
    }

    pub fn frame_bytes(&self) -> usize {
        self.width * self.height * self.layout.bytes_per_pixel()
    }

    /// Reads the next frame. Returns false after the last one.
    pub fn read(&mut self, frame: &mut [u8]) -> Result<bool, Failure> {
        let more = match &mut self.source {
            Source::Video(video) => video.read(frame)?,
            Source::Raw(raw) => {
                let filled = ffmpeg::fill(raw, frame)
                    .map_err(|e| format!("cannot read the raw frames: {e}"))?;
                if filled > 0 && filled < frame.len() {
                    let message = format!(
                        "the input ends inside frame {}, after {filled} of {} bytes",
                        self.frames,
                        frame.len()
                    );
                    if !self.allow_loss {
                        return Err(format!(
                            "{message}. Check --raw and --size. --allow-loss drops this part"
                        )
                        .into());
                    }
                    say(format_args!("warning: {message}. This part is dropped"));
                }
                filled == frame.len()
            }
        };
        self.frames += u64::from(more);
        Ok(more)
    }
}

fn notes(probe: &ffmpeg::Probe) -> Vec<String> {
    let mut notes = Vec::new();
    if probe.sound > 0 {
        notes.push("the input has sound, which is not stored".into());
    }
    if probe.other_streams > 0 {
        notes.push(format!(
            "only the first video stream is stored, {} other streams are not",
            probe.other_streams
        ));
    }
    if probe.rotated {
        notes.push(
            "the video is marked as rotated. The pictures are stored without the rotation".into(),
        );
    }
    if let Some(aspect) = &probe.aspect {
        notes.push(format!(
            "the pixels have the aspect ratio {aspect}, which is not stored"
        ));
    }
    notes
}
