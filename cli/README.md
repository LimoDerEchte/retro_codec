# retro_codec_cli

The command line tool `retro-codec` stores recordings of retro games losslessly with
the video codec [retro_codec](https://crates.io/crates/retro_codec). It makes small
`.rcv` files from videos or raw frames, turns them back, and checks them.

```text
cargo install retro_codec_cli
```

This needs Rust 1.85 or newer. For video files the programs `ffmpeg` and `ffprobe`,
version 5.1 or newer, have to be in the `PATH`. Raw frames work without them.

## When to use it

It is made for the pictures of consoles with 15 or 16 bit colours, recorded without
scaling, filters or lossy compression, up to 1024x1024 pixels.

- **Only the pictures are stored, not the sound.** The tool says so if the input has
  sound.
- **Players cannot open .rcv files.** Decode them to .mkv or .mp4 first.
- Recordings of video platforms and other lossy videos cannot be stored exactly, and
  the files would be large.

## Examples

```text
retro-codec encode recording.mkv recording.rcv
retro-codec verify recording.rcv recording.mkv
retro-codec info recording.rcv
retro-codec decode recording.rcv back.mkv
```

`info` shows:

```text
Size             240x160
Pixel format     rgb555
3D mode          no
Frame rate       23891/400 (59.7275)
Frames           3584
Duration         60.006 s
Keyframes        30
Bytes per frame  188.9 on average, 6985 at most
Bit rate         90.3 kbit/s
8 bit source     lower bits were zero
Exact            yes
Complete         yes
```

Raw frames go through files or pipes, where `-` is the standard input or output. Each
frame is written as soon as it is encoded or decoded.

```text
emulator | retro-codec encode --raw rgb565le --size 256x224 --fps 60 - game.rcv
retro-codec decode --raw bgra game.rcv - | player
```

Other formats work with an own call of ffmpeg:

```text
retro-codec decode --raw rgb24 game.rcv - |
  ffmpeg -f rawvideo -pixel_format rgb24 -video_size 256x224 -framerate 60 -i - out.webm
```

A file name that begins with `-` needs `--` before it.

## Commands

| Command | Purpose |
|---|---|
| `encode <INPUT> <OUTPUT>` | compress a video or raw frames |
| `decode <INPUT> <OUTPUT>` | write a lossless .mkv or .mp4, or raw frames |
| `info <FILE>` | show the content without decoding the pictures |
| `verify <FILE> [ORIGINAL]` | decode everything, and compare every pixel |

`retro-codec <COMMAND> --help` lists all options. The most important ones:

- `--level fast|default|max`: all levels are lossless. Slower ones make smaller files
  that also need more time to decode.
- `--3d`: smaller files for consoles that draw 3D graphics without texture filters, like
  the Nintendo DS. Needs more time. Versions up to 0.1.2 cannot decode these files.
- `--raw <LAYOUT>`: raw frames without header or gaps as `rgb555le`, `rgb565le`,
  `rgb24`, `rgba` or `bgra`. `encode` also needs `--size` and `--fps`.
- `--fps <RATE>`: `60`, `60000/1001` or `59.7275`, always taken exactly as written.
- `--force`: replace an existing file. Without it nothing is overwritten.

Exit codes: 0 success, 1 error or a difference found, 2 wrong usage, 3 the .rcv file is
incomplete or damaged and only a part could be used. Results of `info` go to the
standard output, all messages to the standard error output.

## What lossless means here

The codec stores 5 bits per channel, or 6 for green. Video files have 8. Emulators fill
the lower bits with zeros or repeat the upper bits there. `encode` finds out which one it
is and stores that, so `decode` and `verify` give back the same 8 bit values.

If the lower bits have content of their own, `encode` stops and names the first pixel.
This happens with

- consoles and emulator palettes with more colours, for example most NES palettes,
- colour correction, filters and scaling,
- lossy videos, and videos in YUV or with more than 8 bit.

`--allow-loss` stores such pictures anyway and drops the lower bits. It also drops
transparency, accepts pixel formats that ffmpeg has to convert, and takes what can be
read from a damaged video or an incomplete last raw frame. The file is marked, and `info`,
`decode` and `verify` tell from which frame on it can differ. For such a file,
`verify --allow-loss` compares only what could be stored.

`--format auto` takes RGB555 if it is exact, otherwise RGB565. It has to start again for
that, so with a pipe the right format has to be given.

Not stored are sound, further streams, time stamps, metadata, the shape of the pixels
and the alpha channel.

**Frame rate**: an .rcv file has one constant rate. A video in which a frame is more than
half a frame away from its regular time is refused. With `--fps` the time stamps are
ignored: every frame is stored exactly once, and the speed may change.

**Decoding to video**: .mkv and .mp4 files are written with ffmpeg as H.264 with
`libx264rgb` and `-qp 0`, which is lossless RGB with 8 bit (`gbrp`, profile High 4:4:4
Predictive). Many players and browsers do not support this profile. `--codec ffv1`
writes FFV1 with `bgr0` instead, for a ffmpeg without x264. ffmpeg and the video
formats may round the frame rate slightly, but no frame is added or dropped.

## Files

The [container](CONTAINER.md) has the packets of the codec, the frame rate and checksums.

- The output gets its name only when it is complete. Until then it is called
  `retro-codec-<number>.part` in the same folder. After an error it is deleted. If the
  program is killed it stays there, and can be used up to its last complete frame.
- `decode` writes all frames before the point where a file is cut off or damaged, and
  ends with the exit code 3. Frames after that point are not recovered.
- The format may change before version 1.0. Keep the originals of recordings that
  matter.

## Measurements

Eight recordings of one minute each, about 3600 frames, in the folder `recordings` of the
[repository](https://github.com/LimoDerEchte/retro_codec). They are lossless H.264 files
with 8 bit RGB. Level default, bytes per frame of the whole .rcv file:

| Recording | Size | Stored as | Exact | Bytes per frame |
|---|---|---|---|---|
| Game Boy platform game 1 | 160x144 | rgb565 | yes | 62.1 |
| Game Boy platform game 2 | 160x144 | rgb565 | yes | 75.0 |
| Game Boy Color adventure game | 160x144 | rgb565 | yes | 41.2 |
| GBA adventure game | 240x160 | rgb555 | yes | 188.9 |
| SNES adventure game | 256x224 | rgb565 | yes | 310.5 |
| NES platform game 1 | 256x240 | rgb555 | no | 49.9 |
| NES platform game 2 | 256x240 | rgb555 | no | 88.5 |
| NES platform game 3 | 256x240 | rgb555 | no | 83.7 |

The five exact files were decoded to .mkv, and the hashes of all frames are those of
the recordings. The three NES recordings are refused without `--allow-loss`. Parts of the
GBA recording were used to tune the codec. The README of the library has measurements
of time and a comparison with other codecs.

## Graphics card

```text
cargo install retro_codec_cli --features gpu
```

With this feature, which needs Rust 1.87, `encode --gpu` uses the graphics card for
pictures from 512x512 pixels. The file is the same. For pictures of consoles it brings
nothing.

## Platforms

Tested on x86-64 Linux with ffmpeg 9.1. The tests of the repository also pass
on Windows and macOS.

## License

Licensed under the [Mozilla Public License, Version 2.0](LICENSE).
