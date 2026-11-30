//! Per-operation transformers of [`IntFacts`] and [`derive_facts`], which applies them to an
//! instruction.
//!
//! Each transformer computes both the known bits and the interval of its result from its
//! operands' facts, at the operation's width: sums carry known bits with LLVM's carry rule and
//! bound the interval, wrapping once when every sum wraps; bitwise operations combine known
//! bits; shifts, `byte` and sign extensions move them; comparisons answer when the intervals
//! decide. Division and remainder by zero yield zero, as on the EVM. The tests check every
//! transformer against exhaustive evaluation at small widths, and
//! `scripts/evm-rules/facts.py` checks the answers real compilations get against Z3.

use super::{IntFacts, integer_mask, leaf_facts};
use crate::mir::{ArithmeticKind, CheckedOp, Function, InstKind, ValueId};
use alloy_primitives::U256;

/// `a + b + carry` at the width of `a`, by LLVM's carry propagation over known bits.
fn add_known(a: IntFacts, b: IntFacts, carry: bool) -> (U256, U256) {
    let mask = a.mask();
    let (az, bz) = (a.zeros & mask, b.zeros & mask);
    let carry = U256::from(carry as u8);
    let sum_max = (!az & mask).wrapping_add(!bz & mask).wrapping_add(carry) & mask;
    let sum_min = a.ones.wrapping_add(b.ones).wrapping_add(carry) & mask;
    let carry_zero = !(sum_max ^ az ^ bz) & mask;
    let carry_one = (sum_min ^ a.ones ^ b.ones) & mask;
    let known = (az | a.ones) & (bz | b.ones) & (carry_zero | carry_one);
    (!sum_max & known, sum_min & known)
}

impl IntFacts {
    pub(crate) fn add(self, other: Self) -> Self {
        let (zeros, ones) = add_known(self, other, false);
        let mask = self.mask();
        let range = match (self.lo.checked_add(other.lo), self.hi.checked_add(other.hi)) {
            (_, Some(hi)) if hi <= mask => Some((self.lo + other.lo, hi)),
            // Every sum wraps exactly once.
            (Some(lo), Some(hi)) if lo > mask => {
                Some((lo - mask - U256::ONE, hi - mask - U256::ONE))
            }
            _ => None,
        };
        let (lo, hi) = range.unwrap_or((U256::ZERO, mask));
        Self { zeros, ones, lo, hi, bits: self.bits }.reduce()
    }

    pub(crate) fn sub(self, other: Self) -> Self {
        let not = other.not();
        let (zeros, ones) = add_known(self, not, true);
        let mask = self.mask();
        let (lo, hi) = if self.lo >= other.hi {
            (self.lo - other.hi, self.hi - other.lo)
        } else if self.hi < other.lo {
            // Every difference wraps exactly once.
            let wrap = |a: U256, b: U256| a.wrapping_sub(b) & mask;
            (wrap(self.lo, other.hi), wrap(self.hi, other.lo))
        } else {
            (U256::ZERO, mask)
        };
        Self { zeros, ones, lo, hi, bits: self.bits }.reduce()
    }

    pub(crate) fn mul(self, other: Self) -> Self {
        let mask = self.mask();
        let width = self.width();
        let (lo, hi) = match self.hi.checked_mul(other.hi) {
            Some(hi) if hi <= mask => (self.lo * other.lo, hi),
            _ => (U256::ZERO, mask),
        };
        // The low bits known in both operands are known in the product.
        let known_low = |facts: Self| ((facts.zeros | facts.ones) & mask).trailing_ones() as u32;
        let low = known_low(self).min(known_low(other)).min(width);
        let low_mask = integer_mask(low);
        let product = self.ones.wrapping_mul(other.ones) & low_mask;
        let trailing = (self.trailing_zeros() + other.trailing_zeros()).min(width);
        let zeros = (!product & low_mask) | integer_mask(trailing);
        Self { zeros, ones: product, lo, hi, bits: self.bits }.reduce()
    }

    /// Unsigned division; a zero divisor yields zero.
    pub(crate) fn div(self, other: Self) -> Self {
        if let Some(divisor) = other.as_constant()
            && divisor.is_power_of_two()
        {
            return self.shr_const(divisor.trailing_zeros() as u32);
        }
        let lo = if other.lo.is_zero() { U256::ZERO } else { self.lo / other.hi };
        let hi = self.hi / other.lo.max(U256::ONE);
        Self::range(self.width(), lo, hi)
    }

    /// Unsigned remainder; a zero divisor yields zero.
    pub(crate) fn rem(self, other: Self) -> Self {
        if let Some(divisor) = other.as_constant()
            && divisor.is_power_of_two()
        {
            return self.and(Self::constant(self.width(), divisor - U256::ONE));
        }
        if self.hi < other.lo {
            return self;
        }
        Self::range(self.width(), U256::ZERO, self.hi.min(other.hi.saturating_sub(U256::ONE)))
    }

    /// `(a op b) % n` at 512 bits; a zero modulus yields zero.
    pub(crate) fn modular(self, modulus: Self) -> Self {
        Self::range(self.width(), U256::ZERO, modulus.hi.saturating_sub(U256::ONE))
    }

    #[inline]
    pub(crate) fn and(self, other: Self) -> Self {
        // A mask whose set bits cover every bit the other operand may set keeps it whole.
        let mask = self.mask();
        if (!self.zeros & !other.ones & mask).is_zero() {
            return self;
        }
        if (!other.zeros & !self.ones & mask).is_zero() {
            return other;
        }
        let ones = self.ones & other.ones;
        Self {
            zeros: self.zeros | other.zeros,
            ones,
            lo: ones,
            hi: self.hi.min(other.hi),
            bits: self.bits,
        }
        .reduce()
    }

    #[inline]
    pub(crate) fn or(self, other: Self) -> Self {
        let mask = self.mask();
        let hi = self.hi.checked_add(other.hi).filter(|&hi| hi <= mask).unwrap_or(mask);
        Self {
            zeros: self.zeros & other.zeros,
            ones: self.ones | other.ones,
            lo: self.lo.max(other.lo),
            hi,
            bits: self.bits,
        }
        .reduce()
    }

    #[inline]
    pub(crate) fn xor(self, other: Self) -> Self {
        let mask = self.mask();
        let hi = self.hi.checked_add(other.hi).filter(|&hi| hi <= mask).unwrap_or(mask);
        Self {
            zeros: (self.zeros & other.zeros) | (self.ones & other.ones),
            ones: (self.zeros & other.ones) | (self.ones & other.zeros),
            lo: U256::ZERO,
            hi,
            bits: self.bits,
        }
        .reduce()
    }

    #[inline]
    pub(crate) fn not(self) -> Self {
        let mask = self.mask();
        Self {
            zeros: self.ones | !mask,
            ones: self.zeros & mask,
            lo: self.hi ^ mask,
            hi: self.lo ^ mask,
            bits: self.bits,
        }
        .reduce()
    }

    fn shl_const(self, shift: u32) -> Self {
        let width = self.width();
        if shift >= width {
            return Self::constant(width, U256::ZERO);
        }
        let mask = self.mask();
        let shift = shift as usize;
        let zeros = (self.zeros << shift) | integer_mask(shift as u32);
        let ones = (self.ones << shift) & mask;
        let (lo, hi) = if self.hi <= mask >> shift {
            (self.lo << shift, self.hi << shift)
        } else {
            (U256::ZERO, mask)
        };
        Self { zeros, ones, lo, hi, bits: self.bits }.reduce()
    }

    fn shr_const(self, shift: u32) -> Self {
        let width = self.width();
        if shift >= width {
            return Self::constant(width, U256::ZERO);
        }
        let shift = shift as usize;
        let zeros = (self.zeros >> shift) | !(U256::MAX >> shift);
        Self {
            zeros,
            ones: self.ones >> shift,
            lo: self.lo >> shift,
            hi: self.hi >> shift,
            bits: self.bits,
        }
        .reduce()
    }

    /// `value << shift`; a shift of the width or more yields zero.
    pub(crate) fn shl(self, shift: Self) -> Self {
        let width = self.width();
        if let Some(shift) = shift.as_constant() {
            return self.shl_const(shift.saturating_to::<u32>());
        }
        if shift.lo >= U256::from(width) {
            return Self::constant(width, U256::ZERO);
        }
        let (low, high) = (shift.lo.to::<u32>(), shift.hi.saturating_to::<u32>());
        let mask = self.mask();
        // Every shift keeps at least the shifted trailing zeros.
        let trailing = (self.trailing_zeros() + low).min(width);
        // Shifts of the width or more yield zero, which every interval below holds.
        let longest = high.min(width - 1) as usize;
        let (lo, hi) = if self.hi <= mask >> longest {
            (if high < width { self.lo << low as usize } else { U256::ZERO }, self.hi << longest)
        } else {
            (U256::ZERO, mask)
        };
        Self { zeros: integer_mask(trailing), ones: U256::ZERO, lo, hi, bits: self.bits }.reduce()
    }

    /// `value >> shift`; a shift of the width or more yields zero.
    pub(crate) fn shr(self, shift: Self) -> Self {
        let width = self.width();
        if let Some(shift) = shift.as_constant() {
            return self.shr_const(shift.saturating_to::<u32>());
        }
        let low = shift.lo.saturating_to::<u32>();
        if low >= width {
            return Self::constant(width, U256::ZERO);
        }
        let high = shift.hi.saturating_to::<u32>();
        let lo = if high >= width { U256::ZERO } else { self.lo >> high as usize };
        Self::range(width, lo, self.hi >> low as usize)
    }

    /// Arithmetic `value >> shift`.
    pub(crate) fn sar(self, shift: Self) -> Self {
        let width = self.width();
        if self.sign_clear() {
            return self.shr(shift);
        }
        let Some(shift) = shift.as_constant() else {
            return if self.sign_set() {
                Self::known(width, U256::ZERO, U256::ONE << (width as usize - 1))
            } else {
                Self::top(width)
            };
        };
        let shift = shift.saturating_to::<u32>().min(width - 1) as usize;
        let mask = self.mask();
        let high = mask & !(mask >> shift);
        let mut zeros = (self.zeros & mask) >> shift;
        let mut ones = self.ones >> shift;
        if self.sign_set() {
            ones |= high;
        } else {
            zeros &= !high;
            ones &= !high;
        }
        Self::known(width, zeros, ones)
    }

    /// The byte at big-endian index `index` of the word.
    pub(crate) fn byte(self, index: Self) -> Self {
        let width = self.width();
        let byte = Self::range(width, U256::ZERO, U256::from(255));
        if index.lo >= U256::from(32) {
            return Self::constant(width, U256::ZERO);
        }
        if width != 256 {
            return byte;
        }
        // Join the bytes at every index the facts allow, and zero past the word.
        let last = index.hi.saturating_to::<u32>().min(31);
        if index.as_constant().is_none() {
            // With no known bits, the last byte already reaches 255.
            if (self.zeros | self.ones).is_zero() && last == 31 && self.hi >= U256::from(255) {
                return byte;
            }
            // One reduction for the join of every byte's known bits and upper bound, instead of
            // three per byte, keeps a word of unknown index cheap.
            let (mut zeros, mut ones, mut hi) = (U256::MAX, U256::MAX, U256::ZERO);
            let low = U256::from(255);
            for index in index.lo.to::<u32>()..=last {
                let shift = 8 * (31 - index) as usize;
                zeros &= (self.zeros >> shift) | !low;
                ones &= (self.ones >> shift) & low;
                hi = hi.max((self.hi >> shift).min(low));
            }
            if index.hi >= U256::from(32) {
                ones = U256::ZERO;
            }
            return Self { zeros, ones, lo: ones, hi, bits: self.bits }.reduce();
        }
        let picked = (index.lo.to::<u32>()..=last)
            .map(|index| self.shr_const(8 * (31 - index)).and(Self::constant(256, U256::from(255))))
            .reduce(Self::join)
            .unwrap();
        if index.hi >= U256::from(32) {
            picked.join(Self::constant(256, U256::ZERO))
        } else {
            picked
        }
    }

    /// `signextend(byte, value)` on a word.
    pub(crate) fn sign_extend(self, byte: Self) -> Self {
        let Some(byte) = byte.as_constant().filter(|&byte| byte < U256::from(31)) else {
            return if byte.lo >= U256::from(31) { self } else { Self::top(self.width()) };
        };
        let bits = 8 * (byte.to::<u32>() + 1);
        let sign = bits as usize - 1;
        let low = integer_mask(bits);
        if self.hi <= low >> 1 {
            return self;
        }
        if self.width() < 256 {
            return Self::top(self.width());
        }
        let (zeros, ones) = if self.zeros.bit(sign) {
            (self.zeros | !low, self.ones & low)
        } else if self.ones.bit(sign) {
            (self.zeros & low, self.ones | (!low & self.mask()))
        } else {
            (self.zeros & low, self.ones & low)
        };
        Self::known(self.width(), zeros, ones)
    }

    /// Leading zeros of the operand, a word.
    pub(crate) fn clz(self, bits: u32) -> Self {
        if self.width() != 256 {
            return Self::top(bits);
        }
        let zeros = |value: U256| U256::from(256 - value.bit_len());
        Self::range(bits, zeros(self.hi), zeros(self.lo))
    }

    /// The comparison's truth when the facts decide it.
    pub(crate) fn lt(self, other: Self) -> Option<bool> {
        if self.hi < other.lo {
            Some(true)
        } else if self.lo >= other.hi {
            Some(false)
        } else {
            None
        }
    }

    pub(crate) fn eq(self, other: Self) -> Option<bool> {
        if self.lo > other.hi
            || other.lo > self.hi
            || (self.ones & other.zeros) | (self.zeros & other.ones) != U256::ZERO
        {
            Some(false)
        } else if let (Some(a), Some(b)) = (self.as_constant(), other.as_constant()) {
            Some(a == b)
        } else {
            None
        }
    }

    pub(crate) fn slt(self, other: Self) -> Option<bool> {
        let flip = |facts: Self| {
            let sign = U256::ONE << (facts.width() as usize - 1);
            if facts.sign_clear() || facts.sign_set() {
                Some((facts.lo ^ sign, facts.hi ^ sign))
            } else {
                None
            }
        };
        let (a, b) = (flip(self)?, flip(other)?);
        if a.1 < b.0 {
            Some(true)
        } else if a.0 >= b.1 {
            Some(false)
        } else {
            None
        }
    }

    /// The facts of a boolean whose value is `truth` when known.
    #[inline]
    pub(crate) fn boolean(bits: u32, truth: Option<bool>) -> Self {
        match truth {
            Some(truth) => Self::constant(bits, U256::from(truth as u8)),
            None => Self::range(bits, U256::ZERO, U256::ONE),
        }
    }

    /// The operand's low `bits` bits.
    #[inline]
    pub(crate) fn truncate(self, bits: u32) -> Self {
        let mask = integer_mask(bits);
        if self.hi <= mask {
            return self.with_bits(bits);
        }
        Self::known(bits, self.zeros, self.ones & mask)
    }

    /// The operand widened without changing its value.
    #[inline]
    pub(crate) fn extend(self, bits: u32) -> Self {
        self.with_bits(bits)
    }

    /// The operand's low `from` bits, sign-extended to `bits`.
    pub(crate) fn sign_extend_from(self, from: u32, bits: u32) -> Self {
        let narrow = self.truncate(from);
        if narrow.sign_clear() {
            return narrow.extend(bits);
        }
        let high = integer_mask(bits) & !integer_mask(from);
        if narrow.sign_set() {
            return Self::known(bits, narrow.zeros & integer_mask(from), narrow.ones | high);
        }
        Self::known(bits, narrow.zeros & integer_mask(from), narrow.ones)
    }
}

/// The facts the per-operation transformers derive for an instruction of `width` bits from
/// its operands' facts, which `facts` gives to the depth it is passed.
pub(crate) fn derive_facts(
    func: &Function,
    kind: &InstKind,
    width: u32,
    depth: u32,
    facts: &mut impl FnMut(ValueId, u32) -> IntFacts,
) -> IntFacts {
    let top = IntFacts::top(width);
    let mut facts = |value| facts(value, depth);
    match *kind {
        InstKind::Zext(value) | InstKind::IntToPtr(value) | InstKind::PtrToInt(value, 256) => {
            facts(value).extend(width)
        }
        InstKind::Trunc(value, bits) | InstKind::PtrToInt(value, bits) => {
            facts(value).truncate(bits.min(width))
        }
        InstKind::Sext(value, from, _) => facts(value).sign_extend_from(from, width),
        // One value used twice: `x + x` is even, `x * x` is 0 or 1 mod 4, and `x - x`, `x ^ x`,
        // `x & x` and `x | x` are constants or `x`.
        InstKind::Add(a, b) if a == b => facts(a).shl_const(1),
        InstKind::Mul(a, b) if a == b => {
            let a = facts(a);
            a.mul(a).meet(IntFacts::known(width, U256::from(2), U256::ZERO))
        }
        InstKind::Sub(a, b) | InstKind::Xor(a, b) if a == b => {
            IntFacts::constant(width, U256::ZERO)
        }
        InstKind::And(a, b) | InstKind::Or(a, b) if a == b => facts(a),
        // A sum or `xor` with an unknown operand is unknown.
        InstKind::Add(a, b) | InstKind::Xor(a, b) => {
            let a = facts(a);
            if a == top {
                return top;
            }
            if matches!(kind, InstKind::Add(..)) { a.add(facts(b)) } else { a.xor(facts(b)) }
        }
        InstKind::Or(a, b) => facts(a).or(facts(b)),
        InstKind::Sub(a, b) => facts(a).sub(facts(b)),
        InstKind::Mul(a, b) => facts(a).mul(facts(b)),
        InstKind::Div(a, b) => facts(a).div(facts(b)),
        InstKind::Mod(a, b) => facts(a).rem(facts(b)),
        InstKind::AddMod(_, _, n) | InstKind::MulMod(_, _, n) => top.modular(facts(n)),
        InstKind::And(a, b) => facts(a).and(facts(b)),
        InstKind::Not(a) => facts(a).not(),
        InstKind::Shl(shift, value) => {
            let shift = facts(shift);
            facts(value).shl(shift)
        }
        InstKind::Shr(shift, value) => {
            let shift = facts(shift);
            facts(value).shr(shift)
        }
        InstKind::Sar(shift, value) => {
            let shift = facts(shift);
            facts(value).sar(shift)
        }
        InstKind::Byte(index, value) => {
            let index = facts(index);
            facts(value).byte(index)
        }
        InstKind::SignExtend(byte, value) => {
            let byte = facts(byte);
            facts(value).sign_extend(byte)
        }
        InstKind::Clz(a) => facts(a).clz(width),
        InstKind::Lt(a, b) => IntFacts::boolean(width, facts(a).lt(facts(b))),
        InstKind::Gt(a, b) => IntFacts::boolean(width, facts(b).lt(facts(a))),
        InstKind::SLt(a, b) => IntFacts::boolean(width, facts(a).slt(facts(b))),
        InstKind::SGt(a, b) => IntFacts::boolean(width, facts(b).slt(facts(a))),
        InstKind::Eq(a, b) => IntFacts::boolean(width, facts(a).eq(facts(b))),
        InstKind::Ne(a, b) => IntFacts::boolean(width, facts(a).eq(facts(b)).map(|eq| !eq)),
        InstKind::Select(condition, a, b) => match facts(condition).as_constant() {
            Some(truth) if truth.is_zero() => facts(b),
            Some(_) => facts(a),
            None => {
                let (fa, fb) = (facts(a), facts(b));
                let joined = fa.join(fb);
                // `select(a < b, a, b)` is the smaller of the two and `select(a < b, b, a)` the
                // larger, which a join of the arms forgets.
                let below = match func.value_inst_kind(condition) {
                    Some(&InstKind::Lt(x, y)) => Some((x, y)),
                    Some(&InstKind::Gt(x, y)) => Some((y, x)),
                    _ => None,
                };
                match below {
                    Some((x, y)) if (x, y) == (a, b) => {
                        joined.meet(IntFacts::range(width, U256::ZERO, fa.hi.min(fb.hi)))
                    }
                    Some((x, y)) if (x, y) == (b, a) => {
                        joined.meet(IntFacts::range(width, fa.lo.max(fb.lo), U256::MAX))
                    }
                    _ => joined,
                }
            }
        },
        InstKind::Phi(ref incoming) if !incoming.is_empty() => {
            incoming.iter().map(|&(_, value)| facts(value)).reduce(IntFacts::join).unwrap()
        }
        InstKind::CheckedBinary {
            op: op @ (CheckedOp::Add | CheckedOp::Sub | CheckedOp::Mul),
            arithmetic: ArithmeticKind::Unsigned(bits),
            lhs,
            rhs,
        } => {
            // The operation reverts rather than wrap, so it is exact wherever it exists.
            let max = integer_mask(u32::from(bits));
            let (a, b) = (facts(lhs), facts(rhs));
            match op {
                CheckedOp::Add => IntFacts::range(
                    width,
                    a.lo.saturating_add(b.lo),
                    a.hi.saturating_add(b.hi).min(max),
                ),
                CheckedOp::Sub => {
                    IntFacts::range(width, a.lo.saturating_sub(b.hi), a.hi.saturating_sub(b.lo))
                }
                _ => IntFacts::range(
                    width,
                    a.lo.saturating_mul(b.lo).min(max),
                    a.hi.saturating_mul(b.hi).min(max),
                ),
            }
        }
        _ => leaf_facts(kind, width).unwrap_or(top),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backend::evm::op, mir::utils::eval::eval_opcode};

    const BITS: u32 = 8;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// The facts of a random set of 8-bit values, with the values.
    fn sample(rng: &mut Rng) -> (IntFacts, Vec<u64>) {
        let count = 1 + rng.next() % 5;
        let base = rng.next() & 0xff;
        // Mix nearby values, values sharing bits, and arbitrary ones.
        let values = (0..count)
            .map(|_| match rng.next() % 3 {
                0 => (base + rng.next() % 4) & 0xff,
                1 => base & rng.next() | (rng.next() & 0x0f),
                _ => rng.next() & 0xff,
            })
            .collect::<Vec<_>>();
        let facts = values
            .iter()
            .map(|&value| IntFacts::constant(BITS, U256::from(value)))
            .reduce(IntFacts::join)
            .unwrap();
        (facts, values)
    }

    fn contains(facts: IntFacts, value: u64) -> bool {
        let value = U256::from(value);
        value & facts.zeros == U256::ZERO
            && value & facts.ones == facts.ones
            && facts.lo <= value
            && value <= facts.hi
    }

    #[test]
    fn transformers_are_sound() {
        type Binary = (&'static str, fn(IntFacts, IntFacts) -> IntFacts, fn(u64, u64) -> u64);
        type Compare = (&'static str, Option<bool>, fn(u64, u64) -> bool);
        let binary: &[Binary] = &[
            ("add", IntFacts::add, |a, b| (a + b) & 0xff),
            ("sub", IntFacts::sub, |a, b| a.wrapping_sub(b) & 0xff),
            ("mul", IntFacts::mul, |a, b| (a * b) & 0xff),
            ("div", IntFacts::div, |a, b| a.checked_div(b).unwrap_or(0)),
            ("rem", IntFacts::rem, |a, b| a.checked_rem(b).unwrap_or(0)),
            ("and", IntFacts::and, |a, b| a & b),
            ("or", IntFacts::or, |a, b| a | b),
            ("xor", IntFacts::xor, |a, b| a ^ b),
            ("shl", |v, s| v.shl(s), |v, s| if s >= 8 { 0 } else { (v << s) & 0xff }),
            ("shr", |v, s| v.shr(s), |v, s| if s >= 8 { 0 } else { v >> s }),
            ("sar", |v, s| v.sar(s), |v, s| ((v as u8 as i8) >> s.min(7)) as u8 as u64),
            ("join", IntFacts::join, |a, _| a),
        ];
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..4000 {
            let (a, xs) = sample(&mut rng);
            let (b, ys) = sample(&mut rng);
            for &(name, transfer, concrete) in binary {
                let result = transfer(a, b);
                for &x in &xs {
                    for &y in &ys {
                        let value = concrete(x, y);
                        assert!(
                            contains(result, value),
                            "{name}({a:?}, {b:?}) = {result:?} misses {value}"
                        );
                    }
                }
            }
            let truths: [Compare; 3] = [
                ("lt", a.lt(b), |x, y| x < y),
                ("eq", a.eq(b), |x, y| x == y),
                ("slt", a.slt(b), |x, y| (x as u8 as i8) < (y as u8 as i8)),
            ];
            for (name, truth, concrete) in truths {
                if let Some(truth) = truth {
                    for &x in &xs {
                        for &y in &ys {
                            assert_eq!(concrete(x, y), truth, "{name}({a:?}, {b:?})");
                        }
                    }
                }
            }
            let not = a.not();
            let truncated = a.truncate(4);
            let extended = a.sign_extend_from(4, BITS);
            let clz = a.clz(256);
            for &x in &xs {
                assert!(contains(not, !x & 0xff), "not({a:?}) = {not:?} misses {x}");
                assert!(contains(truncated, x & 0xf), "trunc({a:?}) = {truncated:?}");
                let sext = (((x & 0xf) as i64) << 60 >> 60) as u64 & 0xff;
                assert!(contains(extended, sext), "sext({a:?}) = {extended:?} misses {sext}");
                assert!(contains(clz, 256 - (64 - x.leading_zeros()) as u64), "clz({a:?})");
            }
        }
    }

    #[test]
    fn word_transformers_are_sound() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        // Words near the sign bit and around zero, and byte-sized counts.
        let word = |rng: &mut Rng, small: bool| {
            let low = U256::from(rng.next());
            match rng.next() % 4 {
                _ if small => U256::from(rng.next() % 40),
                0 => low,
                1 => U256::MAX - low,
                2 => (U256::ONE << 255) | low,
                _ => (U256::ONE << 255) - low,
            }
        };
        let facts = |values: &[U256]| {
            values
                .iter()
                .map(|&value| IntFacts::constant(256, value))
                .reduce(IntFacts::join)
                .unwrap()
        };
        type Word = (u8, fn(IntFacts, IntFacts) -> IntFacts);
        let ops: &[Word] = &[
            (op::SAR, |s, v| v.sar(s)),
            (op::BYTE, |i, v| v.byte(i)),
            (op::SIGNEXTEND, |b, v| v.sign_extend(b)),
            (op::SHL, |s, v| v.shl(s)),
            (op::SHR, |s, v| v.shr(s)),
        ];
        for _ in 0..3000 {
            let firsts = (0..1 + rng.next() % 3).map(|_| word(&mut rng, true)).collect::<Vec<_>>();
            let seconds =
                (0..1 + rng.next() % 3).map(|_| word(&mut rng, false)).collect::<Vec<_>>();
            let (a, b) = (facts(&firsts), facts(&seconds));
            for &(opcode, transfer) in ops {
                let result = transfer(a, b);
                for &x in &firsts {
                    for &y in &seconds {
                        let value = eval_opcode(opcode, &[x, y]).unwrap();
                        assert!(
                            value & result.zeros == U256::ZERO
                                && value & result.ones == result.ones
                                && result.lo <= value
                                && value <= result.hi,
                            "{opcode:#x}({a:?}, {b:?}) = {result:?} misses {value:#x}"
                        );
                    }
                }
            }
            if let Some(truth) = b.slt(a) {
                for &x in &firsts {
                    for &y in &seconds {
                        assert_eq!(eval_opcode(op::SLT, &[y, x]).unwrap() == U256::ONE, truth);
                    }
                }
            }
        }
    }

    #[test]
    fn known_bits_and_ranges_reduce() {
        // An interval's common prefix is known.
        let facts = IntFacts::range(BITS, U256::from(0x40), U256::from(0x4f));
        assert_eq!(facts.ones, U256::from(0x40));
        assert_eq!(facts.zeros & U256::from(0xff), U256::from(0xb0));
        // Known bits bound the interval.
        let facts = IntFacts::known(BITS, U256::from(0xf1), U256::from(0x08));
        assert_eq!((facts.lo, facts.hi), (U256::from(0x08), U256::from(0x0e)));
        // `x & (x - 1)` keeps `x`'s upper bound.
        let x = IntFacts::range(BITS, U256::ZERO, U256::from(100));
        let cleared = x.and(x.sub(IntFacts::constant(BITS, U256::ONE)));
        assert!(cleared.hi <= U256::from(100));
    }
}
