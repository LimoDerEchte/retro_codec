// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::failure::Failure;
use crate::pixels::Layout;
use crate::rate::Rate;
use retro_codec::{Level, MAX_DIMENSION, PixelFormat};
use std::ffi::{OsStr, OsString};

const MAIN_HELP: &str = "\
Stores recordings of retro games losslessly with the video codec retro_codec.

Usage: retro-codec <COMMAND> [OPTIONS] ...

Commands:
  encode  Compress a video or raw frames to an .rcv file
  decode  Turn an .rcv file back into a video or raw frames
  info    Show what an .rcv file contains
  verify  Check an .rcv file, and compare it with the original
  help    Show help for a command

Options:
  -h, --help     Show help, also after a command
  -V, --version  Show the version

A file name '-' is the standard input or output. After '--' everything is a file
name, also if it begins with '-'.

Exit codes: 0 success, 1 error or a difference found, 2 wrong usage,
3 the .rcv file is incomplete or damaged and only a part could be used.
";

const ENCODE_HELP: &str = "\
Compresses a video or raw frames to an .rcv file.

Usage: retro-codec encode [OPTIONS] <INPUT> <OUTPUT>

Without --raw the input is a video file and is read with ffmpeg and ffprobe, which
have to be installed. Only the pictures are stored, not the sound.

Options:
      --raw <LAYOUT>     The input has raw frames without header:
                         rgb555le, rgb565le, rgb24, rgba or bgra
      --size <WxH>       Size of raw frames, for example 240x160
      --fps <RATE>       Frames per second: 60, 60000/1001 or 59.7275. Needed for raw
                         frames. For a video it replaces the time stamps
      --level <LEVEL>    fast, default or max. Slower levels make smaller files and
                         also need more time to decode [default: default]
      --3d               Smaller files for consoles that draw 3D graphics without
                         texture filters, like the Nintendo DS. Needs more time
      --format <FORMAT>  Stored pixels: rgb555, rgb565, or auto for the smallest
                         that keeps all colours [default: auto]
      --keyframes <N>    Frames between keyframes, 0 for only one at the start
                         [default: 120]
      --allow-loss       Accept an input that cannot be stored exactly
      --gpu              Use the graphics card for pictures from 512x512 pixels, if
                         the program was built with the feature gpu
  -f, --force            Replace an existing output file
  -q, --quiet            Show only warnings and errors
  -h, --help             Show this help

Examples:
  retro-codec encode recording.mkv recording.rcv
  emulator | retro-codec encode --raw rgb565le --size 256x224 --fps 60 - game.rcv
";

const DECODE_HELP: &str = "\
Turns an .rcv file back into a video or raw frames.

Usage: retro-codec decode [OPTIONS] <INPUT> <OUTPUT>

The output is a lossless video if its name ends with .mkv or .mp4. This needs
ffmpeg. With --raw it has raw frames without header.

Options:
      --raw <LAYOUT>   Write raw frames: rgb555le, rgb565le, rgb24, rgba or bgra
      --codec <CODEC>  h264 or ffv1, for .mkv and .mp4 [default: h264]
  -f, --force          Replace an existing output file
  -q, --quiet          Show only warnings and errors
  -h, --help           Show this help

Examples:
  retro-codec decode recording.rcv recording.mkv
  retro-codec decode --raw bgra recording.rcv - | player
";

const INFO_HELP: &str = "\
Shows size, pixel format, frame rate, frames, duration, bytes per frame and
keyframes of an .rcv file. The pictures are not decoded, use verify for that.

Usage: retro-codec info <FILE>

Options:
  -h, --help  Show this help
";

const VERIFY_HELP: &str = "\
Decodes an .rcv file completely, and compares every pixel with the original.

Usage: retro-codec verify [OPTIONS] <FILE> [ORIGINAL]

Without the original this only finds damage of the .rcv file.

Options:
      --raw <LAYOUT>  The original has raw frames without header:
                      rgb555le, rgb565le, rgb24, rgba or bgra
      --allow-loss    Compare only what the .rcv file can store, for files that were
                      made with encode --allow-loss
  -q, --quiet         Show only warnings and errors
  -h, --help          Show this help

Examples:
  retro-codec verify recording.rcv recording.mkv
  retro-codec verify --raw rgb565le game.rcv game.raw
";

#[derive(Debug, PartialEq)]
pub enum Command {
    Print(String),
    Encode(Encode),
    Decode(Decode),
    Info(OsString),
    Verify(Verify),
}

#[derive(Debug, PartialEq)]
pub struct Encode {
    pub input: OsString,
    pub output: OsString,
    pub raw: Option<Raw>,
    pub fps: Option<Rate>,
    pub level: Level,
    pub format: Option<PixelFormat>,
    pub keyframes: u32,
    pub allow_loss: bool,
    pub enable_3d: bool,
    pub gpu: bool,
    pub force: bool,
    pub quiet: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raw {
    pub layout: Layout,
    pub width: usize,
    pub height: usize,
    pub rate: Rate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VideoCodec {
    H264,
    Ffv1,
}

#[derive(Debug, PartialEq)]
pub struct Decode {
    pub input: OsString,
    pub output: OsString,
    pub raw: Option<Layout>,
    pub codec: Option<VideoCodec>,
    pub force: bool,
    pub quiet: bool,
}

#[derive(Debug, PartialEq)]
pub struct Verify {
    pub file: OsString,
    pub original: Option<OsString>,
    pub raw: Option<Layout>,
    pub allow_loss: bool,
    pub quiet: bool,
}

pub fn parse(args: &[OsString]) -> Result<Command, Failure> {
    let Some((first, rest)) = args.split_first() else {
        return Err(Failure::usage(format!("no command given\n\n{MAIN_HELP}")));
    };
    match first.to_str() {
        Some("-h" | "--help") => Ok(Command::Print(MAIN_HELP.into())),
        Some("-V" | "--version") => Ok(Command::Print(version())),
        Some("help") => match rest {
            [] => Ok(Command::Print(MAIN_HELP.into())),
            [name] => {
                let help = name.to_str().and_then(help).ok_or_else(|| unknown(name))?;
                Ok(Command::Print(help.into()))
            }
            _ => Err(Failure::usage("help takes one command")),
        },
        Some("encode") => encode(rest),
        Some("decode") => decode(rest),
        Some("info") => info(rest),
        Some("verify") => verify(rest),
        _ => Err(unknown(first)),
    }
}

fn version() -> String {
    format!("retro-codec {}\n", env!("CARGO_PKG_VERSION"))
}

fn help(command: &str) -> Option<&'static str> {
    match command {
        "encode" => Some(ENCODE_HELP),
        "decode" => Some(DECODE_HELP),
        "info" => Some(INFO_HELP),
        "verify" => Some(VERIFY_HELP),
        "help" => Some(MAIN_HELP),
        _ => None,
    }
}

fn unknown(command: &OsStr) -> Failure {
    Failure::usage(format!(
        "unknown command {command:?}, expected encode, decode, info, verify or help"
    ))
}

fn encode(args: &[OsString]) -> Result<Command, Failure> {
    let values = [
        "--raw",
        "--size",
        "--fps",
        "--level",
        "--format",
        "--keyframes",
    ];
    let flags = ["--3d", "--allow-loss", "--gpu", "--force", "--quiet"];
    let o = match Options::read("encode", args, &values, &flags)? {
        Ok(options) => options,
        Err(print) => return Ok(print),
    };
    let fps = o.value("--fps", "a rate such as 60, 60000/1001 or 59.7275", |s| {
        Rate::parse(s)
    })?;
    let size = o.value(
        "--size",
        &format!("<width>x<height> with 1 to {MAX_DIMENSION} pixels each, such as 240x160"),
        size,
    )?;
    let layout = o.layout()?;
    let format = o.value("--format", "auto, rgb555 or rgb565", |s| match s {
        "auto" => Some(None),
        "rgb555" => Some(Some(PixelFormat::Rgb555)),
        "rgb565" => Some(Some(PixelFormat::Rgb565)),
        _ => None,
    })?;
    let raw = match (layout, size) {
        (Some(layout), Some((width, height))) => Some(Raw {
            layout,
            width,
            height,
            rate: fps.ok_or_else(|| o.error("--raw needs --fps, raw frames have no frame rate"))?,
        }),
        (Some(_), None) => return Err(o.error("--raw needs --size, raw frames have no header")),
        (None, Some(_)) => {
            return Err(o.error("--size is only for raw frames, together with --raw"));
        }
        (None, None) => None,
    };
    let format = format.flatten();
    if let (Some(own), Some(format)) = (layout.and_then(Layout::stored_as), format) {
        if own != format {
            return Err(o.error("--format cannot differ from the layout of 16 bit raw frames"));
        }
    }
    let [input, output] = o.files(["INPUT", "OUTPUT"])?;
    if input == "-" && raw.is_none() {
        return Err(o.error(
            "the standard input can only have raw frames, which needs --raw, --size and --fps",
        ));
    }
    Ok(Command::Encode(Encode {
        input,
        output,
        raw,
        fps,
        level: o
            .value("--level", "fast, default or max", |s| match s {
                "fast" => Some(Level::Fast),
                "default" => Some(Level::Default),
                "max" => Some(Level::Max),
                _ => None,
            })?
            .unwrap_or_default(),
        format,
        keyframes: o
            .value("--keyframes", "a number of frames", |s| s.parse().ok())?
            .unwrap_or(120),
        allow_loss: o.flag("--allow-loss"),
        enable_3d: o.flag("--3d"),
        gpu: o.flag("--gpu"),
        force: o.flag("--force"),
        quiet: o.flag("--quiet"),
    }))
}

fn decode(args: &[OsString]) -> Result<Command, Failure> {
    let o = match Options::read(
        "decode",
        args,
        &["--raw", "--codec"],
        &["--force", "--quiet"],
    )? {
        Ok(options) => options,
        Err(print) => return Ok(print),
    };
    let raw = o.layout()?;
    let codec = o.value("--codec", "h264 or ffv1", |s| match s {
        "h264" => Some(VideoCodec::H264),
        "ffv1" => Some(VideoCodec::Ffv1),
        _ => None,
    })?;
    if raw.is_some() && codec.is_some() {
        return Err(o.error("--raw and --codec exclude each other"));
    }
    let [input, output] = o.files(["INPUT", "OUTPUT"])?;
    if output == "-" && raw.is_none() {
        return Err(o.error("the standard output can only get raw frames, which needs --raw"));
    }
    Ok(Command::Decode(Decode {
        input,
        output,
        raw,
        codec,
        force: o.flag("--force"),
        quiet: o.flag("--quiet"),
    }))
}

fn info(args: &[OsString]) -> Result<Command, Failure> {
    let o = match Options::read("info", args, &[], &[])? {
        Ok(options) => options,
        Err(print) => return Ok(print),
    };
    let [file] = o.files(["FILE"])?;
    Ok(Command::Info(file))
}

fn verify(args: &[OsString]) -> Result<Command, Failure> {
    let o = match Options::read("verify", args, &["--raw"], &["--allow-loss", "--quiet"])? {
        Ok(options) => options,
        Err(print) => return Ok(print),
    };
    let raw = o.layout()?;
    let (file, original) = if o.files.len() < 2 {
        let [file] = o.files(["FILE"])?;
        (file, None)
    } else {
        let [file, original] = o.files(["FILE", "ORIGINAL"])?;
        (file, Some(original))
    };
    match &original {
        None if raw.is_some() || o.flag("--allow-loss") => {
            return Err(
                o.error("--raw and --allow-loss are only for a comparison with an original")
            );
        }
        Some(original) if original == "-" && raw.is_none() => {
            return Err(o.error("the standard input can only have raw frames, which needs --raw"));
        }
        Some(original) if original == "-" && file == "-" => {
            return Err(o.error("only one of the files can be the standard input"));
        }
        _ => {}
    }
    Ok(Command::Verify(Verify {
        file,
        original,
        raw,
        allow_loss: o.flag("--allow-loss"),
        quiet: o.flag("--quiet"),
    }))
}

fn size(text: &str) -> Option<(usize, usize)> {
    let (width, height) = text.split_once(['x', 'X'])?;
    let side = |s: &str| {
        s.parse()
            .ok()
            .filter(|n| (1..=MAX_DIMENSION).contains(n) && !s.starts_with('+'))
    };
    Some((side(width)?, side(height)?))
}

struct Options {
    command: &'static str,
    values: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
    files: Vec<OsString>,
}

impl Options {
    /// Sorts the arguments. The inner error is a request for help or the version.
    fn read(
        command: &'static str,
        args: &[OsString],
        with_value: &[&'static str],
        flags: &[&'static str],
    ) -> Result<Result<Self, Command>, Failure> {
        let mut o = Self {
            command,
            values: Vec::new(),
            flags: Vec::new(),
            files: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                o.files.extend(args.cloned());
                break;
            }
            if !arg.as_encoded_bytes().starts_with(b"-") || arg == "-" {
                o.files.push(arg.clone());
                continue;
            }
            let text = arg
                .to_str()
                .ok_or_else(|| o.error(&format!("unknown option {arg:?}")))?;
            let (name, value) = match text.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value)),
                _ => (text, None),
            };
            let name = match name {
                "-f" => "--force",
                "-q" => "--quiet",
                "-h" => "--help",
                "-V" => "--version",
                name => name,
            };
            if let Some(&name) = with_value.iter().find(|&&n| n == name) {
                let value = match value {
                    Some(value) => value.to_string(),
                    None => {
                        let next = args
                            .next()
                            .ok_or_else(|| o.error(&format!("{name} needs a value")))?;
                        next.to_string_lossy().into_owned()
                    }
                };
                o.values.push((name, value));
                continue;
            }
            let flag = flags.iter().copied().chain(["--help", "--version"]);
            let Some(flag) = flag.into_iter().find(|&n| n == name) else {
                return Err(o.error(&format!(
                    "unknown option {name:?}. A file name that begins with '-' needs '--' before it"
                )));
            };
            if value.is_some() {
                return Err(o.error(&format!("{flag} takes no value")));
            }
            match flag {
                "--help" => {
                    let text = help(command).unwrap_or(MAIN_HELP);
                    return Ok(Err(Command::Print(text.into())));
                }
                "--version" => return Ok(Err(Command::Print(version()))),
                flag => o.flags.push(flag),
            }
        }
        Ok(Ok(o))
    }

    fn error(&self, message: &str) -> Failure {
        Failure::usage(format!(
            "{message}\nSee 'retro-codec {} --help'.",
            self.command
        ))
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    /// The last one counts if an option is given more than once.
    fn value<T>(
        &self,
        name: &str,
        expected: &str,
        parse: impl Fn(&str) -> Option<T>,
    ) -> Result<Option<T>, Failure> {
        let Some((_, value)) = self.values.iter().rev().find(|(n, _)| *n == name) else {
            return Ok(None);
        };
        match parse(value) {
            Some(value) => Ok(Some(value)),
            None => Err(self.error(&format!("{name} is {value:?}, expected {expected}"))),
        }
    }

    fn layout(&self) -> Result<Option<Layout>, Failure> {
        self.value(
            "--raw",
            "rgb555le, rgb565le, rgb24, rgba or bgra",
            Layout::parse,
        )
    }

    fn files<const N: usize>(&self, names: [&str; N]) -> Result<[OsString; N], Failure> {
        if let Some(name) = names.get(self.files.len()) {
            return Err(self.error(&format!("{name} is missing")));
        }
        if let Some(extra) = self.files.get(N) {
            return Err(self.error(&format!("unexpected argument {extra:?}")));
        }
        if self.files.iter().any(|f| f.is_empty()) {
            return Err(self.error("a file name is empty"));
        }
        self.files
            .clone()
            .try_into()
            .map_err(|_| self.error("wrong number of files"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Command, Failure> {
        parse(
            &line
                .split_whitespace()
                .map(OsString::from)
                .collect::<Vec<_>>(),
        )
    }

    fn message(line: &str) -> String {
        let failure = run(line).unwrap_err();
        assert_eq!(failure.code, crate::failure::USAGE, "{line}");
        failure.message
    }

    #[test]
    fn encode_defaults() {
        let Command::Encode(o) = run("encode a.mkv b.rcv").unwrap() else {
            panic!()
        };
        assert_eq!((o.input, o.output), ("a.mkv".into(), "b.rcv".into()));
        assert_eq!((o.raw, o.fps, o.format), (None, None, None));
        assert_eq!((o.level, o.keyframes), (Level::Default, 120));
        assert!(!o.enable_3d && !o.allow_loss && !o.gpu && !o.force && !o.quiet);
    }

    #[test]
    fn encode_all_options() {
        let line = "encode - --raw=bgra --size 240x160 --fps 59.7275 -f -q --allow-loss --gpu \
                    --3d --level max --format=rgb565 --keyframes 0 -- -out.rcv";
        let Command::Encode(o) = run(line).unwrap() else {
            panic!()
        };
        assert_eq!((o.input, o.output), ("-".into(), "-out.rcv".into()));
        let raw = o.raw.unwrap();
        assert_eq!((raw.width, raw.height), (240, 160));
        assert_eq!(raw.layout, Layout::Bgra);
        assert_eq!(Some(raw.rate), Rate::new(23891, 400));
        assert_eq!((o.level, o.keyframes), (Level::Max, 0));
        assert_eq!(o.format, Some(PixelFormat::Rgb565));
        assert!(o.enable_3d && o.allow_loss && o.gpu && o.force && o.quiet);
    }

    #[test]
    fn last_value_counts() {
        let Command::Encode(o) = run("encode a b --level max --level fast").unwrap() else {
            panic!()
        };
        assert_eq!(o.level, Level::Fast);
    }

    #[test]
    fn other_commands() {
        let Command::Decode(o) = run("decode --codec ffv1 a.rcv b.mkv").unwrap() else {
            panic!()
        };
        assert_eq!((o.codec, o.raw), (Some(VideoCodec::Ffv1), None));
        assert_eq!(run("info -").unwrap(), Command::Info("-".into()));
        let Command::Verify(o) = run("verify a.rcv").unwrap() else {
            panic!()
        };
        assert_eq!(o.original, None);
    }

    #[test]
    fn help_everywhere() {
        for line in [
            "--help",
            "-h",
            "help",
            "help encode",
            "encode --help",
            "info x -h",
        ] {
            assert!(matches!(run(line).unwrap(), Command::Print(t) if t.contains("Usage:")));
        }
        for line in ["--version", "-V", "encode --version"] {
            assert_eq!(run(line).unwrap(), Command::Print(version()));
        }
        assert_eq!(
            run("info -- --help").unwrap(),
            Command::Info("--help".into())
        );
    }

    #[test]
    fn help_fits_a_terminal() {
        for text in [MAIN_HELP, ENCODE_HELP, DECODE_HELP, INFO_HELP, VERIFY_HELP] {
            assert!(text.lines().all(|l| l.len() <= 85));
        }
    }

    #[test]
    fn errors() {
        for (line, expected) in [
            ("", "no command"),
            ("encdoe a b", "unknown command \"encdoe\""),
            ("help me", "unknown command"),
            ("encode", "INPUT is missing"),
            ("encode a", "OUTPUT is missing"),
            ("encode a b c", "unexpected argument \"c\""),
            ("encode --lvl max a b", "unknown option \"--lvl\""),
            ("encode -x a b", "unknown option \"-x\""),
            ("encode a b --level", "--level needs a value"),
            ("encode a b --level best", "expected fast, default or max"),
            ("encode a b --force=yes", "--force takes no value"),
            ("encode a b --fps 0", "--fps is \"0\""),
            ("encode a b --keyframes -1", "--keyframes is \"-1\""),
            ("encode a b --raw rgba --fps 60", "--raw needs --size"),
            ("encode a b --raw rgba --size 8x8", "--raw needs --fps"),
            ("encode a b --size 8x8", "only for raw frames"),
            ("encode a b --raw rgba --fps 60 --size 8x0", "--size is"),
            ("encode a b --raw rgba --fps 60 --size 1025x8", "--size is"),
            ("encode a b --raw yuv420p --fps 60 --size 8x8", "--raw is"),
            (
                "encode a b --raw rgb555le --fps 60 --size 8x8 --format rgb565",
                "--format cannot differ",
            ),
            ("encode - b", "standard input"),
            ("decode a -", "standard output"),
            ("decode a b --raw rgba --codec h264", "exclude"),
            ("verify a --raw rgba", "only for a comparison"),
            ("verify a -", "standard input"),
            ("verify - - --raw rgba", "only one"),
            ("info a b", "unexpected argument"),
        ] {
            let message = message(line);
            assert!(message.contains(expected), "{line}: {message}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_unicode() {
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(vec![b'a', 0xff]);
        let args = ["info".into(), odd.clone()];
        assert_eq!(parse(&args).unwrap(), Command::Info(odd));
        let odd = OsString::from_vec(vec![b'-', 0xff]);
        assert!(parse(&["info".into(), odd]).is_err());
    }
}
