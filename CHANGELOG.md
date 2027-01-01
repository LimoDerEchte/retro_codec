# Changelog

## 0.3.0

Packets without the 3D mode did not change. Those with it are new: 0.3 decodes the packets
of 0.2, but 0.2 cannot decode those of 0.3.

- In the 3D mode the upper and the lower half of the picture are coded independently, and
  `AsyncEncoder` and `AsyncDecoder` do both at the same time. On level Fast the slowest
  frames (p99) of five demanding recordings took 61 to 71 % of the time of 0.2.0
- `Encoder` and `Decoder` write and read the same packets. With the 3D mode they take about
  6 to 19 % longer on average than before
- Most 3D recordings got up to 5 % smaller on level Fast. 2D pictures with the 3D mode
  switched on can get larger, up to 18 % in one recording
- The 3D mode needs more memory, as each half has its own tables

## 0.2.0

Packets without the new mode did not change.

- Optional feature `3d`: `Config::enable_3d` switches on a mode for consoles that draw 3D
  graphics without texture filters, like the Nintendo DS. Packets of such pictures are
  8 to 30 % smaller on level Fast. The keyframes have version 3, which decoders without
  the feature reject

## 0.1.2

The bitstream did not change.

- Optional feature `async`: `AsyncEncoder` and `AsyncDecoder` work in the background of a
  tokio runtime
- New error `Error::Stopped`, only for these two

## 0.1.1

The bitstream did not change: 0.1.0 and 0.1.1 can read each other's packets.

- `Encoder::encode_from` and `Frame::write_to` read and write 19 other colour formats,
  listed in the module `layout`
- `Frame::changes` returns the areas that differ from the previous picture
- Smaller packets when the picture changes its brightness while it scrolls. Encoding takes
  up to 8 % longer on level Fast, and up to 5 % on the others
- Constructed pictures can no longer block the encoder for many seconds

## 0.1.0

First release.

- Encoder and decoder for RGB555 and RGB565 pictures up to 1024x1024 pixels
- Levels Fast, Default and Max
- Bitstream version 2, described in FORMAT.md. It is the first published version
- Optional feature `gpu`: motion search through Vulkan or OpenGL, faster only
  for pictures much larger than those of consoles
- Conversion from and to RGBA, BGRA, XRGB8888 and 0RGB1555
