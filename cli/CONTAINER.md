# The .rcv container

An .rcv file has the packets of one [retro_codec](https://crates.io/crates/retro_codec)
stream, the frame rate, and what is needed to give back 8 bit pixels exactly. The
packets themselves are described in
[FORMAT.md](https://github.com/LimoDerEchte/retro_codec/blob/main/FORMAT.md) of the
library.

The file is written and read from start to end without seeking, so it can go through
a pipe. All numbers are little endian. This is version 1. It can change before 1.0,
then with another version number.

## Header

28 bytes:

| Offset | Bytes | Content |
|---|---|---|
| 0 | 8 | `89 52 43 56 0d 0a 1a 0a`, which is `\x89RCV\r\n\x1a\n` |
| 8 | 1 | version, 1 |
| 9 | 1 | pixel format: 1 RGB555, 2 RGB565 |
| 10 | 2 | reserved, 0 |
| 12 | 2 | width, 1 to 1024 |
| 14 | 2 | height, 1 to 1024 |
| 16 | 4 | frame rate, numerator, at least 1 |
| 20 | 4 | frame rate, denominator, at least 1 |
| 24 | 4 | CRC-32 of bytes 0 to 23 |

The CRC-32 is the one of zlib and PNG. Every keyframe has the size and pixel format of
the header.

Frame `n` is shown at `n * denominator / numerator` seconds. The rate is constant.

## Records

After the header there are records until the end of the file. A record starts with a
length: 7 bits per byte, the lowest first, and the highest bit is set in all bytes but
the last. It has as few bytes as possible, at most 4, and is at most 33554432.

- **Length above 0**: a packet with this number of bytes. Each packet is one frame.
- **Length 0**: one byte follows that says what the record is.

| Byte | Meaning |
|---|---|
| `5a` (`Z`) | 8 bit source: from the next frame on the lower bits are zero |
| `52` (`R`) | 8 bit source: from the next frame on the lower bits repeat the upper bits |
| `4c` (`L`) | from the next frame on the pictures can differ from the source |
| `45` (`E`) | end. 8 bytes with the number of frames and 4 bytes with a CRC-32 follow |

Every other byte is an error.

The CRC-32 at the end covers all bytes before it, from the start of the file. Nothing
follows it.

## Lower bits

If the source had 8 bits per channel, the records `Z` and `R` say how to compute them
from the stored `b` = 5 or 6 bits `v`:

- `Z`: `v << (8 - b)`
- `R`: `v << (8 - b) | v >> (2 * b - 8)`

Without such a record, `R` applies. The writer writes a record only before the first
frame where it matters: all earlier frames have the same 8 bit values with both rules.

## Incomplete files

A file without the end record was not written completely. All packets that are there
completely can be used. A reader has to report that the file is incomplete.

Errors in packets are found by the checks of the packet format, those in the header by
its checksum. The checksum at the end finds the rest, in particular in the records `Z`,
`R` and `L`.

## Example

One frame at 23891/400 frames per second, 240x160, RGB555, source with zeros in the
lower bits. The packet `41` is only a placeholder, not a valid packet.

```text
89 52 43 56 0d 0a 1a 0a  signature
01 01 00 00  version, pixel format, reserved
f0 00 a0 00  240, 160
53 5d 00 00 90 01 00 00  23891, 400
70 fc 51 f4  CRC-32 of the header
00 5a  lower bits are zero
01 41  packet with one byte
00 45  end
01 00 00 00 00 00 00 00  one frame
8c 52 02 80  CRC-32 of the file
```
