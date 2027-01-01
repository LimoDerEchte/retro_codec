// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Division of the picture into parts that do not depend on each other.
//!
//! In the 3D mode nearly all time goes into coding one pixel after the other. Two
//! parts can be coded at the same time.

use crate::Config;
use crate::state::BLOCK;
use alloc::vec::Vec;

/// Largest number of parts in a packet.
pub(crate) const MAX_PARTS: usize = 2;
/// Lower pictures are not divided by the encoder, they need little time anyway.
const MIN_HEIGHT: usize = 64;
/// A length has at most this many bytes with seven bits each.
const LENGTH_BYTES: usize = 4;

/// Does the work for all parts of a picture.
pub(crate) trait Parts {
    /// Calls `work` once for every part. `worth` tells whether all parts need so much time
    /// that another thread pays off. It must not change the result.
    fn run<T: Send + 'static>(&self, parts: &mut Vec<T>, worth: bool, work: fn(&mut T));
}

/// One part after the other on the thread of the caller.
pub(crate) struct InTurn;

impl Parts for InTurn {
    fn run<T: Send + 'static>(&self, parts: &mut Vec<T>, _: bool, work: fn(&mut T)) {
        parts.iter_mut().for_each(work);
    }
}

/// Number of parts that the encoder uses.
pub(crate) fn preferred(config: &Config) -> usize {
    if config.is_3d() && config.height >= MIN_HEIGHT {
        2
    } else {
        1
    }
}

/// Tells whether a decoder accepts this number of parts.
pub(crate) fn is_valid(height: usize, parts: usize) -> bool {
    (1..=MAX_PARTS.min(height.div_ceil(BLOCK))).contains(&parts)
}

/// Heights of the parts from top to bottom. The border is between two rows of blocks, and
/// with an odd number of them the upper part is larger.
pub(crate) fn heights(height: usize, parts: usize) -> impl Iterator<Item = usize> {
    let upper = if parts == 1 {
        height
    } else {
        height.div_ceil(BLOCK).div_ceil(2) * BLOCK
    };
    [upper, height - upper].into_iter().take(parts)
}

/// Writes the length of the first part, the lowest seven bits first. The highest bit of a
/// byte tells that another one follows.
pub(crate) fn push_length(out: &mut Vec<u8>, mut length: usize) {
    debug_assert!(length >> (7 * LENGTH_BYTES) == 0);
    while length > 127 {
        out.push(length as u8 | 128);
        length >>= 7;
    }
    out.push(length as u8);
}

/// Divides the payload of a packet with two parts. `None` if it is damaged.
pub(crate) fn divide(payload: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut length = 0;
    for (i, &b) in payload.iter().take(LENGTH_BYTES).enumerate() {
        length |= (b as usize & 127) << (7 * i);
        if b < 128 {
            return payload[i + 1..].split_at_checked(length);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        for length in [0, 1, 127, 128, 300, 16383, 16384, 70000, 2097152] {
            let mut data = Vec::new();
            push_length(&mut data, length);
            assert_eq!(divide(&data).is_some(), length == 0);
            data.resize(data.len() + length, 5);
            data.push(9);
            let (first, second) = divide(&data).unwrap();
            assert_eq!((first.len(), second), (length, &[9][..]));
        }
        for bad in [
            &[][..],
            &[128],
            &[2, 0],
            &[128, 128, 128, 128, 0],
            &[255; 9],
        ] {
            assert!(divide(bad).is_none());
        }
    }

    #[test]
    fn borders() {
        for height in 1..=1024 {
            assert!(is_valid(height, 1) && !is_valid(height, 0) && !is_valid(height, 3));
            assert_eq!(is_valid(height, 2), height > 8);
            assert!(heights(height, 1).eq([height]));
            if height > 8 {
                let parts: Vec<usize> = heights(height, 2).collect();
                assert!(parts[0] % 8 == 0 && parts[1] > 0 && parts[0] + 8 > parts[1]);
                assert_eq!(parts[0] + parts[1], height);
            }
        }
    }
}
