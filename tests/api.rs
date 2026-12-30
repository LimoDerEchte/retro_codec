// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Arguments, errors and traits of the public types.

use retro_codec::{
    Config, Decoder, Encoder, Error, Level, MAX_DIMENSION, PixelFormat, is_keyframe,
};
use std::fmt::Debug;
use std::panic::{RefUnwindSafe, UnwindSafe};

#[test]
fn defaults() {
    let c = Config::new(240, 160);
    assert_eq!((c.width, c.height, c.keyframe_interval), (240, 160, 120));
    assert_eq!((c.level, c.format), (Level::Default, PixelFormat::Rgb555));
    assert_eq!(Encoder::new(c).unwrap().config(), &c);
}

#[test]
fn dimensions() {
    for (w, h) in [(0, 5), (5, 0), (MAX_DIMENSION + 1, 5), (5, usize::MAX)] {
        let error = Encoder::new(Config::new(w, h)).unwrap_err();
        assert_eq!(error, Error::InvalidDimensions);
    }
}

#[test]
fn buffer_length() {
    let mut e = Encoder::new(Config::new(8, 4)).unwrap();
    for n in [0, 31, 33] {
        assert_eq!(e.encode(&vec![0; n]), Err(Error::InvalidBuffer));
    }
    for (n, stride) in [(100, 7), (100, 0), (37, 10), (100, usize::MAX)] {
        let result = e.encode_with_stride(&vec![0; n], stride);
        assert_eq!(result, Err(Error::InvalidBuffer), "{n} {stride}");
    }
    assert!(e.encode_with_stride(&[0; 38], 10).is_ok());
}

#[test]
fn stride() {
    let (w, h, stride) = (21, 10, 32);
    let packed: Vec<u16> = (0..w * h).map(|i| (i as u16 * 91) & 0x7fff).collect();
    let mut padded = vec![0x5555; stride * h];
    for (d, s) in padded.chunks_mut(stride).zip(packed.chunks(w)) {
        d[..w].copy_from_slice(s);
    }
    let mut a = Encoder::new(Config::new(w, h)).unwrap();
    let mut b = Encoder::new(Config::new(w, h)).unwrap();
    let packet = a.encode(&packed).unwrap();
    assert_eq!(packet, b.encode_with_stride(&padded, stride).unwrap());

    let mut d = Decoder::new();
    let frame = d.decode(packet).unwrap();
    let mut out = vec![0x5555; stride * h];
    frame.copy_to(&mut out, stride).unwrap();
    assert_eq!(out, padded);
    let mut exact = vec![0x5555; stride * (h - 1) + w];
    frame.copy_to(&mut exact, stride).unwrap();
    assert_eq!(exact, padded[..exact.len()]);
    exact.pop();
    assert_eq!(frame.copy_to(&mut exact, stride), Err(Error::InvalidBuffer));
    assert_eq!(frame.copy_to(&mut out, w - 1), Err(Error::InvalidBuffer));
    assert_eq!(frame.rows().len(), h);
    assert_eq!(frame.rows().next_back().unwrap(), &packed[w * (h - 1)..]);
}

#[test]
fn bit_15_is_ignored_in_rgb555() {
    let mut a = Encoder::new(Config::new(16, 16)).unwrap();
    let mut b = Encoder::new(Config::new(16, 16)).unwrap();
    for i in 0..4u16 {
        let clean: Vec<u16> = (0..256).map(|p| (p * 77 + i) & 0x7fff).collect();
        let dirty: Vec<u16> = clean.iter().map(|p| p | (p << 5 & 0x8000)).collect();
        assert_eq!(a.encode(&clean).unwrap(), b.encode(&dirty).unwrap());
    }
}

#[test]
fn keyframes() {
    let mut e = Encoder::new(Config::new(16, 16).keyframe_interval(0)).unwrap();
    assert!(is_keyframe(e.encode(&[5; 256]).unwrap()));
    assert!(!is_keyframe(e.encode(&[5; 256]).unwrap()));
    e.request_keyframe();
    let packet = e.encode(&[5; 256]).unwrap();
    assert!(is_keyframe(packet));
    Decoder::new().decode(packet).unwrap();
    assert!(!is_keyframe(e.encode(&[6; 256]).unwrap()));
    assert!(!is_keyframe(&[]));

    let mut e = Encoder::new(Config::new(8, 8).keyframe_interval(1)).unwrap();
    for _ in 0..3 {
        assert!(is_keyframe(e.encode(&[5; 64]).unwrap()));
    }
}

#[test]
fn traits() {
    // The feature `gpu` must not take any of them away.
    fn shared<T: Send + Sync + Unpin + UnwindSafe + RefUnwindSafe + Debug>(_: &T) {}
    let mut e = Encoder::new(Config::new(8, 8)).unwrap();
    let mut d = Decoder::default();
    shared(&e);
    shared(&d);
    shared(&d.decode(e.encode(&[0; 64]).unwrap()).unwrap());
    let error: Box<dyn core::error::Error + Send + Sync> = Box::new(Error::Corrupt);
    assert_eq!(error.to_string(), "packet content is not valid");
}
