// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::Failure;
use std::io::{BufReader, ErrorKind, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

/// A video file, decoded to RGBA by ffmpeg.
pub struct Clip {
    pub width: usize,
    pub height: usize,
    pub rate: f64,
    ffmpeg: Child,
    output: BufReader<ChildStdout>,
    frame: Vec<u8>,
}

impl Clip {
    pub fn open(path: &Path, crop: Option<[usize; 4]>) -> Result<Self, Failure> {
        let (mut width, mut height, rate) = probe(path)?;
        let mut command = Command::new("ffmpeg");
        command
            .args(["-v", "error", "-nostdin", "-threads", "1", "-i"])
            .arg(path);
        command.args(["-map", "0:v:0", "-fps_mode", "passthrough"]);
        if let Some([w, h, x, y]) = crop {
            command.args(["-vf", &format!("crop={w}:{h}:{x}:{y}")]);
            (width, height) = (w, h);
        }
        command
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdout(Stdio::piped());
        let mut ffmpeg = command
            .spawn()
            .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
        let size = width * height * 4;
        let output = BufReader::with_capacity(size, ffmpeg.stdout.take().unwrap());
        Ok(Self {
            width,
            height,
            rate,
            ffmpeg,
            output,
            frame: vec![0; size],
        })
    }

    pub fn next(&mut self) -> Result<Option<&[u8]>, Failure> {
        match self.output.read_exact(&mut self.frame) {
            Ok(()) => Ok(Some(&self.frame)),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                if self.ffmpeg.wait()?.success() {
                    Ok(None)
                } else {
                    Err("ffmpeg failed".into())
                }
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = self.ffmpeg.kill();
        let _ = self.ffmpeg.wait();
    }
}

fn probe(path: &Path) -> Result<(usize, usize, f64), Failure> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args([
            "stream=width,height,r_frame_rate",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("cannot start ffprobe: {e}"))?;
    let text = String::from_utf8(output.stdout)?;
    let mut lines = text.lines();
    let mut line = || lines.next().ok_or("ffprobe found no video");
    let (width, height) = (line()?.parse()?, line()?.parse()?);
    let (n, d) = line()?
        .split_once('/')
        .ok_or("ffprobe gave no frame rate")?;
    Ok((width, height, n.parse::<f64>()? / d.parse::<f64>()?))
}
