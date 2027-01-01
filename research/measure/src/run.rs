// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::Failure;
use crate::clip::Clip;
use retro_codec::layout::Packed16;
use retro_codec::{
    AsyncDecoder, AsyncEncoder, Config, Decoder, Encoder, Error, Level, PixelFormat, convert,
};
use std::path::PathBuf;
use std::time::Instant;
use tokio::runtime::Runtime;

/// One recording with one setting.
pub struct Job {
    pub index: usize,
    pub file: PathBuf,
    pub level: Level,
    pub enable_3d: bool,
    pub format: PixelFormat,
    pub crop: Option<[usize; 4]>,
    pub keyframes: u32,
    pub frames: usize,
    /// Measures the types that work in the background.
    pub background: bool,
}

enum Codec {
    Direct(Box<Encoder>, Box<Decoder>),
    Background(AsyncEncoder, AsyncDecoder<Packed16>, Runtime),
}

pub struct Outcome {
    pub bytes: u64,
    rate: f64,
    sizes: Vec<f64>,
    encode: Vec<f64>,
    decode: Vec<f64>,
}

impl Job {
    pub fn name(&self) -> String {
        let file = self.file.file_stem().unwrap_or_default().to_string_lossy();
        let mode = if self.enable_3d { "3d" } else { "flat" };
        format!(
            "{file} {} {mode}",
            format!("{:?}", self.level).to_lowercase()
        )
    }

    pub fn run(&self) -> Result<Outcome, Failure> {
        let mut clip = Clip::open(&self.file, self.crop)?;
        let mut config = Config::new(clip.width, clip.height)
            .level(self.level)
            .format(self.format)
            .keyframe_interval(self.keyframes);
        config.enable_3d = self.enable_3d;
        let mut codec = Codec::new(config, self.background)?;
        let mut pixels = vec![0; clip.width * clip.height];
        let (mut sizes, mut encode, mut decode) = (Vec::new(), Vec::new(), Vec::new());
        while sizes.len() < self.frames {
            let Some(rgba) = clip.next()? else { break };
            convert::from_rgba8(self.format, rgba, &mut pixels)?;
            let start = Instant::now();
            let packet = codec.encode(&pixels)?;
            encode.push(start.elapsed().as_secs_f64() * 1e3);
            sizes.push(packet.len() as f64);
            let (equal, time) = codec.decode(packet, &pixels)?;
            decode.push(time);
            if !equal {
                return Err(format!("frame {} came back changed", sizes.len() - 1).into());
            }
        }
        if sizes.is_empty() {
            return Err("the recording has no frames".into());
        }
        let bytes = sizes.iter().sum::<f64>() as u64;
        for values in [&mut sizes, &mut encode, &mut decode] {
            values.sort_unstable_by(f64::total_cmp);
        }
        Ok(Outcome {
            bytes,
            rate: clip.rate,
            sizes,
            encode,
            decode,
        })
    }
}

impl Codec {
    fn new(config: Config, background: bool) -> Result<Self, Failure> {
        let (encoder, decoder) = (Encoder::new(config)?, Decoder::new());
        if !background {
            return Ok(Self::Direct(encoder.into(), decoder.into()));
        }
        let layout = match config.format {
            PixelFormat::Rgb565 => Packed16::Rgb565,
            _ => Packed16::Xrgb1555,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread().build()?;
        let encoder = AsyncEncoder::new(encoder, runtime.handle());
        let decoder = AsyncDecoder::new(decoder, layout, runtime.handle());
        Ok(Self::Background(encoder, decoder, runtime))
    }

    fn encode(&mut self, pixels: &[u16]) -> Result<Vec<u8>, Failure> {
        match self {
            Self::Direct(encoder, _) => Ok(encoder.encode(pixels)?.to_vec()),
            Self::Background(encoder, _, runtime) => {
                encoder.submit(pixels)?;
                Ok(runtime.block_on(encoder.next()).ok_or(Error::Stopped)?)
            }
        }
    }

    /// Returns whether the picture is `expected`, and the time in ms without that check.
    fn decode(&mut self, packet: Vec<u8>, expected: &[u16]) -> Result<(bool, f64), Failure> {
        let start = Instant::now();
        let time = || start.elapsed().as_secs_f64() * 1e3;
        match self {
            Self::Direct(_, decoder) => {
                let frame = decoder.decode(&packet)?;
                let time = time();
                Ok((frame.rows().flatten().eq(expected), time))
            }
            Self::Background(_, decoder, runtime) => {
                decoder.submit(packet)?;
                let frame = runtime.block_on(decoder.next()).ok_or(Error::Stopped)??;
                let time = time();
                Ok((frame.data == expected, time))
            }
        }
    }
}

impl Outcome {
    pub fn line(&self, name: &str) -> String {
        let (size, size99) = summary(&self.sizes);
        let (encode, encode99) = summary(&self.encode);
        let (decode, decode99) = summary(&self.decode);
        format!(
            "{name:<40} {size:>8.1} B/frame {:>6.2} Mbit/s p99 {size99:>6} max {:>6} | \
             encode {encode:>6.2} p99 {encode99:>6.2} | decode {decode:>6.2} p99 {decode99:>6.2} ms",
            size * 8.0 * self.rate / 1e6,
            self.sizes[self.sizes.len() - 1],
        )
    }
}

/// Average and p99 of sorted values.
fn summary(sorted: &[f64]) -> (f64, f64) {
    let average = sorted.iter().sum::<f64>() / sorted.len() as f64;
    (
        average,
        sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)],
    )
}
