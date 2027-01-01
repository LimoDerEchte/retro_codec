# retro_codec

Lossless, zero latency video codec for the RGB555 and RGB565 frames of retro consoles.
The root is the library `retro_codec`, `cli/` the tool `retro_codec_cli` (binary `retro-codec`).
Both have the same version and are published together.

## Rules

- **Lossless** means: every RGB555 or RGB565 pixel comes back unchanged. Reducing other
  formats to these two happens before the codec. No other pixel formats in the bitstream.
- **Packets are part of the API.** The encoder writes the same bytes on every platform and
  with every backend (GPU, async). `tests/golden.rs` and `research/sizes.txt` notice changes.
  Never update either one only to make a check pass.
- A change that old decoders cannot read needs a new keyframe version, a section in
  `FORMAT.md` and a new minor version. Packets of existing modes keep decoding.
- The decoder gets packets from strangers: no panic, no endless work, no large allocation
  for damaged input (`tests/robustness.rs`).
- The library is `no_std` with `alloc`. Only the features `gpu` and `async` may need `std`.
- The oldest supported Rust is in `Cargo.toml`, CI checks it.
- Source files start with the three lines of the MPL notice.
- The published packages contain no names of commercial games and no recordings. Files
  outside of the `include` lists (`recordings/`, `research/`, `.claude/`) may name them.
- Never commit games or BIOS files.
- The repository uses SHA-256 object names on purpose. Cargo cannot use it as a git
  dependency, so examples use crates.io.

## Where things are

| Path | Content |
|---|---|
| `src/encoder.rs`, `src/decoder.rs` | One packet per frame |
| `src/part.rs`, `src/split.rs` | Encoder of one part, and the division of the picture into parts |
| `src/state.rs` | What both sides share: references, block modes, coding of maps and pixels |
| `src/search.rs`, `src/near.rs`, `src/gpu.rs` | Motion search: exact, almost exact (3D mode), on the graphics card |
| `src/model/` | Pixel models of the levels, `texture.rs` is that of the 3D mode |
| `src/background.rs` | `AsyncEncoder` and `AsyncDecoder`, two threads for two parts |
| `FORMAT.md`, `cli/CONTAINER.md` | Bitstream and file format |
| `recordings/` | Eight lossless 2D recordings |
| `research/` | Findings, rejected ideas, plans, measuring and recording tools |

## Work

Skills: `check` before every push, `measure` for sizes and times, `experiment` for ideas that
change the codec, `record` for new recordings, `release` for a new version.

Read `research/README.md` before suggesting or trying a codec change. It lists what was
measured and rejected already.
