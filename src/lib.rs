// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Lossless video codec for the frames of retro game consoles.
//!
//! The codec stores 16 bit pixels in [`PixelFormat::Rgb555`] or
//! [`PixelFormat::Rgb565`], up to [`MAX_DIMENSION`] pixels per side. The module
//! [`layout`] lists other colour formats for input and output. Every call
//! to [`Encoder::encode`] returns the packet of exactly that frame, and
//! [`Decoder::decode`] returns the frame of exactly that packet. There is no
//! lookahead and no reordering.
//!
//! ```
//! use retro_codec::{Config, Decoder, Encoder, Level, PixelFormat};
//!
//! let config = Config::new(240, 160)
//!     .format(PixelFormat::Rgb555)
//!     .level(Level::Default);
//! let mut encoder = Encoder::new(config)?;
//! let mut decoder = Decoder::new();
//!
//! let picture = vec![0x7fff; 240 * 160];
//! let packet = encoder.encode(&picture)?;
//! let frame = decoder.decode(packet)?;
//! assert!(frame.rows().flatten().eq(&picture));
//! # Ok::<(), retro_codec::Error>(())
//! ```
//!
//! # Packet loss
//!
//! A packet depends on all packets since the last keyframe. The transport has to
//! keep packet boundaries and should number the packets. An application should
//!
//! - drop packets that arrive late or twice,
//! - after a gap or an error from [`Decoder::decode`] call
//!   [`Encoder::request_keyframe`] on the sending side, and pass nothing to the
//!   decoder until [`is_keyframe`] returns true.
//!
//! The decoder also notices losses itself, with a 16 bit checksum that depends on
//! all changes of the picture since the last keyframe, and returns an error. It
//! cannot know that a keyframe is an old one that arrives late.
//!
//! # Features
//!
//! Without features the crate has no dependencies, contains no unsafe code and
//! is `no_std`. It needs `alloc`. The result does not depend on the platform.
//!
//! - `gpu`: adds the module `gpu`, which moves the motion search of the encoder to
//!   a graphics card. It is faster only for pictures much larger than those of
//!   retro consoles. Needs `std`, the crate `wgpu` and Rust 1.87.
//! - `3d`: adds `Config::enable_3d`, a mode for consoles that draw 3D graphics without
//!   texture filters, like the Nintendo DS. Encoder and decoder both need the feature.
//!   It adds no dependencies. Best used together with `async`.
//! - `async`: adds `AsyncEncoder` and `AsyncDecoder`, which work in the background of a
//!   tokio runtime. With the 3D mode they use two threads for one picture. Needs `std` and
//!   the crate `tokio`.
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate alloc;
#[cfg(any(feature = "async", feature = "gpu"))]
extern crate std;

#[cfg(feature = "async")]
mod background;
mod config;
pub mod convert;
mod decoder;
mod encoder;
mod error;
mod frame;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod layout;
mod model;
mod motion;
#[cfg(feature = "3d")]
mod near;
mod packet;
mod part;
mod plane;
mod range;
mod search;
mod split;
mod state;

#[cfg(feature = "async")]
pub use background::{AsyncDecoder, AsyncEncoder, DecodedFrame};
pub use config::{Config, Level, MAX_DIMENSION, PixelFormat};
pub use decoder::Decoder;
pub use encoder::Encoder;
pub use error::Error;
pub use frame::{Area, Frame};
pub use packet::is_keyframe;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
