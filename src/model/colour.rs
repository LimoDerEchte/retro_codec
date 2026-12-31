// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::{Model, adapt, code};
use crate::PixelFormat;
use crate::range::BitCoder;

/// Bit positions of a pixel in coding order: green, red, blue, high bits first.
pub(super) fn bit_order(format: PixelFormat) -> &'static [u32] {
    match format {
        PixelFormat::Rgb555 => &[9, 14, 4, 8, 13, 3, 7, 12, 2, 6, 11, 1, 5, 10, 0],
        PixelFormat::Rgb565 => &[10, 15, 4, 9, 14, 3, 8, 13, 2, 7, 12, 1, 6, 11, 0, 5],
    }
}

impl Model {
    /// Codes a colour that was not among the candidates. With `MIX` the
    /// colours `w`, `n` and `p` are contexts.
    pub(super) fn colour<C: BitCoder, const MIX: bool>(
        &mut self,
        rc: &mut C,
        v: u32,
        [w, n, p]: [u32; 3],
    ) -> u32 {
        #[cfg(feature = "3d")]
        if let Some(t) = &mut self.texture {
            return t.code(rc, &self.tables, &mut self.tree, self.order, v, [w, n, p]);
        }
        let mut node = 1usize;
        let keys = [w, n, p].map(|c| (c as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let order = self.order;
        for (i, &shift) in order.iter().enumerate() {
            let bit = v >> shift & 1;
            let b = if MIX {
                let mut st = [0i32; 4];
                let mut ix = [0usize; 3];
                st[0] = self.tables.stretch(self.tree[node] >> 16);
                for k in 0..3 {
                    let h = (keys[k] ^ node as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
                    ix[k] = k << 14 | (h >> 50) as usize;
                    st[k + 1] = self.tables.stretch(self.tree_ctx[ix[k]] >> 16);
                }
                let wt = &mut self.tree_weights[i];
                let dot: i64 = (0..4).map(|k| wt[k] as i64 * st[k] as i64).sum();
                let p = self.tables.squash((dot >> 16) as i32).clamp(24, 65512);
                let b = rc.bit(bit, p);
                let err = ((b << 16) as i32 - p as i32) >> 2;
                for k in 0..4 {
                    wt[k] = wt[k].wrapping_add((st[k] * err) >> 11);
                }
                for &k in &ix {
                    adapt(&mut self.tree_ctx[k], b, 30);
                }
                adapt(&mut self.tree[node], b, 60);
                b
            } else {
                code(rc, &mut self.tree[node], bit, 60)
            };
            node = node << 1 | b as usize;
        }
        let mut out = 0;
        for (i, &shift) in order.iter().rev().enumerate() {
            out |= (node as u32 >> i & 1) << shift;
        }
        out
    }
}
