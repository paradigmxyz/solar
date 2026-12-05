//! The abstract domain of the integer facts: [`IntFacts`], the reduced product of known bits
//! and an unsigned interval of an `N`-bit integer.
//!
//! Both components are lattices, so `join` (at phis and selects) and `meet` (of several
//! derivations of one value) are exact; a wrapping interval, which would not form a lattice,
//! is not used. `reduce` tightens each component with the other after every operation: the
//! interval's common high prefix becomes known bits, and known bits clamp the interval. Facts
//! that contradict each other describe an unreachable value and become top rather than bottom,
//! so a caller never reads an empty set.

use super::integer_mask;
use alloy_primitives::U256;

/// What the analysis knows about an integer of `bits` width: bits known zero, bits known one,
/// and an unsigned interval. Both parts describe the same set, and every constructor reduces
/// each against the other, so either one may be read on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IntFacts {
    /// Bits every value has clear.
    pub(crate) zeros: U256,
    /// Bits every value has set.
    pub(crate) ones: U256,
    /// The smallest value.
    pub(crate) lo: U256,
    /// The largest value.
    pub(crate) hi: U256,
    pub(super) bits: u16,
}

impl IntFacts {
    /// Every value of `bits` width.
    #[inline]
    pub(crate) fn top(bits: u32) -> Self {
        let mask = integer_mask(bits);
        Self { zeros: !mask, ones: U256::ZERO, lo: U256::ZERO, hi: mask, bits: bits as u16 }
    }

    /// Exactly `value`, truncated to `bits`.
    #[inline]
    pub(crate) fn constant(bits: u32, value: U256) -> Self {
        let value = value & integer_mask(bits);
        Self { zeros: !value, ones: value, lo: value, hi: value, bits: bits as u16 }
    }

    /// The values in `[lo, hi]`, clamped to `bits`.
    #[inline]
    pub(crate) fn range(bits: u32, lo: U256, hi: U256) -> Self {
        // What `reduce` derives from an interval alone: the bits above the highest bit where
        // the bounds differ are the same in every value.
        let mask = integer_mask(bits);
        let hi = hi.min(mask);
        if lo > hi || (lo.is_zero() && hi == mask) {
            return Self::top(bits);
        }
        if lo == hi {
            return Self::constant(bits, lo);
        }
        let prefix = !(U256::MAX >> (lo ^ hi).leading_zeros()) & mask;
        Self { zeros: !mask | (!lo & prefix), ones: lo & prefix, lo, hi, bits: bits as u16 }
    }

    /// The values whose bits match `zeros` and `ones`.
    #[inline]
    pub(crate) fn known(bits: u32, zeros: U256, ones: U256) -> Self {
        Self { zeros: zeros | !integer_mask(bits), ones, ..Self::top(bits) }.reduce()
    }

    #[inline]
    pub(crate) fn width(self) -> u32 {
        u32::from(self.bits)
    }

    #[inline]
    pub(super) fn mask(self) -> U256 {
        integer_mask(self.width())
    }

    /// The value, when only one is possible.
    #[inline]
    pub(crate) fn as_constant(self) -> Option<U256> {
        (self.lo == self.hi).then_some(self.lo)
    }

    /// The significant bits of the largest value.
    #[inline]
    pub(crate) fn max_bits(self) -> u32 {
        self.hi.bit_len() as u32
    }

    /// Whether the sign bit is known set.
    #[inline]
    pub(crate) fn sign_set(self) -> bool {
        self.ones.bit(self.width() as usize - 1)
    }

    /// Whether the sign bit is known clear.
    #[inline]
    pub(crate) fn sign_clear(self) -> bool {
        self.zeros.bit(self.width() as usize - 1)
    }

    /// Low bits known zero.
    #[inline]
    pub(crate) fn trailing_zeros(self) -> u32 {
        (self.zeros.trailing_ones() as u32).min(self.width())
    }

    /// The facts of a value that satisfies both, or `self` when they contradict, which only an
    /// unreachable value can.
    #[inline]
    pub(crate) fn meet(self, other: Self) -> Self {
        let met = Self {
            zeros: self.zeros | other.zeros,
            ones: self.ones | other.ones,
            lo: self.lo.max(other.lo),
            hi: self.hi.min(other.hi),
            bits: self.bits,
        };
        if met.zeros & met.ones != U256::ZERO || met.lo > met.hi {
            return self;
        }
        let met = met.reduce();
        if met.zeros & met.ones != U256::ZERO || met.lo > met.hi { self } else { met }
    }

    /// The facts of a value that is one of the two.
    #[inline]
    pub(crate) fn join(self, other: Self) -> Self {
        Self {
            zeros: self.zeros & other.zeros,
            ones: self.ones & other.ones,
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            bits: self.bits,
        }
        .reduce()
    }

    /// Tightens each part with the other: the interval's common prefix is known, and the known
    /// bits bound the interval.
    #[inline]
    pub(super) fn reduce(mut self) -> Self {
        let mask = self.mask();
        // Most queried values know nothing; skip the tightening that would find nothing.
        if self.lo.is_zero()
            && self.ones.is_zero()
            && (self.zeros & mask).is_zero()
            && self.hi >= mask
        {
            return Self::top(self.width());
        }
        self.zeros |= !mask;
        self.ones &= mask;
        self.hi = self.hi.min(mask).min(!self.zeros);
        self.lo = self.lo.max(self.ones);
        // Contradicting facts describe an unreachable value; claim nothing about it.
        if self.lo > self.hi || self.zeros & self.ones != U256::ZERO {
            return Self::top(self.width());
        }
        // Bits above the highest bit where the bounds differ are the same in every value.
        let differ = self.lo ^ self.hi;
        let prefix =
            if differ.is_zero() { mask } else { !(U256::MAX >> differ.leading_zeros()) & mask };
        self.zeros |= !self.lo & prefix;
        self.ones |= self.lo & prefix;
        self.lo = self.lo.max(self.ones);
        self.hi = self.hi.min(!self.zeros & mask);
        if self.lo > self.hi {
            return Self::top(self.width());
        }
        self
    }

    #[inline]
    pub(super) fn with_bits(self, bits: u32) -> Self {
        Self { bits: bits as u16, ..self }.reduce()
    }
}
