// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::fast::grade;
use super::history::{Slot, hash1, learn, lookup};
use super::{Model, NONE, Run, adapt, code, probability};
use crate::range::BitCoder;

impl Model {
    /// Pixel model of [`Level::Default`](crate::Level::Default): three context
    /// tables and a list of candidates.
    #[inline(always)]
    pub(super) fn code_direct<C: BitCoder, const INTER: bool>(&mut self, rc: &mut C, run: Run<'_>) {
        let Run {
            cur,
            pred,
            alt,
            stride,
            from,
            to,
        } = run;
        let start = from - 2 * stride - 2;
        let len = to - from + 2;
        let (above, line) = cur.split_at_mut(from - 2);
        let nn_row = &above[start..][..len];
        let n_row = &above[start + stride..][..len + 2];
        let line = &mut line[..len];
        let p_row = &pred[from - 2..][..len + 2];
        let pn_row = &pred[from - 2 - stride..][..len + 2];
        let ps_row = &pred[from - 2 + stride..][..len];
        let a_row = &alt[from - 2..][..len];
        for x in 2..len {
            let actual = line[x] as u32;
            let (w, ww) = (line[x - 1] as u32, line[x - 2] as u32);
            let (n, nw, ne) = (n_row[x] as u32, n_row[x - 1] as u32, n_row[x + 1] as u32);
            let nn = nn_row[x] as u32;
            let near = w as u64 | (n as u64) << 16 | (nw as u64) << 32 | (ne as u64) << 48;
            let far = ((ww | nn << 16) as u64).wrapping_mul(0xA24B_AED4_963E_E407);
            let s2 = lookup(&self.slots[0], hash1(near.wrapping_add(far)));
            let s3 = lookup(
                &self.slots[1],
                hash1(w as u64 | (n as u64) << 16 | (ne as u64) << 32),
            );
            let v = s2.last();
            let v3 = s3.last();
            let p = p_row[x] as u32;
            let m = if INTER {
                (w != p_row[x - 1] as u32) as usize
                    | ((n != pn_row[x] as u32) as usize) << 1
                    | ((nw != pn_row[x - 1] as u32) as usize) << 2
                    | ((ne != pn_row[x + 1] as u32) as usize) << 3
            } else {
                (w == nw) as usize
                    | ((n == nw) as usize) << 1
                    | ((n == ne) as usize) << 2
                    | ((w == ww) as usize) << 3
            };
            let g2 = grade(s2.last_run());
            let g3 = grade(s3.last_run());
            let u2 = (s2.before_run() != 0) as usize;
            let base = (INTER as usize) << 12;
            let mut dead = [NONE; 8];
            let mut result = NONE;
            let mut rank = 0;
            if g2 != 0 && v3 == v && (!INTER || p == v) {
                let eqs = if INTER {
                    (p_row[x + 1] as u32 == p) as usize
                        | ((ps_row[x] as u32 == p) as usize) << 1
                        | ((w == p) as usize) << 2
                        | ((n == p) as usize) << 3
                } else {
                    (ne == n_row[x + 2] as u32) as usize
                        | ((nn == n) as usize) << 1
                        | ((w == n) as usize) << 2
                        | ((v == w) as usize) << 3
                };
                let k = base | m << 7 | u2 << 6 | (g3 / 2) << 3 | g2;
                let k2 = 1 << 13 | base >> 1 | eqs << 5 | (g2 >> 1) << 3 | (g3 >> 1) << 1 | u2;
                let pr = (probability(self.sure[k]) + probability(self.sure[k2])) >> 1;
                let b = rc.bit((actual == v) as u32, pr);
                adapt(&mut self.sure[k], b, 250);
                adapt(&mut self.sure[k2], b, 250);
                if b != 0 {
                    result = v;
                } else {
                    dead[0] = v;
                    rank = 1;
                }
            }
            if result == NONE {
                let last = |s: Slot| if s.last_run() != 0 { s.last() } else { NONE };
                let before = |s: Slot| {
                    if s.before_run() != 0 {
                        s.before()
                    } else {
                        NONE
                    }
                };
                let mut s4 = s3;
                let mut list = [NONE; 9];
                let eq = (w == n) as usize | ((n == ne) as usize) << 1 | ((w == nw) as usize) << 2;
                let a = a_row[x] as u32;
                let (c2, d2) = (last(s2), before(s2));
                let (c3, d3) = (last(s3), before(s3));
                if INTER {
                    let ahead = (p_row[x + 1] ^ ps_row[x].rotate_left(7)) as u64;
                    s4 = lookup(
                        &self.slots[2],
                        hash1(w as u64 | (n as u64) << 16 | (p as u64) << 32 | ahead << 48),
                    );
                    let (c4, d4) = (last(s4), before(s4));
                    list = match m & 3 {
                        0 => [c4, p, c2, c3, w, n, a, d4, d2],
                        3 => [c4, c2, c3, p, a, w, n, d2, d3],
                        _ => [c4, a, p, c2, c3, w, d4, d2, n],
                    };
                } else {
                    list[..8].copy_from_slice(&[c2, c3, w, n, d2, d3, nw, ne]);
                }
                for (i, &c) in list.iter().enumerate() {
                    if c == NONE || dead.contains(&c) {
                        continue;
                    }
                    let same =
                        (c == c2) as usize | ((c == c3) as usize) << 1 | ((c == w) as usize) << 2;
                    let extra = if INTER {
                        m & 3 | ((c == p) as usize) << 2 | ((c == n) as usize) << 3
                    } else {
                        eq | ((c == n) as usize) << 3
                    };
                    let confidence = if INTER && c == s4.last() {
                        grade(s4.last_run()).min(3)
                    } else if same & 1 != 0 {
                        g2.min(3)
                    } else if same & 2 != 0 {
                        g3.min(3)
                    } else {
                        0
                    };
                    let k = base
                        | i.min(7) << 13
                        | confidence << 8
                        | extra << 4
                        | same << 1
                        | (rank != 0) as usize;
                    if code(rc, &mut self.hit[k], (actual == c) as u32, 250) != 0 {
                        result = c;
                        break;
                    }
                    dead[rank & 7] = c;
                    rank += 1;
                }
                if result == NONE {
                    let p = if INTER { p } else { nw };
                    result = self.colour::<C, false>(rc, actual, [w, n, p]);
                }
                if INTER {
                    learn(&mut self.slots[2], s4, result);
                }
            }
            line[x] = result as u16;
            learn(&mut self.slots[0], s2, result);
            learn(&mut self.slots[1], s3, result);
        }
    }
}
