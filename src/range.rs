// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use alloc::vec::Vec;

pub(crate) trait BitCoder {
    fn bit(&mut self, bit: u32, p1: u32) -> u32;
    fn failed(&self) -> bool;
}

pub(crate) struct RangeEncoder<'a> {
    out: &'a mut Vec<u8>,
    start: usize,
    low: u32,
    range: u32,
}

impl<'a> RangeEncoder<'a> {
    pub fn new(out: &'a mut Vec<u8>) -> Self {
        let start = out.len();
        Self {
            out,
            start,
            low: 0,
            range: u32::MAX,
        }
    }

    #[cold]
    fn carry(&mut self) {
        for b in self.out[self.start..].iter_mut().rev() {
            *b = b.wrapping_add(1);
            if *b != 0 {
                break;
            }
        }
    }

    pub fn finish(mut self) {
        for n in 0..=4u32 {
            let mask = if n == 4 { 0 } else { u32::MAX >> (8 * n) };
            let (sum, over) = self.low.overflowing_add(mask);
            let v = sum & !mask;
            if v.wrapping_sub(self.low) < self.range {
                if over {
                    self.carry();
                }
                for i in 0..n {
                    self.out.push((v >> (24 - 8 * i)) as u8);
                }
                break;
            }
        }
        for _ in 0..4 {
            if self.out.len() > self.start && self.out.last() == Some(&0) {
                self.out.pop();
            }
        }
    }
}

impl BitCoder for RangeEncoder<'_> {
    #[inline(always)]
    fn bit(&mut self, bit: u32, p1: u32) -> u32 {
        let bound = ((self.range as u64 * p1 as u64) >> 16) as u32;
        if bit != 0 {
            self.range = bound;
        } else {
            let (l, over) = self.low.overflowing_add(bound);
            self.low = l;
            self.range -= bound;
            if over {
                self.carry();
            }
        }
        while self.range < 1 << 24 {
            self.out.push((self.low >> 24) as u8);
            self.low <<= 8;
            self.range <<= 8;
        }
        bit
    }

    #[inline(always)]
    fn failed(&self) -> bool {
        false
    }
}

pub(crate) struct RangeDecoder<'a> {
    data: &'a [u8],
    pos: usize,
    code: u32,
    range: u32,
}

impl<'a> RangeDecoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut d = Self {
            data,
            pos: 0,
            code: 0,
            range: u32::MAX,
        };
        for _ in 0..4 {
            d.code = d.code << 8 | d.next();
        }
        d
    }

    #[inline(always)]
    fn next(&mut self) -> u32 {
        let b = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        b as u32
    }
}

impl BitCoder for RangeDecoder<'_> {
    #[inline(always)]
    fn bit(&mut self, _: u32, p1: u32) -> u32 {
        let bound = ((self.range as u64 * p1 as u64) >> 16) as u32;
        let bit = if self.code < bound {
            self.range = bound;
            1
        } else {
            self.code -= bound;
            self.range -= bound;
            0
        };
        while self.range < 1 << 24 {
            self.code = self.code << 8 | self.next();
            self.range <<= 8;
        }
        bit
    }

    #[inline(always)]
    fn failed(&self) -> bool {
        self.pos > self.data.len() + 8
    }
}
