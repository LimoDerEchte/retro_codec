// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Explicit colours of the 3D mode, where they take about half of a packet.

use super::squash::Tables;
use super::{HALF, adapt};
use crate::range::BitCoder;
use crate::{Level, PixelFormat};
use alloc::vec;
use alloc::vec::Vec;

const CONTEXTS: usize = 8;
const TABLE_BITS: u32 = 16;
/// Bits that share a group of 16 neighbouring counters.
const GROUP: usize = 4;
/// Level Default uses the first five contexts, and for the last bits only two.
const FEW: usize = 5;
const LAST: usize = 2;
const LAST_FROM: usize = 12;

pub(super) struct Texture {
    all: bool,
    green: u32,
    counters: Vec<u32>,
    weights: [[i32; CONTEXTS + 1]; 16],
}

impl Texture {
    pub fn new(level: Level, format: PixelFormat) -> Self {
        let all = level == Level::Max;
        let used = if all { CONTEXTS } else { FEW };
        Self {
            all,
            green: format.channels()[1].1.count_ones() - 5,
            counters: vec![HALF; used << TABLE_BITS],
            weights: [[0; CONTEXTS + 1]; 16],
        }
    }

    pub fn reset(&mut self) {
        self.counters.fill(HALF);
        self.weights = [[(1 << 16) / 5; CONTEXTS + 1]; 16];
    }

    fn keys(&self, [w, n, p]: [u32; 3]) -> [u64; CONTEXTS] {
        let split = |c: u32| {
            [
                c >> (10 + self.green) & 31,
                c >> (5 + self.green) & 31,
                c & 31,
            ]
        };
        let (cw, cn, cp) = (split(w), split(n), split(p));
        let mean = |a: [u32; 3], b: [u32; 3], shift: u32| {
            (0..3).fold(0, |k, i| k << 5 | (a[i] + b[i]) >> shift)
        };
        [
            w,
            mean(cw, cp, 2),
            p,
            mean(cw, cn, 2),
            mean(cw, cn, 3) << 15 | mean(cp, cp, 3),
            n,
            mean(cn, cp, 2),
            w << 16 | n,
        ]
        .map(|k| (k as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    /// Codes a colour in the bit order `order`. The contexts are the left and
    /// the upper pixel, and the prediction or in a keyframe the upper left pixel.
    pub fn code<C: BitCoder>(
        &mut self,
        rc: &mut C,
        tables: &Tables,
        tree: &mut [u32],
        order: &[u32],
        v: u32,
        near: [u32; 3],
    ) -> u32 {
        let keys = self.keys(near);
        let mut node = 1usize;
        let mut out = 0;
        for (g, shifts) in order.chunks(GROUP).enumerate() {
            let first = g * GROUP;
            let group = if self.all {
                Self::group::<C, CONTEXTS>
            } else if first < LAST_FROM {
                Self::group::<C, FEW>
            } else {
                Self::group::<C, LAST>
            };
            let bits = shifts.iter().fold(0, |b, &s| b << 1 | v >> s & 1);
            node = group(
                self,
                rc,
                tables,
                tree,
                &keys,
                node,
                first,
                shifts.len(),
                bits,
            );
            for (i, &s) in shifts.iter().rev().enumerate() {
                out |= (node as u32 >> i & 1) << s;
            }
        }
        out
    }

    /// Codes up to four bits, the highest first, with the first `N` contexts.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn group<C: BitCoder, const N: usize>(
        &mut self,
        rc: &mut C,
        tables: &Tables,
        tree: &mut [u32],
        keys: &[u64; CONTEXTS],
        mut node: usize,
        first: usize,
        len: usize,
        bits: u32,
    ) -> usize {
        let lines: [usize; N] = core::array::from_fn(|k| {
            let h = (keys[k] ^ node as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
            k << TABLE_BITS | (h >> (64 - TABLE_BITS)) as usize & !15
        });
        let mut part = 1;
        for i in 0..len {
            let own = tables.stretch(tree[node] >> 16);
            let st = lines.map(|l| tables.stretch(self.counters[l | part] >> 16));
            let weights = &mut self.weights[first + i];
            let mut dot = (weights[0] >> 2).wrapping_mul(own);
            for (w, s) in weights[1..].iter().zip(&st) {
                dot = dot.wrapping_add((w >> 2).wrapping_mul(*s));
            }
            let p = tables.squash(dot >> 14).clamp(24, 65512);
            let b = rc.bit(bits >> (len - 1 - i) & 1, p);
            let err = ((b << 16) as i32 - p as i32) >> 2;
            for (w, s) in weights.iter_mut().zip([own].iter().chain(&st)) {
                *w = (*w + ((s * err) >> 11)).clamp(-(1 << 17), 1 << 17);
            }
            for l in lines {
                adapt(&mut self.counters[l | part], b, 30);
            }
            adapt(&mut tree[node], b, 60);
            node = node << 1 | b as usize;
            part = part << 1 | b as usize;
        }
        node
    }
}
