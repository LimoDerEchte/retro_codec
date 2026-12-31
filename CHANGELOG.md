# Changelog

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
