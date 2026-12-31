// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Search for motions that predict most pixels of a block, but not all of them.
//!
//! In a 3D picture hardly any block moves without a change. Small patches of
//! 4x2 pixels often do, so they vote for the offsets that are then compared
//! block by block.

use crate::motion::{Motion, mismatches};
use crate::plane::{Plane, Rect};
use crate::state::{BLOCK, MAX_ENTRIES, State};
use alloc::vec;
use alloc::vec::Vec;

const REACH: i32 = 32;
const SPAN: i32 = 2 * REACH + 1;
const RESULTS: usize = 32;
const BUCKET_BITS: u32 = 12;
const MAX_EQUAL: usize = 4;
/// Bounds the time for constructed pictures.
const MAX_CHAIN: usize = 32;
const END: u32 = u32::MAX;
/// Corners of the patches inside of a block.
const PATCHES: [(usize, usize); 4] = [(0, 0), (4, 2), (0, 4), (4, 6)];
/// What a block with wrong pixels costs in addition to them.
const BLOCK_PRICE: u32 = 8;
const MOTION_PRICE: u32 = 8;
const MIN_GAIN: u32 = 12;

struct Patch {
    hash: u32,
    x: i16,
    y: i16,
    next: u32,
}

pub(crate) struct NearSearch {
    filter: Vec<u64>,
    heads: Vec<u32>,
    patches: Vec<Patch>,
    votes: Vec<u32>,
    order: Vec<u32>,
    /// Prices of all blocks for one candidate after the other.
    prices: Vec<u32>,
    left: Vec<u32>,
    found: Vec<Motion>,
}

impl NearSearch {
    pub fn new() -> Self {
        Self {
            filter: vec![0; 1 << BUCKET_BITS],
            heads: vec![END; 1 << BUCKET_BITS],
            patches: Vec::new(),
            votes: vec![0; (SPAN * SPAN) as usize],
            order: Vec::new(),
            prices: Vec::new(),
            left: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Replaces the entries of `s` if other motions predict the blocks `changed` better.
    pub fn improve(&mut self, s: &mut State, changed: &[Rect], candidates: &mut Vec<Motion>) {
        self.vote(&s.cur, &s.refs[0], changed);
        self.add_best(candidates);
        self.choose(s, changed, candidates);
        if total(s, &self.found, changed) < total(s, &s.entries, changed) {
            s.entries.clone_from(&self.found);
        }
    }

    fn vote(&mut self, cur: &Plane, old: &Plane, changed: &[Rect]) {
        self.votes.fill(0);
        self.collect_patches(cur, changed);
        if self.patches.is_empty() {
            return;
        }
        for y in 0..old.h - 1 {
            for x in 0..old.w - 3 {
                let (bucket, bit, hash) = hash(old, old.at(x, y));
                if self.filter[bucket] >> bit & 1 == 0 {
                    continue;
                }
                let mut next = self.heads[bucket];
                while let Some(p) = self.patches.get(next as usize) {
                    let (dx, dy) = (x as i32 - p.x as i32, y as i32 - p.y as i32);
                    if p.hash == hash && dx.abs() <= REACH && dy.abs() <= REACH {
                        self.votes[((dy + REACH) * SPAN + dx + REACH) as usize] += 1;
                    }
                    next = p.next;
                }
            }
        }
    }

    fn collect_patches(&mut self, cur: &Plane, changed: &[Rect]) {
        self.filter.fill(0);
        self.heads.fill(END);
        self.patches.clear();
        for r in changed.iter().filter(|r| r.w == BLOCK && r.h == BLOCK) {
            for (dx, dy) in PATCHES {
                let (x, y) = (r.x + dx, r.y + dy);
                let o = cur.at(x, y);
                let rows = [&cur.px[o..o + 4], &cur.px[o + cur.stride..][..4]];
                if rows.into_iter().flatten().all(|&p| p == cur.px[o]) {
                    continue;
                }
                let (bucket, bit, hash) = hash(cur, o);
                let (mut next, mut equal, mut chain) = (self.heads[bucket], 0, 0);
                while let Some(p) = self.patches.get(next as usize) {
                    equal += (p.hash == hash) as usize;
                    chain += 1;
                    next = p.next;
                }
                if equal >= MAX_EQUAL || chain >= MAX_CHAIN {
                    continue;
                }
                self.filter[bucket] |= 1 << bit;
                self.patches.push(Patch {
                    hash,
                    x: x as i16,
                    y: y as i16,
                    next: self.heads[bucket],
                });
                self.heads[bucket] = (self.patches.len() - 1) as u32;
            }
        }
    }

    fn add_best(&mut self, candidates: &mut Vec<Motion>) {
        let votes = &self.votes;
        self.order.clear();
        self.order
            .extend((0..votes.len() as u32).filter(|&i| votes[i as usize] != 0));
        self.order
            .sort_unstable_by_key(|&i| (u32::MAX - votes[i as usize], i));
        for &i in self.order.iter().take(RESULTS) {
            let m = Motion {
                dx: (i as i32 % SPAN - REACH) as i16,
                dy: (i as i32 / SPAN - REACH) as i16,
                ..Motion::default()
            };
            if m != Motion::default() && !candidates.contains(&m) {
                candidates.push(m);
            }
        }
    }

    /// Fills `found` with the candidates that save most, one after the other.
    fn choose(&mut self, s: &State, changed: &[Rect], candidates: &[Motion]) {
        self.found.clear();
        self.found.push(Motion::default());
        self.left.clear();
        self.left
            .extend(changed.iter().map(|&r| price(s, r, Motion::default())));
        self.prices.clear();
        for &m in candidates {
            self.prices.extend(changed.iter().map(|&r| price(s, r, m)));
        }
        while self.found.len() < MAX_ENTRIES && !changed.is_empty() {
            let mut best = (MIN_GAIN, None);
            for (i, prices) in self.prices.chunks_exact(changed.len()).enumerate() {
                let saved = self.left.iter().zip(prices);
                let gain = saved.map(|(l, p)| l.saturating_sub(*p)).sum();
                if gain > best.0 {
                    best = (gain, Some(i));
                }
            }
            let Some(i) = best.1 else {
                break;
            };
            self.found.push(candidates[i]);
            let prices = &self.prices[i * changed.len()..];
            for (l, &p) in self.left.iter_mut().zip(prices) {
                *l = p.min(*l);
            }
        }
    }
}

fn price(s: &State, r: Rect, m: Motion) -> u32 {
    let bad = mismatches(
        &s.cur,
        &s.refs[m.reference as usize],
        r,
        m,
        &s.map,
        u32::MAX,
    );
    if bad == 0 { 0 } else { bad + BLOCK_PRICE }
}

fn total(s: &State, motions: &[Motion], changed: &[Rect]) -> u32 {
    let best = |r: &Rect| motions.iter().map(|&m| price(s, *r, m)).min();
    changed.iter().filter_map(best).sum::<u32>() + MOTION_PRICE * motions.len() as u32
}

/// Bucket, bit in the filter word of that bucket, and hash of a patch.
#[inline(always)]
fn hash(p: &Plane, o: usize) -> (usize, u32, u32) {
    let row = |o: usize| p.px[o..o + 4].iter().fold(0, |a, &v| a << 16 | v as u64);
    let h = (row(o) ^ row(o + p.stride).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let bucket = (h >> (64 - BUCKET_BITS)) as usize;
    (bucket, (h >> 46) as u32 & 63, h as u32)
}
