// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::history::{hash1, learn, lookup};
use super::{Model, NONE, Run, code};
use crate::range::BitCoder;

impl Model {
    /// Pixel model of [`Level::Fast`](crate::Level::Fast): one context table
    /// and a list of candidates.
    #[inline(always)]
    pub(super) fn code_fast<C: BitCoder, const INTER: bool>(&mut self, rc: &mut C, run: Run<'_>) {
        let Run {
            cur,
            pred,
            alt,
            stride,
            from,
            to,
        } = run;
        let len = to - from + 2;
        let (above, line) = cur.split_at_mut(from - 2);
        let n_row = &above[from - stride - 2..][..len + 1];
        let line = &mut line[..len];
        let p_row = &pred[from - 2..][..len];
        let pn_row = &pred[from - 2 - stride..][..len];
        let a_row = &alt[from - 2..][..len];
        for x in 2..len {
            let actual = line[x] as u32;
            let (w, ww) = (line[x - 1] as u32, line[x - 2] as u32);
            let (n, nw, ne) = (n_row[x] as u32, n_row[x - 1] as u32, n_row[x + 1] as u32);
            let p = p_row[x] as u32;
            let m = if INTER {
                (w != p_row[x - 1] as u32) as usize | ((n != pn_row[x] as u32) as usize) << 1
            } else {
                0
            };
            let base = (INTER as usize) << 12;
            if w == n && nw == ne && n == nw && (!INTER || p == w) {
                let k = base | m << 1 | (ww == w) as usize;
                if code(rc, &mut self.sure[k], (actual == w) as u32, 250) != 0 {
                    line[x] = w as u16;
                    continue;
                }
            }
            let near = w as u64 | (n as u64) << 16 | (nw as u64) << 32 | (ne as u64) << 48;
            let s = lookup(&self.slots[0], hash1(near));
            let g = grade(s.last_run());
            let v = if s.raw != 0 { s.last() } else { NONE };
            let d = if s.before_run() != 0 {
                s.before()
            } else {
                NONE
            };
            let list = if !INTER {
                [v, w, n, d, ne, nw, NONE]
            } else if m == 0 {
                [p, v, w, n, a_row[x] as u32, d, ne]
            } else {
                [v, p, a_row[x] as u32, w, n, d, ne]
            };
            let mut result = NONE;
            let mut dead = [NONE; 8];
            for (i, &c) in list.iter().enumerate() {
                if c == NONE || dead.contains(&c) {
                    continue;
                }
                let same = (c == v) as usize
                    | ((c == w) as usize) << 1
                    | ((c == n) as usize) << 2
                    | ((INTER && c == p) as usize) << 3;
                let k = base | 1 << 11 | i.min(3) << 9 | same << 5 | m << 3 | g;
                if code(rc, &mut self.sure[k], (actual == c) as u32, 250) != 0 {
                    result = c;
                    break;
                }
                dead[i] = c;
            }
            if result == NONE {
                let p = if INTER { p } else { nw };
                result = self.colour::<C, false>(rc, actual, [w, n, p]);
            }
            line[x] = result as u16;
            learn(&mut self.slots[0], s, result);
        }
    }
}

/// Reduces a run length to three bits.
#[inline(always)]
pub(super) fn grade(run: usize) -> usize {
    const GRADES: [u8; 32] = {
        let mut g = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            g[i] = match i {
                0..=2 => i as u8,
                3..=4 => 3,
                5..=8 => 4,
                9..=16 => 5,
                17..=30 => 6,
                _ => 7,
            };
            i += 1;
        }
        g
    };
    GRADES[run & 31] as usize
}
