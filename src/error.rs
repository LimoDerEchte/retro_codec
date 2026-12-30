// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use core::fmt;

/// Everything that can go wrong while encoding, decoding or converting.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Error {
    /// The width or height is zero or larger than [`MAX_DIMENSION`](crate::MAX_DIMENSION).
    InvalidDimensions,
    /// The length of a pixel buffer or its stride does not fit the picture.
    InvalidBuffer,
    /// A valid keyframe is larger than the limit set with
    /// [`Decoder::with_max_size`](crate::Decoder::with_max_size).
    SizeLimitExceeded,
    /// The packet ends before its header does.
    Truncated,
    /// The packet header has an unknown type, version, level or size, or a packet
    /// for an unchanged picture is too long.
    InvalidHeader,
    /// The packet was damaged, or an earlier packet it depends on was not decoded.
    ChecksumMismatch,
    /// The packet does not follow the last decoded packet, or there was no keyframe yet.
    MissingReference,
    /// The packet has a correct checksum, but its content is not valid.
    Corrupt,
    /// The background encoder or decoder ended, because its runtime was shut down. Only
    /// with the feature `async`.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidDimensions => "width and height must be between 1 and 1024",
            Self::InvalidBuffer => "pixel buffer length or stride does not fit the picture",
            Self::SizeLimitExceeded => "keyframe is larger than the size limit of the decoder",
            Self::Truncated => "packet ends inside its header",
            Self::InvalidHeader => "packet header is not valid",
            Self::ChecksumMismatch => "packet is damaged or an earlier packet is missing",
            Self::MissingReference => "packet does not follow the last decoded packet",
            Self::Corrupt => "packet content is not valid",
            Self::Stopped => "the runtime of the background encoder or decoder has ended",
        })
    }
}

impl core::error::Error for Error {}
