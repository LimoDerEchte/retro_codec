// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::plane::Plane;
use crate::{Error, PixelFormat};
use core::fmt;

/// A decoded picture, borrowed from the [`Decoder`](crate::Decoder).
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub(crate) plane: &'a Plane,
    pub(crate) format: PixelFormat,
}

impl<'a> Frame<'a> {
    /// Width in pixels.
    pub fn width(&self) -> usize {
        self.plane.w
    }

    /// Height in pixels.
    pub fn height(&self) -> usize {
        self.plane.h
    }

    /// Layout of the pixels.
    pub fn format(&self) -> PixelFormat {
        self.format
    }

    /// The rows from top to bottom, each [`width`](Self::width) pixels long.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &'a [u16]> + ExactSizeIterator + use<'a> {
        let plane = self.plane;
        (0..plane.h).map(move |y| plane.row(y))
    }

    /// Copies the picture to `dst`, where rows start every `stride` pixels.
    ///
    /// Pixels between the rows are not changed. Returns
    /// [`Error::InvalidBuffer`] if `stride` is smaller than the width or `dst`
    /// is too short.
    pub fn copy_to(&self, dst: &mut [u16], stride: usize) -> Result<(), Error> {
        let (w, h) = (self.width(), self.height());
        check_buffer(dst.len(), w, h, stride)?;
        for (dst, src) in dst.chunks_mut(stride).zip(self.rows()) {
            dst[..w].copy_from_slice(src);
        }
        Ok(())
    }
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("width", &self.width())
            .field("height", &self.height())
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

/// The last row may end after `w` pixels.
pub(crate) fn check_buffer(len: usize, w: usize, h: usize, stride: usize) -> Result<(), Error> {
    let needed = stride.checked_mul(h - 1).and_then(|n| n.checked_add(w));
    if stride >= w && needed.is_some_and(|n| len >= n) {
        Ok(())
    } else {
        Err(Error::InvalidBuffer)
    }
}
