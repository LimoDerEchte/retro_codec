// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reads and writes video files with the programs ffmpeg and ffprobe.

use crate::args::VideoCodec;
use crate::container::Header;
use crate::failure::Failure;
use crate::pixels::Layout;
use crate::rate::Rate;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// RGB formats with up to 8 bit that ffmpeg converts to RGBA without rounding.
const EXACT_FORMATS: [&str; 13] = [
    "gbrp", "gbrap", "rgb24", "bgr24", "rgba", "bgra", "argb", "abgr", "rgb0", "bgr0", "0rgb",
    "0bgr", "pal8",
];
const MAX_MESSAGES: usize = 10;
/// Largest distance from the regular time, in frames.
const TOLERANCE: f64 = 0.5;

/// The first video stream of a file, and what else is in it.
#[derive(Debug, Default, PartialEq)]
pub struct Probe {
    index: String,
    pub width: usize,
    pub height: usize,
    pub pix_fmt: String,
    pub rate: Option<Rate>,
    pub sound: usize,
    pub other_streams: usize,
    pub rotated: bool,
    /// Pixels that are not square.
    pub aspect: Option<String>,
}

impl Probe {
    pub fn layout(&self) -> Layout {
        match self.pix_fmt.as_str() {
            "rgb555le" | "rgb555be" => Layout::Rgb555le,
            "rgb565le" | "rgb565be" => Layout::Rgb565le,
            _ => Layout::Rgba,
        }
    }

    /// Whether ffmpeg can deliver the pictures without rounding.
    pub fn exact(&self) -> bool {
        self.layout() != Layout::Rgba || EXACT_FORMATS.contains(&self.pix_fmt.as_str())
    }
}

fn start(command: &mut Command) -> Result<Child, Failure> {
    let name = command.get_program().to_string_lossy().into_owned();
    command.spawn().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            format!(
                "the program {name} was not found. Install ffmpeg 5.1 or newer, \
                 or use raw frames with --raw, which works without it"
            )
            .into()
        } else {
            format!("cannot start {name}: {e}").into()
        }
    })
}

/// With this prefix ffmpeg takes every name as a file, not as an option or an address.
fn file_url(path: &Path) -> OsString {
    let mut url = OsString::from("file:");
    url.push(path);
    url
}

pub fn probe(path: &Path) -> Result<Probe, Failure> {
    let mut command = Command::new("ffprobe");
    command
        .args(["-v", "error", "-show_streams", "-of", "flat", "-i"])
        .arg(file_url(path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = start(&mut command)?
        .wait_with_output()
        .map_err(|e| format!("cannot read from ffprobe: {e}"))?;
    if !output.status.success() {
        let messages = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe cannot read {path:?}:\n{}", messages.trim_end()).into());
    }
    parse_probe(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| format!("there is no video in {path:?}").into())
}

/// Reads lines such as `streams.stream.0.width=240`. Text values are in quotes.
fn parse_probe(text: &str) -> Option<Probe> {
    let mut streams: Vec<Vec<(&str, &str)>> = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some((number, key)) = key
            .strip_prefix("streams.stream.")
            .and_then(|k| k.split_once('.'))
        else {
            continue;
        };
        let Ok(number) = number.parse::<usize>() else {
            continue;
        };
        if number == streams.len() {
            streams.push(Vec::new());
        }
        if let Some(stream) = streams.get_mut(number) {
            stream.push((key, value.trim_matches('"')));
        }
    }
    let get = |stream: &[(&str, &str)], key: &str| -> String {
        let found = stream.iter().find(|(k, _)| *k == key);
        found.map(|(_, v)| v.to_string()).unwrap_or_default()
    };
    let is_picture = |stream: &[(&str, &str)]| {
        get(stream, "codec_type") == "video" && get(stream, "disposition.attached_pic") != "1"
    };
    let video = streams.iter().find(|s| is_picture(s))?;
    let sound = streams
        .iter()
        .filter(|s| get(s, "codec_type") == "audio")
        .count();
    let rate = |key| Rate::parse(&get(video, key));
    let aspect = get(video, "sample_aspect_ratio");
    Some(Probe {
        index: get(video, "index"),
        width: get(video, "width").parse().ok()?,
        height: get(video, "height").parse().ok()?,
        pix_fmt: get(video, "pix_fmt"),
        rate: choose_rate(rate("r_frame_rate"), rate("avg_frame_rate")),
        sound,
        other_streams: streams.len() - 1 - sound,
        rotated: video
            .iter()
            .any(|(k, v)| k.starts_with("side_data") && k.ends_with(".rotation") && *v != "0"),
        aspect: (!["", "N/A", "1:1", "0:1"].contains(&aspect.as_str())).then_some(aspect),
    })
}

/// The first rate is a guess from the time stamps, usually a common rate, the
/// second one is frames by duration. If they disagree the second one is right on average.
fn choose_rate(guess: Option<Rate>, average: Option<Rate>) -> Option<Rate> {
    match (guess, average) {
        (Some(guess), Some(average)) => {
            let same = (guess.as_f64() / average.as_f64() - 1.0).abs() < 1e-5;
            Some(if same { guess } else { average })
        }
        (guess, average) => average.or(guess),
    }
}

/// What ffmpeg writes to its standard error output.
#[derive(Default)]
struct Log {
    messages: Vec<String>,
    more: usize,
    /// Seconds per unit of the time stamps.
    unit: f64,
    first: Option<i64>,
    frames: u64,
    problem: Option<String>,
}

/// What the frames have to be like.
#[derive(Clone, Copy)]
struct Expected {
    bytes: usize,
    rate: Option<Rate>,
}

impl Log {
    fn line(&mut self, line: &str, expected: Option<Expected>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        if let Some(expected) = expected {
            if let Some(tag) = line.strip_prefix('#') {
                if let Some(unit) = tag.strip_prefix("tb 0: ").and_then(Rate::parse) {
                    self.unit = unit.as_f64();
                }
                return;
            }
            if let Some((time, bytes)) = frame_line(line) {
                self.frame(time, bytes, expected);
                return;
            }
        }
        if self.messages.len() < MAX_MESSAGES {
            self.messages.push(line.chars().take(500).collect());
        } else {
            self.more += 1;
        }
    }

    fn frame(&mut self, time: i64, bytes: usize, expected: Expected) {
        let n = self.frames;
        self.frames += 1;
        if self.problem.is_some() {
            return;
        }
        if bytes != expected.bytes {
            self.problem = Some(format!(
                "the size of the pictures changes at frame {n}, but an .rcv file has one size. \
                 Split the video there"
            ));
            return;
        }
        let Some(rate) = expected.rate else { return };
        if time == i64::MIN {
            self.problem =
                Some("the video has no time stamps. Give its frame rate with --fps".into());
            return;
        }
        let first = *self.first.get_or_insert(time);
        let real = time.saturating_sub(first) as f64 * self.unit;
        let regular = n as f64 / rate.as_f64();
        if (real - regular).abs() > TOLERANCE / rate.as_f64() {
            self.problem = Some(format!(
                "the video has a variable frame rate: frame {n} is at {real:.3} s, not at \
                 {regular:.3} s as with {rate} frames per second. An .rcv file has one constant \
                 rate. With --fps every frame is stored once and gets the time of that rate, \
                 which changes the speed"
            ));
        }
    }

    fn text(&self) -> String {
        let mut text = self.messages.join("\n");
        if self.more > 0 {
            text += &format!("\n({} more messages)", self.more);
        }
        text
    }
}

/// Time stamp and size from a line of the muxer framecrc:
/// stream, decoding time, presentation time, duration, size, checksum.
fn frame_line(line: &str) -> Option<(i64, usize)> {
    let mut fields = line.split(',').map(str::trim);
    if fields.next()? != "0" {
        return None;
    }
    fields.next()?;
    let time = match fields.next()? {
        "NOPTS" => i64::MIN,
        time => time.parse().ok()?,
    };
    fields.next()?;
    let bytes = fields.next()?.parse().ok()?;
    fields.next()?.starts_with("0x").then_some((time, bytes))
}

fn lock(log: &Mutex<Log>) -> MutexGuard<'_, Log> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running ffmpeg. It is stopped if the value is dropped before `wait`.
struct Process {
    child: Child,
    log: Arc<Mutex<Log>>,
    listener: Option<JoinHandle<()>>,
}

impl Process {
    fn start(command: &mut Command, expected: Option<Expected>) -> Result<Self, Failure> {
        let mut child = start(command.stderr(Stdio::piped()))?;
        let log = Arc::new(Mutex::new(Log::default()));
        let listener = child.stderr.take().map(|stderr| {
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                let mut stderr = BufReader::new(stderr);
                let mut line = Vec::new();
                while matches!(stderr.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                    lock(&log).line(&String::from_utf8_lossy(&line), expected);
                    line.clear();
                }
            })
        });
        Ok(Self {
            child,
            log,
            listener,
        })
    }

    /// Waits for the end. Returns whether ffmpeg reports success.
    fn wait(&mut self) -> Result<bool, Failure> {
        let status = self
            .child
            .wait()
            .map_err(|e| format!("cannot wait for ffmpeg: {e}"))?;
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
        Ok(status.success())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The pictures of a video file.
pub struct Reader {
    process: Process,
    output: BufReader<ChildStdout>,
    frames: u64,
    timed: bool,
    accept_errors: bool,
}

impl Reader {
    /// With `rate` the frames have to follow each other at this rate.
    pub fn open(
        path: &Path,
        probe: &Probe,
        rate: Option<Rate>,
        accept_errors: bool,
    ) -> Result<Self, Failure> {
        let layout = probe.layout();
        let bytes = probe.width * probe.height * layout.bytes_per_pixel();
        let mut command = Command::new("ffmpeg");
        command
            .args(["-nostdin", "-hide_banner", "-v", "error", "-noautorotate"])
            .arg("-i")
            .arg(file_url(path));
        // The second output reports time and size of each frame of the first one. The
        // unit is fixed because ffmpeg would round to multiples of the guessed rate.
        for output in [
            &["-f", "rawvideo", "pipe:1"][..],
            &["-flush_packets", "1", "-f", "framecrc", "pipe:2"],
        ] {
            command
                .args(["-map", &format!("0:{}", probe.index)])
                .args(["-fps_mode", "passthrough", "-noautoscale"])
                .args(["-enc_time_base", "1:1000000", "-c:v", "rawvideo"])
                .args(["-pix_fmt", layout.name()])
                .args(["-sws_flags", "accurate_rnd+full_chroma_int+full_chroma_inp"])
                .args(output);
        }
        command.stdin(Stdio::null()).stdout(Stdio::piped());
        let mut process = Process::start(&mut command, Some(Expected { bytes, rate }))?;
        let output = process
            .child
            .stdout
            .take()
            .ok_or("ffmpeg has no output pipe")?;
        Ok(Self {
            process,
            output: BufReader::with_capacity(1 << 18, output),
            frames: 0,
            timed: rate.is_some(),
            accept_errors,
        })
    }

    /// Returns false after the last frame.
    pub fn read(&mut self, frame: &mut [u8]) -> Result<bool, Failure> {
        let filled =
            fill(&mut self.output, frame).map_err(|e| format!("cannot read from ffmpeg: {e}"))?;
        if filled == frame.len() {
            self.frames += 1;
            self.check_frames()?;
            return Ok(true);
        }
        let success = self.process.wait()?;
        self.check_frames()?;
        let log = lock(&self.process.log);
        let messages = log.text();
        if !success {
            return Err(failed(&messages));
        }
        if !messages.is_empty() {
            if !self.accept_errors {
                return Err(format!(
                    "ffmpeg found errors in the video, so frames can be damaged or missing. \
                     --allow-loss takes what can be read.\n{messages}"
                )
                .into());
            }
            crate::progress::say(format_args!(
                "warning: ffmpeg found errors in the video, frames can be damaged or missing\n\
                 {messages}"
            ));
        }
        if filled > 0 || (self.timed && !self.accept_errors && log.frames != self.frames) {
            return Err(format!(
                "ffmpeg reported {} frames, but delivered {}",
                log.frames, self.frames
            )
            .into());
        }
        Ok(false)
    }

    fn check_frames(&self) -> Result<(), Failure> {
        match &lock(&self.process.log).problem {
            Some(problem) => Err(problem.as_str().into()),
            None => Ok(()),
        }
    }
}

fn failed(messages: &str) -> Failure {
    if messages.is_empty() {
        return "ffmpeg was stopped or failed without a message".into();
    }
    let hint = if messages.contains("libx264rgb") {
        "\nThis ffmpeg has no encoder libx264rgb. Try --codec ffv1"
    } else if messages.contains("fps_mode") {
        "\nThis ffmpeg is too old, version 5.1 or newer is needed"
    } else {
        ""
    };
    format!("ffmpeg failed:\n{messages}{hint}").into()
}

/// Reads until the buffer is full or the input ends. Returns the number of bytes.
pub fn fill(input: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FileType {
    Matroska,
    Mp4,
}

impl FileType {
    pub fn of(path: &OsStr) -> Option<Self> {
        let extension = Path::new(path).extension()?;
        if extension.eq_ignore_ascii_case("mkv") {
            Some(Self::Matroska)
        } else if extension.eq_ignore_ascii_case("mp4") {
            Some(Self::Mp4)
        } else {
            None
        }
    }
}

/// Writes a lossless video file.
pub struct Writer {
    process: Process,
    input: BufWriter<ChildStdin>,
}

impl Writer {
    pub const LAYOUT: Layout = Layout::Bgra;

    pub fn create(
        path: &Path,
        header: &Header,
        file_type: FileType,
        codec: VideoCodec,
    ) -> Result<Self, Failure> {
        let mut command = Command::new("ffmpeg");
        command
            .args(["-hide_banner", "-v", "error", "-y", "-f", "rawvideo"])
            .args(["-pixel_format", "bgr0"])
            .args([
                "-video_size",
                &format!("{}x{}", header.width, header.height),
            ])
            .args([
                "-framerate",
                &format!("{}/{}", header.rate.num(), header.rate.den()),
            ])
            .args(["-i", "pipe:0", "-fps_mode", "passthrough"])
            .args(match codec {
                VideoCodec::H264 => &["-c:v", "libx264rgb", "-qp", "0", "-preset", "medium"][..],
                VideoCodec::Ffv1 => &["-c:v", "ffv1", "-level", "3", "-slicecrc", "1"],
            })
            .args(["-pix_fmt", "bgr0", "-f"])
            .arg(match file_type {
                FileType::Matroska => "matroska",
                FileType::Mp4 => "mp4",
            })
            .arg(file_url(path))
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        let mut process = Process::start(&mut command, None)?;
        let input = process
            .child
            .stdin
            .take()
            .ok_or("ffmpeg has no input pipe")?;
        Ok(Self {
            process,
            input: BufWriter::with_capacity(1 << 18, input),
        })
    }

    pub fn write(&mut self, frame: &[u8]) -> Result<(), Failure> {
        self.input
            .write_all(frame)
            .map_err(|e| stopped(&mut self.process, &e))
    }

    pub fn finish(self) -> Result<(), Failure> {
        let Self { mut process, input } = self;
        match input.into_inner() {
            Ok(pipe) => drop(pipe),
            Err(e) => return Err(stopped(&mut process, e.error())),
        }
        let success = process.wait()?;
        let messages = lock(&process.log).text();
        if success && messages.is_empty() {
            Ok(())
        } else {
            Err(failed(&messages))
        }
    }
}

/// ffmpeg has closed its input, its messages say why.
fn stopped(process: &mut Process, error: &io::Error) -> Failure {
    if error.kind() != io::ErrorKind::BrokenPipe {
        let _ = process.child.kill();
    }
    let _ = process.wait();
    let messages = lock(&process.log).text();
    if messages.is_empty() {
        format!("cannot write to ffmpeg: {error}").into()
    } else {
        failed(&messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROBE: &str = r#"streams.stream.0.index=0
streams.stream.0.codec_type="video"
streams.stream.0.width=600
streams.stream.0.height=600
streams.stream.0.disposition.attached_pic=1
streams.stream.1.index=1
streams.stream.1.codec_type="audio"
streams.stream.1.tags.title="a\nstreams.stream.2.width=1"
streams.stream.2.index=2
streams.stream.2.codec_type="video"
streams.stream.2.width=240
streams.stream.2.height=160
streams.stream.2.pix_fmt="gbrp"
streams.stream.2.sample_aspect_ratio="8:7"
streams.stream.2.r_frame_rate="60/1"
streams.stream.2.avg_frame_rate="60/1"
streams.stream.2.disposition.attached_pic=0
streams.stream.2.side_data_list.side_data.0.rotation=-90
"#;

    #[test]
    fn probe_output() {
        let probe = parse_probe(PROBE).unwrap();
        let expected = Probe {
            index: "2".into(),
            width: 240,
            height: 160,
            pix_fmt: "gbrp".into(),
            rate: Some(Rate::SIXTY),
            sound: 1,
            other_streams: 1,
            rotated: true,
            aspect: Some("8:7".into()),
        };
        assert_eq!(probe, expected);
        assert!(probe.exact());
        for text in [
            "",
            "=",
            "streams.stream.9.width=1",
            "streams.stream.0.codec_type=\"audio\"",
            "streams.stream.0.codec_type=\"video\"\nstreams.stream.0.width=-1",
        ] {
            assert_eq!(parse_probe(text), None);
        }
    }

    #[test]
    fn rate_of_a_video() {
        let r = |n, d| Rate::new(n, d);
        assert_eq!(choose_rate(r(60, 1), r(60, 1)), r(60, 1));
        assert_eq!(
            choose_rate(r(30000, 1001), r(2997003, 100000)),
            r(30000, 1001)
        );
        assert_eq!(choose_rate(r(120, 1), r(50, 1)), r(50, 1));
        assert_eq!(choose_rate(r(25, 1), None), r(25, 1));
        assert_eq!(choose_rate(None, None), None);
    }

    /// Reads times in ms at 60 frames per second, and returns the number of the wrong frame.
    fn problem(times: &[&str]) -> Option<String> {
        let expected = Some(Expected {
            bytes: 100,
            rate: Some(Rate::SIXTY),
        });
        let mut log = Log::default();
        log.line("#tb 0: 1/1000", expected);
        for time in times {
            log.line(&format!("0, 0, {time}, 1, 100, 0x12345678"), expected);
        }
        assert!(log.messages.is_empty());
        assert_eq!(log.frames, times.len() as u64);
        log.problem
    }

    #[test]
    fn time_stamps() {
        assert_eq!(problem(&["5", "22", "38", "55", "72"]), None);
        assert!(problem(&["0", "17", "50"]).unwrap().contains("frame 2"));
        assert!(problem(&["0", "17", "17"]).unwrap().contains("frame 2"));
        assert!(problem(&["NOPTS"]).unwrap().contains("no time stamps"));
    }

    #[test]
    fn size_and_messages() {
        let expected = Some(Expected {
            bytes: 100,
            rate: None,
        });
        let mut log = Log::default();
        log.line("0, 0, 0, 1, 99, 0x12345678", expected);
        assert!(log.problem.as_ref().unwrap().contains("size"));
        for line in ["error, here", "0, 1", "0, x, y, z, 1, 0x"] {
            log.line(line, expected);
        }
        assert_eq!(log.messages.len(), 3);
        for _ in 0..20 {
            log.line("again", expected);
        }
        assert!(log.text().ends_with("(13 more messages)"));
    }

    #[test]
    fn failure_without_a_message() {
        assert!(failed("").message.ends_with("without a message"));
        assert_eq!(failed("boom").message, "ffmpeg failed:\nboom");
    }

    #[test]
    fn file_types() {
        assert_eq!(FileType::of("a.MKV".as_ref()), Some(FileType::Matroska));
        assert_eq!(FileType::of("-a.mp4".as_ref()), Some(FileType::Mp4));
        assert_eq!(FileType::of("mkv".as_ref()), None);
    }
}
