# retro_codec

RetroCodec is a lossless video codec for the frames of retro game consoles. It
works directly on the 16 bit pixels (RGB555 or RGB565) that such consoles and
their emulators produce.

- **Lossless**: every pixel comes back unchanged.
- **No added latency**: one frame in, one packet out. There is no lookahead, no
  frame reordering and no buffering.
- **Small and portable**: no dependencies, no unsafe code, `no_std` with `alloc`.
  The packets are the same on every platform.

## When to use it

It is made for pixel art: few colours, tiles, sprites, scrolling, and pictures of
up to about 320x240 pixels. Typical uses are streaming an emulator over a
network, and recording game sessions or replays.

It is the wrong choice for

- camera video, 3D rendered pictures, or pictures after a filter, scaler or blur.
  They have to be reduced to 15 or 16 bit first and will be large.
- more than 1024x1024 pixels.
- bandwidth limits that must never be exceeded. The packet size depends on the
  picture, and there is no lossy fallback.
- players and tools that expect a common format. Only this crate reads it.

## Quick start

```toml
[dependencies]
retro_codec = "0.1"
```

```rust
use retro_codec::{Config, Decoder, Encoder, Level, PixelFormat};

fn main() -> Result<(), retro_codec::Error> {
    let config = Config::new(240, 160)
        .format(PixelFormat::Rgb555)
        .level(Level::Default)
        .keyframe_interval(120);
    let mut encoder = Encoder::new(config)?;
    let mut decoder = Decoder::new();
    let mut screen = vec![0u16; 240 * 160];

    for i in 0..3 {
        let picture = vec![i * 0x0421; 240 * 160];
        let packet = encoder.encode(&picture)?;

        let frame = decoder.decode(packet)?;
        assert_eq!((frame.width(), frame.height()), (240, 160));
        frame.copy_to(&mut screen, 240)?;
        assert_eq!(screen, picture);
    }
    Ok(())
}
```

`encode_with_stride` takes buffers with gaps between the rows. The packet does not
contain its own length, so a file or a byte stream needs a container that keeps
the packet boundaries.

There are two examples:

```text
cargo run --release --example round_trip
cargo run --release --example raw_file -- encode 240 160 in.raw out.rc --level max
```

## Levels

All levels are lossless. The decoder does the same modelling work as the encoder,
so the level also decides the cost of decoding.

| Level | Reference pictures | Method | Encoder memory | Decoder memory |
|---|---|---|---|---|
| `Fast` | 1 | one context table | 1.3 MB | 1.0 MB |
| `Default` | 4 | three context tables | 3.1 MB | 2.8 MB |
| `Max` | 16 | four context tables, mixed | 4.5 MB | 4.2 MB |

Memory is for 240x160 pixels.

## Measurements

One recording: a 5 minute clip of a GBA action adventure game, 240x160 pixels,
17919 frames, 59.73 frames per second, a keyframe every 120 frames. Times are for
one core of a Ryzen 7 8845HS in ms per frame, compiled for `x86-64-v3`. All
codecs ran in the same test program.

| Codec | Lossless | Bytes per frame | Encode | Decode |
|---|---|---|---|---|
| RetroCodec Max | yes | 144 | 0.39 | 0.27 |
| RetroCodec Default | yes | 178 | 0.17 | 0.11 |
| RetroCodec Fast | yes | 217 | 0.12 | 0.07 |
| ZMBV | yes | 863 | 1.86 | 0.01 |
| x264 veryfast, lossless, 5 bit RGB planes | yes | 1679 | 0.34 | 0.10 |
| libaom realtime, cpu-used 6, 4:4:4 lossless | yes | 2824 | 2.58 | 0.20 |
| WebP lossless, method 0 | yes | 7811 | 0.81 | 0.19 |
| FFV1, keyframe every 120 frames | yes | 17147 | 1.30 | 1.76 |
| x264 veryfast, 4:4:4, crf 23 | **no** | 681 | 0.26 | 0.07 |

Slowest 1 % of the frames, and keyframes:

| Level | Encode p99 | Decode p99 | Average keyframe | Bytes per frame with only one keyframe |
|---|---|---|---|---|
| `Fast` | 0.75 ms | 0.70 ms | 4.6 KB | not measured |
| `Default` | 1.07 ms | 1.08 ms | 4.1 KB | 140 |
| `Max` | 3.09 ms | 3.14 ms | 3.6 KB | 111 |

How far these numbers can be trusted:

- **Parts of this clip were used to tune the codec.** The other codecs did not
  have this advantage.
- It is a single game. Other games and other consoles have not been tested. Games
  with noisy pictures, 3D graphics or video sequences will need more.
- The other codecs are made for other or more general material. x264 and libaom
  have slower settings that give smaller files.
- The worst case is far away from these numbers: a frame of random noise with
  240x160 pixels takes about 72 KB and many times longer to encode and decode.
- Times depend on the compiler, the target and the load of the machine.

`cargo bench` measures synthetic pictures. They allow comparing machines, but say
nothing about the size of real recordings.

## Network use

A packet depends on all packets since the last keyframe. If one is missing, the
decoder notices this and returns an error instead of a wrong picture. The
sequence number shows most losses, and a 16 bit checksum that includes the
history covers the rest.

The simplest reliable scheme:

```rust
use retro_codec::{Config, Decoder, Encoder, Error};

fn main() -> Result<(), Error> {
    // Keyframes only on request.
    let mut encoder = Encoder::new(Config::new(8, 8).keyframe_interval(0))?;
    let mut decoder = Decoder::with_max_size(320, 240);
    let mut shown = 0;

    for number in 0..20 {
        let packet = encoder.encode(&[number; 64])?;
        if number == 7 {
            continue; // lost on the way
        }
        match decoder.decode(packet) {
            Ok(_frame) => shown += 1,
            // Keep the old picture on screen. In a real application this
            // request goes back to the sender over the network.
            Err(_) => encoder.request_keyframe(),
        }
    }
    assert_eq!(shown, 18);
    Ok(())
}
```

What the application has to do:

- **Drop late and repeated packets.** Give each packet a number and ignore it if
  it is not newer than the last one. The decoder accepts every intact keyframe,
  also an old one.
- **Wait for order if the network reorders.** A packet that comes too early gives
  an error, but does not harm the decoder. It can be passed in again after the
  missing one has arrived.
- **Split large packets.** Most packets fit into one UDP datagram, keyframes
  usually do not.
- **Limit requests.** Until the keyframe arrives, every packet gives an error. One
  request per round trip is enough.
- **Handle a lost request or feedback channel.** Without a way back, use a
  `keyframe_interval` that fits the acceptable freeze time.
- **Encrypt or sign if needed.** The checksum finds transmission errors, not
  manipulation. Hostile packets can produce wrong pictures, but no panics.
  Memory is bounded by the picture size: 43 MB for 1024x1024 on level Max.
  `Decoder::with_max_size` sets a lower limit.

After `Error::Corrupt` the decoder needs a keyframe. All other errors leave it
unchanged.

## Pixel formats

The codec stores `Rgb555` and `Rgb565`. The module `convert` handles these layouts:

| Layout | To the codec | From the codec |
|---|---|---|
| 8 bit RGBA, BGRA, XRGB8888 | loses the lower 3 bits per channel, 2 for green with `Rgb565` | no loss |
| 0RGB1555 | no loss | no loss from `Rgb555`; `Rgb565` loses 1 bit of green |
| RGB565 | no conversion needed | no conversion needed |

XRGB8888, RGB565 and 0RGB1555 are the three formats of libretro cores. If a core
delivers XRGB8888 for a console with 15 bit colours, the lower bits usually carry
no information and nothing visible is lost. This is not the case if the core
applies a colour correction, or for consoles with more colours.

The conversion to 8 bit repeats the upper bits in the lower ones, so white becomes
255. The console pixels are always exact, but the 8 bit values can differ from
those of an emulator that fills the lower bits in another way.

## Platforms

The crate is plain Rust with integer arithmetic. The tests compare hashes of
packets, so `cargo test` proves that a platform writes the same bytes.

- Tests passed: x86-64 and 32 bit x86 Linux, and big endian s390x in Miri
  (small pictures only)
- Compiles: AArch64 Linux, macOS and Android, x86-64 Windows, WebAssembly, and
  Cortex-M4F without operating system

The minimum supported Rust version is 1.85.

## Format

[FORMAT.md](FORMAT.md) describes the bitstream completely. Releases before 1.0
may change the bitstream. The version number in every keyframe then changes too,
and decoders reject versions they do not know.

## License

Licensed under the [Mozilla Public License, Version 2.0](LICENSE).

You can use this crate in projects with any license, including closed ones. If you
distribute changed versions of its files, the source code of those files has to
stay available under the MPL-2.0.
