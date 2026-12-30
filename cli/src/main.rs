// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Command line tool for the video codec `retro_codec`.
#![forbid(unsafe_code)]

mod args;
mod container;
mod decode;
mod encode;
mod failure;
mod ffmpeg;
mod info;
mod input;
mod output;
mod pixels;
mod progress;
mod rate;
mod stored;
mod verify;

use args::Command;
use failure::Failure;
use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(failure) => {
            if !failure.message.is_empty() {
                progress::say(format_args!("error: {}", failure.message));
            }
            ExitCode::from(failure.code)
        }
    }
}

fn run(args: &[OsString]) -> Result<u8, Failure> {
    match args::parse(args)? {
        Command::Print(text) => {
            print(&text)?;
            Ok(0)
        }
        Command::Encode(options) => encode::run(&options),
        Command::Decode(options) => decode::run(&options),
        Command::Info(file) => info::run(&file),
        Command::Verify(options) => verify::run(&options),
    }
}

/// Unlike `println`, does not panic if the reader has closed the pipe.
fn print(text: &str) -> Result<(), Failure> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(failure::stdout)
}
