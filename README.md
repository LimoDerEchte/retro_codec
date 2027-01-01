# retro_codec

RetroCodec is a lossless video codec for the frames of retro game consoles. It
stores the 16 bit pixels (RGB555 or RGB565) that such consoles produce, and reads and
writes RGBA, XRGB8888 and [other colour formats](#pixel-formats) directly.

On crates.io: the library [retro_codec](https://crates.io/crates/retro_codec) and the
command line tool [retro_codec_cli](https://crates.io/crates/retro_codec_cli).

- **Lossless for RGB555 and RGB565**: every such pixel comes back unchanged. Sources with
  more colours are reduced to one of these formats first.
- **No added latency**: one frame in, one packet out. There is no lookahead, no
  frame reordering and no buffering.
- **Small and portable**: no dependencies by default, no unsafe code, `no_std`
  with `alloc`.
  The packets are the same on every platform.

## When to use it

It is made for pixel art: few colours, tiles, sprites, scrolling, and pictures of
up to about 320x240 pixels. Typical uses are streaming an emulator over a
network, and recording game sessions or replays.

It is the wrong choice for

- camera video, 3D rendered pictures, or pictures after a filter, scaler or blur.
  They have to be reduced to 15 or 16 bit first and will be large. For 3D graphics
  without such filters there is the [3D mode](#3d-mode).
- more than 1024x1024 pixels.
- bandwidth limits that must never be exceeded. The packet size depends on the
  picture, and there is no lossy fallback.
- players and tools that expect a common format. Only this crate reads it.

## Quick start

```toml
[dependencies]
retro_codec = "0.3"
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

`encode_with_stride` takes buffers with gaps between the rows. `encode_from` and
`Frame::write_to` take other colour formats, see [Pixel formats](#pixel-formats).
`Frame::changes` lists the areas that differ from the previous picture, so that only
these have to be copied to a texture.

The packet does not contain its own length, so a file or a byte stream needs a
container that keeps the packet boundaries.

There are two examples. In a clone of the repository:

```text
cargo run --release --example round_trip
cargo run --release --example raw_file -- encode 240 160 in.raw out.rc --level max
```

What the crate leaves to the application: sound, timestamps, packet numbers,
splitting of packets and file formats.

`Encoder` and `Decoder` can be moved to and shared between threads. The size of
the pictures is fixed for an `Encoder`; make a new one if it changes. A `Decoder`
follows the stream at the next keyframe. One encoder can serve several receivers
if all of them get every packet; request a keyframe when one joins.

## In the background

With the optional feature `async`, `AsyncEncoder` and `AsyncDecoder` do the work on
threads of a [tokio](https://tokio.rs) runtime. You submit frames or packets, and
retrieve the results in the same order. **This is the recommended way for the
[3D mode](#3d-mode)**, where they do both halves of a picture at the same time, and for
programs that use tokio anyway. Without the 3D mode a direct call is usually fast enough.

```toml
[dependencies]
retro_codec = { version = "0.3", features = ["async"] }
tokio = { version = "1", features = ["rt-multi-thread"] }
```

```rust,ignore,standalone_crate
use retro_codec::layout::{Bytes, Packed32};
use retro_codec::{AsyncDecoder, AsyncEncoder, Config, Decoder, Encoder, Error};

fn main() -> Result<(), Error> {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let encoder = Encoder::new(Config::new(240, 160))?;
    let encoder = AsyncEncoder::new(encoder, runtime.handle());
    let decoder = AsyncDecoder::new(Decoder::new(), Bytes::Rgba, runtime.handle());

    let screen = vec![0x00ff_8000_u32; 240 * 160];
    encoder.submit_from(Packed32::Xrgb8888, &screen, 240)?;

    runtime.block_on(async {
        while let Some(packet) = encoder.next().await {
            decoder.submit(packet)?;
            let frame = decoder.next().await.unwrap()?;
            assert_eq!(frame.data.len(), 240 * 160 * 4);
            if encoder.pending() == 0 {
                break;
            }
        }
        Ok(())
    })
}
```

- `submit` only copies the frame and never waits for the codec. It does not have to be
  called from the runtime.
- `next().await` waits for a result. `retrieve()` returns `None` if there is none yet,
  for programs that ask regularly. Ask also when nothing new was submitted, otherwise
  the last packet before a still picture stays there.
- Every frame gives one packet, and every packet one picture or one error.
- There is no limit for waiting frames. If `pending()` grows, leave out frames before
  `submit`, never packets.
- A frame took 0.05 to 0.2 ms longer than with a direct call.
- When the runtime is shut down, `next()` returns `None` and `submit` an error.
- The feature needs `std` and the crate `tokio` with its features `rt` and `sync`. In
  WebAssembly tokio has no threads for this.

## 3D mode

The optional feature `3d` adds a mode for consoles that draw 3D graphics without texture
filters, like the Nintendo DS. There, parts of the picture move, but hardly any block
stays exactly the same. The mode also uses motions that are only almost right, and codes
new colours better. It works with all levels, and like without it every RGB555 or RGB565
pixel comes back unchanged.

```toml
[dependencies]
retro_codec = { version = "0.3", features = ["3d"] }
```

```rust,ignore,standalone_crate
use retro_codec::{Config, Decoder, Encoder, Level, PixelFormat};

fn main() -> Result<(), retro_codec::Error> {
    let config = Config::new(256, 192)
        .format(PixelFormat::Rgb565)
        .level(Level::Fast)
        .enable_3d();
    let mut encoder = Encoder::new(config)?;
    let packet = encoder.encode(&[0; 256 * 192])?;
    Decoder::new().decode(packet)?;
    Ok(())
}
```

- The decoder needs the feature too, but no setting. Without the feature it rejects the
  keyframes with `Error::InvalidHeader`.
- Without `enable_3d()` the packets are the same as without the feature.
- **Use `AsyncEncoder` and `AsyncDecoder`** from the feature `async` if time matters. From
  a height of 64 pixels the upper and the lower half are coded independently, and these two
  do them on two threads. `Encoder` and `Decoder` write and read the same packets, one half
  after the other.
- The packets have a new version since 0.3. This version still decodes those of 0.2, but
  0.2 cannot decode these. Update the receiving side first, or both together.
- Use the mode only for 3D graphics. Recordings of eight 2D games were between 4 % smaller
  and 18 % larger than with the 3D mode of 0.2, because the halves do not share anything.
- Use one encoder per screen. The second screen often stands still and then needs almost
  nothing.
- `Level::Fast` is the best choice for streaming. In five of the six recordings below its
  packets are smaller than those of `Level::Default` without the mode.
- The Nintendo DS itself has 6 bits per colour channel. The reduction to RGB565 cuts off
  the lowest bit of red and blue, so its pictures are not always stored exactly.

One minute each of the 3D screen of Nintendo DS games, 256x192 pixels, 3600 frames,
RGB565, a keyframe every 120 frames. Bytes per frame without and with the 3D mode. Parts
of these recordings were used to develop the mode:

| Recording | Fast | Default | Max |
|---|---|---|---|
| Adventure game, 3D | 4011, 2816 | 3368, 2527 | 2952, 2360 |
| Action game, 3D | 7809, 5301 | 7254, 5061 | 6521, 4874 |
| Racing game, 3D | 10396, 8059 | 9846, 7746 | 8901, 7515 |
| Tactics game, 2D | 1661, 1351 | 1538, 1297 | 1300, 1229 |
| Platform game, 2D with 3D figures | 1213, 1004 | 1065, 920 | 933, 857 |
| Role-playing game, 3D seen from above | 665, 616 | 537, 513 | 454, 452 |

Average and p99 time in ms per frame with the 3D mode, `AsyncEncoder` and `AsyncDecoder`, on
a laptop with a Ryzen 7 8845HS that saved power. `Encoder` and `Decoder` take 1.5
to 1.8 times as long:

| Recording | Fast: encode | decode | Default: encode | decode | Max: encode | decode |
|---|---|---|---|---|---|---|
| Action game, 3D | 2.8, 11 | 2.4, 10 | 3.8, 13 | 3.4, 13 | 6.8, 24 | 6.1, 23 |
| Racing game, 3D | 4.4, 11 | 3.5, 9.9 | 6.4, 16 | 5.5, 15 | 11, 26 | 9.6, 24 |
| Platform game, 2D with 3D figures | 1.6, 6.5 | 0.9, 5.4 | 2.4, 9.1 | 1.5, 8.4 | 3.5, 14 | 2.4, 14 |

**A frame at 60 frames per second has 16.7 ms.** Pictures in which everything changes can
take longer on levels Default and Max, and with `Encoder` and `Decoder` also on level Fast.
Pictures larger than these can take longer on every level. Without the 3D mode, the p99 of level Fast was about 6 ms or less in these three recordings.

The mode needs more memory, because each half has its own tables: 7, 18 and 25 MB for the
encoder and 6, 17 and 24 MB for the decoder on levels Fast, Default and Max at 256x192
pixels.

## Command line tool

The separate crate [retro_codec_cli](https://crates.io/crates/retro_codec_cli) installs
the program `retro-codec`. It converts video files and raw frames to files with this
codec and back, and compares them with the original. Its source and
[documentation](https://github.com/LimoDerEchte/retro_codec/tree/main/cli) are in the
folder `cli` of the repository.

```text
cargo install retro_codec_cli
retro-codec encode recording.mkv recording.rcv
```

## Levels

All levels are lossless. The decoder does the same modelling work as the encoder,
so the level also decides the cost of decoding.

| Level | Reference pictures | Method | Encoder memory | Decoder memory |
|---|---|---|---|---|
| `Fast` | 1 | one context table | 1.6 MB | 1.0 MB |
| `Default` | 4 | three context tables | 3.4 MB | 2.8 MB |
| `Max` | 16 | four context tables, mixed | 4.9 MB | 4.2 MB |

Memory is for 240x160 pixels and typical pictures. For pictures that compress badly
the encoder needs some 100 KB more.

## Measurements

All times are for one core of a Ryzen 7 8845HS under Linux. The same measurement can
differ by up to 20 % between two days, so compare only times from the same table.

Sizes are those of version 0.1.1, and 0.2.0 and 0.3.0 make the same packets. The times were
measured with 0.1.0. Versions 0.1.0 and 0.1.1 were then compared in turns with five
recordings: 0.1.1 needs up to 8 % more time to encode on level Fast and up to 5 % on the
others, and the same time to decode.

### Comparison with other codecs

One recording: a 5 minute clip of a GBA action adventure game, 240x160 pixels,
17919 frames, 59.73 frames per second, a keyframe every 120 frames. Times are in
ms per frame and averages of two passes over the whole recording. RetroCodec was
compiled for `x86-64-v3`. All codecs were measured one after the other in the same way.

| Codec | Lossless | Bytes per frame | Encode | Decode |
|---|---|---|---|---|
| RetroCodec Max | yes | 142 | 0.46 | 0.32 |
| RetroCodec Default | yes | 175 | 0.20 | 0.12 |
| RetroCodec Fast | yes | 210 | 0.13 | 0.08 |
| ZMBV | yes | 863 | 2.57 | 0.02 |
| x264 veryfast, lossless, 5 bit RGB planes | yes | 1679 | 0.38 | 0.12 |
| libaom realtime, cpu-used 6, 4:4:4 lossless | yes | 2824 | 3.10 | 0.26 |
| WebP lossless, method 0 | yes | 7811 | 0.86 | 0.21 |
| FFV1, keyframe every 120 frames | yes | 17147 | 1.36 | 1.83 |
| x264 veryfast, 4:4:4, crf 23 | **no** | 681 | 0.30 | 0.07 |

Slowest 1 % of the frames, and keyframes:

| Level | Encode p99 | Decode p99 | Average keyframe | Bytes per frame with only one keyframe |
|---|---|---|---|---|
| `Fast` | 0.89 ms | 0.67 ms | 4.6 KB | 172 |
| `Default` | 1.24 ms | 1.11 ms | 4.1 KB | 136 |
| `Max` | 3.79 ms | 3.67 ms | 3.6 KB | 109 |

How far these numbers can be trusted:

- **Parts of this recording were used to tune the codec.** The other codecs did
  not have this advantage.
- It is a single game. The next section shows other games, but no other codecs.
- The other codecs are made for other or more general material. x264 and libaom
  have slower settings that give smaller files.
- Compiled for the default `x86-64` target, RetroCodec took 0.13, 0.19 and
  0.44 ms to encode and 0.07, 0.12 and 0.29 ms to decode for Fast, Default and Max,
  with a p99 of 0.82, 1.24 and 3.62 ms and 0.65, 1.10 and 3.56 ms.

### By console

Eight recordings of one minute each, about 3600 frames, RGB555, a keyframe every
120 frames. They are lossless and in the folder `recordings` of the
[repository](https://github.com/LimoDerEchte/retro_codec), not in the package. Only
the GBA recording fits RGB555 exactly. The NES recordings have 8 bit per channel, and
the Game Boy and SNES recordings have 6 bits of green; the lower bits were cut off
before encoding. **The GBA recording is the second minute of the recording above,
of which parts were used for tuning.** The other seven were not used for tuning.

Bytes per frame, average keyframe, and packets that are larger than 1200 bytes,
each for Fast / Default / Max:

| Recording | Size | Bytes per frame | Keyframe | Over 1200 bytes |
|---|---|---|---|---|
| Game Boy platform game 1 | 160x144 | 79 / 60 / 45 | 587 / 503 / 452 | 0 / 0 / 0 % |
| Game Boy platform game 2 | 160x144 | 98 / 73 / 56 | 1004 / 837 / 725 | 0.1 / 0.1 / 0.1 % |
| Game Boy Color adventure game | 160x144 | 55 / 40 / 31 | 1713 / 1366 / 1143 | 0.8 / 0.6 / 0.3 % |
| GBA adventure game | 240x160 | 223 / 188 / 152 | 5676 / 5171 / 4606 | 0.8 / 0.8 / 0.8 % |
| NES platform game 1 | 256x240 | 91 / 49 / 37 | 959 / 681 / 606 | 0.1 / 0 / 0 % |
| NES platform game 2 | 256x240 | 135 / 87 / 62 | 1860 / 923 / 720 | 0.8 / 0.4 / 0.1 % |
| NES platform game 3 | 256x240 | 121 / 83 / 64 | 1212 / 939 / 791 | 0.4 / 0.2 / 0.2 % |
| SNES adventure game | 256x224 | 410 / 309 / 246 | 4041 / 3030 / 2547 | 11.7 / 3.3 / 1.3 % |

Average and p99 time in ms per frame:

| Recording | Fast: encode | decode | Default: encode | decode | Max: encode | decode |
|---|---|---|---|---|---|---|
| Game Boy platform game 1 | 0.05, 0.16 | 0.03, 0.09 | 0.06, 0.16 | 0.04, 0.10 | 0.17, 0.45 | 0.07, 0.23 |
| Game Boy platform game 2 | 0.07, 0.34 | 0.03, 0.17 | 0.09, 0.48 | 0.05, 0.32 | 0.21, 1.06 | 0.10, 0.81 |
| Game Boy Color adventure game | 0.03, 0.27 | 0.02, 0.12 | 0.04, 0.40 | 0.03, 0.24 | 0.11, 0.77 | 0.06, 0.60 |
| GBA adventure game | 0.12, 0.67 | 0.07, 0.33 | 0.20, 1.05 | 0.13, 0.71 | 0.48, 2.03 | 0.32, 1.63 |
| NES platform game 1 | 0.11, 0.43 | 0.05, 0.29 | 0.11, 0.75 | 0.06, 0.48 | 0.27, 1.71 | 0.10, 1.50 |
| NES platform game 2 | 0.12, 0.55 | 0.06, 0.37 | 0.15, 1.03 | 0.08, 0.65 | 0.38, 2.08 | 0.15, 1.74 |
| NES platform game 3 | 0.12, 0.49 | 0.07, 0.43 | 0.15, 1.02 | 0.09, 0.70 | 0.36, 2.03 | 0.15, 1.73 |
| SNES adventure game | 0.34, 1.32 | 0.14, 0.83 | 0.45, 1.89 | 0.24, 1.49 | 0.94, 4.41 | 0.65, 4.56 |

The numbers are medians of eight passes of the crate, compiled for the default
`x86-64` target, on one pinned core of a desktop computer without other heavy
programs.

### Difficult pictures

- The slowest frame of the SNES recording took 8.5 ms to encode and 8.6 ms to decode
  on level Max. Together this is about one frame at 60 frames per second.
- A change of brightness is cheap, also while the picture scrolls, as long as each
  old colour becomes one new colour and the picture has no more than about 250 colours.
  Transparent layers over a moving background need large packets.
- Games with noisy pictures or video sequences were not measured and will need more. For
  3D graphics see [3D mode](#3d-mode).
- Random noise takes slightly more than its bits: a frame with 240x160 pixels in
  RGB555 needs about 72 KB. It took 5, 7 and 28 ms to encode and 5, 7 and 32 ms to
  decode for Fast, Default and Max.
- Pictures can be constructed for which the search of the encoder is slower. One with
  1024x1024 pixels took 0.3 seconds on level Fast. Version 0.1.0 needed over 20 seconds
  for it, so use at least 0.1.1 if others can choose the pictures you encode.

`cargo bench` measures synthetic pictures. They allow comparing machines, but say
nothing about the size of real recordings.

## Graphics card

The optional feature `gpu` moves the motion search of the encoder to a graphics
card, through Vulkan or OpenGL (4.3, or ES 3.1). **You do not need it for console
pictures: there it is slower than the processor.** In the measurements below both are
about equal at 400x300 pixels, and at 512x512 the gain is still small. At 1024x1024 it
depends on the picture: random noise takes less than half the time, tiles gain nothing.

```toml
[dependencies]
retro_codec = { version = "0.3", features = ["gpu"] }
```

```rust,ignore,standalone_crate
use retro_codec::gpu::{Backend, GpuContext, Policy};
use retro_codec::{Config, Encoder};

fn main() -> Result<(), retro_codec::Error> {
    let mut encoder = Encoder::new(Config::new(1024, 768))?;
    if let Ok(context) = GpuContext::new(Backend::Auto) {
        encoder.attach_gpu(&context, Policy::Auto);
    }
    encoder.encode(&vec![0; 1024 * 768])?;
    Ok(())
}
```

- The packets are the same as without a graphics card. The decoder does not use it.
- `Policy::Auto` takes the graphics card for pictures of at least 512x512 pixels,
  `Policy::Always` for every search. `Encoder::gpu_searches` counts them.
- One context can serve many encoders, also in different threads.
- If the graphics card fails, the encoder continues on the processor. The module
  documentation describes the details and one exception, `panic = "abort"`.
- An OpenGL context of your program is not touched, because all OpenGL calls run on
  separate threads.
- The feature needs `std`, Rust 1.87 and the crate `wgpu`, with its dependencies
  66 crates on Linux. For Rust 1.87 to 1.89 cargo may have to select older versions
  of them, which `resolver = "3"` does.

Median time in ms to encode a frame on level Fast, if the frame needs a search.
Measured with `cargo bench --features gpu --bench gpu` on a Ryzen 7 8845HS with
its integrated Radeon 780M, Mesa 26.3, Linux. The scene "tiles" is made of
repeated tiles, "noise" is random; both jump to another place in every frame.

Average of four runs:

| Size | Tiles: CPU | Vulkan | OpenGL | Noise: CPU | Vulkan | OpenGL |
|---|---|---|---|---|---|---|
| 160x144 | 0.21 | 0.33 | 0.58 | 0.45 | 0.60 | 0.74 |
| 240x160 | 0.33 | 0.50 | 0.63 | 0.66 | 0.76 | 0.99 |
| 320x240 | 0.62 | 0.68 | 0.84 | 1.18 | 1.22 | 1.37 |
| 400x300 | 0.93 | 0.90 | 1.08 | 1.76 | 1.66 | 1.84 |
| 512x384 | 1.44 | 1.27 | 1.46 | 2.81 | 2.45 | 2.66 |
| 512x512 | 1.95 | 1.65 | 1.78 | 3.65 | 3.13 | 3.48 |
| 1024x1024 | 7.95 | 7.88 | 8.54 | 27.5 | 12.1 | 12.7 |

These frames follow each other without a pause. With a pause of 16 ms, like in a
game with 60 frames per second, processor and graphics card save power in between
and need longer. These times vary more, up to a factor of 1.3 between the runs:

| Size | Tiles: CPU | Vulkan | OpenGL | Noise: CPU | Vulkan | OpenGL |
|---|---|---|---|---|---|---|
| 240x160 | 0.97 | 1.18 | 1.52 | 1.81 | 1.85 | 2.11 |
| 512x512 | 3.52 | 3.33 | 3.78 | 6.16 | 5.48 | 5.79 |
| 1024x1024 | 11.8 | 10.6 | 11.6 | 30.5 | 15.5 | 16.8 |

In the eight recordings above, on level Max, frames with a search took 0.12 to
0.17 ms longer with Vulkan in the median, and 0.26 to 0.43 ms longer with OpenGL.
No other graphics card was measured. With a card that has its own memory the
transfer takes longer, so the limit can be higher there.

## Network use

A packet depends on all changes of the picture since the last keyframe. Losses need no
help from the application to be noticed: every packet has a 16 bit checksum that
includes this history, so the decoder returns an error instead of a wrong picture. This
also holds for long losses, and for a lost first keyframe of a new `Encoder`. Only a
loss of 64 packets, or a multiple, that all repeat the same picture stays unnoticed. The
picture is still correct then.

About 1 in 65536 damaged packets passes by chance. After a loss the chance is the same
each time the 6 bit sequence number fits again, which is once per 64 packets until the
next keyframe. So request a keyframe after an error, or use a `keyframe_interval`.

**The application still has to number the packets if they can arrive late or in another
order.** The decoder cannot know that a keyframe is an old one. A late packet for an
unchanged picture cannot show a wrong picture, but it can take the place of the next
packet, and then the decoder needs a keyframe.

The simplest reliable scheme is to pass nothing to the decoder after a gap until
the next keyframe:

```rust
use retro_codec::{Config, Decoder, Encoder, Error, is_keyframe};

fn main() -> Result<(), Error> {
    // Keyframes only on request.
    let mut encoder = Encoder::new(Config::new(8, 8).keyframe_interval(0))?;
    let mut decoder = Decoder::with_max_size(320, 240);
    let (mut expected, mut shown) = (0u32, 0);

    for number in 0..20u32 {
        // The application sends the number together with the packet.
        let packet = encoder.encode(&[number as u16; 64])?;
        if number == 7 {
            continue; // lost on the way
        }
        // Until the keyframe arrives, the old picture stays on screen. In a real
        // application the request goes back to the sender over the network.
        if number != expected && !is_keyframe(packet) {
            encoder.request_keyframe();
            continue;
        }
        match decoder.decode(packet) {
            Ok(_frame) => {
                expected = number + 1;
                shown += 1;
            }
            Err(_) => encoder.request_keyframe(),
        }
    }
    assert_eq!(shown, 18);
    Ok(())
}
```

What the application has to do:

- **Drop late and repeated packets.** Ignore a packet if its number is not newer
  than the last one. The number needs at least 16 bits. The decoder accepts every
  intact keyframe, even an old one.
- **Continue the numbers across encoders.** A new `Encoder` starts a new stream with a
  keyframe. With numbers that start again, its packets would look old. Or send an id of
  the stream with each packet.
- **Wait for order if the network reorders.** Hold back a packet that comes too early
  until the missing one has arrived, or give up and request a keyframe.
- **Split large packets.** Every packet can be larger than a datagram. On GBA and
  SNES most keyframes are larger than 1200 bytes, a common limit for UDP. If one part
  is lost, the packet is lost.
- **Limit requests.** One request per round trip is enough until the keyframe
  arrives.
- **Handle a lost request or feedback channel.** Without a way back, use a
  `keyframe_interval` that fits the acceptable freeze time.
- **Encrypt or sign if needed.** The checksum finds transmission errors, not
  manipulation. Hostile packets can produce wrong pictures, but no panics. Memory is
  bounded by the picture size: 43 MB for 1024x1024 on level Max, or 62 MB with the 3D
  mode, and a copy of the packet while it is decoded.
  `Decoder::with_max_size` sets a lower limit.

After `Error::Corrupt` the decoder needs a keyframe. After other errors it still
accepts the packet that follows the last decoded one.

## Pixel formats

The codec stores `Rgb555` and `Rgb565`. `Encoder::encode_from` and `Frame::write_to`
convert other formats without a second buffer:

```rust
use retro_codec::layout::{Bytes, Packed32};
use retro_codec::{Config, Decoder, Encoder};

fn main() -> Result<(), retro_codec::Error> {
    let screen = vec![0x00ff_8000_u32; 240 * 160];
    let mut encoder = Encoder::new(Config::new(240, 160))?;
    let packet = encoder.encode_from(Packed32::Xrgb8888, &screen, 240)?;

    let mut decoder = Decoder::new();
    let mut texture = vec![0u8; 240 * 160 * 4];
    decoder.decode(packet)?.write_to(Bytes::Rgba, &mut texture, 240 * 4)?;
    Ok(())
}
```

| Buffer | Type | Formats |
|---|---|---|
| `[u8]` | `Bytes` | `Rgba`, `Bgra`, `Argb`, `Abgr`, `Rgb`, `Bgr` |
| `[u16]` | `Packed16` | `Argb1555`, `Abgr1555`, `Xrgb1555`, `Xbgr1555`, `Rgba5551`, `Rgb565`, `Bgr565` |
| `[u32]` | `Packed32` | `Argb8888`, `Abgr8888`, `Rgba8888`, `Bgra8888`, `Xrgb8888`, `Xbgr8888` |

The module `layout` tells which of them libretro, OpenGL, Vulkan, Java and others use.
For a picture of 240x160 pixels the conversion took 0.03 ms or less. The module `convert`
has functions for single buffers.

| Conversion | To the codec | From the codec |
|---|---|---|
| 8 bit per channel | loses the lower 3 bits per channel, 2 for green with `Rgb565`, and alpha | no loss |
| 5 bit per channel | no loss, apart from the alpha bit | no loss from `Rgb555`; `Rgb565` loses 1 bit of green |
| 6 bit green | `Rgb555` loses 1 bit of green | no loss |

XRGB8888, RGB565 and 0RGB1555 are the three formats of libretro cores. If a core
delivers XRGB8888 for a console with 15 bit colours, the lower bits usually carry
no information and nothing visible is lost. This is not the case if the core
applies a colour correction, or for consoles with more colours.

The conversion to 8 bit repeats the upper bits in the lower ones, so white becomes
255. The console pixels are always exact, but the 8 bit values can differ from
those of an emulator that fills the lower bits in another way.

`Rgb555` has 15 bits. The codec ignores the highest bit of each pixel, and it is 0 in
decoded pictures.

## Platforms

The crate is plain Rust with integer arithmetic. The tests compare hashes of
packets, so `cargo test` proves that a platform writes the same bytes.

- Tests passed: Linux on x86-64, 32 bit x86 and AArch64, Windows and macOS on
  x86-64, and in the emulator QEMU big endian s390x Linux
- Compiles: AArch64 macOS, iOS and Android, WebAssembly, and Cortex-M4F without
  operating system

The feature `gpu` was tested on Linux with Mesa: Radeon 780M and software
rendering, each with Vulkan and OpenGL. For Windows, Android and iOS it was only
compiled. On macOS and WebAssembly it compiles, but finds no graphics card.

The minimum supported Rust version is 1.85, with the feature `gpu` 1.87.

## Format

[FORMAT.md](FORMAT.md) describes the bitstream completely. Releases before 1.0
may change the bitstream. The version number in every keyframe then changes too,
and decoders reject versions they do not know.

## License

Licensed under the [Mozilla Public License, Version 2.0](LICENSE).

You can use this crate in projects with any license, including closed ones. If you
distribute changed versions of its files, the source code of those files has to
stay available under the MPL-2.0.
