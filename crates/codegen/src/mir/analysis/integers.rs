//! Integer facts: known bits and unsigned intervals of typed scalars.
//!
//! [`int_facts`] answers what a value may hold by walking its definitions on demand, to
//! [`FACTS_DEPTH`] definitions and within [`FACTS_BUDGET`] visits shared across phi inputs.
//! [`IntFacts`] is the reduced product of known zero and one bits with an unsigned interval:
//! each transformer computes both parts, and every constructor tightens each part with the
//! other, so masks bound ranges and ranges fix leading bits. Both parts form lattices, so
//! joins at phis and meets of several derivations are exact; a wrapping interval, which is not
//! a lattice, is not used. Narrow MIR types use their own width: the sign is bit `N - 1`.
//!
//! The per-operation transformers lose facts when a pattern uses one value twice or masks away
//! an operand, as `x + x`, `x * (x < k)`, `b + (a - b) * c` and `(x | y) & m` do, so
//! [`int_facts`] also applies a few composite transformers and meets their facts with the
//! sequential ones. Callers that know more about a value, such as a loop counter's range or a
//! flow-sensitive bound, pass it as `known`, which replaces what the definition would show.
//! Interval queries ([`unsigned_bounds`]) and no-wrap proofs ([`arithmetic_no_wrap`]) read the
//! same facts; address and affine analyses use the no-wrap proof before treating modular
//! arithmetic as an ordinary offset. `scripts/evm-rules/facts.py` checks these transformers
//! against the best facts Z3 finds for logged queries.

use crate::{
    backend::evm::{op, select::InstKindOpcode},
    mir::{
        ArithmeticKind, Callee, CheckedOp, Function, FunctionId, InstKind, MirType, Module,
        Terminator, Value, ValueId,
        analysis::fact_profile::{self, Pred},
        memory::EvmMemoryLayout,
    },
};
use alloy_primitives::U256;
use solar_data_structures::map::FxHashMap;

#[inline]
pub(crate) fn integer_bits(func: &Function, value: ValueId) -> u32 {
    func.value_ty(value).and_then(MirType::integer_bits).unwrap_or(256)
}

#[inline]
pub(crate) fn integer_max(func: &Function, value: ValueId) -> U256 {
    let bits = integer_bits(func, value);
    integer_mask(bits)
}

/// The low `bits` set in an EVM word.
#[inline]
pub(crate) fn integer_mask(bits: u32) -> U256 {
    U256::MAX >> (256 - bits)
}

/// The range of `heap_floor`. Codegen rejects a fixed memory end plus heap guard above
/// [`EvmMemoryLayout::MAX_HEAP_FLOOR`] (`2^62`). A constructor adds its argument blob to that end,
/// which must be copied to memory before MIR executes, so the blob fits in `2^61` bytes (more
/// costs more gas than a transaction has), and rounds up to a word: the floor stays below `2^63`.
/// A constant allocation size then bumps it without wrapping. This bounds the compiler's floor,
/// not a free-memory-pointer slot that assembly writes.
pub(crate) fn heap_floor_bounds() -> (U256, U256) {
    (U256::from(EvmMemoryLayout::HEAP_START), U256::from(EvmMemoryLayout::MAX_HEAP_FLOOR) << 1)
}

/// The unsigned interval of `value`.
pub(crate) fn unsigned_bounds(func: &Function, value: ValueId) -> (U256, U256) {
    unsigned_bounds_with(func, value, &|_| None)
}

/// Like [`unsigned_bounds`], with the intervals `known` supplies for some values.
pub(crate) fn unsigned_bounds_with(
    func: &Function,
    value: ValueId,
    known: &impl Fn(ValueId) -> Option<(U256, U256)>,
) -> (U256, U256) {
    bounds_with(func, value, &mut { FACTS_BUDGET }, known)
}

fn bounds_with(
    func: &Function,
    value: ValueId,
    budget: &mut u32,
    known: &impl Fn(ValueId) -> Option<(U256, U256)>,
) -> (U256, U256) {
    let known = |value| {
        known(value).map(|(lo, hi)| IntFacts::range(integer_bits(func, value).min(256), lo, hi))
    };
    let facts = int_facts_with(func, value, FACTS_DEPTH, budget, &known);
    (facts.lo, facts.hi)
}

#[track_caller]
pub(crate) fn arithmetic_no_wrap(func: &Function, value: ValueId) -> bool {
    no_wrap_with(func, value, &|_| None)
}

#[track_caller]
pub(crate) fn no_wrap_with(
    func: &Function,
    value: ValueId,
    known: &impl Fn(ValueId) -> Option<(U256, U256)>,
) -> bool {
    let Value::Inst(id) = func.value(value) else { return true };
    let kind = &func.inst(*id).kind;
    let mut budget = FACTS_BUDGET;
    // The average `(a & b) + ((a ^ b) >> 1)` never wraps.
    let average = matches!(*kind, InstKind::Add(p, q)
        if average(func, p, q).is_some());
    let answer = average
        || arithmetic_bounds(kind, integer_max(func, value), |operand| {
            bounds_with(func, operand, &mut budget, known)
        })
        .is_some();
    if fact_profile::enabled() {
        fact_profile::log(
            func,
            std::panic::Location::caller(),
            &[value],
            FACTS_DEPTH + 1,
            Pred::NoWrap,
            Some(answer),
            known,
        );
    }
    answer
}

fn arithmetic_bounds(
    kind: &InstKind,
    max: U256,
    mut bounds: impl FnMut(ValueId) -> (U256, U256),
) -> Option<(U256, U256)> {
    let range = match *kind {
        InstKind::Add(a, b) => {
            let (a, b) = (bounds(a), bounds(b));
            (a.0.checked_add(b.0)?, a.1.checked_add(b.1)?)
        }
        InstKind::Sub(a, b) => {
            let (a, b) = (bounds(a), bounds(b));
            (a.0.checked_sub(b.1)?, a.1.checked_sub(b.0)?)
        }
        InstKind::Mul(a, b) => {
            let (a, b) = (bounds(a), bounds(b));
            (a.0.checked_mul(b.0)?, a.1.checked_mul(b.1)?)
        }
        InstKind::Shl(count, value) => {
            let (count, value) = (bounds(count), bounds(value));
            if count.1 >= U256::from(256) {
                return None;
            }
            let hi = count.1.to::<usize>();
            if value.1 > (max >> hi) {
                return None;
            }
            (value.0 << count.0.to::<usize>(), value.1 << hi)
        }
        _ => return None,
    };
    (range.1 <= max).then_some(range)
}

/// Like [`unsigned_bounds`], bounding call results by `returns`, as [`return_bounds`] computes.
#[track_caller]
pub(crate) fn unsigned_bounds_with_returns(
    func: &Function,
    value: ValueId,
    returns: &FxHashMap<FunctionId, U256>,
) -> (U256, U256) {
    let known = |value| {
        let Value::Inst(inst) = func.value(value) else { return None };
        let InstKind::ICall { function: Callee::Function(callee), .. } = func.inst(*inst).kind
        else {
            return None;
        };
        returns.get(&callee).map(|&max| (U256::ZERO, max))
    };
    unsigned_bounds_with(func, value, &known)
}

/// The largest word each function can return, for functions that return one word on every
/// path and whose returned values have a proven bound below their type's maximum.
///
/// A call to a function in the map yields at most its bound. Bounds only depend on functions
/// already in the map, so a recursive call contributes its type's full range and the result is
/// sound without assuming anything about the function being bounded.
pub(crate) fn return_bounds(module: &Module) -> FxHashMap<FunctionId, U256> {
    let mut bounds = FxHashMap::default();
    // Each round can bound the callers of the functions bounded by the one before; a few rounds
    // reach the short call chains of value helpers.
    for _ in 0..4 {
        let mut changed = false;
        for (id, func) in module.functions.iter_enumerated() {
            if bounds.contains_key(&id) || func.return_components() != [MirType::I256] {
                continue;
            }
            let mut widest = Some(U256::ZERO);
            for block in &func.blocks {
                widest = match &block.terminator {
                    Some(Terminator::Return { values }) => match values.as_slice() {
                        &[value] => widest.map(|widest| {
                            widest.max(unsigned_bounds_with_returns(func, value, &bounds).1)
                        }),
                        _ => None,
                    },
                    Some(Terminator::TailCall { .. }) => None,
                    _ => widest,
                };
            }
            if let Some(widest) = widest.filter(|&widest| widest < U256::MAX) {
                bounds.insert(id, widest);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    bounds
}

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
    bits: u16,
}

impl IntFacts {
    /// Every value of `bits` width.
    pub(crate) fn top(bits: u32) -> Self {
        let mask = integer_mask(bits);
        Self { zeros: !mask, ones: U256::ZERO, lo: U256::ZERO, hi: mask, bits: bits as u16 }
    }

    /// Exactly `value`, truncated to `bits`.
    pub(crate) fn constant(bits: u32, value: U256) -> Self {
        let value = value & integer_mask(bits);
        Self { zeros: !value, ones: value, lo: value, hi: value, bits: bits as u16 }
    }

    /// The values in `[lo, hi]`, clamped to `bits`.
    pub(crate) fn range(bits: u32, lo: U256, hi: U256) -> Self {
        if lo == hi && hi <= integer_mask(bits) {
            return Self::constant(bits, lo);
        }
        Self { lo, hi, ..Self::top(bits) }.reduce()
    }

    /// The values whose bits match `zeros` and `ones`.
    pub(crate) fn known(bits: u32, zeros: U256, ones: U256) -> Self {
        Self { zeros: zeros | !integer_mask(bits), ones, ..Self::top(bits) }.reduce()
    }

    pub(crate) fn width(self) -> u32 {
        u32::from(self.bits)
    }

    fn mask(self) -> U256 {
        integer_mask(self.width())
    }

    /// The value, when only one is possible.
    pub(crate) fn as_constant(self) -> Option<U256> {
        (self.lo == self.hi).then_some(self.lo)
    }

    /// The significant bits of the largest value.
    pub(crate) fn max_bits(self) -> u32 {
        self.hi.bit_len() as u32
    }

    /// Whether the sign bit is known set.
    pub(crate) fn sign_set(self) -> bool {
        self.ones.bit(self.width() as usize - 1)
    }

    /// Whether the sign bit is known clear.
    pub(crate) fn sign_clear(self) -> bool {
        self.zeros.bit(self.width() as usize - 1)
    }

    /// Low bits known zero.
    pub(crate) fn trailing_zeros(self) -> u32 {
        (self.zeros.trailing_ones() as u32).min(self.width())
    }

    /// The facts of a value that satisfies both, or `self` when they contradict, which only an
    /// unreachable value can.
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
    fn reduce(mut self) -> Self {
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

    fn with_bits(self, bits: u32) -> Self {
        Self { bits: bits as u16, ..self }.reduce()
    }
}

// === Transformers ===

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
    pub(crate) fn boolean(bits: u32, truth: Option<bool>) -> Self {
        match truth {
            Some(truth) => Self::constant(bits, U256::from(truth as u8)),
            None => Self::range(bits, U256::ZERO, U256::ONE),
        }
    }

    /// The operand's low `bits` bits.
    pub(crate) fn truncate(self, bits: u32) -> Self {
        let mask = integer_mask(bits);
        if self.hi <= mask {
            return self.with_bits(bits);
        }
        Self::known(bits, self.zeros, self.ones & mask)
    }

    /// The operand widened without changing its value.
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

// === Traversal ===

/// How many defining instructions [`int_facts`] follows from the queried value.
pub(crate) const FACTS_DEPTH: u32 = 8;

/// How many instructions one query may visit in total, so that shared producers and wide phis
/// do not multiply the work at each depth.
pub(crate) const FACTS_BUDGET: u32 = 64;

/// What `value` is known to hold, from its definition and its operands' definitions.
pub(crate) fn int_facts(func: &Function, value: ValueId) -> IntFacts {
    int_facts_with(func, value, FACTS_DEPTH, &mut { FACTS_BUDGET }, &|_| None)
}

/// Like [`int_facts`], to `depth` definitions and within `budget` visits. `known` supplies facts
/// a caller proved for a value, such as an argument's width or a loop counter's range; they
/// replace what the definition would show.
pub(crate) fn int_facts_with(
    func: &Function,
    value: ValueId,
    depth: u32,
    budget: &mut u32,
    known: &impl Fn(ValueId) -> Option<IntFacts>,
) -> IntFacts {
    let width = integer_bits(func, value).min(256);
    if let Some(constant) = func.value_u256(value) {
        return IntFacts::constant(width, constant);
    }
    if let Some(facts) = known(value) {
        return IntFacts::top(width).meet(facts);
    }
    let top = IntFacts::top(width);
    let Value::Inst(id) = func.value(value) else { return top };
    let kind = &func.inst(*id).kind;
    // Past the depth or budget, a value still bounds itself without reading operands.
    let leaf = || leaf_facts(kind, width).unwrap_or(top);
    let Some(depth) = depth.checked_sub(1) else { return leaf() };
    let Some(remaining) = budget.checked_sub(1) else { return leaf() };
    *budget = remaining;
    let mut operand = |value, depth| int_facts_with(func, value, depth, budget, known);
    let derived = derive_facts(func, kind, width, depth, &mut operand);
    match composite_facts(func, kind, width, depth, &mut operand) {
        Some(composite) => derived.meet(composite),
        None => derived,
    }
}

/// The facts of a value that `kind` bounds without reading operands: the heap floor, a data
/// size, and an opcode whose result is declared narrower than a word, as `calldatasize` is.
fn leaf_facts(kind: &InstKind, width: u32) -> Option<IntFacts> {
    match *kind {
        InstKind::HeapFloor => {
            let (lo, hi) = heap_floor_bounds();
            Some(IntFacts::range(width, lo, hi))
        }
        InstKind::DataSize(size) => Some(IntFacts::range(width, U256::ZERO, size.bound())),
        _ => {
            let bits = op::definition(kind.evm_opcode()?)?.result_bits;
            (bits < 256).then(|| IntFacts::range(width, U256::ZERO, integer_mask(u32::from(bits))))
        }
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

/// The facts of a pattern of a few instructions rooted at `kind`, of `width` bits, that the
/// per-operation transformers lose, because the pattern uses one value twice or discards the
/// high bits of a computation. `facts` gives a value's facts to the depth it is passed; each
/// instruction the pattern looks through costs one level of `depth`.
pub(crate) fn composite_facts(
    func: &Function,
    kind: &InstKind,
    width: u32,
    depth: u32,
    facts: &mut impl FnMut(ValueId, u32) -> IntFacts,
) -> Option<IntFacts> {
    let inner = depth.checked_sub(1)?;
    match *kind {
        InstKind::Add(p, q) => {
            let kinds = [func.value_inst_kind(p), func.value_inst_kind(q)];
            let mul = kinds.iter().any(|kind| matches!(kind, Some(InstKind::Mul(..))));
            let and = kinds.iter().any(|kind| matches!(kind, Some(InstKind::And(..))));
            if !mul && !and {
                return None;
            }
            // `b + (a - b) * c` with a boolean `c` is `c ? a : b`.
            if mul
                && let Some((condition, a, b)) =
                    arithmetic_select(func, p, q).or_else(|| arithmetic_select(func, q, p))
            {
                return (facts(condition, inner).hi <= U256::ONE)
                    .then(|| facts(a, inner).join(facts(b, depth)));
            }
            // `(a & b) + ((a ^ b) >> 1)` is the average `(a + b) / 2` without overflow.
            let (a, b) = average(func, p, q)?;
            let (a, b) = (facts(a, inner), facts(b, inner));
            let half = |x: U256, y: U256| (x >> 1) + (y >> 1) + (x & y & U256::ONE);
            Some(IntFacts::range(width, half(a.lo, b.lo), half(a.hi, b.hi)))
        }
        // `x * (x < k)` is `x` when below `k` and zero otherwise.
        InstKind::Mul(p, q) => {
            let bound = guarded_factor(func, p, q).or_else(|| guarded_factor(func, q, p))?;
            Some(IntFacts::range(
                width,
                U256::ZERO,
                facts(bound, inner).hi.saturating_sub(U256::ONE),
            ))
        }
        // `x & (2^k - 1)` and a truncation keep the low bits of `x`, which the arithmetic and
        // bitwise operations below compute from their operands' low bits alone.
        InstKind::And(p, q) => [(p, q), (q, p)].into_iter().find_map(|(value, mask)| {
            let mask = func.value_u256(mask).filter(|_| narrows(func, value))?;
            let bits = mask.bit_len() as u32;
            (bits < width && (mask.wrapping_add(U256::ONE) & mask).is_zero()).then(|| {
                narrow_facts(func, value, bits, inner, &mut { NARROW_NODES }, facts).extend(width)
            })
        }),
        InstKind::Trunc(value, bits)
            if bits < integer_bits(func, value) && narrows(func, value) =>
        {
            Some(narrow_facts(func, value, bits.min(width), inner, &mut { NARROW_NODES }, facts))
        }
        _ => None,
    }
}

/// Whether [`narrow_facts`] looks through the definition of `value`; otherwise it would only
/// repeat the sequential facts.
fn narrows(func: &Function, value: ValueId) -> bool {
    matches!(
        func.value_inst_kind(value),
        Some(
            InstKind::Add(..)
                | InstKind::Sub(..)
                | InstKind::Mul(..)
                | InstKind::And(..)
                | InstKind::Or(..)
                | InstKind::Xor(..)
                | InstKind::Not(..)
                | InstKind::Shl(..)
                | InstKind::Zext(..)
                | InstKind::Trunc(..)
        )
    )
}

/// How many operations one narrowing may look through.
const NARROW_NODES: u32 = 16;

/// The facts of the low `bits` bits of `value`. Sums, differences, products, left shifts and
/// the bitwise operations compute their low bits from their operands' low bits alone, so the
/// narrowing moves into their operands, to `depth` definitions and through at most `nodes`
/// operations: the low byte of `((s & ~0xff) | a) & m` is the low byte of `a` when `m` keeps
/// it.
fn narrow_facts<F: FnMut(ValueId, u32) -> IntFacts>(
    func: &Function,
    value: ValueId,
    bits: u32,
    depth: u32,
    nodes: &mut u32,
    facts: &mut F,
) -> IntFacts {
    let step = depth.checked_sub(1).zip(nodes.checked_sub(1));
    let (Some(kind), Some((inner, remaining))) = (func.value_inst_kind(value), step) else {
        return facts(value, depth).truncate(bits);
    };
    *nodes = remaining;
    let low = |value, nodes: &mut u32, facts: &mut F| {
        narrow_facts(func, value, bits, inner, nodes, facts)
    };
    match *kind {
        InstKind::Add(a, b) => low(a, nodes, facts).add(low(b, nodes, facts)),
        InstKind::Sub(a, b) => low(a, nodes, facts).sub(low(b, nodes, facts)),
        InstKind::Mul(a, b) => low(a, nodes, facts).mul(low(b, nodes, facts)),
        InstKind::And(a, b) => low(a, nodes, facts).and(low(b, nodes, facts)),
        InstKind::Or(a, b) => low(a, nodes, facts).or(low(b, nodes, facts)),
        InstKind::Xor(a, b) => low(a, nodes, facts).xor(low(b, nodes, facts)),
        InstKind::Not(a) => low(a, nodes, facts).not(),
        InstKind::Shl(shift, a) => {
            let shift = facts(shift, inner);
            low(a, nodes, facts).shl(shift)
        }
        InstKind::Zext(a) | InstKind::Trunc(a, _) if integer_bits(func, a) >= bits => {
            low(a, nodes, facts)
        }
        _ => facts(value, depth).truncate(bits),
    }
}

/// The condition and arms of `b + (a - b) * c`, given the product and `b`.
fn arithmetic_select(
    func: &Function,
    product: ValueId,
    b: ValueId,
) -> Option<(ValueId, ValueId, ValueId)> {
    let &InstKind::Mul(p, q) = func.value_inst_kind(product)? else { return None };
    [(p, q), (q, p)].into_iter().find_map(|(difference, condition)| {
        match func.value_inst_kind(difference) {
            Some(&InstKind::Sub(a, arm)) if arm == b => Some((condition, a, b)),
            _ => None,
        }
    })
}

/// The operands of `(a & b) + ((a ^ b) >> 1)`, given its two summands in either order.
pub(crate) fn average(func: &Function, p: ValueId, q: ValueId) -> Option<(ValueId, ValueId)> {
    [(p, q), (q, p)].into_iter().find_map(|(both, half)| {
        if let Some(&InstKind::And(a, b)) = func.value_inst_kind(both)
            && let Some(&InstKind::Shr(shift, difference)) = func.value_inst_kind(half)
            && let Some(&InstKind::Xor(x, y)) = func.value_inst_kind(difference)
            && func.value_u256(shift) == Some(U256::ONE)
            && ((x, y) == (a, b) || (x, y) == (b, a))
        {
            Some((a, b))
        } else {
            None
        }
    })
}

/// The bound `k` when `factor` is the boolean `x < k` widened, given `x`.
fn guarded_factor(func: &Function, factor: ValueId, x: ValueId) -> Option<ValueId> {
    let factor = match func.value_inst_kind(factor)? {
        &InstKind::Zext(inner) => inner,
        _ => factor,
    };
    match *func.value_inst_kind(factor)? {
        InstKind::Lt(a, k) | InstKind::Gt(k, a) if a == x => Some(k),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::utils::eval::eval_opcode;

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
