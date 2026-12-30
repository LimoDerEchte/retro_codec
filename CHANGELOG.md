# Changelog

## 0.1.0

First release.

- Encoder and decoder for RGB555 and RGB565 pictures up to 1024x1024 pixels
- Levels Fast, Default and Max
- Bitstream version 2, described in FORMAT.md. It is the first published version
- Optional feature `gpu`: motion search through Vulkan or OpenGL, faster only
  for pictures much larger than those of consoles
- Conversion from and to RGBA, BGRA, XRGB8888 and 0RGB1555
