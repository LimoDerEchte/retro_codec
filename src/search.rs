// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Motion search of the encoder.
//!
//! The work has three steps:
//!
//! 1. [`BlockTable::build`] hashes the changed 8x8 blocks of the current picture.
//! 2. [`count_votes`] hashes every 8x8 position of the reference picture and
//!    gives one vote to the offset of each block with the same hash.
//! 3. [`Votes::take_best`] returns the offsets with the most votes.
//!
//! Step 2 takes nearly all of the time. It is the only one that the feature `gpu`
//! replaces. The replacement fills [`Votes`] with exactly the same numbers. The
//! packets are then identical, because the other steps are shared.

use crate::MAX_DIMENSION;
use crate::motion::Motion;
use crate::plane::{Plane, Rect};
use alloc::vec;
use alloc::vec::Vec;

/// Largest offset in both directions.
pub(crate) const REACH: i32 = 64;
/// Number of offsets per direction.
pub(crate) const SPAN: usize = (2 * REACH + 1) as usize;

pub(crate) const X_FACTOR: u32 = 0x9E37_79B1;
const Y_FACTOR: u32 = 0x85EB_CA77;
const BUCKET_FACTOR: u32 = 0x2545_F491;
pub(crate) const BUCKETS: usize = 1024;
const MAX_EQUAL_BLOCKS: u32 = 8;
/// Bounds the time of a search for constructed pictures. Pictures without
/// deliberate collisions stay far below it.
const MAX_CHAIN: u32 = 64;
const END: u16 = u16::MAX;

const fn square(a: u32) -> u32 {
    a.wrapping_mul(a)
}

/// Bucket, and bit in the filter word of that bucket.
#[inline(always)]
fn bucket(hash: u32) -> (usize, u32) {
    let k = hash.wrapping_mul(BUCKET_FACTOR);
    ((k >> 22) as usize, k >> 16 & 63)
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub hash: u32,
    pub x: u16,
    pub y: u16,
    /// Next entry of the same bucket, `u16::MAX` at the end.
    pub next: u16,
}

/// Hash table of the blocks to be found.
pub(crate) struct BlockTable {
    pub filter: Vec<u64>,
    pub heads: Vec<u16>,
    pub entries: Vec<Entry>,
}

impl BlockTable {
    fn new() -> Self {
        Self {
            filter: vec![0; BUCKETS],
            heads: vec![END; BUCKETS],
            entries: Vec::new(),
        }
    }

    /// Leaves out partial blocks, single coloured blocks, and blocks of which
    /// there are already eight equal ones or whose bucket is full.
    pub fn build(&mut self, cur: &Plane, blocks: &[Rect]) {
        self.filter.fill(0);
        self.heads.fill(END);
        self.entries.clear();
        for r in blocks {
            if r.w != 8 || r.h != 8 {
                continue;
            }
            let mut hash = 0u32;
            let mut factor = 1u32;
            let first = cur.px[cur.at(r.x, r.y)];
            let mut flat = true;
            for y in 0..8 {
                let o = cur.at(r.x, r.y + y);
                let line = &cur.px[o..o + 8];
                flat &= line.iter().all(|&p| p == first);
                let v = line.iter().rev().fold(0u32, |a, &p| {
                    a.wrapping_mul(X_FACTOR).wrapping_add(p as u32)
                });
                hash = hash.wrapping_add(v.wrapping_mul(factor));
                factor = factor.wrapping_mul(Y_FACTOR);
            }
            if flat {
                continue;
            }
            let (b, bit) = bucket(hash);
            self.filter[b] |= 1 << bit;
            let (mut next, mut equal, mut chain) = (self.heads[b], 0, 0);
            while let Some(e) = self.entries.get(next as usize) {
                equal += (e.hash == hash) as u32;
                chain += 1;
                next = e.next;
            }
            if equal >= MAX_EQUAL_BLOCKS || chain >= MAX_CHAIN {
                continue;
            }
            self.entries.push(Entry {
                hash,
                x: r.x as u16,
                y: r.y as u16,
                next: self.heads[b],
            });
            self.heads[b] = (self.entries.len() - 1) as u16;
        }
    }
}

/// Votes per offset. The index is `(dy + REACH) * SPAN + dx + REACH`.
///
/// A block gives at most one vote to an offset, so a counter never exceeds the
/// number of blocks, which is at most 16384.
pub(crate) struct Votes {
    pub counts: Vec<u16>,
    /// Indices of all counters that are not zero, in any order.
    pub touched: Vec<u32>,
}

impl Votes {
    pub fn new() -> Self {
        Self {
            counts: vec![0; SPAN * SPAN],
            touched: Vec::new(),
        }
    }

    #[inline(always)]
    fn add(&mut self, dx: i32, dy: i32) {
        let (x, y) = (dx + REACH, dy + REACH);
        if (0..SPAN as i32).contains(&x) && (0..SPAN as i32).contains(&y) {
            let i = y as usize * SPAN + x as usize;
            if self.counts[i] == 0 {
                self.touched.push(i as u32);
            }
            self.counts[i] += 1;
        }
    }

    /// Appends the `want` best offsets to `out`, without the zero offset and
    /// those already present, and clears the votes.
    ///
    /// Equal votes are ordered by `(|dx| + |dy|, dx, dy)`. This is a total
    /// order, so the result does not depend on the order in `touched`.
    fn take_best(&mut self, want: usize, out: &mut Vec<Motion>) {
        let place = |i: u32| {
            let dx = (i as usize % SPAN) as i32 - REACH;
            let dy = (i as usize / SPAN) as i32 - REACH;
            (dx.abs() + dy.abs(), dx, dy)
        };
        let counts = &self.counts;
        let by = |&a: &u32, &b: &u32| {
            counts[b as usize]
                .cmp(&counts[a as usize])
                .then_with(|| place(a).cmp(&place(b)))
        };
        if self.touched.len() > want {
            self.touched.select_nth_unstable_by(want, by);
            self.touched.truncate(want);
        }
        self.touched.sort_unstable_by(by);
        for &i in &self.touched {
            let (_, dx, dy) = place(i);
            let m = Motion {
                dx: dx as i16,
                dy: dy as i16,
                ..Motion::default()
            };
            if m != Motion::default() && !out.contains(&m) {
                out.push(m);
            }
        }
        self.clear();
    }

    pub fn clear(&mut self) {
        self.counts.fill(0);
        self.touched.clear();
    }
}

pub(crate) struct Search {
    pub table: BlockTable,
    pub votes: Votes,
    pub hashes: Vec<u32>,
    #[cfg(feature = "gpu")]
    pub gpu: Option<crate::gpu::GpuSearch>,
}

impl Search {
    pub fn new() -> Self {
        Self {
            table: BlockTable::new(),
            votes: Votes::new(),
            hashes: Vec::new(),
            #[cfg(feature = "gpu")]
            gpu: None,
        }
    }

    /// Appends up to `want` offsets at which `blocks` of `cur` appear in `prev`.
    pub fn run(
        &mut self,
        cur: &Plane,
        prev: &Plane,
        blocks: &[Rect],
        want: usize,
        out: &mut Vec<Motion>,
    ) {
        if cur.w < 8 || cur.h < 8 {
            return;
        }
        self.table.build(cur, blocks);
        if self.table.entries.is_empty() {
            return;
        }
        #[cfg(feature = "gpu")]
        let counted = match &mut self.gpu {
            Some(gpu) => gpu.count_votes(&self.table, prev, &mut self.votes),
            None => false,
        };
        #[cfg(not(feature = "gpu"))]
        let counted = false;
        if !counted {
            count_votes(&self.table, prev, &mut self.hashes, &mut self.votes);
        }
        self.votes.take_best(want, out);
    }
}

/// Requires a picture of at least 8x8 pixels and cleared votes.
pub(crate) fn count_votes(
    table: &BlockTable,
    prev: &Plane,
    hashes: &mut Vec<u32>,
    votes: &mut Votes,
) {
    let (n, m) = (prev.w - 7, prev.h - 7);
    hashes.resize(n * prev.h, 0);
    for (y, dst) in hashes.chunks_exact_mut(n).enumerate() {
        hash_row(dst, prev.row(y));
    }
    let y2 = square(Y_FACTOR);
    for (k, factor) in [(1, Y_FACTOR), (2, y2), (4, square(y2))] {
        for y in 0..prev.h - k {
            let (a, b) = hashes.split_at_mut((y + k) * n);
            for (a, b) in a[y * n..][..n].iter_mut().zip(&b[..n]) {
                *a = a.wrapping_add(b.wrapping_mul(factor));
            }
        }
    }
    for (y, row) in hashes.chunks_exact(n).take(m).enumerate() {
        for (x, &hash) in row.iter().enumerate() {
            let (b, bit) = bucket(hash);
            if table.filter[b] >> bit & 1 == 0 {
                continue;
            }
            let mut next = table.heads[b];
            while let Some(e) = table.entries.get(next as usize) {
                if e.hash == hash {
                    votes.add(x as i32 - e.x as i32, y as i32 - e.y as i32);
                }
                next = e.next;
            }
        }
    }
}

/// Hashes the eight pixels starting at each position by doubling the length three times.
fn hash_row(dst: &mut [u32], src: &[u16]) {
    let n = dst.len();
    let mut t = [0u32; MAX_DIMENSION];
    let t = &mut t[..n + 7];
    for (t, &s) in t.iter_mut().zip(src) {
        *t = s as u32;
    }
    let x2 = square(X_FACTOR);
    for (k, factor, len) in [(1, X_FACTOR, n + 6), (2, x2, n + 4), (4, square(x2), n)] {
        for i in 0..len {
            t[i] = t[i].wrapping_add(t[i + k].wrapping_mul(factor));
        }
    }
    dst.copy_from_slice(&t[..n]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_offset_with_fixed_tie_break() {
        let (w, h) = (96, 80);
        let mut prev = Plane::new(w, h);
        let mut r = 1u32;
        for y in 0..h {
            for p in prev.row_mut(y) {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *p = (r >> 17) as u16;
            }
        }
        let mut cur = Plane::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let o = cur.at(x, y);
                cur.px[o] = prev.clamped(x as i32 + 5, y as i32 - 3);
            }
        }
        let blocks: Vec<Rect> = (0..h / 8 * (w / 8))
            .map(|i| Rect {
                x: i % (w / 8) * 8,
                y: i / (w / 8) * 8,
                w: 8,
                h: 8,
            })
            .collect();
        let mut out = Vec::new();
        let mut search = Search::new();
        search.run(&cur, &prev, &blocks, 24, &mut out);
        assert_eq!((out[0].dx, out[0].dy), (5, -3));

        let mut votes = Votes::new();
        for (dx, dy) in [(1, 0), (0, 1), (0, -1), (-1, 0), (0, 0), (2, 0), (2, 0)] {
            votes.add(dx, dy);
        }
        votes.add(65, 0);
        votes.add(0, -65);
        out.clear();
        votes.take_best(5, &mut out);
        let offsets: Vec<_> = out.iter().map(|m| (m.dx, m.dy)).collect();
        assert_eq!(offsets, [(2, 0), (-1, 0), (0, -1), (0, 1)]);
        assert!(votes.touched.is_empty() && votes.counts.iter().all(|&c| c == 0));
    }

    #[test]
    fn deliberate_collisions_are_limited() {
        let (w, h) = (1024, 128);
        let mut cur = Plane::new(w, h);
        let mut blocks = Vec::new();
        for i in 0..w * h / 64 {
            let (x, y) = (i % 128 * 8, i / 128 * 8);
            let o = cur.at(x, y);
            cur.px[o] = i as u16 + 1;
            // The hash is linear, so the last pixel can steer it.
            let last = X_FACTOR
                .wrapping_pow(7)
                .wrapping_mul(Y_FACTOR.wrapping_pow(7));
            let p = (0..=u16::MAX)
                .find(|&p| bucket((i as u32 + 1).wrapping_add(last.wrapping_mul(p as u32))).0 == 7);
            let o = cur.at(x + 7, y + 7);
            cur.px[o] = p.unwrap();
            blocks.push(Rect { x, y, w: 8, h: 8 });
        }
        let mut table = BlockTable::new();
        table.build(&cur, &blocks);
        assert!(
            table
                .heads
                .iter()
                .enumerate()
                .all(|(b, &e)| (e == END) == (b != 7))
        );
        assert_eq!(table.entries.len(), MAX_CHAIN as usize);
    }
}
