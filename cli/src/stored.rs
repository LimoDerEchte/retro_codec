// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::container::{self, Header, Reader, Record};
use crate::failure::Failure;
use crate::input;
use crate::pixels::Fill;
use retro_codec::{Decoder, Frame};
use std::ffi::OsStr;
use std::io::{BufReader, Read};

pub type File = Reader<BufReader<Box<dyn Read>>>;

pub fn open(path: &OsStr) -> Result<File, Failure> {
    let file = BufReader::with_capacity(1 << 16, input::open(path)?);
    Reader::new(file).map_err(|e| format!("cannot read {path:?}: {e}").into())
}

/// The pictures of an .rcv file.
pub struct Stored {
    file: File,
    decoder: Decoder,
    pub fill: Fill,
    /// The first frame that can differ from the source.
    pub reduced: Option<u64>,
    pub frames: u64,
}

pub enum Next<'a> {
    Frame(Frame<'a>, Fill),
    End,
    /// Nothing after this point can be used.
    Damaged(String),
}

impl Stored {
    pub fn open(path: &OsStr) -> Result<Self, Failure> {
        let file = open(path)?;
        let header = file.header();
        Ok(Self {
            decoder: Decoder::with_max_size(header.width, header.height),
            file,
            fill: Fill::default(),
            reduced: None,
            frames: 0,
        })
    }

    pub fn header(&self) -> Header {
        *self.file.header()
    }

    pub fn next(&mut self) -> Result<Next<'_>, Failure> {
        let header = *self.file.header();
        loop {
            let packet = match self.file.next() {
                Ok(Record::Packet(packet)) => packet,
                Ok(Record::Fill(fill)) => {
                    self.fill = fill;
                    continue;
                }
                Ok(Record::Reduced) => {
                    self.reduced.get_or_insert(self.frames);
                    continue;
                }
                Ok(Record::End) => return Ok(Next::End),
                Err(container::Error::Io(e)) => {
                    return Err(format!("cannot read the .rcv file: {e}").into());
                }
                Err(e) => return Ok(Next::Damaged(e.to_string())),
            };
            return Ok(match self.decoder.decode(packet) {
                Ok(frame)
                    if (frame.width(), frame.height(), frame.format())
                        == (header.width, header.height, header.format) =>
                {
                    self.frames += 1;
                    Next::Frame(frame, self.fill)
                }
                Ok(_) => Next::Damaged("a picture does not fit the header of the file".into()),
                Err(e) => Next::Damaged(format!("the file is damaged: {e}")),
            });
        }
    }
}
