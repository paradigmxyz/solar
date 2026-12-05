//! ISLE rewrite rules for the e-graph pass.
//!
//! The rules live in `isle/mir/egraph` and `isle/mir/word`. The instruction vocabulary
//! they match on is generated from the MIR operation schema into `isle/mir/prelude.isle`, and
//! `build.rs` compiles both into Rust. This module implements the extractors
//! and constructors the rules call. Root operations and nested definitions expose
//! constants on the right of declared commutative pairs and comparisons, using
//! the same canonicalization as e-graph insertion and materialization. Each rule
//! runs once per commuted spelling of the root (see `commute`), so it states a
//! commutative operation in one operand order.

use super::{OperandViews, canonical, same_value};
use crate::{
    backend::evm::{op, select::InstKindOpcode},
    mir::{
        ArgIdx, BlockId, Function, Immediate, InstKind, MirType, Op, ResultKind, Value as MirValue,
        ValueId,
        analysis::integers::{
            FACTS_DEPTH, IntFacts, int_facts_with, integer_bits, integer_mask,
            profile::{self as fact_profile, Pred},
        },
        transform::commute::{Reading, Spellings, commutative_definition, swappable},
        utils::eval::eval_opcode,
    },
    target::Target,
};
use alloy_primitives::U256;
use solar_config::EvmVersion;
use solar_data_structures::{index::IndexVec, map::FxHashMap};

/// Rewrite-rule name of a MIR value.
type Value = ValueId;

/// Bound on the results one `multi` term collects, required by generated code.
const MAX_ISLE_RETURNS: usize = 8;

#[allow(
    clippy::all,
    clippy::nursery,
    clippy::pedantic,
    dead_code,
    non_camel_case_types,
    non_snake_case,
    rust_2018_idioms,
    unnameable_types,
    unreachable_code,
    unreachable_patterns,
    unreachable_pub,
    unused_imports,
    unused_mut,
    unused_variables
)]
mod generated {
    use crate::isle_log as log;

    include!(concat!(env!("OUT_DIR"), "/egraph.isle.rs"));
}

/// Context the rewrite rules run against: one function plus its value table.
pub(super) struct RuleContext<'a> {
    func: &'a mut Function,
    evm_version: EvmVersion,
    target: Option<&'a Target>,
    /// Original block of the root, for rules that must not extend cross-block dependencies.
    block: Option<BlockId>,
    /// Pre-pass use counts for profitability guards, when available.
    uses: Option<&'a IndexVec<ValueId, u32>>,
    /// Up to two retained equivalent definitions exposed during bounded matching.
    views: OperandViews,
    /// The commuted spelling of the root being matched.
    reading: Reading,
    integer_ty: MirType,
    /// The integer facts of values already queried in this pass.
    facts: Option<&'a mut FxHashMap<ValueId, IntFacts>>,
}

impl<'a> RuleContext<'a> {
    /// Creates a context over `func`.
    pub(super) fn new(func: &'a mut Function, evm_version: EvmVersion) -> Self {
        Self {
            func,
            evm_version,
            target: None,
            block: None,
            uses: None,
            views: [None; 2],
            reading: Reading::default(),
            integer_ty: MirType::I256,
            facts: None,
        }
    }

    /// Shares the integer facts of values across the rule contexts of one pass.
    pub(super) fn with_facts(mut self, facts: &'a mut FxHashMap<ValueId, IntFacts>) -> Self {
        self.facts = Some(facts);
        self
    }

    /// The integer facts of `value`, computed once per pass.
    fn int_facts(&mut self, value: ValueId) -> IntFacts {
        match &mut self.facts {
            Some(facts) => *facts.entry(value).or_insert_with(|| rule_facts(self.func, value)),
            None => rule_facts(self.func, value),
        }
    }

    /// Supplies the session cost model for conservative materialization guards.
    pub(super) fn with_target(mut self, target: &'a Target) -> Self {
        self.target = Some(target);
        self
    }

    /// Restricts placement-sensitive matching to producers in this block.
    pub(super) fn with_block(mut self, block: BlockId) -> Self {
        self.block = Some(block);
        self
    }

    /// Supplies existing use counts without rebuilding use information per rule.
    pub(super) fn with_uses(mut self, uses: &'a IndexVec<ValueId, u32>) -> Self {
        self.uses = Some(uses);
        self
    }

    /// Exposes an existing operand class alternative without rewriting its definition.
    pub(super) fn with_views(mut self, views: OperandViews) -> Self {
        self.views = views;
        self
    }

    /// Appends every equivalent instruction the rules can build for `op`,
    /// whose operands must be in [`Function::canonical_op`] order.
    pub(super) fn rewrite(&mut self, op: &Op, alternatives: &mut Vec<Op>) {
        self.integer_ty = self.operation_type(op).unwrap_or(MirType::I256);
        self.reading.read_commutative = false;
        generated::constructor_rewrite(self, op, alternatives);
        if !self.reading.read_commutative && !swappable(self.func, op) {
            return;
        }
        // The spellings after the written one.
        for (root, commuted) in self.spellings(op).rest(op) {
            self.reading.commuted = commuted;
            let written = alternatives.len();
            generated::constructor_rewrite(self, &root, alternatives);
            // A symmetric rule builds the same instruction from every spelling.
            let mut kept = written;
            for next in written..alternatives.len() {
                let alternative = canonical(alternatives[next]);
                if !alternatives[..written].iter().any(|&earlier| canonical(earlier) == alternative)
                {
                    alternatives[kept] = alternatives[next];
                    kept += 1;
                }
            }
            alternatives.truncate(kept);
        }
        self.reading.commuted.clear();
    }

    /// Returns the value `op` is equal to, when a rule applies. The operands
    /// of `op` must be in [`Function::canonical_op`] order.
    pub(super) fn simplify(&mut self, op: &Op) -> Option<ValueId> {
        self.integer_ty = self.operation_type(op).unwrap_or(MirType::I256);
        self.reading.read_commutative = false;
        let simplified = generated::constructor_simplify(self, op);
        if simplified.is_some() || !self.reading.read_commutative && !swappable(self.func, op) {
            return simplified;
        }
        let mut simplified = None;
        for (root, commuted) in self.spellings(op).rest(op) {
            self.reading.commuted = commuted;
            simplified = generated::constructor_simplify(self, &root);
            if simplified.is_some() {
                break;
            }
        }
        self.reading.commuted.clear();
        simplified
    }

    fn integer_mask(&self) -> U256 {
        crate::mir::analysis::integers::integer_mask(self.integer_ty.integer_bits().unwrap())
    }

    fn operation_type(&self, op: &Op) -> Option<MirType> {
        let value = match *op {
            // Inverting a comparison folds its bound at the input width.
            Op::Eq { a, .. } | Op::Ne { a, .. }
                if let Some(kind) = self.func.value_inst_kind(a)
                    && matches!(
                        kind,
                        InstKind::Lt(..) | InstKind::Gt(..) | InstKind::SLt(..) | InstKind::SGt(..)
                    ) =>
            {
                kind.op().first_operand()?
            }
            // Boolean combinations can fold bounds of their compared integers.
            Op::Or { a, b }
                if let Some(InstKind::Eq(x, _)) = self.func.value_inst_kind(a)
                    && let Some(InstKind::Eq(y, _)) = self.func.value_inst_kind(b)
                    && self.func.value_ty(*x) == self.func.value_ty(*y) =>
            {
                *x
            }
            Op::Select { true_val, .. } => true_val,
            Op::Eq { a, .. }
            | Op::Ne { a, .. }
            | Op::Lt { a, .. }
            | Op::Gt { a, .. }
            | Op::SLt { a, .. }
            | Op::SGt { a, .. } => a,
            _ if op.result_kind() == ResultKind::Integer => op.first_operand()?,
            _ => return None,
        };
        self.func.value_ty(value).filter(|ty| ty.integer_bits().is_some())
    }

    /// Every order in which the rules see `op`.
    fn spellings(&self, op: &Op) -> Spellings {
        Spellings::new(self.func, op, |value| {
            match self.views.iter().flatten().find(|&&(operand, _)| operand == value) {
                Some(&(_, view)) => Some(view),
                None => commutative_definition(self.func, value),
            }
        })
    }

    fn has_const(&self, value: ValueId, expected: U256) -> bool {
        self.func.value_u256(value) == Some(expected)
    }
}

/// How many defining instructions a rule's integer facts follow. The e-graph asks about most
/// values it visits, and an [`IntFacts`] step costs several times a [`max_bits_with_args`]
/// step, so the facts walk stays shallow and meets the deeper leading-zero bound.
const RULE_FACTS_DEPTH: u32 = 2;

/// How many instructions one rule query visits: a value and two levels of binary operands, with
/// one to spare for a phi.
const RULE_FACTS_BUDGET: u32 = 8;

/// The facts rules read for `value`: its [`IntFacts`] to [`RULE_FACTS_DEPTH`] definitions, met
/// with the leading zeros [`max_bits_with_args`] finds to [`FACTS_DEPTH`].
fn rule_facts(func: &Function, value: ValueId) -> IntFacts {
    let facts =
        int_facts_with(func, value, RULE_FACTS_DEPTH, &mut { RULE_FACTS_BUDGET }, &|_| None);
    let bits = max_bits_with_args(func, value, FACTS_DEPTH, &|_| 256).clamp(1, 256);
    facts.meet(IntFacts::range(facts.width(), U256::ZERO, integer_mask(bits)))
}

/// Logs a rule's integer-fact decision for offline synthesis.
fn profile(func: &Function, consumer: &str, value: ValueId, pred: Pred, answer: bool) {
    if fact_profile::enabled() {
        let depth = RULE_FACTS_DEPTH;
        fact_profile::log(func, &consumer, &[value], depth, pred, Some(answer), &|_| None);
    }
}

/// Bounds a value using caller-proved argument widths instead of nominal types.
pub(in crate::mir::transform) fn max_bits_with_args(
    func: &Function,
    value: ValueId,
    depth: u32,
    argument_bits: &impl Fn(ArgIdx) -> u32,
) -> u32 {
    max_bits_with_budget(func, value, depth, &mut 64, argument_bits)
}

fn max_bits_with_budget(
    func: &Function,
    value: ValueId,
    depth: u32,
    budget: &mut u32,
    argument_bits: &impl Fn(ArgIdx) -> u32,
) -> u32 {
    let width = func.value_ty(value).and_then(MirType::integer_bits).unwrap_or(256).min(256);
    // Shared producers and wide phis must not multiply the work at each depth.
    let Some(remaining) = budget.checked_sub(1) else { return width };
    *budget = remaining;
    if let Some(constant) = func.value_u256(value) {
        return constant.bit_len() as u32;
    }
    if let MirValue::Arg(index) = func.value(value) {
        return argument_bits(*index).min(width);
    }
    if depth == 0 {
        return width;
    }
    let Some(kind) = func.value_inst_kind(value) else { return width };
    if let Some(definition) = kind.evm_opcode().and_then(op::definition)
        && definition.result_bits < 256
    {
        return u32::from(definition.result_bits).min(width);
    }
    let mut bits = |value| max_bits_with_budget(func, value, depth - 1, budget, argument_bits);
    let shift = |shift| func.value_u256(shift).map(|shift| shift.min(U256::from(256)).to::<u32>());
    match *kind {
        InstKind::Zext(value) | InstKind::Trunc(value, _) => bits(value),
        InstKind::DataSize(size) => size.bound().bit_len() as u32,
        InstKind::And(a, b) => {
            let a = bits(a);
            if a == 0 { 0 } else { a.min(bits(b)) }
        }
        InstKind::Or(a, b) | InstKind::Xor(a, b) | InstKind::Select(_, a, b) => {
            let a = bits(a);
            if a == width { width } else { a.max(bits(b)) }
        }
        InstKind::Add(a, b) => {
            let a = bits(a);
            if a >= width - 1 { width } else { (a.max(bits(b)) + 1).min(width) }
        }
        InstKind::Mul(a, b) => {
            let a = bits(a);
            let b = bits(b);
            match (a, b) {
                (0, _) | (_, 0) => 0,
                (1, _) => b,
                (_, 1) => a,
                _ => (a + b).min(width),
            }
        }
        InstKind::Shl(amount, value) => match shift(amount) {
            Some(amount) if amount >= width => 0,
            Some(amount) => (bits(value) + amount).min(width),
            None => width,
        },
        InstKind::Shr(amount, value) => match shift(amount) {
            Some(amount) => bits(value).saturating_sub(amount),
            None => width,
        },
        InstKind::Div(value, divisor) => match func.value_u256(divisor) {
            Some(divisor) if divisor.is_zero() => 0,
            Some(divisor) => bits(value).saturating_sub(divisor.bit_len() as u32 - 1),
            None => bits(value),
        },
        InstKind::Mod(value, modulus) => match func.value_u256(modulus) {
            Some(modulus) => bits(value).min(modulus.bit_len() as u32),
            None => bits(value),
        },
        InstKind::Phi(ref incoming) => {
            if incoming.is_empty() {
                return width;
            }
            let mut widest = 0;
            for &(_, value) in incoming {
                widest = widest.max(bits(value));
                if widest == width {
                    break;
                }
            }
            widest
        }
        _ => width,
    }
    .min(width)
}

/// Returns whether `value` is always below `bound`.
fn below(func: &Function, facts: IntFacts, value: ValueId, bound: U256) -> bool {
    let answer = facts.hi < bound;
    if !bound.is_zero() {
        profile(func, "below", value, Pred::Ule(bound - U256::ONE), answer);
    }
    answer
}

/// Returns whether `value` never exceeds `bound`.
fn at_most(func: &Function, facts: IntFacts, value: ValueId, bound: U256) -> bool {
    let answer = facts.hi <= bound;
    profile(func, "at_most", value, Pred::Ule(bound), answer);
    answer
}

/// Returns whether the value carries the canonical boolean invariant.
pub(in crate::mir::transform) fn is_bool_value(func: &Function, value: ValueId) -> bool {
    func.value_ty(value) == Some(MirType::I1)
}

/// Whether `value`'s sign bit is set through any depth of `or` and `sar`, which the shallow
/// facts walk may not reach.
fn has_known_sign_bit(func: &Function, value: ValueId) -> bool {
    if let Some(constant) = func.value_u256(value) {
        return constant.bit(integer_bits(func, value) as usize - 1);
    }
    match func.value_inst_kind(value) {
        Some(InstKind::Or(a, b)) => has_known_sign_bit(func, *a) || has_known_sign_bit(func, *b),
        Some(InstKind::Sar(_, value)) => has_known_sign_bit(func, *value),
        _ => false,
    }
}

impl generated::Context for RuleContext<'_> {
    fn single_use(&mut self, value: Value) -> bool {
        self.uses.and_then(|uses| uses.get(value)) == Some(&1)
    }

    fn u256_mul(&mut self, a: U256, b: U256) -> U256 {
        a.wrapping_mul(b) & self.integer_mask()
    }
    fn u256_or(&mut self, a: U256, b: U256) -> U256 {
        a | b
    }
    fn u256_xor(&mut self, a: U256, b: U256) -> U256 {
        a ^ b
    }
    fn u256_div(&mut self, a: U256, b: U256) -> U256 {
        if b.is_zero() { U256::ZERO } else { a / b }
    }

    fn push_not_larger(&mut self, replacement: U256, original: U256) -> bool {
        self.target.is_some_and(|target| {
            let after = target.push(replacement);
            let before = target.push(original);
            target.runtime_gas(after) <= target.runtime_gas(before) && after.bytes <= before.bytes
        })
    }

    fn inst_data(&mut self, value: Value) -> Option<Op> {
        let op = self
            .views
            .iter()
            .flatten()
            .find(|&&(operand, _)| operand == value)
            .map(|&(_, op)| op)
            .or_else(|| self.func.value_inst_kind(value).map(InstKind::op))
            .filter(|op| {
                matches!(
                    op,
                    Op::Eq { .. }
                        | Op::Ne { .. }
                        | Op::Lt { .. }
                        | Op::Gt { .. }
                        | Op::SLt { .. }
                        | Op::SGt { .. }
                        | Op::Zext { .. }
                        | Op::Trunc { .. }
                        | Op::Sext { .. }
                        | Op::PtrToInt { .. }
                        | Op::IntToPtr { .. }
                ) || if op.result_kind() == ResultKind::Integer || matches!(op, Op::Select { .. }) {
                    self.func
                        .value_ty(value)
                        .filter(|ty| ty.integer_bits().is_some())
                        .unwrap_or(MirType::I256)
                        == self.integer_ty
                } else {
                    self.operation_type(op).unwrap_or(MirType::I256) == self.integer_ty
                }
            })?;
        Some(self.reading.view(self.func, value, op))
    }

    fn iconst(&mut self, value: Value) -> Option<U256> {
        self.func.value_u256(value)
    }

    fn nonzero_const(&mut self, value: Value) -> Option<U256> {
        self.func.value_u256(value).filter(|constant| !constant.is_zero())
    }

    fn zero(&mut self, value: Value) -> Option<()> {
        self.has_const(value, U256::ZERO).then_some(())
    }

    fn one(&mut self, value: Value) -> Option<()> {
        self.has_const(value, U256::ONE).then_some(())
    }

    fn all_ones(&mut self, value: Value) -> Option<()> {
        let value = self.func.value_u256(value)?;
        (value == self.integer_mask()).then_some(())
    }

    fn bool_value(&mut self, value: Value) -> Option<()> {
        is_bool_value(self.func, value).then_some(())
    }

    fn integer_bits(&mut self, value: Value) -> Option<u32> {
        let MirType::Int(bits) = self.func.value_ty(value)? else { return None };
        (bits.get() <= 256).then_some(bits.get())
    }

    fn u32_lt(&mut self, a: u32, b: u32) -> bool {
        a < b
    }

    fn u32_le(&mut self, a: u32, b: u32) -> bool {
        a <= b
    }

    fn current_address(&mut self, value: Value) -> Option<()> {
        let value = match self.func.value_inst_kind(value) {
            Some(InstKind::Zext(inner)) => *inner,
            _ => value,
        };
        matches!(self.func.value_inst_kind(value), Some(InstKind::Address)).then_some(())
    }

    fn is_zero_or_one(&mut self, value: Value) -> bool {
        self.has_const(value, U256::ZERO) || self.has_const(value, U256::ONE)
    }

    fn below_const(&mut self, value: Value, bound: U256) -> bool {
        let facts = self.int_facts(value);
        below(self.func, facts, value, bound)
    }

    fn at_most_const(&mut self, value: Value, bound: U256) -> bool {
        let facts = self.int_facts(value);
        at_most(self.func, facts, value, bound)
    }

    fn shifted_out(&mut self, shift: U256, value: Value) -> bool {
        let answer = shift >= U256::from(self.int_facts(value).max_bits());
        if shift < U256::from(256) {
            let bound = integer_mask(shift.to::<u32>());
            profile(self.func, "shifted_out", value, Pred::Ule(bound), answer);
        }
        answer
    }

    fn sign_clear(&mut self, byte: U256, value: Value) -> bool {
        // `signextend(b, x)` reads bit `8 * (b + 1) - 1` as the sign.
        if byte >= U256::from(31) {
            return false;
        }
        let sign = 8 * byte.to::<u32>() + 7;
        let answer = self.int_facts(value).max_bits() <= sign;
        profile(self.func, "sign_clear", value, Pred::Ule(integer_mask(sign)), answer);
        answer
    }

    fn mask_covers(&mut self, mask: U256, value: Value) -> bool {
        // Every bit the value may set survives the mask.
        let answer = (!self.int_facts(value).zeros & !mask).is_zero();
        if (mask.wrapping_add(U256::ONE) & mask).is_zero() {
            profile(self.func, "mask_covers", value, Pred::Ule(mask), answer);
        }
        answer
    }

    fn has_bitwise_shifting(&mut self) -> bool {
        self.evm_version.has_bitwise_shifting()
    }

    fn has_self_balance(&mut self) -> bool {
        self.evm_version.has_self_balance()
    }

    fn imm(&mut self, value: U256) -> Value {
        self.func
            .alloc_value(MirValue::Immediate(Immediate::for_type(Some(self.integer_ty), value)))
    }

    fn imm_zero_like(&mut self, value: Value) -> Value {
        self.func.alloc_value(MirValue::Immediate(Immediate::for_type(
            self.func.value_ty(value),
            U256::ZERO,
        )))
    }

    fn imm_bool(&mut self, value: bool) -> Value {
        self.func.alloc_value(MirValue::Immediate(Immediate::I1(value)))
    }

    fn integer_width(&mut self) -> u64 {
        u64::from(self.integer_ty.integer_bits().unwrap())
    }

    fn integer_sign_bit(&mut self) -> u64 {
        self.integer_width() - 1
    }

    fn is_i256(&mut self) -> bool {
        self.integer_ty == MirType::I256
    }

    fn u256(&mut self, value: u64) -> U256 {
        U256::from(value)
    }

    fn u256_max(&mut self) -> U256 {
        self.integer_mask()
    }

    fn u256_not(&mut self, value: U256) -> U256 {
        !value & self.integer_mask()
    }

    fn u256_is_zero(&mut self, value: U256) -> bool {
        value.is_zero()
    }

    fn u256_is_one(&mut self, value: U256) -> bool {
        value == U256::ONE
    }

    fn u256_is_all_ones(&mut self, value: U256) -> bool {
        value == self.integer_mask()
    }

    fn u256_gt(&mut self, value: U256, limit: u64) -> bool {
        value > U256::from(limit)
    }

    fn u256_ge(&mut self, value: U256, limit: u64) -> bool {
        value >= U256::from(limit)
    }

    fn u256_lt(&mut self, value: U256, limit: u64) -> bool {
        value < U256::from(limit)
    }

    fn u256_eq(&mut self, value: U256, expected: u64) -> bool {
        value == U256::from(expected)
    }

    fn u256_has_bits(&mut self, value: U256, bits: u64) -> bool {
        let bits = U256::from(bits);
        value & bits == bits
    }

    fn u256_add(&mut self, a: U256, b: U256) -> U256 {
        a.wrapping_add(b) & self.integer_mask()
    }

    fn u256_sub(&mut self, a: U256, b: U256) -> U256 {
        a.wrapping_sub(b) & self.integer_mask()
    }

    fn u256_neg(&mut self, value: U256) -> U256 {
        U256::ZERO.wrapping_sub(value) & self.integer_mask()
    }

    fn u256_and(&mut self, a: U256, b: U256) -> U256 {
        a & b
    }

    fn u256_mul_fits(&mut self, a: U256, b: U256) -> bool {
        a.checked_mul(b).is_some_and(|value| value <= self.integer_mask())
    }

    fn u256_add_fits(&mut self, a: U256, b: U256) -> bool {
        a.checked_add(b).is_some_and(|value| value <= self.integer_mask())
    }

    fn u256_shl(&mut self, shift: U256, value: U256) -> U256 {
        eval_opcode(op::SHL, &[shift, value]).expect("SHL has word semantics") & self.integer_mask()
    }

    fn u256_shr(&mut self, shift: U256, value: U256) -> U256 {
        eval_opcode(op::SHR, &[shift, value]).expect("SHR has word semantics")
    }

    fn u256_byte(&mut self, index: U256, value: U256) -> U256 {
        eval_opcode(op::BYTE, &[index, value]).expect("BYTE has word semantics")
    }

    fn in_current_block(&mut self, value: Value) -> bool {
        self.block.is_some_and(|block| {
            matches!(self.func.value(value), MirValue::Inst(inst)
                if self.func.blocks[block].instructions.contains(inst))
        })
    }

    fn u256_same(&mut self, a: U256, b: U256) -> bool {
        a == b
    }

    fn shift_sum(&mut self, a: U256, b: U256) -> U256 {
        let width = U256::from(self.integer_ty.integer_bits().unwrap());
        (a.min(width) + b.min(width)).min(width)
    }

    fn sign_byte(&mut self, shift: U256) -> Option<U256> {
        if self.integer_ty == MirType::I256
            && shift < U256::from(256)
            && shift.byte(0).is_multiple_of(8)
        {
            Some(U256::from(31 - shift.to::<u32>() / 8))
        } else {
            None
        }
    }

    fn u256_min(&mut self, a: U256, b: U256) -> U256 {
        a.min(b)
    }

    fn u256_le(&mut self, a: U256, b: U256) -> bool {
        a <= b
    }

    fn power_of_two_shift(&mut self, value: U256) -> Option<U256> {
        if value.is_zero() || !(value & (value - U256::ONE)).is_zero() {
            return None;
        }
        let shift = U256::from(value.trailing_zeros());
        (!shift.is_zero()).then_some(shift)
    }

    fn same_value(&mut self, a: Value, b: Value) -> bool {
        same_value(self.func, a, b)
    }

    fn has_known_sign_bit(&mut self, value: Value) -> bool {
        let answer = self.int_facts(value).sign_set() || has_known_sign_bit(self.func, value);
        let sign = U256::ONE << (integer_bits(self.func, value).min(256) - 1);
        profile(self.func, "has_known_sign_bit", value, Pred::Uge(sign), answer);
        answer
    }
}
