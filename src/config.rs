// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::Error;

/// Largest supported width and height in pixels.
pub const MAX_DIMENSION: usize = 1024;

/// Trade-off between packet size and time.
///
/// All levels are lossless. The level also decides the cost of decoding,
/// because the decoder repeats the modelling of the encoder.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum Level {
    /// One reference picture and one context table.
    Fast,
    /// Four reference pictures and direct context modelling.
    #[default]
    Default,
    /// Sixteen reference pictures and context mixing.
    Max,
}

impl Level {
    pub(crate) fn references(self) -> usize {
        match self {
            Self::Fast => 1,
            Self::Default => 4,
            Self::Max => 16,
        }
    }
}

/// Layout of a 16 bit pixel.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum PixelFormat {
    /// Red in bits 10 to 14, green in bits 5 to 9, blue in bits 0 to 4.
    ///
    /// Bit 15 is not part of the picture: the encoder ignores it and the
    /// decoder returns it as zero.
    #[default]
    Rgb555,
    /// Red in bits 11 to 15, green in bits 5 to 10, blue in bits 0 to 4.
    Rgb565,
}

impl PixelFormat {
    pub(crate) fn mask(self) -> u16 {
        match self {
            Self::Rgb555 => 0x7fff,
            Self::Rgb565 => 0xffff,
        }
    }

    /// Shift and maximum of red, green and blue.
    pub(crate) fn channels(self) -> [(u32, i32); 3] {
        match self {
            Self::Rgb555 => [(10, 31), (5, 31), (0, 31)],
            Self::Rgb565 => [(11, 31), (5, 63), (0, 31)],
        }
    }
}

/// Settings of an [`Encoder`](crate::Encoder).
///
/// The decoder does not need them, every keyframe contains what it has to know.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub struct Config {
    /// Width in pixels, 1 to [`MAX_DIMENSION`].
    pub width: usize,
    /// Height in pixels, 1 to [`MAX_DIMENSION`].
    pub height: usize,
    /// Trade-off between packet size and time.
    pub level: Level,
    /// Format in which the codec stores the pixels, and the input format of
    /// [`Encoder::encode`](crate::Encoder::encode).
    pub format: PixelFormat,
    /// Distance between keyframes in frames.
    ///
    /// With 0 only the first frame and requested frames are keyframes.
    pub keyframe_interval: u32,
    /// Uses the 3D mode. Only with the feature `3d`.
    ///
    /// It is made for consoles that draw 3D graphics without texture filters, like the
    /// Nintendo DS. Packets are smaller there, and pixels still come back unchanged.
    /// Encoding and decoding take longer. `AsyncEncoder` and `AsyncDecoder` from the feature
    /// `async` do the upper and the lower half at the same time. The decoder has to be built with the feature
    /// `3d` too, otherwise it rejects the keyframes with
    /// [`Error::InvalidHeader`](crate::Error::InvalidHeader).
    #[cfg(feature = "3d")]
    pub enable_3d: bool,
}

impl Config {
    /// Settings for [`Level::Default`], [`PixelFormat::Rgb555`] and a keyframe
    /// every 120 frames.
    pub const fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            level: Level::Default,
            format: PixelFormat::Rgb555,
            keyframe_interval: 120,
            #[cfg(feature = "3d")]
            enable_3d: false,
        }
    }

    /// Sets the level.
    #[must_use]
    pub const fn level(mut self, level: Level) -> Self {
        self.level = level;
        self
    }

    /// Sets the pixel format.
    #[must_use]
    pub const fn format(mut self, format: PixelFormat) -> Self {
        self.format = format;
        self
    }

    /// Sets the distance between keyframes in frames, 0 for keyframes only on request.
    #[must_use]
    pub const fn keyframe_interval(mut self, frames: u32) -> Self {
        self.keyframe_interval = frames;
        self
    }

    /// Switches the 3D mode on, see [`enable_3d`](Self#structfield.enable_3d). Only with
    /// the feature `3d`.
    #[cfg(feature = "3d")]
    #[must_use]
    pub const fn enable_3d(mut self) -> Self {
        self.enable_3d = true;
        self
    }

    pub(crate) const fn is_3d(&self) -> bool {
        #[cfg(feature = "3d")]
        return self.enable_3d;
        #[cfg(not(feature = "3d"))]
        false
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        if dimensions_are_valid(self.width, self.height) {
            Ok(())
        } else {
            Err(Error::InvalidDimensions)
        }
    }
}

pub(crate) fn dimensions_are_valid(width: usize, height: usize) -> bool {
    (1..=MAX_DIMENSION).contains(&width) && (1..=MAX_DIMENSION).contains(&height)
}
