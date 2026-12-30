// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt::Arguments;
use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(200);

/// Writes a line to the standard error output, and ignores if that is closed.
pub fn say(text: Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "retro-codec: {text}");
}

/// Counts frames, and shows the number if the standard error output is a terminal.
pub struct Progress {
    pub frames: u64,
    visible: bool,
    shown: bool,
    start: Instant,
    last: Instant,
}

impl Progress {
    pub fn new(quiet: bool) -> Self {
        let now = Instant::now();
        Self {
            frames: 0,
            visible: !quiet && std::io::stderr().is_terminal(),
            shown: false,
            start: now,
            last: now,
        }
    }

    pub fn frame(&mut self) {
        self.frames += 1;
        if self.visible && self.last.elapsed() >= INTERVAL {
            self.last = Instant::now();
            self.shown = true;
            let speed = self.frames as f64 / self.start.elapsed().as_secs_f64();
            let mut err = std::io::stderr();
            let _ = write!(err, "\r{} frames, {speed:.0} per second  ", self.frames);
            let _ = err.flush();
        }
    }

    pub fn clear(&mut self) {
        if self.shown {
            let _ = write!(std::io::stderr(), "\r{:50}\r", "");
            self.shown = false;
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.clear();
    }
}
