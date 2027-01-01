---
name: check
description: Run everything locally that CI checks for retro_codec. Use before a commit, push or release, or when asked whether the repository is fine.
---

Run `scripts/check.sh`. It prints one line per step and the output of failed steps. Allow
it 10 minutes in the foreground. `scripts/check.sh quick` leaves out the packages and sizes.

- Changed sizes: if the change was meant to alter packets, compare them with the skill
  `measure` and explain them, then write `research/sizes.txt` again. Otherwise it is a bug.
- A failing golden test without an intended format or encoder change is a bug as well.
- Only CI checks Windows, macOS, 32 bit, big endian, other targets, the oldest Rust and the
  GPU backends in software. Say so when you report the result.
