//! Composite transformers: facts of a pattern of a few instructions that the per-operation
//! transformers lose when they run in sequence.
//!
//! As "A Fistful of Abstract Values" (Kennedy et al., POPL 2027) shows, a sequence of
//! per-operation transformers forgets that two operands are the same value or that a mask
//! discards an operand's high bits. Profiling the compiler's queries against Z3's best answers
//! found these patterns where a consumer's decision flips: `b + (a - b) * c` with a boolean `c`
//! (a select), the overflow-free average `(a & b) + ((a ^ b) >> 1)`, `x * (x < k)`, and a low
//! mask or truncation of sums, products, shifts and bitwise operations, whose low bits depend
//! only on their operands' low bits. Each pattern has a closed form, so no lookup table is
//! needed. The walk meets these facts with the sequential ones, so a composite can only add
//! facts; each instruction a pattern looks through costs one level of depth, and narrowing
//! visits at most `NARROW_NODES` instructions.

use super::{IntFacts, integer_bits};
use crate::mir::{Function, InstKind, ValueId};
use alloy_primitives::U256;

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
