---
name: record
description: Make a lossless recording of a game in a libretro core without a window, for measuring retro_codec on new material.
---

Use `research/record/record.py`, `--help` explains it. It needs Python with numpy, ffmpeg,
a libretro core and a game file that the user has. Never download games or BIOS files.

1. Find the inputs in steps: short recordings of a few hundred frames, then look at single
   frames taken out with ffmpeg. Menus need pauses between the button presses.
2. Record one minute (3600 frames) of real gameplay with much movement, no menus.
3. Check the last line: "pure RGB555" means that the codec stores the picture exactly.
   Many repeated frames mean that the game draws slowly or stands still.
4. Turn off everything that changes the picture afterwards: filters, colour correction,
   blending of frames. PCSX ReARMed: `--option pcsx_rearmed_dithering=disabled` is how the
   PS1 should be streamed, record it also with `enabled`.

New recordings stay outside of the repository unless the user wants them in it.
`recordings/` has its own rules, see `recordings/TASES.md`.
