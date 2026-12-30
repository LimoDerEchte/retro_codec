// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The .rcv container, described in CONTAINER.md.

use crate::pixels::Fill;
use crate::rate::Rate;
use retro_codec::{MAX_DIMENSION, PixelFormat};
use std::fmt;
use std::io::{self, Read, Write};

const MAGIC: [u8; 8] = *b"\x89RCV\r\n\x1a\n";
const VERSION: u8 = 1;
const HEADER: usize = 28;
/// Far above every packet, so that a damaged length is found early.
const MAX_PACKET: usize = 32 << 20;

const END: u8 = b'E';
const FILL_ZEROS: u8 = b'Z';
const FILL_REPEAT: u8 = b'R';
const REDUCED: u8 = b'L';

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    pub format: PixelFormat,
    pub rate: Rate,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The first bytes are not those of a container.
    Foreign,
    /// The file ends before the end record.
    Truncated,
    Damaged(&'static str),
    Unsupported(String),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Foreign => f.write_str("this is not an .rcv file"),
            Self::Truncated => f.write_str("the file is not complete"),
            Self::Damaged(what) => write!(f, "the file is damaged: {what}"),
            Self::Unsupported(what) => f.write_str(what),
        }
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ c >> 1
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// The CRC-32 of zlib and PNG.
#[derive(Clone, Copy)]
struct Crc(u32);

impl Crc {
    fn new() -> Self {
        Self(!0)
    }

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = CRC_TABLE[usize::from(self.0 as u8 ^ b)] ^ self.0 >> 8;
        }
    }

    fn value(self) -> u32 {
        !self.0
    }
}

pub struct Writer<W> {
    out: W,
    crc: Crc,
    frames: u64,
    size: u64,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W, header: &Header) -> io::Result<Self> {
        let mut h = Vec::with_capacity(HEADER);
        h.extend(MAGIC);
        h.extend([VERSION, format_code(header.format), 0, 0]);
        h.extend((header.width as u16).to_le_bytes());
        h.extend((header.height as u16).to_le_bytes());
        h.extend(header.rate.num().to_le_bytes());
        h.extend(header.rate.den().to_le_bytes());
        let mut crc = Crc::new();
        crc.update(&h);
        h.extend(crc.value().to_le_bytes());
        let mut writer = Self {
            out,
            crc: Crc::new(),
            frames: 0,
            size: 0,
        };
        writer.put(&h)?;
        Ok(writer)
    }

    pub fn packet(&mut self, packet: &[u8]) -> io::Result<()> {
        if packet.is_empty() || packet.len() > MAX_PACKET {
            return Err(io::Error::other("packet does not fit the container"));
        }
        let mut n = packet.len();
        let mut length = [0; 4];
        let mut used = 0;
        while n > 127 {
            length[used] = n as u8 | 0x80;
            n >>= 7;
            used += 1;
        }
        length[used] = n as u8;
        self.put(&length[..=used])?;
        self.put(packet)?;
        self.frames += 1;
        Ok(())
    }

    /// The fill of all following frames.
    pub fn fill(&mut self, fill: Fill) -> io::Result<()> {
        self.put(&match fill {
            Fill::Zeros => [0, FILL_ZEROS],
            Fill::Repeat => [0, FILL_REPEAT],
        })
    }

    /// The following frames can differ from the source.
    pub fn reduced(&mut self) -> io::Result<()> {
        self.put(&[0, REDUCED])
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// Writes the end record. Returns the output and the size of the file.
    pub fn finish(mut self) -> io::Result<(W, u64)> {
        self.put(&[0, END])?;
        self.put(&self.frames.to_le_bytes())?;
        self.put(&self.crc.value().to_le_bytes())?;
        self.out.flush()?;
        Ok((self.out, self.size))
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.crc.update(bytes);
        self.size += bytes.len() as u64;
        self.out.write_all(bytes)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Record<'a> {
    Packet(&'a [u8]),
    Fill(Fill),
    Reduced,
    End,
}

/// Reads records. Nothing of the file is trusted.
pub struct Reader<R> {
    input: R,
    crc: Crc,
    header: Header,
    packet: Vec<u8>,
    frames: u64,
    size: u64,
}

impl<R: Read> Reader<R> {
    pub fn new(mut input: R) -> Result<Self, Error> {
        let mut h = Vec::with_capacity(HEADER);
        input.by_ref().take(HEADER as u64).read_to_end(&mut h)?;
        if h.is_empty() || h[..h.len().min(8)] != MAGIC[..h.len().min(8)] {
            return Err(Error::Foreign);
        }
        if h.len() < HEADER {
            return Err(Error::Truncated);
        }
        let u16_at = |i: usize| usize::from(u16::from_le_bytes([h[i], h[i + 1]]));
        let u32_at = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        if h[8] != VERSION {
            return Err(Error::Unsupported(format!(
                "the file has version {} of the container, this program knows only {VERSION}",
                h[8]
            )));
        }
        let mut crc = Crc::new();
        crc.update(&h[..HEADER - 4]);
        if u32_at(HEADER - 4) != crc.value() {
            return Err(Error::Damaged("the checksum of the header is wrong"));
        }
        let format = match h[9] {
            1 => PixelFormat::Rgb555,
            2 => PixelFormat::Rgb565,
            _ => return Err(Error::Damaged("unknown pixel format")),
        };
        if h[10..12] != [0, 0] {
            return Err(Error::Damaged("reserved bytes are not zero"));
        }
        let (width, height) = (u16_at(12), u16_at(14));
        if ![width, height]
            .iter()
            .all(|n| (1..=MAX_DIMENSION).contains(n))
        {
            return Err(Error::Damaged("wrong picture size"));
        }
        let rate = Rate::new(u32_at(16).into(), u32_at(20).into())
            .ok_or(Error::Damaged("wrong frame rate"))?;
        let mut crc = Crc::new();
        crc.update(&h);
        Ok(Self {
            input,
            crc,
            header: Header {
                width,
                height,
                format,
                rate,
            },
            packet: Vec::new(),
            frames: 0,
            size: HEADER as u64,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Bytes up to the end of the last complete record.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The next record. After `End` or an error there is nothing more to read.
    pub fn next(&mut self) -> Result<Record<'_>, Error> {
        let mut length = 0;
        let mut head = 0;
        loop {
            let byte = self.byte()?;
            length |= usize::from(byte & 0x7f) << (7 * head);
            head += 1;
            if byte & 0x80 == 0 {
                if byte == 0 && head > 1 {
                    return Err(Error::Damaged("wrong packet length"));
                }
                break;
            }
            if head == 4 {
                return Err(Error::Damaged("wrong packet length"));
            }
        }
        if length > MAX_PACKET {
            return Err(Error::Damaged("wrong packet length"));
        }
        if length > 0 {
            self.packet.clear();
            // Memory grows with the data that is really there.
            self.input
                .by_ref()
                .take(length as u64)
                .read_to_end(&mut self.packet)?;
            if self.packet.len() < length {
                return Err(Error::Truncated);
            }
            self.crc.update(&self.packet);
            self.size += (head + length) as u64;
            self.frames += 1;
            return Ok(Record::Packet(&self.packet));
        }
        let record = match self.byte()? {
            FILL_ZEROS => Record::Fill(Fill::Zeros),
            FILL_REPEAT => Record::Fill(Fill::Repeat),
            REDUCED => Record::Reduced,
            END => {
                self.end()?;
                self.size += 12;
                Record::End
            }
            _ => return Err(Error::Damaged("unknown record")),
        };
        self.size += 2;
        Ok(record)
    }

    fn end(&mut self) -> Result<(), Error> {
        let mut frames = [0; 8];
        self.fill_buffer(&mut frames)?;
        self.crc.update(&frames);
        let mut crc = [0; 4];
        self.fill_buffer(&mut crc)?;
        if u32::from_le_bytes(crc) != self.crc.value() {
            return Err(Error::Damaged("the checksum at the end is wrong"));
        }
        if u64::from_le_bytes(frames) != self.frames {
            return Err(Error::Damaged("the number of frames is wrong"));
        }
        let mut rest = Vec::new();
        self.input.by_ref().take(1).read_to_end(&mut rest)?;
        if !rest.is_empty() {
            return Err(Error::Damaged("there is more data after the end"));
        }
        Ok(())
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let mut byte = [0];
        self.fill_buffer(&mut byte)?;
        self.crc.update(&byte);
        Ok(byte[0])
    }

    fn fill_buffer(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
        self.input.read_exact(buffer).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                Error::Truncated
            } else {
                Error::Io(e)
            }
        })
    }
}

fn format_code(format: PixelFormat) -> u8 {
    if format == PixelFormat::Rgb555 { 1 } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER_VALUES: Header = Header {
        width: 240,
        height: 160,
        format: PixelFormat::Rgb565,
        rate: Rate::SIXTY,
    };

    fn packets() -> Vec<Vec<u8>> {
        [1, 127, 128, 16383, 16384, 70000]
            .iter()
            .map(|&n| (0..n).map(|i| (i * 7) as u8).collect())
            .collect()
    }

    fn sample() -> Vec<u8> {
        let mut w = Writer::new(Vec::new(), &HEADER_VALUES).unwrap();
        for (i, p) in packets().iter().enumerate() {
            match i {
                1 => w.fill(Fill::Zeros).unwrap(),
                3 => w.reduced().unwrap(),
                4 => w.fill(Fill::Repeat).unwrap(),
                _ => {}
            }
            w.packet(p).unwrap();
        }
        let (bytes, size) = w.finish().unwrap();
        assert_eq!(bytes.len() as u64, size);
        bytes
    }

    /// Number of packets, and how reading ended.
    fn read(bytes: &[u8]) -> (usize, Result<u64, Error>) {
        let mut r = match Reader::new(bytes) {
            Ok(r) => r,
            Err(e) => return (0, Err(e)),
        };
        let expected = packets();
        let mut n = 0;
        loop {
            match r.next() {
                Ok(Record::Packet(p)) => {
                    if expected.get(n).is_none_or(|e| e != p) {
                        return (n, Err(Error::Damaged("other packet")));
                    }
                    n += 1;
                }
                Ok(Record::End) => return (n, Ok(r.size())),
                Ok(_) => {}
                Err(e) => return (n, Err(e)),
            }
        }
    }

    #[test]
    fn crc_check_value() {
        let mut crc = Crc::new();
        crc.update(b"123456789");
        assert_eq!(crc.value(), 0xcbf4_3926);
    }

    #[test]
    fn documented_bytes() {
        let header = Header {
            rate: Rate::new(23891, 400).unwrap(),
            format: PixelFormat::Rgb555,
            ..HEADER_VALUES
        };
        let mut w = Writer::new(Vec::new(), &header).unwrap();
        w.fill(Fill::Zeros).unwrap();
        w.packet(&[0x41]).unwrap();
        let bytes = w.finish().unwrap().0;
        let text: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let documented: String = include_str!("../CONTAINER.md")
            .split("```text\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap()
            .lines()
            .map(|l| l.split("  ").next().unwrap().to_string() + " ")
            .collect();
        assert_eq!(documented.trim(), text.join(" "));
    }

    #[test]
    fn round_trip() {
        let bytes = sample();
        let mut r = Reader::new(&bytes[..]).unwrap();
        assert_eq!(r.header(), &HEADER_VALUES);
        let mut kinds = String::new();
        loop {
            match r.next().unwrap() {
                Record::Packet(_) => kinds.push('p'),
                Record::Fill(Fill::Zeros) => kinds.push('z'),
                Record::Fill(Fill::Repeat) => kinds.push('r'),
                Record::Reduced => kinds.push('l'),
                Record::End => break,
            }
        }
        assert_eq!(kinds, "pzpplprpp");
        let (n, end) = read(&bytes);
        assert_eq!((n, end.unwrap()), (6, bytes.len() as u64));
    }

    #[test]
    fn every_truncation_keeps_the_complete_packets() {
        let bytes = sample();
        let mut last = 0;
        // Steps of 1 near the start and the end, larger ones inside the big packets.
        let cuts = (0..600).chain((600..bytes.len() - 50).step_by(97));
        for cut in cuts.chain(bytes.len() - 50..bytes.len()) {
            let (n, end) = read(&bytes[..cut]);
            match end {
                Err(Error::Truncated) => {}
                Err(Error::Foreign) => assert_eq!(cut, 0),
                other => panic!("{cut}: {other:?}"),
            }
            assert!(n >= last);
            last = n;
        }
        assert_eq!(last, 6);
    }

    #[test]
    fn every_flipped_bit_is_found() {
        let mut w = Writer::new(Vec::new(), &HEADER_VALUES).unwrap();
        w.fill(Fill::Zeros).unwrap();
        for p in &packets()[..3] {
            w.packet(p).unwrap();
        }
        w.reduced().unwrap();
        let bytes = w.finish().unwrap().0;
        for bit in 0..bytes.len() * 8 {
            let mut bad = bytes.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            assert!(read(&bad).1.is_err(), "bit {bit}");
        }
        assert!(read(&bytes).1.is_ok());
    }

    #[test]
    fn data_after_the_end() {
        let mut bytes = sample();
        bytes.push(0);
        assert!(matches!(read(&bytes).1, Err(Error::Damaged(_))));
    }

    #[test]
    fn header_with_wrong_values() {
        let good = sample();
        // Offset and value, with a checksum that is correct for the wrong value.
        for (at, value) in [(8, 2), (9, 0), (9, 3), (10, 1), (11, 1), (13, 5)] {
            let mut bad = good.clone();
            bad[at] = value;
            assert!(rejected(bad), "{at} {value}");
        }
        for range in [12..14, 14..16, 16..20, 20..24] {
            let mut bad = good.clone();
            bad[range.clone()].fill(0);
            assert!(rejected(bad), "{range:?}");
        }
    }

    fn rejected(mut bytes: Vec<u8>) -> bool {
        let mut crc = Crc::new();
        crc.update(&bytes[..24]);
        bytes[24..28].copy_from_slice(&crc.value().to_le_bytes());
        Reader::new(&bytes[..]).is_err()
    }

    #[test]
    fn wrong_lengths() {
        for tail in [
            &[0x80, 0x00][..],
            &[0x81, 0x80, 0x00],
            &[0xff, 0xff, 0xff, 0xff, 0x01],
            &[0xff, 0xff, 0xff, 0x7f],
            &[0x00, 0x00],
        ] {
            let mut bytes = sample()[..HEADER].to_vec();
            bytes.extend(tail);
            assert!(matches!(read(&bytes).1, Err(Error::Damaged(_))), "{tail:?}");
        }
        // A large length without data does not allocate it.
        let mut bytes = sample()[..HEADER].to_vec();
        bytes.extend([0x80, 0x80, 0x80, 0x10, 1, 2, 3]);
        let mut r = Reader::new(&bytes[..]).unwrap();
        assert!(matches!(r.next(), Err(Error::Truncated)));
        assert!(r.packet.capacity() < 1 << 16);
    }

    #[test]
    fn packets_the_container_cannot_hold() {
        let mut w = Writer::new(Vec::new(), &HEADER_VALUES).unwrap();
        assert!(w.packet(&[]).is_err());
        assert!(w.packet(&vec![0; MAX_PACKET + 1]).is_err());
    }
}
