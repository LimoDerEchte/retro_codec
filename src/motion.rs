// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::plane::{Plane, Rect};

/// Where a block is copied from: an offset in one of the reference pictures,
/// optionally followed by the colour map.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Motion {
    pub dx: i16,
    pub dy: i16,
    pub reference: u8,
    pub mapped: bool,
}

#[inline(always)]
fn inside(p: &Plane, r: Rect, m: Motion) -> bool {
    let x = r.x as i32 + m.dx as i32;
    let y = r.y as i32 + m.dy as i32;
    x >= 0 && y >= 0 && x as usize + r.w <= p.w && y as usize + r.h <= p.h
}

pub(crate) fn predict(dst: &mut Plane, src: &Plane, r: Rect, m: Motion, map: &[u16]) {
    let fast = inside(src, r, m);
    for y in r.y..r.y + r.h {
        let o = dst.at(r.x, y);
        let sy = y as i32 + m.dy as i32;
        let out = &mut dst.px[o..o + r.w];
        if fast {
            let s = src.at((r.x as i32 + m.dx as i32) as usize, sy as usize);
            let line = &src.px[s..s + r.w];
            // The fixed length lets the compiler use a single vector move.
            if let (Ok(d), Ok(s)) = (
                <&mut [u16; 8]>::try_from(&mut *out),
                <&[u16; 8]>::try_from(line),
            ) {
                *d = *s;
            } else {
                out.copy_from_slice(line);
            }
        } else {
            for (i, d) in out.iter_mut().enumerate() {
                *d = src.clamped((r.x + i) as i32 + m.dx as i32, sy);
            }
        }
        if m.mapped {
            for d in out.iter_mut() {
                *d = map[*d as usize];
            }
        }
    }
}

/// Counts wrong pixels of a prediction and stops after the row in which `limit` is reached.
pub(crate) fn mismatches(
    cur: &Plane,
    src: &Plane,
    r: Rect,
    m: Motion,
    map: &[u16],
    limit: u32,
) -> u32 {
    let fast = inside(src, r, m) && !m.mapped;
    let mut bad = 0;
    for y in r.y..r.y + r.h {
        let o = cur.at(r.x, y);
        let a = &cur.px[o..o + r.w];
        let sy = y as i32 + m.dy as i32;
        if fast {
            let s = src.at((r.x as i32 + m.dx as i32) as usize, sy as usize);
            let b = &src.px[s..s + r.w];
            if let (Ok(a), Ok(b)) = (<&[u16; 8]>::try_from(a), <&[u16; 8]>::try_from(b)) {
                let n: u16 = a.iter().zip(b).map(|(a, b)| (a != b) as u16).sum();
                bad += n as u32;
            } else {
                bad += a.iter().zip(b).map(|(a, b)| (a != b) as u32).sum::<u32>();
            }
        } else {
            for (i, a) in a.iter().enumerate() {
                let mut p = src.clamped((r.x + i) as i32 + m.dx as i32, sy);
                if m.mapped {
                    p = map[p as usize];
                }
                bad += (*a != p) as u32;
            }
        }
        if bad >= limit {
            break;
        }
    }
    bad
}

#[inline(always)]
fn eight(p: &Plane, o: usize) -> u128 {
    p.px[o..o + 8]
        .iter()
        .enumerate()
        .fold(0, |v, (i, &x)| v | (x as u128) << (16 * i))
}

/// Tells whether the prediction is exact.
#[inline]
pub(crate) fn same(cur: &Plane, src: &Plane, r: Rect, m: Motion, map: &[u16]) -> bool {
    if r.w != 8 || m.mapped || !inside(src, r, m) {
        return mismatches(cur, src, r, m, map, 1) == 0;
    }
    let mut a = cur.at(r.x, r.y);
    let mut b = src.at(
        (r.x as i32 + m.dx as i32) as usize,
        (r.y as i32 + m.dy as i32) as usize,
    );
    for _ in 0..r.h {
        if eight(cur, a) != eight(src, b) {
            return false;
        }
        a += cur.stride;
        b += src.stride;
    }
    true
}
