// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::decoder::DecoderPart;
use crate::layout::Layout;
use crate::motion::{Motion, same};
use crate::plane::Rect;
use crate::state::State;
use crate::{Config, Error, PixelFormat};
use core::fmt;

/// A decoded picture, borrowed from the [`Decoder`](crate::Decoder).
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    config: &'a Config,
    /// From top to bottom.
    parts: &'a [DecoderPart],
}

/// What the last packet did to a part of the picture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Nothing,
    Blocks,
    Everything,
}

/// A rectangle of pixels in a picture.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Area {
    /// First column.
    pub x: usize,
    /// First row.
    pub y: usize,
    /// Width in pixels, at least 1.
    pub width: usize,
    /// Height in pixels, at least 1.
    pub height: usize,
}

impl<'a> Frame<'a> {
    pub(crate) fn new(config: &'a Config, parts: &'a [DecoderPart]) -> Self {
        Self { config, parts }
    }

    /// Width in pixels.
    pub fn width(&self) -> usize {
        self.config.width
    }

    /// Height in pixels.
    pub fn height(&self) -> usize {
        self.config.height
    }

    /// Layout of the pixels.
    pub fn format(&self) -> PixelFormat {
        self.config.format
    }

    /// The rows from top to bottom, each [`width`](Self::width) pixels long.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &'a [u16]> + ExactSizeIterator + use<'a> {
        let parts = self.parts;
        let border = parts[0].state.cur.h;
        (0..self.config.height).map(move |y| {
            let (part, y) = if y < border { (0, y) } else { (1, y - border) };
            parts[part].state.refs[0].row(y)
        })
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

    /// Writes the picture to `dst` in another colour format.
    ///
    /// Rows start every `stride` elements of `dst`. **Elements are not pixels:** for
    /// [`Bytes::Rgba`](crate::layout::Bytes::Rgba) without gaps `stride` is
    /// `width * 4`, for formats with one number per pixel it is `width`. Elements
    /// between the rows are not changed. The module [`layout`](crate::layout)
    /// lists the formats.
    ///
    /// Returns [`Error::InvalidBuffer`] if a row does not fit into `stride` or
    /// `dst` is too short. An empty `Vec` with enough capacity is too short, create it
    /// with `vec![0; stride * height]`.
    pub fn write_to<L: Layout>(
        &self,
        layout: L,
        dst: &mut [L::Element],
        stride: usize,
    ) -> Result<(), Error> {
        let n = self.width() * layout.elements_per_pixel();
        check_buffer(dst.len(), n, self.height(), stride)?;
        for (dst, src) in dst.chunks_mut(stride).zip(self.rows()) {
            layout.store(self.config.format, src, &mut dst[..n]);
        }
        Ok(())
    }

    /// The parts of the picture that differ from the previously decoded one.
    ///
    /// The areas do not overlap, and are ordered from top to bottom and from left
    /// to right. They consist of blocks of 8x8 pixels, in which at least one pixel
    /// changed. After a keyframe there is one area with the whole picture, and after
    /// a packet for an unchanged picture there is none.
    ///
    /// This allows to update only a part of a texture. "Previously" means the last
    /// successful call of [`Decoder::decode`](crate::Decoder::decode). An application
    /// that does not show every picture has to collect the areas of all of them.
    pub fn changes(&self) -> impl Iterator<Item = Area> + use<'a> {
        let everything = self.parts[0].change == Change::Everything;
        let whole = Area {
            x: 0,
            y: 0,
            width: self.width(),
            height: self.height(),
        };
        let border = self.parts[0].state.cur.h;
        let blocks = self.parts.iter().enumerate().flat_map(move |(i, part)| {
            changed_blocks(part).map(move |area| Area {
                y: area.y + i * border,
                ..area
            })
        });
        everything.then_some(whole).into_iter().chain(blocks)
    }
}

/// The areas of a part whose blocks changed, relative to this part.
fn changed_blocks(part: &DecoderPart) -> impl Iterator<Item = Area> + use<'_> {
    let s = &part.state;
    let blocks = if part.change == Change::Blocks {
        s.cols * s.rows
    } else {
        0
    };
    let mut i = 0;
    core::iter::from_fn(move || {
        while i < blocks && !block_changed(s, i) {
            i += 1;
        }
        if i >= blocks {
            return None;
        }
        let first = s.rect(i % s.cols, i / s.cols);
        let mut width = 0;
        loop {
            width += s.rect(i % s.cols, i / s.cols).w;
            i += 1;
            if i % s.cols == 0 || !block_changed(s, i) {
                break;
            }
        }
        Some(Area {
            x: first.x,
            y: first.y,
            width,
            height: first.h,
        })
    })
}

fn block_changed(s: &State, i: usize) -> bool {
    let m = s.modes[i];
    let r: Rect = s.rect(i % s.cols, i / s.cols);
    let still = !m.coded && s.entries[m.entry as usize] == Motion::default();
    !still && !same(&s.refs[0], s.previous(), r, Motion::default(), &s.map)
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("width", &self.width())
            .field("height", &self.height())
            .field("format", &self.format())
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
