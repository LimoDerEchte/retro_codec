# RetroCodec bitstream

This document describes bitstream version 2 completely enough to write another
decoder. It includes the optional [3D mode](#3d-mode), which has the version numbers 3
and 4. The encoder is free in its decisions, see [Encoder](#encoder).

## Contents

1. [Conventions](#conventions)
2. [Packets](#packets)
3. [Checksum and chain](#checksum-and-chain)
4. [State](#state)
5. [Range decoder](#range-decoder)
6. [Counters](#counters)
7. [Keyframe payload](#keyframe-payload)
8. [Inter payload](#inter-payload)
9. [Pixels](#pixels)
10. [Level Fast](#level-fast)
11. [Level Default](#level-default)
12. [Level Max](#level-max)
13. [3D mode](#3d-mode)
14. [Divided pictures](#divided-pictures)
15. [Encoder](#encoder)
16. [Example](#example)

## Conventions

- All arithmetic is integer arithmetic. `u32` and `u64` values wrap around on
  overflow. `>>` on signed values rounds towards minus infinity. `/` is only
  used on values that are not negative and rounds down.
- Operator precedence is that of Rust: `*` `/` `%`, then `+` `-`, then `<<`
  `>>`, then `&`, then `^`, then `|`, then comparisons.
- `[a == b]` is 1 if the condition holds, otherwise 0.
- `a..b` includes `a` and excludes `b`.
- Multi-byte header fields are little endian.
- A pixel is a 16 bit value. RGB555: red in bits 10 to 14, green 5 to 9, blue 0
  to 4, bit 15 is 0. RGB565: red in bits 11 to 15, green 5 to 10, blue 0 to 4.
- `NONE` is a colour value that is different from every pixel (65536).
- The picture is divided into blocks of 8x8 pixels, starting at the top left.
  There are `cols = ceil(width / 8)` times `rows = ceil(height / 8)` blocks.
  Blocks at the right and bottom edge can be smaller. Block order is left to
  right, then top to bottom.

## Packets

One frame is one packet. The transport has to preserve packet boundaries, the
length is not part of the packet.

Bits 6 and 7 of the first byte are the packet type, bits 0 to 5 the sequence
number. The sequence number grows by one with every packet of any type, modulo
64. The first packet of a stream can have any number.

| Type | Name | Content |
|---|---|---|
| 0 | repeat | The picture is the same as the previous one. |
| 1 | inter | The picture is coded with references to earlier ones. |
| 2 | key | The picture is coded on its own and resets all state. |
| 3 | reserved | Reject. |

**Repeat packet**: exactly 3 bytes

| Byte | Content |
|---|---|
| 0 | type and sequence number |
| 1..3 | CRC |

**Inter packet**

| Byte | Content |
|---|---|
| 0 | type and sequence number |
| 1..3 | CRC |
| 3.. | payload |

**Key packet**

| Byte | Content |
|---|---|
| 0 | type and sequence number |
| 1 | bits 3 to 7: version, 2, or 3 and 4 for the [3D mode](#3d-mode), otherwise reject; bit 2: pixel format, 0 = RGB555, 1 = RGB565; bits 0 and 1: level, 0 = Fast, 1 = Default, 2 = Max, 3 = reject |
| 2..4 | width, 1 to 1024 |
| 4..6 | height, 1 to 1024 |
| 6..8 | CRC |
| 8.. | payload |

A decoder accepts a repeat or inter packet only if its sequence number follows
that of the last accepted packet. It accepts a key packet with any sequence
number. The CRC of every packet has to be correct.

## Checksum and chain

`chain` is a `u32` that depends on the last keyframe and all inter packets since
then.

The CRC has 16 bits, polynomial `0x1021`, processes the most significant bit
first and has no final XOR. It covers all bytes of the packet except the CRC
field itself. The initial value is 0 for a key packet and the lower 16 bits of
`chain` for a repeat or inter packet. So a missing predecessor also shows up as a
wrong CRC.

After a key or inter packet, `chain` becomes `mix(payload, mix(header, chain))`.
`header` means the bytes before the CRC, 6 for a key packet and 1 for an inter
packet. For a key packet the old `chain` counts as 0. A repeat packet does not
change `chain`.

```text
mix(bytes, seed):
    M = 0x9E3779B97F4A7C15
    h: u64 = (seed ^ length(bytes) << 32) * M
    for each complete group of 8 bytes, as little endian u64 v:
        h = (h ^ v) * M;  h = h ^ h >> 29
    for each remaining byte v:
        h = (h ^ v) * M;  h = h ^ h >> 29
    return lower 32 bits of (h ^ h >> 32)
```

## State

A keyframe sets the state to these values before its payload is decoded:

- `refs`: the last decoded pictures, `refs[0]` is the latest. 1 picture for
  level Fast, 4 for Default, 16 for Max. All pixels 0.
- `pred` and `alt`: two predicted pictures. All pixels 0.
- `last_coded`: one flag per block. All false.
- All counters, context tables and weights: the initial values given below.

After a key or inter packet the decoded picture is inserted at `refs[0]`, the
others move back by one and the oldest is dropped. A repeat packet changes
nothing but the sequence number.

Pixels outside of the picture are 0 when they are read as a neighbour, in the
current picture as well as in `pred` and `alt`.

## Range decoder

Input is the payload. Bytes after its end read as 0.

```text
range: u32 = 0xFFFFFFFF
code:  u32 = the first 4 bytes, big endian

bit(p):                      p = probability of a 1 in units of 1/65536
    bound = (range * p) >> 16          with a 64 bit product
    if code < bound:  bit = 1, range = bound
    else:             bit = 0, code -= bound, range -= bound
    while range < 2^24:
        code = code << 8 | next byte
        range = range << 8
    return bit
```

A packet is corrupt if more than `length(payload) + 8` bytes were read. This is
checked after each row of pixels.

## Counters

Most probabilities come from adaptive counters. A counter is a `u32`: the upper
22 bits are the probability of a 1, the lower 10 bits are the number of coded
bits up to a limit.

```text
prob(c) = clamp(c >> 16, 24, 65512)

adapt(c, bit, limit):
    n = c & 1023
    p = c >> 10
    target = 2^22 - 1 if bit else 0
    p = p + ((target - p) * (131072 / (2 * n + 3)) >> 16)      signed, 64 bit
    c = p << 10 | min(n + 1, limit)

code(c, limit):
    b = bit(prob(c)); adapt(c, b, limit); return b

tree(t, bits):               t = array of counters
    node = 1
    repeat bits times:  node = node * 2 + code(t[node], 60)
    return node - 2^bits
```

`HALF` is the counter value `0x80000000`.

## Keyframe payload

The payload contains only pixels. All blocks are coded, see [Pixels](#pixels).
`pred` and `alt` stay 0 and `last_coded` stays false.

## Inter payload

The payload consists of motions, colour map (if used), block modes, pixels, in
this order. All counters of this section start as `HALF`.

### Motions

```text
count = tree(count_tree, 4) + 1
for i in 0..count:
    k = min(i, 2)
    mapped    = code(mapped_flag[min(i, 1)], 60)
    reference = tree(reference_tree[k], 4)
    dy        = tree(dy_tree[k], 8) - 128
    dx        = tree(dx_tree[k], 8) - 128
```

A packet is corrupt if `reference` is not smaller than the number of reference
pictures, or if `mapped` is set and `reference` is not 0.

### Colour map

Only present if at least one motion is mapped. It gives a new colour for each
colour that occurs in `refs[0]`. These colours are processed in ascending order,
and for each colour the channels red, green, blue. `max` is 31, or 63 for green
in RGB565.

`known[channel][value]` starts empty for every packet. The counters `map_ctx`
persist between packets.

```text
v = value of the channel in the old colour
if known[channel][v] exists:
    p = known[channel][v]
    ctx = map_ctx[channel][0]
else:
    look for u in the order v-1, v+1, v-2, v+2, ... within 0..=max
    with an existing known[channel][u]
    p = clamp(v + known[channel][u] - u, 0, max), or v if there is none
    ctx = map_ctx[channel][1]
d = 0
if code(ctx.nonzero, 60):
    negative = code(ctx.sign, 60)
    d = 1
    while d < max and code(ctx.more[d], 60):  d += 1
    if negative:  d = -d
new = (p + d) & max
known[channel][v] = new
```

`map[old colour]` is the combination of the three new values.

### Block modes

Each block has an `entry`, which is an index into the motions, and a flag
`coded`. For each block in block order, `left`, `up` and `upright` are the modes
of the neighbours in this packet. Neighbours outside of the picture have entry 0
and are not coded.

If there is only one motion, `entry` is 0 and nothing is read for it. Otherwise:

```text
e = [up.entry == upright.entry]
if left.entry == up.entry:
    if code(entry_ctx[e], 120):            entry = left.entry
    else:                                  entry = tree(entry_tree, n)
else:
    if code(entry_ctx[2 + e], 120):        entry = left.entry
    else if code(entry_up_ctx[e], 120):    entry = up.entry
    else:                                  entry = tree(entry_tree, n)
```

`n` is the number of bits of `count - 1`. All values of `n` use the same array
`entry_tree`. An entry of `count` or more is corrupt.

Then for the same block:

```text
near = last_coded of the left, right, upper or lower neighbour is set
c = [left.coded] | [up.coded] << 1 | [upright.coded] << 2
  | [last_coded of this block] << 3 | [near] << 4
coded = code(coded_ctx[c], 250)
```

`last_coded` contains the flags of the last inter packet. It is replaced by the
new flags after the packet.

### Prediction

A motion predicts the pixel at `(x, y)` with the pixel of `refs[reference]` at
`(x + dx, y + dy)`. Each coordinate is clamped to the picture. If `mapped` is
set, the result is `map[pixel]`.

For every block, `pred` is filled with the prediction of its entry.

For every **coded** block, `alt` is also filled with the prediction of a second
motion. `alt` keeps its old content in all other blocks, also from earlier
packets, and this content is used as context. The second motion is found like
this:

1. `top` is the entry used by most blocks of this packet, coded or not. Of
   several, it is the one with the lowest index. `second` is chosen by the same
   rule from all other entries, and is 0 if there are none.
2. Look at the left, upper, right and lower neighbour, in this order and only
   inside of the picture. Take the first whose entry is different from that of
   the block.
3. If there is none, take `second` if the block uses `top`, otherwise `top`.
4. If the motion found is equal to the motion of the block in all four values,
   use the same offset with `mapped` = false and `reference` = 1, or 0 on level
   Fast.

The current picture starts as a copy of `pred`. The prediction of all blocks is
complete before the first pixel is decoded.

## Pixels

Pixels are decoded row by row over the whole width of the picture, from left to
right. In an inter packet, pixels of blocks that are not coded are skipped. They
keep the value of `pred`.

The letters below mean pixels of the current picture relative to the position
`(x, y)`:

```text
            nn   nne          nn = (x, y-2)     nne = (x+1, y-2)
       nw   n    ne   nee     nw = (x-1, y-1)   n = (x, y-1)   ne = (x+1, y-1)   nee = (x+2, y-1)
www ww w    X                 w = (x-1, y)      ww = (x-2, y)  www = (x-3, y)
```

`p` and `a` are the pixels of `pred` and `alt` at `(x, y)`. `pred(dx, dy)` and
`alt(dx, dy)` are pixels relative to `(x, y)`. `INTER` is 1 in an inter packet
and 0 in a key packet.

### Colour history

The levels use tables which remember the last two colours of a context. A slot
has a check value and

- `last`: the last colour, and `last_run`: how often it came in a row, up to 31.
- `before`: the colour before that, and `before_run`: its run length, 0 if there
  was none.

All slots start empty. In an empty slot, `last_run` and `before_run` are 0. The
value of `last` is 0 for an empty slot where a formula uses it directly.

```text
A = 0x9E3779B97F4A7C15
B = 0xD6E8FEB86659FD93
hash1(a)    = h = a * B;            (h ^ h >> 32) * A
hash2(a, b) = h = (a ^ b * A) * B;  (h ^ h >> 32) * B

lookup(table, h):
    i = (h >> 40) & (size(table) - 1)
    check = (h & 0xFFFF) | 1
    if slot i has this check value:        found slot i
    else if slot i^1 has this check value: found slot i^1
    else: new slot, at i^1 if last_run[i] > last_run[i^1], otherwise at i

learn(slot, colour):
    if the slot was new in lookup:
        last = colour, last_run = 1, before = 0, before_run = 0
    else if last == colour:
        last_run = min(last_run + 1, 31)
    else:
        before = last, before_run = min(last_run, 7)
        last = colour, last_run = 1
    write slot and check value
```

A new slot counts as empty until it is learned, whatever the table contains at
its place. `learn` works on the values that `lookup` returned. Slots that were
never written have the check value 0, which never matches.

`grade(run)` reduces a run length to three bits:

| run | 0 | 1 | 2 | 3, 4 | 5 to 8 | 9 to 16 | 17 to 30 | 31 |
|---|---|---|---|---|---|---|---|---|
| grade | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |

### Explicit colour

A colour that was not among the candidates is coded bit by bit in this order of
bit positions:

- RGB555: 9, 14, 4, 8, 13, 3, 7, 12, 2, 6, 11, 1, 5, 10, 0
- RGB565: 10, 15, 4, 9, 14, 3, 8, 13, 2, 7, 12, 1, 6, 11, 0, 5

`node` starts as 1 and becomes `node * 2 + bit` after each bit.

Levels Fast and Default read each bit with `code(colour_tree[node], 60)`. All
counters start as `HALF`.

Level Max mixes this counter with three others. See
[there](#explicit-colour-on-level-max).

## Level Fast

One history table `H0` with 2^15 slots. An array `sure` of 16384 counters, which
start as `0xF0000000`.

For each pixel:

```text
m = INTER ? [w != pred(-1, 0)] | [n != pred(0, -1)] << 1 : 0
base = INTER << 12

if w == n and nw == ne and n == nw and (not INTER or p == w):
    if code(sure[base | m << 1 | [ww == w]], 250):
        the pixel is w; done, nothing is learned

s = lookup(H0, hash1(w | n << 16 | nw << 32 | ne << 48))
v = s.last   or NONE if s is empty
d = s.before or NONE if s.before_run == 0

list = key packet:      v, w, n, d, ne, nw
       inter, m == 0:   p, v, w, n, a, d, ne
       inter, m != 0:   v, p, a, w, n, d, ne
for i, c in list, starting with i = 0:
    skip c if it is NONE or was already tried in this loop
    same = [c == v] | [c == w] << 1 | [c == n] << 2 | (INTER and [c == p]) << 3
    k = base | 1 << 11 | min(i, 3) << 9 | same << 5 | m << 3 | grade(s.last_run)
    if code(sure[k], 250):  the pixel is c; leave the loop
if no candidate was right:  the pixel is an explicit colour
learn(s, pixel)
```

`i` counts all places of the list, also skipped ones.

## Level Default

Three history tables `H0`, `H1`, `H2` with 2^16 slots each. Counters:
`sure[16384]`, start `0xF0000000`; `hit[65536]`, start `0xC0000000`.

```text
s2 = lookup(H0, hash1((w | n << 16 | nw << 32 | ne << 48) + (ww | nn << 16) * 0xA24BAED4963EE407))
s3 = lookup(H1, hash1(w | n << 16 | ne << 32))
g2 = grade(s2.last_run)
g3 = grade(s3.last_run)
u2 = [s2.before_run != 0]
base = INTER << 12

m = inter:  [w != pred(-1, 0)] | [n != pred(0, -1)] << 1 | [nw != pred(-1, -1)] << 2 | [ne != pred(1, -1)] << 3
    key:    [w == nw] | [n == nw] << 1 | [n == ne] << 2 | [w == ww] << 3
```

**Step 1.** If `s2` is not empty and `s3.last == s2.last` and, in an inter
packet, `p == s2.last`:

```text
v = s2.last
q = inter:  [pred(1, 0) == p] | [pred(0, 1) == p] << 1 | [w == p] << 2 | [n == p] << 3
    key:    [ne == nee] | [nn == n] << 1 | [w == n] << 2 | [v == w] << 3
k1 = base | m << 7 | u2 << 6 | (g3 >> 1) << 3 | g2
k2 = 1 << 13 | base >> 1 | q << 5 | (g2 >> 1) << 3 | (g3 >> 1) << 1 | u2
b = bit((prob(sure[k1]) + prob(sure[k2])) >> 1)
adapt(sure[k1], b, 250)
adapt(sure[k2], b, 250)
```

`s3.last` of an empty slot counts as 0 here. If `b` is 1, the pixel is `v`, and
only step 3 follows. Otherwise `v` counts as tried in step 2.

**Step 2.** In an inter packet, find

```text
r = pred(0, 1) rotated left by 7 within 16 bits
s4 = lookup(H2, hash1(w | n << 16 | p << 32 | (pred(1, 0) ^ r) << 48))
```

`c2`, `c3`, `c4` are `last` of `s2`, `s3`, `s4`, or `NONE` if the slot is empty.
`d2`, `d3`, `d4` are `before`, or `NONE` if `before_run` is 0. Candidates:

```text
key:                     c2, c3, w, n, d2, d3, nw, ne
inter, m & 3 == 0:       c4, p, c2, c3, w, n, a, d4, d2
inter, m & 3 == 3:       c4, c2, c3, p, a, w, n, d2, d3
inter, m & 3 is 1 or 2:  c4, a, p, c2, c3, w, d4, d2, n

for i, c in list, starting with i = 0:
    skip c if it is NONE or was already tried
    same = [c == c2] | [c == c3] << 1 | [c == w] << 2
    extra = inter:  m & 3 | [c == p] << 2 | [c == n] << 3
            key:    [w == n] | [n == ne] << 1 | [w == nw] << 2 | [c == n] << 3
    conf = min(3, inter and c == s4.last:  grade(s4.last_run)
                  else if c == c2:         g2
                  else if c == c3:         g3
                  else:                    0)
    k = base | min(i, 7) << 13 | conf << 8 | extra << 4 | same << 1 | [a colour was already tried]
    if code(hit[k], 250):  the pixel is c; leave the loop
if no candidate was right:  the pixel is an explicit colour
in an inter packet:  learn(s4, pixel)
```

`s4.last` of an empty slot counts as 0 in the formula of `conf`. "Already tried"
includes the colour of step 1.

**Step 3.** `learn(s2, pixel)` and `learn(s3, pixel)`.

## Level Max

### Logistic functions

`S` is this table with 89 values:

```text
    1     1     2     2     3     4     5     6     8    10    13    17
   22    28    36    47    60    77    98   126   162   208   267   342
  439   562   720   922  1179  1506  1921  2446  3108  3938  4971  6249
 7812  9702 11955 14595 17625 21025 24743 28693 32768 36843 40793 44511
47911 50941 53581 55834 57724 59287 60565 61598 62428 63090 63615 64030
64357 64614 64816 64974 65097 65194 65269 65328 65374 65410 65438 65459
65476 65489 65500 65508 65514 65519 65523 65526 65528 65530 65531 65532
65533 65534 65534 65535 65535
```

```text
q(x) = for x in 0..=5632:
       i = min(x / 64, 87);  f = x - 64 * i
       (S[i] * (64 - f) + S[i + 1] * f) / 64

squash(x) = q(clamp(x, -2816, 2816) + 2816)

stretch(c) = for the upper 12 bits j = c >> 20 of a counter:
       0 if j == 2048, otherwise
       (smallest x in 0..=5632 with q(x) >= 16 * j + 8, or 5632 if there is none) - 2816
```

### Slots and inputs

Four history tables `H0` to `H3` with 2^16 slots each.

```text
near = w | n << 16 | nw << 32 | ne << 48
s2 = lookup(H0, hash2(near, ww | nn << 16))
s3 = lookup(H1, hash2(w | n << 16 | ne << 32, 7))
inter:
    s4 = lookup(H2, hash2(w | n << 16 | p << 32 | pred(1, 0) << 48, pred(0, 1)))
    s5 = lookup(H3, hash2(p | a << 16 | w << 32, n))
key:
    s4 = lookup(H2, hash2(near, ww | nn << 16 | nee << 32 | (nne ^ www << 5) << 48))
    s5 = lookup(H3, hash2(w | n << 16, 3))
```

All values are `u64`, and `(nne ^ www << 5) << 48` keeps only the lower 16 bits
of the bracket.

There are 14 inputs. Each has a candidate colour `cand[i]` and a context
`ctx[i]` below 64. A slot supplies two inputs:

```text
last colour:    cand = s.last,   ctx = r(s.last_run) + 10 * min(s.before_run, 4)
colour before:  cand = s.before, ctx = min(s.before_run, 7) + 8 * min(s.last_run, 7)

r(run) = run for 0 to 5, 6 for 6 to 8, 7 for 9 to 15, 8 for 16 to 30, 9 for 31
```

`cand` of the colour before is `NONE` if `before_run` is 0, the context is as
given. An empty slot supplies two times `NONE` with context 0.

```text
eq = [w == nw] | [n == nw] << 1 | [n == ne] << 2 | [w == ww] << 3 | [n == nn] << 4 | [w == n] << 5
m  = [w != pred(-1, 0)] | [n != pred(0, -1)] << 1 | [nw != pred(-1, -1)] << 2
   | [ne != pred(1, -1)] << 3 | [ww != pred(-2, 0)] << 4 | [nn != pred(0, -2)] << 5
ma = [w != alt(-1, 0)] | [n != alt(0, -1)] << 1 | [ne != alt(1, -1)] << 2 | (m & 3) << 3 | [a == p] << 5
```

| Input | Inter packet | Key packet |
|---|---|---|
| 0 | `p`, context `m` | last colour of `s5` |
| 1 | `a`, context `ma` | colour before of `s5` |
| 2, 7 | last colour and colour before of `s2` | same |
| 3, 8 | last colour and colour before of `s3` | same |
| 4, 9 | last colour and colour before of `s4` | same |
| 5, 6, 10, 11 | `w`, `n`, `nw`, `ne`, context `eq` | same |
| 12, 13 | last colour and colour before of `s5` | `NONE`, context 0 |

The weight set is `ws = min(1 + (m & 3), 3)` in an inter packet and
`ws = [w == n] | [n == ne] << 1` in a key packet.

### Step 1: quick test

`rank` starts as 0. If `s2.last_run >= 6`, `s3` is not empty,
`s3.last == s2.last` and, in an inter packet, `p == s2.last`:

```text
k = ctx[2] % 10 + (inter: 200 + 10 * ctx[0], key: 10 * ws)
b = code(sure[k], 250)
```

The counters `sure` start as `0xF0000000`. If `b` is 1, the pixel is `s2.last`.
It is learned in `s2` and `s3` only, and the pixel is done. Otherwise `rank`
becomes 1, and every `cand[i]` with this colour becomes `NONE`.

### Step 2: mixed candidates

`cnt[i][t][h][c]` are counters for input `i`, `t` in 0..4, `h` in 0..2 and
context `c`. They start as `0xE0000000` for `h` = 1 and as `0x10000000` for
`h` = 0. `W[t][g][ws]` are vectors of 14 signed 32 bit weights, which all start
as 10922.

```text
while rank < 5:
    t = min(rank, 3)
    best = 0;  c = cand[0]
    for i in 0..14 with cand[i] != NONE:
        v = (cnt[i][t][1][ctx[i]] >> 10) * 16 + i
        if v > best:  best = v, c = cand[i]
    if c == NONE:  leave the loop
    for i in 0..14:
        if cand[i] != NONE:
            used[i] = cnt[i][t][[cand[i] == c]][ctx[i]]
            st[i] = stretch(used[i])
        else:
            st[i] = 0
    g = min(7, number of i with cand[i] == c)
    weights = W[t][g][ws]
    dot = sum of (weights[i] >> 2) * st[i]
    P = clamp(squash(dot >> 14), 16, 65520)
    b = bit(P)
    err = (b * 65536 - P) >> 2
    for i in 0..14:
        weights[i] = clamp(weights[i] + (st[i] * err >> 12), -131072, 131072)
        if cand[i] != NONE:  adapt(used[i], b, 250)
    if b:  the pixel is c; leave the loop
    every cand[i] equal to c becomes NONE
    rank += 1
```

The start value `c = cand[0]` matters: if only input 0 is left and the
probability in its counter has fallen to 0, then `v > best` is never true.

If the loop ends without a pixel, the pixel is an explicit colour. At the end the
pixel is learned in `s2`, `s3`, `s4` and `s5`.

### Explicit colour on level Max

Besides `colour_tree` there are three arrays `T[k]` with 16384 counters each,
which start as `HALF`, and for each of the 15 or 16 bits a vector `V` of four
signed 32 bit weights, which all start as 26214.

The three contexts are the colours `w`, `n` and `z`, with `z = p` in an inter
packet and `z = nw` in a key packet.

```text
key[k] = (colour + 1) * A                        for k = 0, 1, 2
for bit number i with its node:
    c0 = colour_tree[node]
    ck = T[k][((key[k] ^ node) * B) >> 50]       for k = 0, 1, 2
    st = stretch(c0), stretch(c of k = 0), stretch(c of k = 1), stretch(c of k = 2)
    dot = sum of V[i][j] * st[j] for j in 0..4   signed, 64 bit
    P = clamp(squash(dot >> 16), 24, 65512)      dot >> 16 is cut to 32 bits
    b = bit(P)
    err = (b * 65536 - P) >> 2
    V[i][j] = V[i][j] + (st[j] * err >> 11)      for j in 0..4, wraps at 32 bits
    adapt(ck, b, 30)                             for k = 0, 1, 2
    adapt(c0, b, 60)
```

`A` and `B` are the constants of the [colour history](#colour-history).

## 3D mode

A key packet with version 3 or 4 switches the 3D mode on, one with version 2 switches it
off. A decoder without support for it rejects both. Version 4 can also
[divide the picture](#divided-pictures). Everything else is as described above, except for
two differences:

1. The history tables have four times as many slots: 2^17 on level Fast, 2^18 on
   levels Default and Max.
2. All levels, also Max, code the explicit colour as follows.

`N` is the number of contexts: 5 on levels Fast and Default, 8 on level Max. There are
`N` arrays `T[k]` with 65536 counters each, which start as `HALF`, and for each of the
15 or 16 bits a vector `V` of nine signed 32 bit weights, which all start as 13107.
`colour_tree` is used as well.

`z` is `p` in an inter packet and `nw` in a key packet. `five(c)` are the upper five
bits of red, green and blue of a colour. The function

```text
mean(c, d, s) = r << 10 | g << 5 | b      with each channel (five(c) + five(d)) >> s
```

gives the contexts, as `u32`:

| k | Context `x[k]` |
|---|---|
| 0 | `w` |
| 1 | `mean(w, z, 2)` |
| 2 | `z` |
| 3 | `mean(w, n, 2)` |
| 4 | `mean(w, n, 3) << 15 \| mean(z, z, 3)` |
| 5 | `n` |
| 6 | `mean(n, z, 2)` |
| 7 | `w << 16 \| n` |

The bits are read in the same [order](#explicit-colour) as always, in groups of four.
In RGB555 the last group has three bits.

```text
key[k] = (x[k] + 1) * A                          for k in 0..N
node = 1
for bit number i:
    M = 2 if N == 5 and i >= 12, otherwise N
    if i % 4 == 0:
        line[k] = ((key[k] ^ node) * B) >> 48, with the lower 4 bits set to 0
        part = 1
    c0 = colour_tree[node]
    ck = T[k][line[k] + part]                    for k in 0..M
    st = stretch(c0), stretch(ck for k in 0..M)
    dot = sum of (V[i][j] >> 2) * st[j]          for j in 0..=M, wraps at 32 bits
    P = clamp(squash(dot >> 14), 24, 65512)
    b = bit(P)
    err = (b * 65536 - P) >> 2
    V[i][j] = clamp(V[i][j] + (st[j] * err >> 11), -131072, 131072)     for j in 0..=M
    adapt(ck, b, 30)                             for k in 0..M
    adapt(c0, b, 60)
    node = node * 2 + b
    part = part * 2 + b
```

`stretch` and `squash` are those of [level Max](#logistic-functions).

## Divided pictures

Version 4 is the 3D mode of version 3 with a picture that consists of one or two parts,
which can be coded at the same time. Repeat packets and all headers stay the same. The CRC
and `chain` cover the whole packet, including the fields described here, so a packet is
either valid with all its parts or not at all.

The payload of a key packet with version 4 starts with one byte, the number of parts. It
is 1, or 2 if the picture is more than 8 pixels high. Reject all other values. The number
stays the same until the next key packet.

With one part everything is as with version 3, after this byte.

With two parts the upper one is `ceil(rows / 2) * 8` pixels high, with
`rows = ceil(height / 8)` of the whole picture. The lower one has the rest. What follows
in the payload of key and inter packets is:

| Content |
|---|
| length `L` of the first payload in bytes |
| first payload, `L` bytes, of the upper part |
| second payload, all remaining bytes, of the lower part |

`L` has one to four bytes with seven bits each, the lowest bits first. Bit 7 is set in
every byte but the last. An encoder uses as few bytes as possible. A packet is damaged if
the fourth byte has bit 7 set, or if fewer than `L` bytes are left.

Each part is coded like a picture of its own with the full width and the height of the
part. It has its own [state](#state), its own range decoder and its own counters, and its
coordinates start at its upper left corner. Motions, neighbours and contexts never reach
into the other part: pixels outside of the part count as outside of the picture.

In an inter packet an empty payload means that this part did not change. Its state stays
completely as it is, so nothing is inserted in `refs`. In a key packet an empty payload has
no special meaning, its bytes read as 0 as usual.

If one part is damaged, the whole picture is invalid until the next key packet.

The encoder of this crate uses two parts from a height of 64 pixels.

## Encoder

The decoder defines the format. An encoder has to arrive at the same state as
the decoder, and is free to choose packet types, motions, colour map and modes.
A block that is not coded has to be predicted exactly, otherwise the picture is
not lossless.

The range encoder has to write a number from which the decoder reads the same
bits. Bytes at the end which are 0 can be left out, but at most as many that the
decoder does not read more than 8 bytes after the end.

The encoder of this crate also makes its decisions in a fixed way. Identical
input gives identical packets on every platform. The hashes in `tests/golden.rs`
check this.

## Example

Four frames of 8x8 pixels in RGB555 on level Fast:

1. The left four columns are blue (`0x001F`), the right four red (`0x7C00`).
2. The same, but the pixel at x = 3, y = 3 is green (`0x03E0`).
3. The same as frame 2.
4. The same as frame 1.

```text
81 10 08 00 08 00 b3 ab ff db 6d a3 b2 aa 64 57
42 8f 31 ff bf bf 96 ee e7 34 3e
03 18 ea
44 d9 6a 6f 8f 7f b5 3a 84 08 20 00 61 b3 14 00 e3 f7 6f 00 29
```

The first packet starts with type 2 and sequence number 1, then version 2,
RGB555 and level 0, width 8, height 8 and the CRC `0xABB3`.
