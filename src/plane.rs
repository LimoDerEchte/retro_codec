// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use alloc::vec;
use alloc::vec::Vec;

const SIDE_MARGIN: usize = 4;
const TOP_MARGIN: usize = 2;
const BOTTOM_MARGIN: usize = 1;

/// A picture with a margin of zeros, so that contexts need no bounds handling.
#[derive(Clone)]
pub(crate) struct Plane {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub px: Vec<u16>,
}

impl Plane {
    pub fn new(w: usize, h: usize) -> Self {
        let stride = w + 2 * SIDE_MARGIN;
        Self {
            w,
            h,
            stride,
            px: vec![0; stride * (TOP_MARGIN + h + BOTTOM_MARGIN)],
        }
    }

    #[inline(always)]
    pub fn at(&self, x: usize, y: usize) -> usize {
        (y + TOP_MARGIN) * self.stride + SIDE_MARGIN + x
    }

    #[inline(always)]
    pub fn row(&self, y: usize) -> &[u16] {
        let o = self.at(0, y);
        &self.px[o..o + self.w]
    }

    #[inline(always)]
    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        let o = self.at(0, y);
        &mut self.px[o..o + self.w]
    }

    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut [u16]> {
        let (w, h) = (self.w, self.h);
        let rows = self.px.chunks_exact_mut(self.stride);
        rows.skip(TOP_MARGIN)
            .take(h)
            .map(move |row| &mut row[SIDE_MARGIN..SIDE_MARGIN + w])
    }

    /// Pixel at a position that is moved to the nearest one inside the picture.
    #[inline(always)]
    pub fn clamped(&self, x: i32, y: i32) -> u16 {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        self.px[self.at(x, y)]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}
