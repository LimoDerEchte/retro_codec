# Changelog

## 0.3.0

- Files made with `--3d` have a new version of the 3D mode. Older versions of this program
  cannot decode them, but this one still decodes the old files. Other files did not change

## 0.2.0

- `encode --3d` makes smaller files for consoles that draw 3D graphics without texture
  filters, like the Nintendo DS. Older versions of this program cannot decode them
- `info` shows whether a file uses this mode

## 0.1.2

No changes, only the version of the library.

## 0.1.1

- Uses `retro_codec` 0.1.1: smaller files when the picture changes its brightness while it
  scrolls. The file format did not change.

## 0.1.0

First release.

- Commands `encode`, `decode`, `info` and `verify`
- Container .rcv, version 1, described in CONTAINER.md
- Raw frames in RGB555, RGB565, RGB24, RGBA and BGRA from files and pipes
- Video files through ffmpeg
- Optional feature `gpu`
