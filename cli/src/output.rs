// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::failure::{self, Failure};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

/// The output file. It gets its final name only when it is complete.
pub struct Output {
    target: Target,
    force: bool,
}

enum Target {
    Stdout,
    /// A device or named pipe, which cannot be replaced.
    Special(PathBuf),
    File {
        temporary: PathBuf,
        path: PathBuf,
        file: Option<File>,
    },
}

impl Output {
    /// `input` must not be the same file.
    pub fn create(path: &OsStr, input: &OsStr, force: bool) -> Result<Self, Failure> {
        if path == "-" {
            if io::stdout().is_terminal() {
                return Err("binary data is not written to a terminal".into());
            }
            return Ok(Self {
                target: Target::Stdout,
                force,
            });
        }
        let mut path = PathBuf::from(path);
        if let Ok(meta) = fs::metadata(&path) {
            if meta.is_dir() {
                return Err(format!("{path:?} is a directory").into());
            }
            if !meta.is_file() {
                return Ok(Self {
                    target: Target::Special(path),
                    force,
                });
            }
            // Replaces the file behind a symbolic link, not the link.
            if let Ok(real) = fs::canonicalize(&path) {
                if input != "-" && fs::canonicalize(input).is_ok_and(|input| input == real) {
                    return Err("input and output are the same file".into());
                }
                if !force {
                    return Err(exists(&path));
                }
                path = real;
            }
        } else if !force && fs::symlink_metadata(&path).is_ok() {
            // A symbolic link without a target.
            return Err(exists(&path));
        }
        let (temporary, file) =
            temporary(&path).map_err(|e| format!("cannot write next to {path:?}: {e}"))?;
        Ok(Self {
            target: Target::File {
                temporary,
                path,
                file: Some(file),
            },
            force,
        })
    }

    /// Whether the output can be discarded and written again.
    pub fn can_restart(&self) -> bool {
        matches!(self.target, Target::File { .. })
    }

    pub fn is_stdout(&self) -> bool {
        matches!(self.target, Target::Stdout)
    }

    /// Where another program has to write to.
    pub fn path(&self) -> Option<&Path> {
        match &self.target {
            Target::Stdout => None,
            Target::Special(path) => Some(path),
            Target::File { temporary, .. } => Some(temporary),
        }
    }

    /// Opens the output for this program.
    pub fn writer(&mut self) -> Result<Box<dyn Write>, Failure> {
        Ok(match &mut self.target {
            Target::Stdout => Box::new(io::stdout().lock()),
            Target::Special(path) => Box::new(
                OpenOptions::new()
                    .write(true)
                    .open(&*path)
                    .map_err(|e| format!("cannot open {path:?}: {e}"))?,
            ),
            Target::File {
                temporary, file, ..
            } => Box::new(match file.take() {
                Some(file) => file,
                None => File::create(&*temporary)
                    .map_err(|e| format!("cannot write {temporary:?}: {e}"))?,
            }),
        })
    }

    pub fn error(&self, error: io::Error) -> Failure {
        match &self.target {
            Target::Stdout => failure::stdout(error),
            Target::Special(path) | Target::File { path, .. } => {
                format!("cannot write {path:?}: {error}").into()
            }
        }
    }

    /// Gives the complete file its name. All writers have to be closed.
    pub fn finish(mut self) -> Result<(), Failure> {
        let force = self.force;
        let Target::File {
            temporary,
            path,
            file,
        } = &mut self.target
        else {
            return Ok(());
        };
        drop(file.take());
        let result = OpenOptions::new()
            .write(true)
            .open(&*temporary)
            .and_then(|f| f.sync_all())
            .and_then(|()| {
                if force {
                    return fs::rename(&*temporary, &*path);
                }
                // A link fails if somebody has created the file in the meantime. Not
                // every file system has links.
                match fs::hard_link(&*temporary, &*path) {
                    Ok(()) => fs::remove_file(&*temporary),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
                    Err(_) if fs::symlink_metadata(&*path).is_ok() => {
                        Err(io::ErrorKind::AlreadyExists.into())
                    }
                    Err(_) => fs::rename(&*temporary, &*path),
                }
            });
        result.map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                exists(path)
            } else {
                format!("cannot write {path:?}: {e}").into()
            }
        })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Target::File {
            temporary, file, ..
        } = &mut self.target
        {
            drop(file.take());
            let _ = fs::remove_file(temporary);
        }
    }
}

fn exists(path: &Path) -> Failure {
    format!("{path:?} exists already. --force replaces it").into()
}

/// Creates a new file in the folder of `path`.
fn temporary(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut number = 0;
    loop {
        let name = format!("retro-codec-{}-{number}.part", std::process::id());
        let temporary = path.with_file_name(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && number < 100 => number += 1,
            result => return result.map(|file| (temporary, file)),
        }
    }
}
