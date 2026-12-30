// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::history::{Slot, hash2, learn, lookup};
use super::{HALF, Model, NONE, Run, adapt, code};
use crate::range::BitCoder;

/// Number of candidates, each of which is also an input of the mixer.
pub(super) const INPUTS: usize = 14;
/// Index of the counter for inputs without a candidate.
pub(super) const UNUSED: usize = INPUTS << 9;

/// The two colours of a slot, each with its context.
#[inline(always)]
fn candidates(s: Slot) -> [(u32, usize); 2] {
    if s.raw == 0 {
        return [(NONE, 0); 2];
    }
    let (n0, n1) = (s.last_run(), s.before_run());
    let q = match n0 {
        0..=5 => n0,
        6..=8 => 6,
        9..=15 => 7,
        16..=30 => 8,
        _ => 9,
    };
    let before = if n1 == 0 { NONE } else { s.before() };
    [
        (s.last(), q + 10 * n1.min(4)),
        (before, n1.min(7) + 8 * n0.min(7)),
    ]
}

impl Model {
    /// Pixel model of [`Level::Max`](crate::Level::Max): four context tables
    /// and a mixer that weights all candidates.
    #[inline(always)]
    pub(super) fn code_mixed<C: BitCoder, const INTER: bool>(&mut self, rc: &mut C, run: Run<'_>) {
        let Run {
            cur,
            pred,
            alt,
            stride,
            from,
            to,
        } = run;
        for o in from..to {
            let g = |i: usize| cur[i] as u32;
            let (w, ww) = (g(o - 1), g(o - 2));
            let (n, nw, ne) = (g(o - stride), g(o - stride - 1), g(o - stride + 1));
            let nn = g(o - 2 * stride);
            let actual = g(o);
            let near = w as u64 | (n as u64) << 16 | (nw as u64) << 32 | (ne as u64) << 48;
            let s2 = lookup(&self.slots[0], hash2(near, (ww | nn << 16) as u64));
            let s3 = lookup(
                &self.slots[1],
                hash2(w as u64 | (n as u64) << 16 | (ne as u64) << 32, 7),
            );
            let s4;
            let s5;
            let mut cand = [NONE; INPUTS];
            let mut ctx = [0usize; INPUTS];
            let mut put = |i: usize, (c, x): (u32, usize)| {
                cand[i] = c;
                ctx[i] = x;
            };
            let weight_set = if INTER {
                let q = |i: usize| pred[i] as u32;
                let r = |i: usize| alt[i] as u32;
                let (p, a) = (q(o), r(o));
                let m = (w != q(o - 1)) as usize
                    | ((n != q(o - stride)) as usize) << 1
                    | ((nw != q(o - stride - 1)) as usize) << 2
                    | ((ne != q(o - stride + 1)) as usize) << 3
                    | ((ww != q(o - 2)) as usize) << 4
                    | ((nn != q(o - 2 * stride)) as usize) << 5;
                put(0, (p, m));
                let x = (w != r(o - 1)) as usize
                    | ((n != r(o - stride)) as usize) << 1
                    | ((ne != r(o - stride + 1)) as usize) << 2
                    | (m & 3) << 3
                    | ((a == p) as usize) << 5;
                put(1, (a, x));
                s4 = lookup(
                    &self.slots[2],
                    hash2(
                        w as u64 | (n as u64) << 16 | (p as u64) << 32 | (q(o + 1) as u64) << 48,
                        q(o + stride) as u64,
                    ),
                );
                s5 = lookup(
                    &self.slots[3],
                    hash2(p as u64 | (a as u64) << 16 | (w as u64) << 32, n as u64),
                );
                let [last, before] = candidates(s5);
                put(12, last);
                put(13, before);
                (1 + (m & 3)).min(3)
            } else {
                let nee = g(o + 2 - stride) as u64;
                let nne = g(o + 1 - 2 * stride) as u64;
                let www = g(o - 3) as u64;
                let far = ww as u64 | (nn as u64) << 16 | nee << 32 | (nne ^ www << 5) << 48;
                s4 = lookup(&self.slots[2], hash2(near, far));
                s5 = lookup(&self.slots[3], hash2(w as u64 | (n as u64) << 16, 3));
                let [last, before] = candidates(s5);
                put(0, last);
                put(1, before);
                (w == n) as usize | ((n == ne) as usize) << 1
            };
            for (i, s) in [(2, s2), (3, s3), (4, s4)] {
                let [last, before] = candidates(s);
                put(i, last);
                put(i + 5, before);
            }
            let x = (w == nw) as usize
                | ((n == nw) as usize) << 1
                | ((n == ne) as usize) << 2
                | ((w == ww) as usize) << 3
                | ((n == nn) as usize) << 4
                | ((w == n) as usize) << 5;
            put(5, (w, x));
            put(6, (n, x));
            put(10, (nw, x));
            put(11, (ne, x));

            let mut rank = 0usize;
            let mut result = NONE;
            let v = s2.last();
            if s2.last_run() >= 6
                && s3.raw != 0
                && s3.last() == v
                && (!INTER || pred[o] as u32 == v)
            {
                let k = ctx[2] % 10
                    + if INTER {
                        200 + ctx[0] * 10
                    } else {
                        weight_set * 10
                    };
                if code(rc, &mut self.sure[k], (actual == v) as u32, 250) != 0 {
                    cur[o] = v as u16;
                    learn(&mut self.slots[0], s2, v);
                    learn(&mut self.slots[1], s3, v);
                    continue;
                }
                rank = 1;
                remove(&mut cand, v);
            }
            let mut base = [0usize; INPUTS];
            for i in 0..INPUTS {
                base[i] = i << 9 | ctx[i];
            }
            while rank < 5 {
                let tries = rank.min(3);
                let mut best = 0;
                // Stays the choice if its counter has reached zero.
                let mut c = cand[0];
                for i in 0..INPUTS {
                    let p = self.counters[base[i] | tries << 7 | 64] >> 10 << 4 | i as u32;
                    if cand[i] != NONE && p > best {
                        best = p;
                        c = cand[i];
                    }
                }
                if c == NONE {
                    break;
                }
                let mut agree = 0;
                let mut st = [0i32; INPUTS];
                let mut ix = [0usize; INPUTS];
                for i in 0..INPUTS {
                    let hit = (cand[i] == c) as usize;
                    agree += hit;
                    let k = base[i] | tries << 7 | hit << 6;
                    ix[i] = if cand[i] != NONE { k } else { UNUSED };
                    st[i] = self.tables.stretch(self.counters[ix[i]] >> 16);
                }
                let ws = &mut self.weights[tries << 5 | agree.min(7) << 2 | weight_set];
                let mut dot = 0i32;
                for i in 0..INPUTS {
                    dot = dot.wrapping_add((ws[i] >> 2).wrapping_mul(st[i]));
                }
                let p = self.tables.squash(dot >> 14).clamp(16, 65520);
                let b = rc.bit((actual == c) as u32, p);
                let err = ((b << 16) as i32 - p as i32) >> 2;
                for i in 0..INPUTS {
                    ws[i] = (ws[i] + ((st[i] * err) >> 12)).clamp(-(1 << 17), 1 << 17);
                    adapt(&mut self.counters[ix[i]], b, 250);
                }
                self.counters[UNUSED] = HALF;
                if b != 0 {
                    result = c;
                    break;
                }
                remove(&mut cand, c);
                rank += 1;
            }
            if result == NONE {
                let p = if INTER { pred[o] as u32 } else { nw };
                result = self.colour::<C, true>(rc, actual, [w, n, p]);
            }
            cur[o] = result as u16;
            learn(&mut self.slots[0], s2, result);
            learn(&mut self.slots[1], s3, result);
            learn(&mut self.slots[2], s4, result);
            learn(&mut self.slots[3], s5, result);
        }
    }
}

#[inline(always)]
fn remove(cand: &mut [u32; INPUTS], c: u32) {
    for x in cand {
        if *x == c {
            *x = NONE;
        }
    }
}
