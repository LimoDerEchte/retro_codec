// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Encodes and decodes files with raw 16 bit pixels.
//!
//! ```text
//! cargo run --release --example raw_file -- encode 240 160 in.raw out.rc --level max
//! cargo run --release --example raw_file -- decode out.rc back.raw
//! ```
//!
//! The raw file contains frames without header or gaps, two bytes per pixel,
//! little endian. With `rgb555` the highest bit is not kept. The encoded file contains each packet with its length in
//! front (32 bit, little endian). This container belongs to the example and is
//! not part of the RetroCodec format.

use retro_codec::{Config, Decoder, Encoder, Level, PixelFormat};
use std::error::Error;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "usage:
  raw_file encode <width> <height> <input> <output> [options]
  raw_file decode <input> <output>

options:
  --level fast|default|max    default: default
  --format rgb555|rgb565      default: rgb555
  --keyframes <interval>      default: 120, 0 for only the first frame";

/// More than any packet can need.
const MAX_PACKET: usize = 16 << 20;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["encode", width, height, input, output, ref options @ ..] => {
            parse(width, height, options).and_then(|config| encode(config, input, output))
        }
        ["decode", input, output] => decode(input, output),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn parse(width: &str, height: &str, options: &[&str]) -> Result<Config, Box<dyn Error>> {
    let mut config = Config::new(width.parse()?, height.parse()?);
    for option in options.chunks(2) {
        config = match option {
            ["--level", "fast"] => config.level(Level::Fast),
            ["--level", "default"] => config.level(Level::Default),
            ["--level", "max"] => config.level(Level::Max),
            ["--format", "rgb555"] => config.format(PixelFormat::Rgb555),
            ["--format", "rgb565"] => config.format(PixelFormat::Rgb565),
            ["--keyframes", n] => config.keyframe_interval(n.parse()?),
            _ => return Err(format!("unknown option {}\n{USAGE}", option.join(" ")).into()),
        };
    }
    Ok(config)
}

/// Fills the buffer. Returns false if the file ends before its first byte.
fn read_block(file: &mut impl Read, buffer: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn encode(config: Config, input: &str, output: &str) -> Result<(), Box<dyn Error>> {
    let mut encoder = Encoder::new(config)?;
    let mut input = BufReader::new(File::open(input)?);
    let mut output = BufWriter::new(File::create(output)?);
    let mut bytes = vec![0; config.width * config.height * 2];
    let mut pixels = vec![0; config.width * config.height];
    let (mut frames, mut size) = (0u64, 0u64);
    while read_block(&mut input, &mut bytes)? {
        for (p, b) in pixels.iter_mut().zip(bytes.chunks_exact(2)) {
            *p = u16::from_le_bytes([b[0], b[1]]);
        }
        let packet = encoder.encode(&pixels)?;
        output.write_all(&(packet.len() as u32).to_le_bytes())?;
        output.write_all(packet)?;
        frames += 1;
        size += packet.len() as u64;
    }
    output.flush()?;
    println!("{frames} frames, {size} bytes in packets");
    Ok(())
}

fn decode(input: &str, output: &str) -> Result<(), Box<dyn Error>> {
    let mut decoder = Decoder::new();
    let mut input = BufReader::new(File::open(input)?);
    let mut output = BufWriter::new(File::create(output)?);
    let mut length = [0; 4];
    let mut packet = Vec::new();
    let mut frames = 0u64;
    while read_block(&mut input, &mut length)? {
        let length = u32::from_le_bytes(length) as usize;
        if length > MAX_PACKET {
            return Err("this is not a file of this example".into());
        }
        packet.resize(length, 0);
        input.read_exact(&mut packet)?;
        let frame = decoder.decode(&packet)?;
        for p in frame.rows().flatten() {
            output.write_all(&p.to_le_bytes())?;
        }
        frames += 1;
    }
    output.flush()?;
    println!("{frames} frames");
    Ok(())
}
