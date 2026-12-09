//! Numbers and digests as the interchange writes them.

use alloy_primitives::U256;
use serde::{Deserialize, Serialize, de::Error as _};
use std::{fmt, str::FromStr};

macro_rules! string_schema {
    ($ty:ty, $name:literal, $description:literal, $pattern:literal) => {
        #[cfg(feature = "schema")]
        impl schemars::JsonSchema for $ty {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                $name.into()
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({
                    "description": $description,
                    "type": "string",
                    "pattern": $pattern
                })
            }
        }
    };
}

macro_rules! via_str {
    ($ty:ty) => {
        impl Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
                s.parse().map_err(D::Error::custom)
            }
        }
    };
}

/// A 256-bit EVM word: `0x` and its value in lowercase hexadecimal without leading zeros
/// (`"0x0"` for zero). Lean's `Word`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Word(pub U256);

impl Word {
    /// The word of a small number.
    pub fn from_u64(n: u64) -> Self {
        Self(U256::from(n))
    }
}

impl From<U256> for Word {
    fn from(w: U256) -> Self {
        Self(w)
    }
}

impl From<u64> for Word {
    fn from(n: u64) -> Self {
        Self::from_u64(n)
    }
}

impl fmt::Display for Word {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

impl FromStr for Word {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || format!("{s:?} is not a word (0x, then lowercase hex without leading zeros)");
        let digits = s.strip_prefix("0x").ok_or_else(bad)?;
        let canonical = !digits.is_empty()
            && digits.len() <= 64
            && digits.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && (digits == "0" || !digits.starts_with('0'));
        if !canonical {
            return Err(bad());
        }
        U256::from_str_radix(digits, 16).map(Self).map_err(|_| bad())
    }
}

via_str!(Word);
string_schema!(
    Word,
    "Word",
    "A 256-bit word: 0x and lowercase hex without leading zeros.",
    "^0x(0|[1-9a-f][0-9a-f]{0,63})$"
);

/// An integer of any size: its decimal digits, with `-` before a negative one and no leading
/// zeros. Lean's `Int` (or `Nat`, for a field that is never negative).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Int(String);

impl Int {
    /// The integer's decimal text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether it is negative.
    pub fn is_negative(&self) -> bool {
        self.0.starts_with('-')
    }
}

macro_rules! int_from {
    ($($t:ty),*) => {$(
        impl From<$t> for Int {
            fn from(n: $t) -> Self {
                Self(n.to_string())
            }
        }
    )*};
}
int_from!(i8, i16, i32, i64, i128, u8, u16, u32, u64, u128, usize);

impl From<U256> for Int {
    fn from(n: U256) -> Self {
        Self(n.to_string())
    }
}

impl fmt::Display for Int {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Int {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let digits = s.strip_prefix('-').unwrap_or(s);
        let canonical = !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && (digits == "0" || !digits.starts_with('0'))
            && s != "-0";
        if canonical {
            Ok(Self(s.to_owned()))
        } else {
            Err(format!("{s:?} is not a decimal integer"))
        }
    }
}

via_str!(Int);
string_schema!(
    Int,
    "Int",
    "An integer: decimal digits without leading zeros, - before a negative one.",
    "^(0|-?[1-9][0-9]*)$"
);

/// A SHA-256 digest: 64 lowercase hexadecimal digits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256(pub [u8; 32]);

impl fmt::Display for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for Sha256 {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = Hex::from_str(s).map_err(|_| format!("{s:?} is not a SHA-256 digest"))?;
        bytes
            .0
            .try_into()
            .map(Self)
            .map_err(|_| format!("{s:?} is not a SHA-256 digest (64 hex digits)"))
    }
}

via_str!(Sha256);
string_schema!(Sha256, "Sha256", "A SHA-256 digest: 64 lowercase hex digits.", "^[0-9a-f]{64}$");

/// Bytes as lowercase hexadecimal, two digits a byte, without `0x` (as solar's `bin-runtime`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Hex(pub Vec<u8>);

impl fmt::Display for Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in &self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for Hex {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || format!("{s:?} is not lowercase hex bytes");
        if !s.len().is_multiple_of(2) || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(bad());
        }
        let nibble = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
        Ok(Self(s.as_bytes().chunks(2).map(|p| nibble(p[0]) << 4 | nibble(p[1])).collect()))
    }
}

via_str!(Hex);
string_schema!(
    Hex,
    "Hex",
    "Bytes as lowercase hex, two digits a byte, without 0x.",
    "^([0-9a-f]{2})*$"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_canonical() {
        assert_eq!(Word::from_u64(0).to_string(), "0x0");
        assert_eq!(Word::from_u64(255).to_string(), "0xff");
        assert_eq!(Word(U256::MAX).to_string(), format!("0x{}", "f".repeat(64)));
        for bad in
            ["0", "0x", "0x00", "0x0f", "0xFF", "ff", "0x1g", &format!("0x1{}", "0".repeat(64))]
        {
            assert!(bad.parse::<Word>().is_err(), "{bad}");
        }
        assert_eq!("0xff".parse::<Word>().unwrap(), Word::from_u64(255));
    }

    #[test]
    fn ints_are_canonical() {
        for good in [
            "0",
            "7",
            "-7",
            "115792089237316195423570985008687907853269984665640564039457584007913129639936",
        ] {
            assert_eq!(good.parse::<Int>().unwrap().as_str(), good);
        }
        for bad in ["", "-", "-0", "01", "+1", "1.0", "0x1"] {
            assert!(bad.parse::<Int>().is_err(), "{bad}");
        }
    }

    #[test]
    fn hex_and_digests() {
        assert_eq!("00ff".parse::<Hex>().unwrap().0, vec![0, 255]);
        assert!("0FF0".parse::<Hex>().is_err());
        assert!("abc".parse::<Hex>().is_err());
        assert!("00".repeat(31).parse::<Sha256>().is_err());
        let d = "ab".repeat(32);
        assert_eq!(d.parse::<Sha256>().unwrap().to_string(), d);
    }
}
