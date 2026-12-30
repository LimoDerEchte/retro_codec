// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use alloc::vec;
use alloc::vec::Vec;

/// Logistic function in 16 bit fixed point, sampled at steps of a quarter.
const SQUASH: [i32; 89] = [
    1, 1, 2, 2, 3, 4, 5, 6, 8, 10, 13, 17, 22, 28, 36, 47, 60, 77, 98, 126, 162, 208, 267, 342,
    439, 562, 720, 922, 1179, 1506, 1921, 2446, 3108, 3938, 4971, 6249, 7812, 9702, 11955, 14595,
    17625, 21025, 24743, 28693, 32768, 36843, 40793, 44511, 47911, 50941, 53581, 55834, 57724,
    59287, 60565, 61598, 62428, 63090, 63615, 64030, 64357, 64614, 64816, 64974, 65097, 65194,
    65269, 65328, 65374, 65410, 65438, 65459, 65476, 65489, 65500, 65508, 65514, 65519, 65523,
    65526, 65528, 65530, 65531, 65532, 65533, 65534, 65534, 65535, 65535,
];

/// Conversion between probabilities and the logistic domain.
pub(super) struct Tables {
    squash: Vec<u16>,
    stretch: Vec<i16>,
}

impl Tables {
    pub fn new() -> Self {
        let squash: Vec<u16> = (0..5633i32)
            .map(|x| {
                let i = (x / 64).min(87) as usize;
                let f = x - i as i32 * 64;
                ((SQUASH[i] * (64 - f) + SQUASH[i + 1] * f) / 64) as u16
            })
            .collect();
        let mut stretch = vec![0i16; 4096];
        let mut x = 0usize;
        for (i, s) in stretch.iter_mut().enumerate() {
            let p = i as u32 * 16 + 8;
            while x < 5632 && (squash[x] as u32) < p {
                x += 1;
            }
            *s = x as i16 - 2816;
        }
        stretch[2048] = 0;
        Self { squash, stretch }
    }

    #[inline(always)]
    pub fn squash(&self, x: i32) -> u32 {
        self.squash[(x.clamp(-2816, 2816) + 2816) as usize] as u32
    }

    #[inline(always)]
    pub fn stretch(&self, p: u32) -> i32 {
        self.stretch[(p >> 4 & 4095) as usize] as i32
    }
}
