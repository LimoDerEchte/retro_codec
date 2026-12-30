// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

/// Frames per second as a reduced fraction. Both numbers are at least 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rate {
    num: u32,
    den: u32,
}

impl Rate {
    #[cfg(test)]
    pub const SIXTY: Self = Self { num: 60, den: 1 };

    pub fn new(num: u64, den: u64) -> Option<Self> {
        let (mut a, mut b) = (num, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let num = u32::try_from(num.checked_div(a)?).ok()?;
        let den = u32::try_from(den.checked_div(a)?).ok()?;
        (num > 0 && den > 0).then_some(Self { num, den })
    }

    /// Reads `60`, `60000/1001` or `59.94`.
    pub fn parse(text: &str) -> Option<Self> {
        let number = |s: &str| -> Option<u64> {
            let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if digits { s.parse().ok() } else { None }
        };
        if let Some((num, den)) = text.split_once('/') {
            return Self::new(number(num)?, number(den)?);
        }
        let Some((whole, part)) = text.split_once('.') else {
            return Self::new(number(text)?, 1);
        };
        let den = 10u64.checked_pow(u32::try_from(part.len()).ok()?)?;
        let num = number(whole)?
            .checked_mul(den)?
            .checked_add(number(part)?)?;
        Self::new(num, den)
    }

    pub fn num(self) -> u32 {
        self.num
    }

    pub fn den(self) -> u32 {
        self.den
    }

    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{} ({:.4})", self.num, self.den, self.as_f64())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid() {
        let cases = [
            ("60", 60, 1),
            ("120/2", 60, 1),
            ("59.7275", 23891, 400),
            ("60000/1001", 60000, 1001),
            ("39375000/655171", 39375000, 655171),
            ("0.5", 1, 2),
            ("4294967295", u32::MAX, 1),
        ];
        for (text, num, den) in cases {
            assert_eq!(Rate::parse(text), Some(Rate { num, den }), "{text}");
        }
    }

    #[test]
    fn invalid() {
        for text in [
            "",
            ".",
            "0",
            "0/1",
            "1/0",
            "0/0",
            "-60",
            "+60",
            "60fps",
            "1/2/3",
            "1.",
            ".5",
            "1.2.3",
            "4294967296",
            "1.00000000000000000000001",
            "18446744073709551616",
            "nan",
        ] {
            assert_eq!(Rate::parse(text), None, "{text}");
        }
    }
}
