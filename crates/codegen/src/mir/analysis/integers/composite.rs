//! Composite transformers: facts of a pattern of a few instructions that the per-operation
//! transformers lose when they run in sequence.
//!
//! As "A Fistful of Abstract Values" (Kennedy et al., POPL 2027) shows, a sequence of
//! per-operation transformers forgets that two operands are the same value or that a mask
//! discards an operand's high bits. Profiling the compiler's queries against Z3's best answers
//! found these patterns where a consumer's decision flips: the overflow-free average
//! `(a & b) + ((a ^ b) >> 1)` and `x * (x < k)`, beside the repeated operands that the
//! per-operation transformers in `transfer` already handle. Each pattern has a closed form, so no
//! lookup table is needed. The walk meets these facts with the sequential ones, so a composite
//! can only add facts; each instruction a pattern looks through costs one level of depth.
//!
//! The profile also found `b + (a - b) * c` with a boolean `c` and low masks pushed through
//! arithmetic, but their facts sit three or more definitions down, past the depth the e-graph's
//! queries walk, and no other consumer's answer changed with them on the corpus.

use super::IntFacts;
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
        // `(a & b) + ((a ^ b) >> 1)` is the average `(a + b) / 2` without overflow.
        InstKind::Add(p, q) => {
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
        _ => None,
    }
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
