// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::Failure;
use crate::run::Job;
use retro_codec::{Level, PixelFormat};
use std::path::PathBuf;

const USAGE: &str = "usage: measure [options] FILE...
  --levels fast,default,max   levels to measure (default: all)
  --modes flat,3d             without and with the 3D mode (default: both)
  --format 555|565            pixel format of the codec (default: 555)
  --crop W:H:X:Y              use only this part of the picture
  --keyframes N               distance between keyframes (default: 120)
  --frames N                  stop after N frames
  --threads N                 measurements at the same time (default: all cores)
  --alone                     one measurement at a time, for times worth quoting
  --async                     use the types that work in the background of tokio
  --write FILE                store the sizes in FILE
  --check FILE                compare the sizes with FILE, fail if one differs";

pub struct Options {
    pub threads: usize,
    pub write: Option<PathBuf>,
    pub check: Option<PathBuf>,
    levels: Vec<Level>,
    modes: Vec<bool>,
    format: PixelFormat,
    crop: Option<[usize; 4]>,
    keyframes: u32,
    frames: usize,
    background: bool,
    files: Vec<PathBuf>,
}

impl Options {
    pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, Failure> {
        let mut o = Self {
            threads: std::thread::available_parallelism()?.get(),
            write: None,
            check: None,
            levels: vec![Level::Fast, Level::Default, Level::Max],
            modes: vec![false, true],
            format: PixelFormat::Rgb555,
            crop: None,
            keyframes: 120,
            frames: usize::MAX,
            background: false,
            files: Vec::new(),
        };
        while let Some(arg) = args.next() {
            if arg == "--alone" {
                o.threads = 1;
                continue;
            }
            if arg == "--async" {
                o.background = true;
                continue;
            }
            if !arg.starts_with("--") {
                o.files.push(arg.into());
                continue;
            }
            let value = args.next().ok_or(USAGE)?;
            match arg.as_str() {
                "--levels" => o.levels = value.split(',').map(level).collect::<Result<_, _>>()?,
                "--modes" => o.modes = value.split(',').map(mode).collect::<Result<_, _>>()?,
                "--format" => {
                    o.format = match value.as_str() {
                        "555" => PixelFormat::Rgb555,
                        "565" => PixelFormat::Rgb565,
                        _ => return Err(USAGE.into()),
                    }
                }
                "--crop" => {
                    let parts = value
                        .split(':')
                        .map(str::parse)
                        .collect::<Result<Vec<_>, _>>()?;
                    o.crop = Some(parts.try_into().map_err(|_| USAGE)?);
                }
                "--keyframes" => o.keyframes = value.parse()?,
                "--frames" => o.frames = value.parse()?,
                "--threads" => o.threads = value.parse::<usize>()?.max(1),
                "--write" => o.write = Some(value.into()),
                "--check" => o.check = Some(value.into()),
                _ => return Err(USAGE.into()),
            }
        }
        if o.files.is_empty() {
            Err(USAGE.into())
        } else {
            Ok(o)
        }
    }

    pub fn jobs(&self) -> Result<Vec<Job>, Failure> {
        let mut jobs = Vec::new();
        for file in &self.files {
            for &level in &self.levels {
                for &enable_3d in &self.modes {
                    jobs.push(Job {
                        index: jobs.len(),
                        file: file.clone(),
                        level,
                        enable_3d,
                        format: self.format,
                        crop: self.crop,
                        keyframes: self.keyframes,
                        frames: self.frames,
                        background: self.background,
                    });
                }
            }
        }
        Ok(jobs)
    }
}

fn level(name: &str) -> Result<Level, Failure> {
    match name {
        "fast" => Ok(Level::Fast),
        "default" => Ok(Level::Default),
        "max" => Ok(Level::Max),
        _ => Err(USAGE.into()),
    }
}

fn mode(name: &str) -> Result<bool, Failure> {
    match name {
        "flat" => Ok(false),
        "3d" => Ok(true),
        _ => Err(USAGE.into()),
    }
}
