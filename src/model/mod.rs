// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Adaptive pixel models. There is one per level, all share the colour coder.

mod colour;
mod direct;
mod fast;
mod history;
mod mixed;
mod squash;
#[cfg(feature = "3d")]
mod texture;

use crate::range::BitCoder;
use crate::{Config, Level};
use alloc::vec;
use alloc::vec::Vec;
use mixed::{INPUTS, UNUSED};
use squash::Tables;

/// Marks a missing colour candidate.
const NONE: u32 = 1 << 16;

/// Counter with probability one half that has seen nothing.
///
/// The upper 22 bits are the probability of a one, the lower 10 bits the
/// number of coded bits up to a limit, which sets the speed of adaptation.
pub(crate) const HALF: u32 = 1 << 31;

static RECIPROCAL: [u32; 1024] = {
    let mut t = [0; 1024];
    let mut i = 0;
    while i < 1024 {
        t[i] = 131072 / (2 * i as u32 + 3);
        i += 1;
    }
    t
};

#[inline(always)]
fn probability(c: u32) -> u32 {
    (c >> 16).clamp(24, 65512)
}

#[inline(always)]
fn adapt(c: &mut u32, bit: u32, limit: u32) {
    let n = *c & 1023;
    let p = (*c >> 10) as i64;
    let target = if bit != 0 { (1i64 << 22) - 1 } else { 0 };
    let p = p + (((target - p) * RECIPROCAL[n as usize] as i64) >> 16);
    *c = (p as u32) << 10 | if n < limit { n + 1 } else { limit };
}

#[inline(always)]
pub(crate) fn code<C: BitCoder>(rc: &mut C, c: &mut u32, bit: u32, limit: u32) -> u32 {
    let b = rc.bit(bit, probability(*c));
    adapt(c, b, limit);
    b
}

/// Codes a number of `bits` bits as a binary tree, which uses `1 << bits` contexts.
pub(crate) fn code_bits<C: BitCoder>(rc: &mut C, ctx: &mut [u32], bits: u32, v: u32) -> u32 {
    let mut node = 1usize;
    for i in (0..bits).rev() {
        node = node << 1 | code(rc, &mut ctx[node], v >> i & 1, 60) as usize;
    }
    node as u32 & ((1 << bits) - 1)
}

/// Pixels `from..to` of one row, as indices into three planes of the same
/// size. `alt` is the second prediction. An encoder finds the pixels to code
/// in `cur`; contexts only use those that come earlier in coding order.
pub(crate) struct Run<'a> {
    pub cur: &'a mut [u16],
    pub pred: &'a [u16],
    pub alt: &'a [u16],
    pub stride: usize,
    pub from: usize,
    pub to: usize,
}

/// State of all pixel contexts. Tables which the level does not use are empty.
pub(crate) struct Model {
    level: Level,
    order: &'static [u32],
    tables: Tables,
    slots: [Vec<u64>; 4],
    sure: Vec<u32>,
    hit: Vec<u32>,
    counters: Vec<u32>,
    weights: Vec<[i32; INPUTS]>,
    tree: Vec<u32>,
    tree_ctx: Vec<u32>,
    tree_weights: Vec<[i32; 4]>,
    #[cfg(feature = "3d")]
    texture: Option<texture::Texture>,
}

impl Model {
    pub fn new(config: &Config) -> Self {
        let level = config.level;
        let order = colour::bit_order(config.format);
        let larger = 2 * config.is_3d() as u32;
        let (used, slots) = match level {
            Level::Fast => (1, 1 << (15 + larger)),
            Level::Default => (3, 1 << (16 + larger)),
            Level::Max => (4, 1 << (16 + larger)),
        };
        let direct = level == Level::Default;
        let mixed = level == Level::Max;
        let size = |used: bool, n: usize| if used { n } else { 0 };
        let mut m = Self {
            level,
            order,
            tables: Tables::new(),
            slots: core::array::from_fn(|i| vec![0; size(i < used, slots)]),
            sure: vec![0; 1 << 14],
            hit: vec![0; size(direct, 1 << 16)],
            counters: vec![0; size(mixed, UNUSED + 1)],
            weights: vec![[0; INPUTS]; size(mixed, 128)],
            tree: vec![0; 1 << order.len()],
            tree_ctx: vec![0; size(mixed, 3 << 14)],
            tree_weights: vec![[0; 4]; size(mixed, order.len())],
            #[cfg(feature = "3d")]
            texture: config
                .is_3d()
                .then(|| texture::Texture::new(level, config.format)),
        };
        m.reset();
        m
    }

    pub fn reset(&mut self) {
        for s in &mut self.slots {
            s.fill(0);
        }
        self.sure.fill(0xF000_0000);
        self.hit.fill(0xC000_0000);
        for (i, c) in self.counters.iter_mut().enumerate() {
            *c = if i >> 6 & 1 == 1 {
                0xE000_0000
            } else {
                0x1000_0000
            };
        }
        if let Some(c) = self.counters.get_mut(UNUSED) {
            *c = HALF;
        }
        self.weights.fill([(1 << 16) * 20 / 120; INPUTS]);
        self.tree.fill(HALF);
        self.tree_ctx.fill(HALF);
        self.tree_weights.fill([(1 << 16) * 4 / 10; 4]);
        #[cfg(feature = "3d")]
        if let Some(t) = &mut self.texture {
            t.reset();
        }
    }

    /// Codes the pixels of `run`. A decoder writes them to `run.cur`.
    pub fn code<C: BitCoder>(&mut self, rc: &mut C, run: Run<'_>, inter: bool) {
        match (self.level, inter) {
            (Level::Fast, false) => self.code_fast::<C, false>(rc, run),
            (Level::Fast, true) => self.code_fast::<C, true>(rc, run),
            (Level::Default, false) => self.code_direct::<C, false>(rc, run),
            (Level::Default, true) => self.code_direct::<C, true>(rc, run),
            (Level::Max, false) => self.code_mixed::<C, false>(rc, run),
            (Level::Max, true) => self.code_mixed::<C, true>(rc, run),
        }
    }
}
