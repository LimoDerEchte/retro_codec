# Research

What was measured, what was rejected, and what could come next. Nothing here is part of the
published packages.

| Path | Content |
|---|---|
| `measure/` | Program that measures sizes and times, and proves that every frame comes back |
| `sizes.txt` | Expected bytes of all recordings, checked by CI. Columns: recording, level, mode, bytes |
| `record/record.py` | Records a game in a libretro core without a window |

After a change that is meant to alter packets:

```sh
cargo run --release --manifest-path research/measure/Cargo.toml -- --write research/sizes.txt recordings/*.mkv
```

Numbers below are for one minute of a game, a keyframe every 120 frames, on one core of a
Ryzen 7 8845HS. The 3D recordings are not in the repository: five Nintendo DS games (RGB565),
three PS1 games and two racing games for the GBA (RGB555).

## Two halves in the 3D mode (0.3.0)

Built as keyframe version 4. Before, one core coded all pixels one after the other. Nearly all
the time of the 3D mode goes there, which is why decoding takes about as long as encoding. If the upper
and the lower half are coded independently, two threads can share the work.

The estimate of 2027-01-01 with two separate encoders, each with its own half (`--crop`),
which is exactly what was built afterwards. Nothing is predicted across the border.
Four measurements ran at the same time, so the times are rough.

| Recording, Fast, 3D mode | Bytes, whole | Bytes, halves | Encode p99, whole | slower half | Decode p99, whole | slower half |
|---|---|---|---|---|---|---|
| PS1 platform game | 19694 | -3.5 % | 44 ms | 23 ms | 45 ms | 23 ms |
| PS1 platform game, no dithering | 11723 | -4.5 % | 29 ms | 16 ms | 26 ms | 14 ms |
| PS1 role-playing game | 12842 | -2.5 % | 22 ms | 12 ms | 20 ms | 11 ms |
| PS1 racing game | 8258 | -1.8 % | 18 ms | 12 ms | 16 ms | 11 ms |
| PS1 racing game, no dithering | 4339 | -0.8 % | 15 ms | 10 ms | 10 ms | 7 ms |
| DS racing game | 8297 | -2.9 % | 16 ms | 10 ms | 15 ms | 10 ms |
| DS action game | 5469 | -3.0 % | 15 ms | 9 ms | 15 ms | 8 ms |
| GBA racing game 1 | 2560 | -1.7 % | 9 ms | 6 ms | 7 ms | 5 ms |
| GBA racing game 2 | 1360 | -2.9 % | | | | |

The halves are smaller because each has its own list of 16 motions and its own statistics.

- **Only for the 3D mode.** The 2D recordings get larger on every level: 4 to 16 % with
  halves, 9 to 48 % with quarters. Their packets have to stay as they are.
- Quarters: another 0 to 1.5 % smaller on most 3D recordings, 0 to 1 % larger on one. They
  could help with four free cores.
- `Encoder` and `Decoder` code the halves one after the other and write the same bytes.
  `AsyncEncoder` and `AsyncDecoder` use two threads.

Measured with the finished code against 0.2.0 on 2027-01-01, every frame with both versions
directly after one another, power-saver profile, handing over included:

| `AsyncEncoder`, `AsyncDecoder` | Encode p99 | Decode p99 |
|---|---|---|
| Fast, five demanding PS1 and DS recordings | 61 to 69 % | 62 to 71 % |
| Default, two of them | 61 and 65 % | 59 and 66 % |
| Max, two of them | 58 and 62 % | 59 and 63 % |

- `Encoder` and `Decoder` take 6 to 19 % longer on average than 0.2.0 in the 3D mode: two
  sets of tables do not fit into the cache of one core. Without the 3D mode nothing changed.
- Tables of half the size for each half bring that back to the time of 0.2.0, but packets
  get 0.7 to 4 % larger, which is the whole gain of the halves. Only the history tables:
  0.1 to 2.8 % larger, 4 to 12 % slower than 0.2.0. Only the colour counters: 0.5 to 2 %
  larger, 5 to 12 % slower. Rejected.
- Against 0.2.0 all eight PS1 and GBA recordings are 0.3 to 4.6 % smaller on all levels.
  Of the six DS recordings, the racing and the action game are 2 to 3 % smaller. The tactics
  game in 2D (2 to 3 %) and the role-playing game (1 to 2 %) are larger on all levels, the
  adventure game only on Default and Max (1 and 2 %).
- `std::thread::scope` instead of tokio's blocking threads: about the same time.
- Each frame gives the second half to another thread only if at least 8 rows changed in both
  halves, or if both payloads have at least 200 bytes.

## Findings

- **3D without texture filters** (DS, PS1): hardly any 8x8 block moves without a change, but
  most of its pixels do. That is why the 3D mode exists. It makes level Fast 8 to 30 % smaller.
- **PS1 dithering** makes packets 1.6 to 1.9 times as large with level Fast and the 3D mode. The pattern is
  fixed to the screen, so moved pixels differ by one step. Turning it off in the emulator
  saves 39 to 47 % and changes about 42 % of the pixels, nearly all by one step.
- **H.264 on the PS1 and GBA recordings** (x264 veryfast, zerolatency): lossless is 2.8 to
  7.7 times as large as level Fast with the 3D mode. 4:4:4 with crf 4 is larger too, and only
  70 to 83 % of the pixels are exact. It reaches the same size between crf 8 and 18 on the
  PS1, and not even with crf 18 on the GBA.
- **Two screens** (DS): one encoder per screen.
- Compiling for `x86-64-v3` changes the 3D mode by less than 10 %.

## Rejected

| Idea | Result |
|---|---|
| Codes for "one step brighter or darker" against dithering | 1 to 3 % larger |
| Dithering phase as context for colours | no change |
| Dithering phase as context for hits | below 1 % |
| Almost equal colours count in the price of a motion | larger |
| Motion search up to 64 pixels instead of 32 | no change |
| 32 motions instead of 16 | 1 to 2 % smaller on the PS1, up to a third more encode time |
| Exact 18 bit colour for the DS | 29 to 38 % larger |
| Motion search on the graphics card for console sizes | slower than the processor, used from 512x512 |

## Ideas, not examined

- Recovery from a state that the receiver has confirmed, instead of a keyframe
- Splitting packets that are larger than a network packet
