// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Hash tables that remember the last two colours seen in a context.
//!
//! A slot is a `u64`: bits 0 to 15 last colour, 16 to 31 the colour before,
//! 32 to 39 run length of the last colour, 40 to 47 run length of the colour
//! before, 48 to 63 check value of the context. Zero is an empty slot.

#[inline(always)]
pub(super) fn hash2(a: u64, b: u64) -> u64 {
    let h = (a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    (h ^ h >> 32).wrapping_mul(0xD6E8_FEB8_6659_FD93)
}

#[inline(always)]
pub(super) fn hash1(a: u64) -> u64 {
    let h = a.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    (h ^ h >> 32).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// A slot found for a context. `raw` is zero if the context is new.
#[derive(Clone, Copy)]
pub(super) struct Slot {
    index: usize,
    check: u64,
    pub raw: u64,
}

impl Slot {
    #[inline(always)]
    pub fn last(self) -> u32 {
        self.raw as u16 as u32
    }

    #[inline(always)]
    pub fn before(self) -> u32 {
        (self.raw >> 16) as u16 as u32
    }

    #[inline(always)]
    pub fn last_run(self) -> usize {
        (self.raw >> 32 & 0xff) as usize
    }

    #[inline(always)]
    pub fn before_run(self) -> usize {
        (self.raw >> 40 & 0xff) as usize
    }
}

#[inline(always)]
pub(super) fn lookup(t: &[u64], h: u64) -> Slot {
    let index = (h >> 40) as usize & (t.len() - 1);
    let check = (h & 0xffff) | 1;
    let (a, b) = (t[index], t[index ^ 1]);
    if a >> 48 == check {
        return Slot {
            index,
            check,
            raw: a,
        };
    }
    if b >> 48 == check {
        return Slot {
            index: index ^ 1,
            check,
            raw: b,
        };
    }
    let replace_neighbour = (a >> 32 & 0xff) > (b >> 32 & 0xff);
    Slot {
        index: index ^ replace_neighbour as usize,
        check,
        raw: 0,
    }
}

#[inline(always)]
pub(super) fn learn(t: &mut [u64], s: Slot, colour: u32) {
    let c = colour as u64;
    let new = if s.raw == 0 {
        c | 1 << 32
    } else {
        let last = s.raw & 0xffff;
        let run = s.raw >> 32 & 0xff;
        if last == c {
            (s.raw & 0xffff_ffff) | (run + 1).min(31) << 32 | (s.raw & 0xff << 40)
        } else {
            c | last << 16 | 1 << 32 | run.min(7) << 40
        }
    };
    t[s.index] = new & 0xffff_ffff_ffff | s.check << 48;
}
