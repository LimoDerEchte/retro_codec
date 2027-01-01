// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The encoder of one part of the picture. Usually the only part is the whole picture.

use crate::motion::{Motion, mismatches, same};
#[cfg(feature = "3d")]
use crate::near::NearSearch;
use crate::plane::{Plane, Rect};
use crate::range::RangeEncoder;
use crate::search::Search;
use crate::state::{MAX_ENTRIES, Mode, State};
use crate::{Config, Level};
use alloc::vec;
use alloc::vec::Vec;

const SEARCH_RESULTS: usize = 24;
const RECENT_MOTIONS: usize = 6;
/// Only every eighth row is used to compare colour maps.
const MAP_SAMPLING: usize = 8;
const MAX_MAPPED: usize = 4;
const SHAPE_RESULTS: usize = 6;

pub(crate) struct EncoderPart {
    pub state: State,
    pub search: Search,
    /// Sum of the main motions since each reference picture.
    offsets: Vec<(i32, i32)>,
    changed: Vec<Rect>,
    candidates: Vec<Motion>,
    /// For each candidate one bit per changed block it predicts exactly.
    covers: Vec<u64>,
    recent: Vec<Motion>,
    /// Per old colour the most frequent new colour and above it a count.
    majority: Vec<u32>,
    shapes: Option<[Plane; 2]>,
    #[cfg(feature = "3d")]
    near: Option<NearSearch>,
    /// Result of the last [`key`](Self::key) or [`inter`](Self::inter).
    pub payload: Vec<u8>,
}

impl EncoderPart {
    /// Requires a valid configuration with the height of this part.
    pub fn new(config: Config) -> Self {
        Self {
            state: State::new(config),
            search: Search::new(),
            offsets: vec![(0, 0); config.level.references()],
            changed: Vec::new(),
            candidates: Vec::new(),
            covers: Vec::new(),
            recent: Vec::new(),
            majority: vec![0; 1 << 16],
            shapes: None,
            #[cfg(feature = "3d")]
            near: config.is_3d().then(NearSearch::new),
            payload: Vec::new(),
        }
    }

    /// Tells whether the picture differs from the previous one.
    pub fn is_changed(&self) -> bool {
        self.state.cur.px != self.state.refs[0].px
    }

    /// Codes the picture on its own and resets all state.
    pub fn key(&mut self) {
        let s = &mut self.state;
        s.reset();
        self.offsets.fill((0, 0));
        self.payload.clear();
        let mut rc = RangeEncoder::new(&mut self.payload);
        // Coding only fails while decoding, here and in `inter`.
        let _ = s.code_pixels(&mut rc, false);
        rc.finish();
        s.push_reference();
    }

    /// Codes the picture with references to earlier ones. Without a change the payload is
    /// empty and the state stays as it is.
    pub fn inter(&mut self) {
        self.payload.clear();
        if !self.is_changed() {
            return;
        }
        self.choose_motions();
        let s = &mut self.state;
        let mut rc = RangeEncoder::new(&mut self.payload);
        let _ = s.code_entries(&mut rc);
        if s.has_map() {
            s.code_map(&mut rc, Some(&self.majority));
        }
        choose_modes(s);
        let _ = s.code_modes(&mut rc);
        s.build_prediction();
        let _ = s.code_pixels(&mut rc, true);
        rc.finish();
        // The first entry always has reference 0, and a bit that is 0 makes the number
        // that the range encoder writes larger than 0.
        debug_assert!(!self.payload.is_empty());
        s.finish_modes();
        self.track_offsets();
        self.state.push_reference();
    }

    /// Fills the list of motions with those that predict most of the changed blocks.
    fn choose_motions(&mut self) {
        let s = &mut self.state;
        s.entries.clear();
        s.entries.push(Motion::default());
        self.changed.clear();
        for by in 0..s.rows {
            for bx in 0..s.cols {
                let r = s.rect(bx, by);
                if !same(&s.cur, &s.refs[0], r, Motion::default(), &s.map) {
                    self.changed.push(r);
                }
            }
        }
        self.candidates.clear();
        self.candidates.extend_from_slice(&self.recent);
        for (r, &(dx, dy)) in self.offsets.iter().enumerate().skip(1) {
            if dx.abs() <= 120 && dy.abs() <= 120 {
                self.candidates.push(Motion {
                    dx: dx as i16,
                    dy: dy as i16,
                    reference: r as u8,
                    mapped: false,
                });
            }
        }
        self.candidates.retain(|m| *m != Motion::default());
        self.covers.clear();
        self.cover(0);
        if self.search_is_worthwhile() {
            let known = self.candidates.len();
            self.search.run(
                &self.state.cur,
                &self.state.refs[0],
                &self.changed,
                SEARCH_RESULTS,
                &mut self.candidates,
            );
            self.cover(known);
        }
        let open = self.pick_candidates();
        let s = &self.state;
        for m in &s.entries {
            if m.reference == 0 && *m != Motion::default() {
                self.recent.retain(|r| r != m);
                self.recent.insert(0, *m);
            }
        }
        self.recent.truncate(RECENT_MOTIONS);
        let blocks = s.modes.len();
        #[cfg(feature = "3d")]
        let changed = self.near.is_some().then(|| self.changed.clone());
        if open * 5 > blocks {
            self.try_map(open);
        }
        #[cfg(feature = "3d")]
        if let (Some(near), Some(changed)) = (&mut self.near, changed) {
            if open * 16 > blocks {
                near.improve(&mut self.state, &changed, &mut self.candidates);
            }
        }
    }

    /// Number of words per candidate in `covers`.
    fn cover_words(&self) -> usize {
        self.changed.len().div_ceil(64)
    }

    /// Computes the covers of the candidates starting at `from`.
    fn cover(&mut self, from: usize) {
        let s = &self.state;
        for &m in &self.candidates[from..] {
            let reference = &s.refs[m.reference as usize];
            for part in self.changed.chunks(64) {
                let mut bits = 0u64;
                for (i, r) in part.iter().enumerate() {
                    bits |= u64::from(same(&s.cur, reference, *r, m, &s.map)) << i;
                }
                self.covers.push(bits);
            }
        }
    }

    /// The search is skipped if the known motions explain nearly everything.
    fn search_is_worthwhile(&self) -> bool {
        let words = self.cover_words();
        let mut left = self.changed.len();
        for w in 0..words {
            let covered = self.covers.chunks_exact(words).fold(0, |a, c| a | c[w]);
            left -= covered.count_ones() as usize;
        }
        match self.state.config.level {
            Level::Fast => left * 4 > self.state.modes.len(),
            Level::Default => left * 8 > self.state.modes.len(),
            Level::Max => left > 0,
        }
    }

    /// Moves the best candidates to the entries, one after the other. Returns
    /// the number of changed blocks that no entry predicts.
    fn pick_candidates(&mut self) -> usize {
        let words = self.cover_words();
        let entries = &mut self.state.entries;
        let mut open = self.changed.len();
        while open != 0 && entries.len() < MAX_ENTRIES {
            let mut best = (1, 0);
            for (i, c) in self.covers.chunks_exact(words).enumerate() {
                let n = c.iter().map(|b| b.count_ones() as usize).sum();
                if n > best.0 {
                    best = (n, i);
                }
            }
            let (n, chosen) = best;
            if n < 2 {
                break;
            }
            entries.push(self.candidates[chosen]);
            open -= n;
            for w in 0..words {
                let taken = self.covers[chosen * words + w];
                for c in self.covers.chunks_exact_mut(words) {
                    c[w] &= !taken;
                }
            }
        }
        open
    }

    /// Adds a colour map if it explains a tenth of the open blocks, together
    /// with the motions it needs when the picture also scrolls.
    fn try_map(&mut self, open: usize) {
        let mut moves = vec![Motion::default()];
        let mut best = (0, 0);
        let mut useful = false;
        if self.colours_differ() {
            let sampled = self.state.cur.h.div_ceil(MAP_SAMPLING) * self.state.cur.w;
            moves.extend_from_slice(&self.recent);
            let known = moves.len();
            let mut i = 0;
            while i < moves.len() {
                let score = self.score_map(moves[i], MAP_SAMPLING);
                if score > best.0 {
                    best = (score, i);
                }
                i += 1;
                if i == known && best.0 * 8 < sampled * 7 {
                    self.search_shapes(&mut moves);
                }
            }
            let s = &self.state;
            let rows = (0..s.cur.h).step_by(MAP_SAMPLING);
            let still = rows.flat_map(|y| s.cur.row(y).iter().zip(s.refs[0].row(y)));
            let still = still.filter(|(a, b)| a == b).count();
            useful = best.0 > still + sampled / 2;
        }
        moves.swap(0, best.1);
        self.score_map(moves[0], 1);
        let s = &mut self.state;
        for (m, c) in s.map.iter_mut().zip(&self.majority) {
            *m = *c as u16;
        }
        for m in &mut moves {
            m.mapped = true;
        }
        let explains = |r: &Rect, m: Motion| same(&s.cur, &s.refs[0], *r, m, &s.map);
        let left = self.changed.iter().filter(|r| !explains(r, moves[0]));
        if left.count() * 10 >= open * 9 && !useful {
            return;
        }
        let mut chosen = vec![moves[0]];
        if moves.len() > 1 {
            self.changed.retain(|r| {
                !explains(r, moves[0])
                    && !s
                        .entries
                        .iter()
                        .any(|&m| same(&s.cur, &s.refs[m.reference as usize], *r, m, &s.map))
            });
            while chosen.len() < MAX_MAPPED {
                let count = |m: Motion| self.changed.iter().filter(|r| explains(r, m)).count();
                let mut most = (1, Motion::default());
                for &m in &moves {
                    let n = count(m);
                    if n > most.0 {
                        most = (n, m);
                    }
                }
                if most.0 < 2 {
                    break;
                }
                self.changed.retain(|r| !explains(r, most.1));
                chosen.push(most.1);
            }
        }
        for m in &chosen {
            let m = Motion {
                mapped: false,
                ..*m
            };
            if m != Motion::default() {
                self.recent.retain(|r| *r != m);
                self.recent.insert(0, m);
            }
        }
        self.recent.truncate(RECENT_MOTIONS);
        s.entries.splice(0..0, chosen);
        s.entries.truncate(MAX_ENTRIES);
    }

    /// Tells whether a quarter of the pixels changed to colours that were less
    /// frequent before. A fade does this, but not a motion.
    fn colours_differ(&mut self) -> bool {
        let s = &self.state;
        let sampled = s.cur.h.div_ceil(MAP_SAMPLING) * s.cur.w;
        self.majority.fill(0);
        for y in (0..s.cur.h).step_by(MAP_SAMPLING) {
            for (&c, &p) in s.cur.row(y).iter().zip(s.refs[0].row(y)) {
                let new = &mut self.majority[c as usize];
                *new = new.wrapping_add(1);
                let old = &mut self.majority[p as usize];
                *old = old.wrapping_sub(1);
            }
        }
        let mut more = 0;
        for y in (0..s.cur.h).step_by(MAP_SAMPLING) {
            for &c in s.cur.row(y) {
                let n = core::mem::take(&mut self.majority[c as usize]) as i32;
                more += n.max(0) as usize;
            }
        }
        more * 4 > sampled
    }

    /// Finds the most frequent new colour of every old one for a motion of the
    /// whole picture. Looks at every `step`th row and returns how many of its
    /// pixels the result explains, less one for each colour.
    fn score_map(&mut self, motion: Motion, step: usize) -> usize {
        let s = &self.state;
        let (w, h) = (s.cur.w as i32, s.cur.h as i32);
        let (dx, dy) = (motion.dx as i32, motion.dy as i32);
        let (x0, x1) = ((-dx).max(0), (w - dx).min(w));
        let (y0, y1) = ((-dy).max(0), (h - dy).min(h));
        self.majority.fill(0);
        if x0 >= x1 {
            return 0;
        }
        let rows = || {
            (y0..y1).step_by(step).map(|y| {
                let old = &s.refs[0].row((y + dy) as usize)[(x0 + dx) as usize..(x1 + dx) as usize];
                old.iter()
                    .zip(&s.cur.row(y as usize)[x0 as usize..x1 as usize])
            })
        };
        let mut colours = 0;
        for (&p, &c) in rows().flatten() {
            let m = &mut self.majority[p as usize];
            colours += (*m == 0) as usize;
            if *m >> 16 == 0 {
                *m = c as u32 | 1 << 16;
            } else if *m as u16 == c {
                *m = m.saturating_add(1 << 16) & 0xffff_0000 | c as u32;
            } else {
                *m -= 1 << 16;
            }
        }
        if step == 1 {
            return 0;
        }
        rows()
            .flatten()
            .filter(|&(&p, &c)| self.majority[p as usize] as u16 == c)
            .count()
            .saturating_sub(colours)
    }

    /// Searches for moved parts by comparing which neighbouring pixels are
    /// equal. A change of all colours does not disturb this.
    fn search_shapes(&mut self, moves: &mut Vec<Motion>) {
        let s = &self.state;
        let [cur, old] = self
            .shapes
            .get_or_insert_with(|| [Plane::new(s.cur.w, s.cur.h), Plane::new(s.cur.w, s.cur.h)]);
        outline(&s.cur, cur);
        outline(&s.refs[0], old);
        self.search
            .run(cur, old, &self.changed, SHAPE_RESULTS, moves);
    }

    /// Follows the most used motion to know where older references are.
    fn track_offsets(&mut self) {
        let s = &self.state;
        let usage = s.usage();
        let top = (0..s.entries.len()).max_by_key(|&i| usage[i]).unwrap_or(0);
        let e = s.entries[top];
        let (dx, dy) = if e.reference == 0 {
            (e.dx as i32, e.dy as i32)
        } else {
            (0, 0)
        };
        self.offsets.rotate_right(1);
        self.offsets[0] = (0, 0);
        for o in self.offsets.iter_mut().skip(1) {
            *o = (o.0 + dx, o.1 + dy);
        }
    }
}

/// Writes for each pixel to which of its neighbours it is equal.
fn outline(src: &Plane, dst: &mut Plane) {
    let last = src.h - 1;
    for y in 0..src.h {
        let below = src.row((y + 1).min(last));
        let row = src.row(y);
        let out = dst.row_mut(y);
        for x in 0..src.w {
            let (next, far) = ((x + 1).min(src.w - 1), (x + 2).min(src.w - 1));
            out[x] = (row[x] == row[next]) as u16
                | ((row[x] == below[x]) as u16) << 1
                | ((row[x] == row[far]) as u16) << 2
                | ((row[x] == below[next]) as u16) << 3;
        }
    }
}

/// Picks the entry with the fewest wrong pixels for every block. The entries
/// of the left and the upper block are cheaper to code and are preferred.
fn choose_modes(s: &mut State) {
    for i in 0..s.modes.len() {
        let (bx, by) = (i % s.cols, i / s.cols);
        let r = s.rect(bx, by);
        let left = if bx > 0 { s.modes[i - 1].entry } else { 0 };
        let up = if by > 0 { s.modes[i - s.cols].entry } else { 0 };
        let mut best_cost = u32::MAX;
        let mut mode = Mode::default();
        let order = [left, up].into_iter().chain(0..s.entries.len() as u8);
        for (k, entry) in order.enumerate() {
            let m = s.entries[entry as usize];
            let price = k.min(2) as u32;
            if best_cost <= price {
                break;
            }
            let reference = &s.refs[m.reference as usize];
            let limit = (best_cost - price).div_ceil(2);
            let bad = mismatches(&s.cur, reference, r, m, &s.map, limit);
            let cost = bad * 2 + price;
            if cost < best_cost {
                best_cost = cost;
                mode = Mode {
                    entry,
                    coded: bad != 0,
                };
            }
        }
        s.modes[i] = mode;
    }
}
