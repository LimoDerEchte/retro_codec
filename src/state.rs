// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::model::{HALF, Model, Run, code, code_bits};
use crate::motion::{Motion, predict};
use crate::plane::{Plane, Rect};
use crate::range::BitCoder;
use crate::{Config, Error};
use alloc::vec;
use alloc::vec::Vec;
use core::mem;

pub(crate) const BLOCK: usize = 8;
pub(crate) const MAX_ENTRIES: usize = 16;

const COUNT_BITS: u32 = 4;
const REFERENCE_BITS: u32 = 4;
const OFFSET_BITS: u32 = 8;
const OFFSET_BIAS: i16 = 128;

/// Decision for one block: index of its motion, and whether pixels follow.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Mode {
    pub entry: u8,
    pub coded: bool,
}

/// Everything that encoder and decoder have to keep identical.
///
/// The `code_*` functions serve both sides: with an encoder the values are
/// read from the state, with a decoder they are written to it.
pub(crate) struct State {
    pub config: Config,
    pub cols: usize,
    pub rows: usize,
    model: Model,
    /// Reference pictures, the latest first.
    pub refs: Vec<Plane>,
    pub cur: Plane,
    pred: Plane,
    /// Second prediction. It is only updated for blocks with coded pixels and
    /// keeps its content elsewhere, which later contexts depend on.
    alt: Plane,
    pub entries: Vec<Motion>,
    pub modes: Vec<Mode>,
    last_coded: Vec<bool>,
    pub map: Vec<u16>,
    colours: Vec<u16>,
    seen: Vec<u64>,
    ctx_coded: Vec<u32>,
    ctx_entry: Vec<u32>,
    ctx_motion: Vec<u32>,
    ctx_map: Vec<u32>,
    pub chain: u32,
    pub sequence: u8,
}

impl State {
    /// Requires a valid configuration.
    pub fn new(config: Config) -> Self {
        let (w, h) = (config.width, config.height);
        let (cols, rows) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
        let plane = Plane::new(w, h);
        Self {
            config,
            cols,
            rows,
            model: Model::new(config.level, config.format),
            refs: vec![plane.clone(); config.level.references()],
            cur: plane.clone(),
            pred: plane.clone(),
            alt: plane,
            entries: Vec::with_capacity(MAX_ENTRIES + 1),
            modes: vec![Mode::default(); cols * rows],
            last_coded: vec![false; cols * rows],
            map: vec![0; 1 << 16],
            colours: Vec::new(),
            seen: vec![0; 1024],
            ctx_coded: vec![HALF; 32],
            ctx_entry: vec![HALF; 32],
            ctx_motion: vec![HALF; 2048],
            ctx_map: vec![HALF; 480],
            chain: 0,
            sequence: 0,
        }
    }

    pub fn reset(&mut self) {
        self.model.reset();
        for c in [
            &mut self.ctx_coded,
            &mut self.ctx_entry,
            &mut self.ctx_motion,
            &mut self.ctx_map,
        ] {
            c.fill(HALF);
        }
        for r in self.refs.iter_mut().chain([&mut self.pred, &mut self.alt]) {
            r.px.fill(0);
        }
        self.last_coded.fill(false);
        self.chain = 0;
    }

    pub fn rect(&self, bx: usize, by: usize) -> Rect {
        let (x, y) = (bx * BLOCK, by * BLOCK);
        Rect {
            x,
            y,
            w: BLOCK.min(self.cur.w - x),
            h: BLOCK.min(self.cur.h - y),
        }
    }

    /// Makes the current picture the latest reference.
    pub fn push_reference(&mut self) {
        self.refs.rotate_right(1);
        mem::swap(&mut self.refs[0], &mut self.cur);
    }

    /// The picture before the latest reference, directly after [`push_reference`](Self::push_reference).
    pub fn previous(&self) -> &Plane {
        self.refs.get(1).unwrap_or(&self.cur)
    }

    pub fn has_map(&self) -> bool {
        self.entries.iter().any(|e| e.mapped)
    }

    /// Lists the colours of the latest reference in ascending order.
    fn collect_colours(&mut self) {
        self.seen.fill(0);
        self.colours.clear();
        for y in 0..self.cur.h {
            for &p in self.refs[0].row(y) {
                self.seen[p as usize >> 6] |= 1 << (p & 63);
            }
        }
        for (i, &bits) in self.seen.iter().enumerate() {
            let mut b = bits;
            while b != 0 {
                self.colours
                    .push((i as u32 * 64 + b.trailing_zeros()) as u16);
                b &= b - 1;
            }
        }
    }

    /// Codes the colour map for all colours of the latest reference.
    ///
    /// An encoder passes its wishes in `want`: the new colour in the lower 16
    /// bits, and zero above if any new colour will do.
    pub fn code_map<C: BitCoder>(&mut self, rc: &mut C, want: Option<&[u32]>) {
        const UNKNOWN: i32 = i32::MIN;
        self.collect_colours();
        let mut known = [[UNKNOWN; 64]; 3];
        let channels = self.config.format.channels();
        for i in 0..self.colours.len() {
            let c = self.colours[i] as usize;
            let used = want.is_none_or(|w| w[c] >> 16 != 0);
            let target = want.map_or(0, |w| w[c] & 0xffff);
            let mut out = 0u32;
            for (ch, &(shift, max)) in channels.iter().enumerate() {
                let v = (c as i32 >> shift) & max;
                let k = known[ch][v as usize];
                let (p, cx) = if k != UNKNOWN {
                    (k, 0)
                } else {
                    let near = (1..=max).find_map(|d| {
                        [v - d, v + d]
                            .into_iter()
                            .filter(|u| (0..=max).contains(u))
                            .find(|&u| known[ch][u as usize] != UNKNOWN)
                    });
                    let p = near.map_or(v, |u| (v + known[ch][u as usize] - u).clamp(0, max));
                    (p, 1)
                };
                let r = if used {
                    (target as i32 >> shift & max) - p
                } else {
                    0
                };
                let ctx = &mut self.ctx_map[(ch * 2 + cx) * 80..][..80];
                let mut d = 0;
                if code(rc, &mut ctx[0], (r != 0) as u32, 60) != 0 {
                    let neg = code(rc, &mut ctx[1], (r < 0) as u32, 60) != 0;
                    d = 1;
                    while d < max
                        && code(rc, &mut ctx[1 + d as usize], (r.abs() > d) as u32, 60) != 0
                    {
                        d += 1;
                    }
                    if neg {
                        d = -d;
                    }
                }
                let q = (p + d) & max;
                known[ch][v as usize] = q;
                out |= (q as u32) << shift;
            }
            self.map[c] = out as u16;
        }
    }

    /// Codes the list of motions the blocks can choose from.
    pub fn code_entries<C: BitCoder>(&mut self, rc: &mut C) -> Result<(), Error> {
        let ctx = &mut self.ctx_motion;
        let n = code_bits(rc, ctx, COUNT_BITS, self.entries.len() as u32 - 1) as usize + 1;
        self.entries.resize(n, Motion::default());
        for (i, e) in self.entries.iter_mut().enumerate() {
            let slot = 64 + i.min(2) * 600;
            let offset = |v: i16| (v + OFFSET_BIAS) as u32;
            e.mapped = code(rc, &mut ctx[32 + i.min(1)], e.mapped as u32, 60) != 0;
            e.reference = code_bits(rc, &mut ctx[slot..], REFERENCE_BITS, e.reference as u32) as u8;
            e.dy = code_bits(rc, &mut ctx[slot + 32..], OFFSET_BITS, offset(e.dy)) as i16
                - OFFSET_BIAS;
            e.dx = code_bits(rc, &mut ctx[slot + 300..], OFFSET_BITS, offset(e.dx)) as i16
                - OFFSET_BIAS;
            if e.reference as usize >= self.refs.len() || e.mapped && e.reference != 0 {
                return Err(Error::Corrupt);
            }
        }
        Ok(())
    }

    /// Codes the mode of every block.
    pub fn code_modes<C: BitCoder>(&mut self, rc: &mut C) -> Result<(), Error> {
        let cols = self.cols;
        for i in 0..self.modes.len() {
            let (x, y) = (i % cols, i / cols);
            let get = |ok: bool, d: usize| {
                if ok {
                    self.modes[i - d]
                } else {
                    Mode::default()
                }
            };
            let left = get(x > 0, 1);
            let up = get(y > 0, cols);
            let up_right = get(y > 0 && x + 1 < cols, cols - 1);
            let m = self.modes[i];
            let mut entry = 0u8;
            if self.entries.len() > 1 {
                let ctx = &mut self.ctx_entry;
                let same = left.entry == up.entry;
                let level = (up.entry == up_right.entry) as usize;
                let first = if same { level } else { 2 + level };
                entry = if code(rc, &mut ctx[first], (m.entry == left.entry) as u32, 120) != 0 {
                    left.entry
                } else if !same
                    && code(rc, &mut ctx[8 + level], (m.entry == up.entry) as u32, 120) != 0
                {
                    up.entry
                } else {
                    let bits = (self.entries.len() - 1).ilog2() + 1;
                    code_bits(rc, &mut ctx[16..], bits, m.entry as u32) as u8
                };
                if entry as usize >= self.entries.len() {
                    return Err(Error::Corrupt);
                }
            }
            let near = x > 0 && self.last_coded[i - 1]
                || x + 1 < cols && self.last_coded[i + 1]
                || y > 0 && self.last_coded[i - cols]
                || y + 1 < self.rows && self.last_coded[i + cols];
            let cx = left.coded as usize
                | (up.coded as usize) << 1
                | (up_right.coded as usize) << 2
                | (self.last_coded[i] as usize) << 3
                | (near as usize) << 4;
            let coded = code(rc, &mut self.ctx_coded[cx], m.coded as u32, 250) != 0;
            self.modes[i] = Mode { entry, coded };
        }
        Ok(())
    }

    /// Number of blocks per entry.
    pub fn usage(&self) -> [u32; MAX_ENTRIES] {
        let mut usage = [0u32; MAX_ENTRIES];
        for m in &self.modes {
            usage[m.entry as usize] += 1;
        }
        usage
    }

    /// Builds the prediction of all blocks, and a second one for coded blocks.
    pub fn build_prediction(&mut self) {
        let usage = self.usage();
        let most_used = |skip: Option<usize>| {
            (0..self.entries.len())
                .rev()
                .filter(|&i| Some(i) != skip)
                .max_by_key(|&i| usage[i])
                .unwrap_or(0)
        };
        let top = most_used(None);
        let second = most_used(Some(top));
        let cols = self.cols;
        for by in 0..self.rows {
            for bx in 0..cols {
                let i = by * cols + bx;
                let r = self.rect(bx, by);
                let m = self.modes[i];
                let e = self.entries[m.entry as usize];
                let reference = &self.refs[e.reference as usize];
                predict(&mut self.pred, reference, r, e, &self.map);
                if !m.coded {
                    continue;
                }
                let neighbours = [
                    (bx > 0, i.wrapping_sub(1)),
                    (by > 0, i.wrapping_sub(cols)),
                    (bx + 1 < cols, i + 1),
                    (by + 1 < self.rows, i + cols),
                ];
                let other = neighbours
                    .iter()
                    .filter(|n| n.0)
                    .map(|n| self.modes[n.1].entry as usize)
                    .find(|&e| e != m.entry as usize)
                    .unwrap_or(if m.entry as usize == top { second } else { top });
                let mut a = self.entries[other];
                if a == e {
                    a.reference = (self.refs.len() - 1).min(1) as u8;
                    a.mapped = false;
                }
                let reference = &self.refs[a.reference as usize];
                predict(&mut self.alt, reference, r, a, &self.map);
            }
        }
    }

    /// Starts a decoded picture with the prediction.
    pub fn start_from_prediction(&mut self) {
        self.cur.px.copy_from_slice(&self.pred.px);
    }

    /// Codes the pixels of all blocks, or with `inter` those of coded blocks,
    /// row by row over the whole width.
    pub fn code_pixels<C: BitCoder>(&mut self, rc: &mut C, inter: bool) -> Result<(), Error> {
        for y in 0..self.cur.h {
            let row = y / BLOCK * self.cols;
            let base = self.cur.at(0, y);
            let mut bx = 0;
            while bx < self.cols {
                let start = bx;
                while bx < self.cols && (!inter || self.modes[row + bx].coded) {
                    bx += 1;
                }
                if bx > start {
                    let run = Run {
                        stride: self.cur.stride,
                        cur: &mut self.cur.px,
                        pred: &self.pred.px,
                        alt: &self.alt.px,
                        from: base + start * BLOCK,
                        to: base + (bx * BLOCK).min(self.cur.w),
                    };
                    self.model.code(rc, run, inter);
                }
                bx += 1;
            }
            if rc.failed() {
                return Err(Error::Corrupt);
            }
        }
        Ok(())
    }

    /// Remembers which blocks were coded for the contexts of the next picture.
    pub fn finish_modes(&mut self) {
        for (l, m) in self.last_coded.iter_mut().zip(&self.modes) {
            *l = m.coded;
        }
    }
}
