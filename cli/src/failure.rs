// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::io;

pub const ERROR: u8 = 1;
pub const USAGE: u8 = 2;
/// The input was incomplete, but the output contains everything before the damage.
pub const INCOMPLETE: u8 = 3;

/// Ends the program with an exit code and a message.
#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: USAGE,
            message: message.into(),
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            code: ERROR,
            message,
        }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

/// The reader of a pipe may stop at any time, which needs no message.
pub fn stdout(error: io::Error) -> Failure {
    if error.kind() == io::ErrorKind::BrokenPipe {
        String::new().into()
    } else {
        format!("cannot write to the standard output: {error}").into()
    }
}
