---
name: measure
description: Measure packet sizes and times of retro_codec on recordings, or compare two versions. Use for questions about size, bitrate, speed or regressions.
---

```sh
cargo build --release --manifest-path research/measure/Cargo.toml
research/measure/target/release/measure recordings/*.mkv
```

Every frame is decoded again and compared, so a finished run also proves that it was
lossless. Options are in `research/measure/src/options.rs`.

- **Sizes** are exact and do not depend on the load. Run them in parallel (the default).
- **Times** only with `--alone`, pinned with `taskset`, on an idle computer. They differ by
  up to 20 % between days: compare two versions in turns (old, new, old, new), never
  with a number from a table.
- Look at p99, not only the average. A frame at 60 frames per second has 16.7 ms, and
  encoder and decoder both need their part.
- Nintendo DS recordings contain both screens: measure one with
  `--format 565 --crop 256:192:0:0` or `:0:192`.

Compare with an older version, in a temporary directory outside of the repository:

```sh
git worktree add "$TMP/old" v0.2.0
rm -rf "$TMP/old/research" && cp -r research "$TMP/old/"
cargo build --release --manifest-path "$TMP/old/research/measure/Cargo.toml"
git worktree remove --force "$TMP/old"   # at the end
```

The measuring program needs at least 0.2.0.
