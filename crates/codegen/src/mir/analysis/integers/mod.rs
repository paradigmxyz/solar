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
//! Run in sequence, per-operation transformers lose facts when a pattern uses one value twice,
//! as `x + x`, `x * (x < k)` and the average `(a & b) + ((a ^ b) >> 1)` do. The transformers
//! handle an operation whose operands are one value, and [`int_facts`] meets the facts of the
//! other patterns' composite transformers with the sequential ones. Callers that know more about a
//! value, such as a loop counter's range or a flow-sensitive bound, pass it as `known`, which
//! replaces what the definition would show. Interval queries ([`unsigned_bounds`]) and no-wrap
//! proofs ([`arithmetic_no_wrap`]) walk intervals alone, with the same depth and budget: they need
//! no bits, and an interval step costs a fraction of an [`IntFacts`] step. Address and affine
//! analyses use the no-wrap proof before treating modular arithmetic as an ordinary offset.
//! `scripts/evm-rules/facts.py` checks these transformers against the best facts Z3 finds for
//! logged queries.
//!
//! This module holds the queries and the demand-driven walk. [`IntFacts`] and its lattice
//! operations live in `domain`, the per-operation transformers in `transfer`, the composite
//! transformers in `composite`, and the opt-in query log for offline checks in `profile`.

use crate::{
    backend::evm::{op, select::InstKindOpcode},
    mir::{
        Callee, Function, FunctionId, InstKind, MirType, Module, Terminator, Value, ValueId,
        analysis::integers::profile::{self as fact_profile, Pred},
        memory::EvmMemoryLayout,
    },
};
use alloy_primitives::U256;
use solar_data_structures::map::FxHashMap;

mod composite;
mod domain;
pub(crate) mod profile;
mod transfer;

pub(crate) use composite::{average, composite_facts};
pub(crate) use domain::IntFacts;
pub(crate) use transfer::derive_facts;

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
    bounds_with(func, value, FACTS_DEPTH, &mut { FACTS_BUDGET }, known)
}

/// The interval of `value`, to `depth` definitions and within `budget` visits. Interval
/// queries walk intervals alone: [`int_facts`] costs several times more per step, and the known
/// bits it adds changed no interval query's answer on the benchmark corpus.
fn bounds_with(
    func: &Function,
    value: ValueId,
    depth: u32,
    budget: &mut u32,
    known: &impl Fn(ValueId) -> Option<(U256, U256)>,
) -> (U256, U256) {
    if let Some(value) = func.value_u256(value) {
        return (value, value);
    }
    if let Some(range) = known(value) {
        return range;
    }
    let max = integer_max(func, value);
    let full = (U256::ZERO, max);
    let Some(depth) = depth.checked_sub(1) else { return full };
    let Some(remaining) = budget.checked_sub(1) else { return full };
    *budget = remaining;
    let Value::Inst(id) = func.value(value) else { return full };
    let mut bounds = |value| bounds_with(func, value, depth, budget, known);
    match &func.inst(*id).kind {
        InstKind::HeapFloor => heap_floor_bounds(),
        InstKind::Zext(value) | InstKind::PtrToInt(value, 256) | InstKind::IntToPtr(value) => {
            bounds(*value)
        }
        InstKind::Trunc(value, _) => {
            let range = bounds(*value);
            if range.1 <= max { range } else { full }
        }
        InstKind::And(a, b) => (U256::ZERO, bounds(*a).1.min(bounds(*b).1)),
        InstKind::Div(a, b) => {
            let divisor = bounds(*b).0;
            (U256::ZERO, if divisor.is_zero() { max } else { bounds(*a).1 / divisor })
        }
        InstKind::Shr(shift, value) => {
            let count = bounds(*shift).0;
            if count >= U256::from(256) {
                (U256::ZERO, U256::ZERO)
            } else {
                (U256::ZERO, bounds(*value).1 >> count.to::<usize>())
            }
        }
        InstKind::Select(_, a, b) => {
            let a = bounds(*a);
            let b = bounds(*b);
            (a.0.min(b.0), a.1.max(b.1))
        }
        InstKind::Phi(incoming) if !incoming.is_empty() => incoming
            .iter()
            .map(|&(_, value)| bounds(value))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .unwrap(),
        kind => arithmetic_bounds(kind, max, bounds).unwrap_or(full),
    }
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
            bounds_with(func, operand, FACTS_DEPTH, &mut budget, known)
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

/// Like [`unsigned_bounds`], bounding the result of an operation whose opcode is declared narrower
/// than a word, as `calldatasize` is.
pub(crate) fn unsigned_bounds_with_opcodes(func: &Function, value: ValueId) -> (U256, U256) {
    unsigned_bounds_with_opcodes_and(func, value, |_| None)
}

/// Like [`unsigned_bounds_with_opcodes`], also bounding the values `known` ranges.
pub(crate) fn unsigned_bounds_with_opcodes_and(
    func: &Function,
    value: ValueId,
    known: impl Fn(ValueId) -> Option<(U256, U256)>,
) -> (U256, U256) {
    let known = |value| {
        known(value).or_else(|| {
            let Value::Inst(inst) = func.value(value) else { return None };
            let bits = op::definition(func.inst(*inst).kind.evm_opcode()?)?.result_bits;
            (bits < 256).then(|| (U256::ZERO, integer_mask(u32::from(bits))))
        })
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
pub(crate) fn leaf_facts(kind: &InstKind, width: u32) -> Option<IntFacts> {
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
