//! Interprocedural MIR function compaction.
//!
//! This module removes unused internal parameters and results and combines equivalent internal
//! function bodies. These transforms preserve external ABI entry signatures: only direct MIR call
//! edges are rewritten. Before pruning, direct callers reuse an argument or constant when every
//! explicit return in the callee returns that same value. Calls remain in place, including their
//! effects and failure paths. Tail calls, mixed return values, and baked signature-frame addresses
//! prevent forwarding. In `-Osize`, a tail call to a function that never returns, such as a revert
//! helper, returns nothing. In `-Ogas` such forwarding grew measured code:
//! once the callee's result is pruned, every caller pushes the constant where the result used to
//! arrive on the stack. No recursive summary or control-flow fixed point is needed.
//!
//! Constants must reach a pure instruction or a non-return terminator. Direct stores and returns
//! alone do not justify discarding the call result and pushing the same constant again.
//!
//! Structural buckets include canonical operand identities and constants, avoiding pairwise
//! comparisons between bodies with the same opcodes but different inputs. Hash collisions still
//! require the exact equivalence check.
//!
//! Equivalent bodies merge their source origins, independently of structural
//! matching, so later lowering cannot attribute shared code to one arbitrary body.
//! Recursive pairs need no call-graph analysis: corresponding calls must target the same
//! function or one of the two bodies being compared. Matching all other instructions, operands
//! and CFG edges closes that pairwise equivalence proof, including mutual recursion.

use super::utils::is_internal_body;
use crate::mir::{
    ArgIdx, Callee, EffectKind, Function, FunctionId, Immediate, InstId, InstKind, MirType, Module,
    StorageAlias, Terminator, Value, ValueId,
    analysis::direct_callees,
    memory::EvmMemoryLayout,
    pass::{MirPass, ModuleAnalyses},
};
use solar_data_structures::{
    bit_set::DenseBitSet,
    index::{IndexVec, index_vec},
    map::{FxHashMap, FxHasher},
};
use std::hash::{Hash, Hasher};

type ArgDependents = IndexVec<FunctionId, IndexVec<ArgIdx, Vec<(FunctionId, ArgIdx)>>>;

/// Removes dead internal arguments and results together, in the shape of LLVM's dead-argument
/// elimination: removing a dead result can strand the arguments that only fed it, and removing a
/// dead argument can strand the call whose result kept another function's result live, so the two
/// analyses are iterated to a joint fixed point.
///
/// Result pruning removes a complete SSA result, including a struct.
/// It leaves legacy multi-result signatures intact because their extra results use a shared buffer.
pub(crate) struct DeadArgElim;

impl MirPass for DeadArgElim {
    fn name(&self) -> &'static str {
        "dead-arg-elim"
    }

    fn is_contract_wide(&self) -> bool {
        true
    }

    fn run_pass(
        &self,
        _gcx: solar_sema::Gcx<'_>,
        module: &mut Module,
        _analyses: &mut ModuleAnalyses,
    ) -> bool {
        let size = module.optimization.is_size();
        let forwarded = forward_returned_values(module, size);
        let mut changed = forwarded != 0;
        // Pruning keeps every `ret` and tail call, so the returning set holds for the loop.
        let returning = module.returning_functions();
        loop {
            let pruned = prune_unused_args(module) + prune_unused_returns(module, &returning);
            if pruned == 0 {
                break;
            }
            changed = true;
        }
        changed
    }
}

fn forward_returned_values(module: &mut Module, size: bool) -> usize {
    let cold =
        if size { module.cold_functions() } else { DenseBitSet::new_empty(module.functions.len()) };
    let roots = module.root_functions();
    let returned = module
        .functions
        .iter_enumerated()
        .filter_map(|(id, func)| {
            let value = returned_value(func, &cold)?;
            (is_internal_body(&roots, id, func) && frame_offsets_are_local(func))
                .then_some((id, value))
        })
        .collect::<FxHashMap<_, _>>();
    if returned.is_empty() {
        return 0;
    }
    let mut forwarded = 0;
    let mut calls = Vec::new();
    let mut used = DenseBitSet::new_empty(0);
    let mut constant_uses = DenseBitSet::new_empty(0);
    let mut replacements = FxHashMap::default();
    for func in &mut module.functions {
        calls.clear();
        calls.extend(func.instructions().filter(|&inst| {
            matches!(func.inst(inst).kind, InstKind::ICall { function: Callee::Function(function), .. }
            if returned.contains_key(&function))
        }));
        if calls.is_empty() {
            continue;
        }
        used.clear_to(func.num_values());
        constant_uses.clear_to(func.num_values());
        for block in &func.blocks {
            for &inst in &block.instructions {
                let kind = &func.inst(inst).kind;
                kind.visit_operands(|value| {
                    used.insert(value);
                    if kind.effect_kind() == EffectKind::Pure {
                        constant_uses.insert(value);
                    }
                });
            }
            if let Some(term) = &block.terminator {
                term.visit_operands(|value| {
                    used.insert(value);
                    if !matches!(term, Terminator::Return { .. }) {
                        constant_uses.insert(value);
                    }
                });
            }
        }
        replacements.clear();
        for &inst in &calls {
            let Some(result) = func.inst_result_value(inst).filter(|&value| used.contains(value))
            else {
                continue;
            };
            let InstKind::ICall { function: Callee::Function(function), args } =
                &func.inst(inst).kind
            else {
                unreachable!()
            };
            let replacement = match &returned[function] {
                ReturnedValue::Argument(arg) => {
                    let Some(&value) = args.get(arg.index()) else { continue };
                    value
                }
                ReturnedValue::Constant(value) => {
                    if !constant_uses.contains(result) {
                        continue;
                    }
                    // callee.constant => caller.constant
                    func.alloc_value(Value::Immediate(value.clone()))
                }
            };
            replacements.insert(result, replacement);
        }
        forwarded += replacements.len();
        // result = icall callee, args; use result => icall callee, args; use returned_value
        func.replace_uses_canonicalized(&replacements);
    }
    forwarded
}

#[derive(PartialEq, Eq)]
enum ReturnedValue {
    Argument(ArgIdx),
    Constant(Immediate),
}

/// The argument or constant every return of `func` returns. A tail call to a function that
/// never returns, such as a shared revert helper, returns nothing.
fn returned_value(func: &Function, cold: &DenseBitSet<FunctionId>) -> Option<ReturnedValue> {
    if func.return_components().len() != 1 {
        return None;
    }
    let mut returned = None;
    for block in &func.blocks {
        match &block.terminator {
            Some(Terminator::Return { values }) => {
                let [value] = values.as_slice() else { return None };
                let value = match func.value(*value) {
                    Value::Arg(arg) => ReturnedValue::Argument(*arg),
                    Value::Immediate(value) => ReturnedValue::Constant(value.clone()),
                    _ => return None,
                };
                if returned.as_ref().is_some_and(|previous| *previous != value) {
                    return None;
                }
                returned = Some(value);
            }
            Some(Terminator::TailCall { function, .. }) if !cold.contains(*function) => {
                return None;
            }
            _ => {}
        }
    }
    returned
}

/// Redirects calls to alpha-equivalent internal function bodies.
pub(crate) struct MergeEquivalentFunctions;

impl MirPass for MergeEquivalentFunctions {
    fn name(&self) -> &'static str {
        "merge-equivalent-functions"
    }

    fn is_contract_wide(&self) -> bool {
        true
    }

    fn run_pass(
        &self,
        _gcx: solar_sema::Gcx<'_>,
        module: &mut Module,
        _analyses: &mut ModuleAnalyses,
    ) -> bool {
        merge_equivalent_functions(module) != 0
    }
}

fn has_rewritable_signature(
    roots: &DenseBitSet<FunctionId>,
    func_id: FunctionId,
    func: &Function,
    is_called: bool,
) -> bool {
    is_called
        && !func.params.is_empty()
        && func.params.len() == func.arg_indices().count()
        && is_internal_body(roots, func_id, func)
        && frame_offsets_are_local(func)
}

/// Returns whether every baked frame address belongs to the local region that moves with the
/// signature prefix. Parsed MIR may explicitly address a parameter, result, or frame-header slot;
/// those accesses do not identify which signature component they refer to, so changing that
/// function's signature would be ambiguous.
fn frame_offsets_are_local(func: &Function) -> bool {
    let Some(local_start) = func
        .params
        .len()
        .checked_add(func.return_components().len())
        .and_then(EvmMemoryLayout::internal_frame_prefix)
    else {
        return false;
    };
    let local_end = if func.internal_frame_size == 0 {
        None
    } else {
        let Some(end) = local_start.checked_add(func.internal_frame_size) else { return false };
        Some(end)
    };

    func.instructions().all(|inst_id| match func.inst(inst_id).kind {
        InstKind::InternalFrameAddr(offset) => {
            offset >= local_start && local_end.is_none_or(|end| offset < end)
        }
        _ => true,
    })
}

/// Rebases every static-frame address in `func` after `removed_slots` leading parameter or result
/// slots were removed from its signature.
///
/// `local_memory_addr` bakes each frame-local address as `header + (params + returns) * word +
/// local_offset`, so every `InternalFrameAddr` offset lands in the locals region above the
/// signature prefix. Shrinking the signature shifts that prefix — and with it every local — down by
/// one word per removed slot, so the baked offsets must move too or they would point at a stale
/// slot: the backend recomputes the frame layout and spill base from the current parameter and
/// result counts, so leaving the offsets high aliases the locals onto spill slots or a nested
/// callee frame. The removed parameters and results are dead, so their own slots (if any) never
/// remain referenced and `internal_frame_size` is unchanged; the shift is a uniform subtraction,
/// mirroring the inliner's frame-prefix rebasing.
fn rebase_frame_offsets(func: &mut Function, removed_slots: u64) {
    if removed_slots == 0 {
        return;
    }
    let shift = removed_slots * EvmMemoryLayout::WORD_SIZE;
    let local_start =
        EvmMemoryLayout::internal_frame_prefix(func.params.len() + func.return_components().len())
            .expect("MIR frame prefix overflow");
    let old_local_start = local_start.checked_add(shift).expect("MIR frame prefix overflow");
    let local_end = (func.internal_frame_size != 0).then(|| {
        local_start.checked_add(func.internal_frame_size).expect("MIR local frame region overflow")
    });
    let name = func.name;
    func.for_each_instruction_mut(|_, inst| {
        if let InstKind::InternalFrameAddr(offset) = &mut inst.kind {
            assert!(
                *offset >= old_local_start,
                "frame-local offset precedes the old signature prefix: \
                 func=`{name}` offset={offset} old_local_start={old_local_start} \
                 removed={removed_slots}"
            );
            *offset = offset
                .checked_sub(shift)
                .expect("frame-local offset precedes the removed signature prefix");
            assert!(
                *offset >= local_start,
                "rebased frame-local offset precedes the locals region"
            );
            assert!(
                local_end.is_none_or(|end| *offset < end),
                "rebased frame-local offset exceeds the locals region"
            );
        }
    });
}

/// Computes the least fixed point of argument liveness and removes every argument outside it.
fn prune_unused_args(module: &mut Module) -> usize {
    let roots = module.root_functions();
    let mut called = DenseBitSet::new_empty(module.functions.len());
    let mut live = module
        .functions
        .iter()
        .map(|func| DenseBitSet::<ArgIdx>::new_empty(func.params.len()))
        .collect::<IndexVec<FunctionId, _>>();
    let mut dependents = module
        .functions
        .iter()
        .map(|func| index_vec![Vec::new(); func.params.len()])
        .collect::<IndexVec<FunctionId, _>>();

    // Record direct uses and argument-forwarding dependencies in one scan. A dependency points
    // from the callee argument whose liveness is required to the caller argument that supplies it.
    for (func_id, func) in module.functions.iter_enumerated() {
        for inst_id in func.instructions() {
            let kind = &func.inst(inst_id).kind;
            if let InstKind::ICall { function: Callee::Function(function), args, .. } = kind {
                called.insert(*function);
                record_arg_dependencies(func_id, func, *function, args, &mut live, &mut dependents);
            } else {
                kind.visit_operands(|operand| {
                    mark_arg_live(func, operand, &mut live[func_id]);
                });
            }
        }
        for block in &func.blocks {
            let Some(term) = &block.terminator else { continue };
            if let Terminator::TailCall { function, args } = term {
                called.insert(*function);
                record_arg_dependencies(func_id, func, *function, args, &mut live, &mut dependents);
            } else {
                term.visit_operands(|operand| {
                    mark_arg_live(func, operand, &mut live[func_id]);
                });
            }
        }
    }

    // An argument is live when it participates in a non-call operation, or when it is forwarded
    // into a live callee argument. Starting candidate arguments dead computes transitive deadness,
    // including arguments forwarded around an otherwise-unused recursive cycle.
    for (func_id, func) in module.functions.iter_enumerated() {
        if !has_rewritable_signature(&roots, func_id, func, called.contains(func_id)) {
            live[func_id].insert_all();
        }
    }
    let mut worklist = Vec::new();
    for (func_id, args) in live.iter_enumerated() {
        for index in args.iter() {
            worklist.push((func_id, index));
        }
    }
    while let Some((func_id, index)) = worklist.pop() {
        for &(dependent_func, dependent_arg) in &dependents[func_id][index] {
            if dependent_arg.index() < live[dependent_func].domain_size()
                && live[dependent_func].insert(dependent_arg)
            {
                worklist.push((dependent_func, dependent_arg));
            }
        }
    }

    let removed = live.iter().map(|args| args.domain_size() - args.count()).sum();
    if removed == 0 {
        return 0;
    }

    // Rewrite every edge before rewriting argument identities in the callees. Any computation
    // that fed a removed argument remains in the caller; ordinary DCE may remove it only when its
    // effects permit that.
    let mut removed_call_operands = 0usize;
    for func in &mut module.functions {
        func.for_each_instruction_mut(|_, inst| {
            if let InstKind::ICall { function: Callee::Function(function), args, .. } =
                &mut inst.kind
            {
                let old_len = args.len();
                *args = live_args(args, &live[*function]).collect();
                removed_call_operands += old_len - args.len();
            }
        });
        for block in &mut func.blocks {
            if let Some(Terminator::TailCall { function, args }) = &mut block.terminator {
                let old_len = args.len();
                *args = live_args(args, &live[*function]).collect();
                removed_call_operands += old_len - args.len();
            }
        }
    }

    let mut remap = IndexVec::<ArgIdx, Option<ArgIdx>>::new();
    let function_ids = module.functions.indices();
    for func_id in function_ids {
        if live[func_id].count() == live[func_id].domain_size() {
            continue;
        }
        let func = module.function_mut(func_id);

        let old_params = func.params.clone();
        remap.clear();
        let mut new_params = IndexVec::with_capacity(old_params.len());
        for (index, &ty) in old_params.iter_enumerated() {
            remap.push(live[func_id].contains(index).then(|| new_params.push(ty)));
        }

        for index in 0..func.num_values() {
            let value = ValueId::from_usize(index);
            let Value::Arg(old_index) = func.value(value) else { continue };
            let old_index = old_index.to_owned();
            *func.value_mut(value) =
                remap[old_index].map(Value::Arg).unwrap_or(Value::Undef(old_params[old_index]));
        }
        let removed_slots = (old_params.len() - new_params.len()) as u64;
        func.set_params(new_params);
        rebase_frame_offsets(func, removed_slots);
    }

    tracing::debug!(
        target: "solar::codegen::function_compaction",
        removed_parameters = removed,
        removed_call_operands,
        "pruned unused internal arguments"
    );
    removed
}

/// Keeps the call operands whose callee parameter is live.
fn live_args<'a>(
    args: &'a [ValueId],
    live: &'a DenseBitSet<ArgIdx>,
) -> impl Iterator<Item = ValueId> + 'a {
    args.iter()
        .enumerate()
        .filter_map(|(index, &arg)| live.contains(ArgIdx::new(index)).then_some(arg))
}

fn mark_arg_live(func: &Function, value: ValueId, live: &mut DenseBitSet<ArgIdx>) -> bool {
    let Value::Arg(index) = func.value(value) else { return false };
    if index.index() >= live.domain_size() {
        return false;
    }
    live.insert(*index)
}

fn record_arg_dependencies(
    caller_id: FunctionId,
    caller: &Function,
    callee_id: FunctionId,
    args: &[ValueId],
    live: &mut IndexVec<FunctionId, DenseBitSet<ArgIdx>>,
    dependents: &mut ArgDependents,
) {
    for (index, &arg) in args.iter().enumerate() {
        let callee_arg = ArgIdx::new(index);
        if !value_dependencies_are_pure(caller, arg) {
            if callee_arg.index() < live[callee_id].domain_size() {
                live[callee_id].insert(callee_arg);
            } else {
                // A malformed extra call operand is diagnosed by validation, but retaining the
                // caller dependency keeps this optional transform conservative before that point.
                mark_arg_live(caller, arg, &mut live[caller_id]);
            }
            continue;
        }
        let Value::Arg(caller_arg) = caller.value(arg) else { continue };
        if let Some(callee_dependents) = dependents[callee_id].get_mut(callee_arg) {
            callee_dependents.push((caller_id, *caller_arg));
        } else {
            // A malformed extra call operand was conservatively treated as live by the fixed-point
            // implementation. Validation rejects it later, but preserve that behavior here.
            mark_arg_live(caller, arg, &mut live[caller_id]);
        }
    }
}

/// Removes a complete SSA result when every direct caller discards it.
///
/// Scalar and struct results both have one SSA value. Legacy multi-result signatures still carry
/// extra results through a shared buffer and remain unchanged. Preserve the memory-return flag
/// before erasing the signature, including when a nested struct field refers to memory.
fn prune_unused_returns(module: &mut Module, returning: &DenseBitSet<FunctionId>) -> usize {
    let roots = module.root_functions();
    let mut called = DenseBitSet::new_empty(module.functions.len());
    for func in &module.functions {
        for callee in direct_callees(func) {
            called.insert(callee);
        }
    }

    let mut candidates = DenseBitSet::new_empty(module.functions.len());
    for (func_id, func) in module.functions.iter_enumerated() {
        if called.contains(func_id)
            && func.return_components().len() == 1
            && is_internal_body(&roots, func_id, func)
            && frame_offsets_are_local(func)
            && returned_value_dependencies_are_pure(func)
        {
            candidates.insert(func_id);
        }
    }
    // A result is required (`live`) for every function except the candidates whose result the
    // fixed point may still discard.
    let mut live = DenseBitSet::new_filled(module.functions.len());
    live.subtract(&candidates);

    // Tail calls forward their caller's result contract. Direct calls require a result only when
    // its SSA value has a material use. A return in a candidate whose own result is still dead is
    // not a material use, which lets discarded forwarding chains collapse to a fixed point.
    loop {
        let mut changed = false;
        for (caller_id, caller) in module.functions.iter_enumerated() {
            for inst_id in caller.instructions() {
                let InstKind::ICall { function: Callee::Function(function), .. } =
                    caller.inst(inst_id).kind
                else {
                    continue;
                };
                if !candidates.contains(function) || live.contains(function) {
                    continue;
                }
                let Some(result) = caller.inst_result_value(inst_id) else { continue };
                if has_material_use(caller, result, live.contains(caller_id)) {
                    live.insert(function);
                    changed = true;
                }
            }
            for block in &caller.blocks {
                // A tail call to a function that reaches no `ret` delivers no result, so the
                // validator checks no result arity for it. A cold callee that still reaches a
                // `ret`, such as one that calls an aborting helper first, keeps the contract.
                if let Some(Terminator::TailCall { function, .. }) = &block.terminator
                    && returning.contains(*function)
                {
                    if candidates.contains(*function)
                        && !live.contains(*function)
                        && live.contains(caller_id)
                    {
                        live.insert(*function);
                        changed = true;
                    }
                    // The reverse direction: a candidate tail-caller cannot drop its
                    // return contract while the callee still delivers a result, or the
                    // rewritten call sites would disagree with the value the tail
                    // callee leaves behind.
                    if live.contains(*function)
                        && candidates.contains(caller_id)
                        && !live.contains(caller_id)
                    {
                        live.insert(caller_id);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    let mut removed_set = candidates;
    removed_set.subtract(&live);
    if removed_set.is_empty() {
        return 0;
    }

    let mut calls = Vec::new();
    for func in &mut module.functions {
        calls.clear();
        calls.extend(func.instructions().filter(|&inst_id| {
            matches!(
                func.inst(inst_id).kind,
                InstKind::ICall { function: Callee::Function(function), .. } if removed_set.contains(function)
            )
        }));
        for &inst_id in &calls {
            func.remove_inst_result(inst_id);
        }
    }

    for func_id in removed_set.iter() {
        let may_return_memory =
            module.type_may_reference_memory(module.function(func_id).return_components()[0]);
        let func = module.function_mut(func_id);
        // Candidates carry exactly one result, so clearing it removes one signature slot.
        func.attributes.may_return_memory |= may_return_memory;
        let removed_slots = func.return_components().len() as u64;
        func.set_return_type(MirType::Void);
        for block in &mut func.blocks {
            if let Some(Terminator::Return { values }) = &mut block.terminator {
                values.clear();
            }
        }
        rebase_frame_offsets(func, removed_slots);
    }

    let removed = removed_set.count();
    tracing::debug!(
        target: "solar::codegen::function_compaction",
        removed_returns = removed,
        "pruned unused internal results"
    );
    removed
}

/// Returns whether discarding `value` can expose only pure instructions to later DCE.
///
/// Reads are deliberately retained even when their loaded value is otherwise unused: memory reads
/// can expand memory, state reads affect warm/cold access costs, and
/// environment reads such as `gas` are directly observable. Argument leaves are safe here because
/// argument pruning applies this same proof to every concrete call operand and propagates caller
/// argument dependencies to a fixed point.
fn value_dependencies_are_pure(func: &Function, value: ValueId) -> bool {
    let mut seen = DenseBitSet::new_empty(func.num_values());
    let mut worklist = Vec::new();
    worklist.push(value);
    while let Some(value) = worklist.pop() {
        if !seen.insert(value) {
            continue;
        }
        match func.value(value) {
            Value::Arg(_) | Value::Immediate(_) | Value::Undef(_) => {}
            Value::Error(_) => return false,
            Value::Inst(inst_id) => {
                let inst = func.inst(*inst_id);
                if inst.kind.effect_kind() != EffectKind::Pure
                    || inst.metadata.effect().is_some_and(|effect| effect != EffectKind::Pure)
                {
                    return false;
                }
                worklist.extend(inst.kind.operands());
            }
        }
    }
    true
}

fn returned_value_dependencies_are_pure(func: &Function) -> bool {
    func.blocks.iter().all(|block| {
        let Some(Terminator::Return { values }) = &block.terminator else { return true };
        values.iter().all(|&value| value_dependencies_are_pure(func, value))
    })
}

fn has_material_use(func: &Function, value: ValueId, function_result_live: bool) -> bool {
    if func.instructions().any(|inst_id| func.inst(inst_id).kind.operands().contains(&value)) {
        return true;
    }
    func.blocks.iter().any(|block| {
        block.terminator.as_ref().is_some_and(|term| match term {
            Terminator::Return { values } if !function_result_live => {
                values.contains(&value) && values.len() != 1
            }
            _ => term.operands().contains(&value),
        })
    })
}

/// A source-independent operand identity used for alpha-equivalence.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CanonValue {
    Arg(ArgIdx),
    Inst(usize),
    Immediate(Immediate),
    Undef(MirType),
}

/// A source-independent storage alias identity.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CanonStorageAlias {
    Slot(alloy_primitives::U256),
    Symbolic(CanonValue),
    Offset { base: CanonValue, offset: alloy_primitives::U256 },
}

struct CanonValues<'a> {
    func: &'a Function,
    active_insts: FxHashMap<InstId, usize>,
}

impl<'a> CanonValues<'a> {
    fn new(func: &'a Function) -> Self {
        let active_insts =
            func.instructions().enumerate().map(|(index, inst)| (inst, index)).collect();
        Self { func, active_insts }
    }

    fn value(&self, value: ValueId) -> Option<CanonValue> {
        Some(match self.func.value(value) {
            Value::Arg(index) => CanonValue::Arg(*index),
            Value::Inst(inst) => CanonValue::Inst(*self.active_insts.get(inst)?),
            Value::Immediate(immediate) => CanonValue::Immediate(immediate.clone()),
            Value::Undef(ty) => CanonValue::Undef(*ty),
            Value::Error(_) => return None,
        })
    }

    fn storage_alias(&self, alias: StorageAlias) -> Option<CanonStorageAlias> {
        Some(match alias {
            StorageAlias::Slot(slot) => CanonStorageAlias::Slot(slot),
            StorageAlias::Symbolic(value) => CanonStorageAlias::Symbolic(self.value(value)?),
            StorageAlias::Offset { base, offset } => {
                CanonStorageAlias::Offset { base: self.value(base)?, offset }
            }
        })
    }
}

/// Redirects one wave of equivalent functions, then repeats because merging leaf callees can make
/// their callers equivalent on the next wave. Dead-function elimination follows this pass in the
/// canonical pipeline and removes redirected bodies.
fn merge_equivalent_functions(module: &mut Module) -> usize {
    let roots = module.root_functions();
    let mut merged = DenseBitSet::new_empty(module.functions.len());
    let mut total = 0;
    let mut merged_instructions = 0usize;
    let mut groups = FxHashMap::<u64, Vec<FunctionId>>::default();
    let mut replacements = FxHashMap::default();
    let mut representatives = Vec::new();

    loop {
        groups.clear();
        for (func_id, func) in module.functions.iter_enumerated() {
            if !merged.contains(func_id)
                && !func.blocks.is_empty()
                && is_internal_body(&roots, func_id, func)
            {
                groups.entry(equivalence_bucket(func)).or_default().push(func_id);
            }
        }

        replacements.clear();
        for candidates in groups.values() {
            representatives.clear();
            for &candidate in candidates {
                if let Some(&representative) = representatives.iter().find(|&&representative| {
                    equivalent_functions(
                        representative,
                        module.function(representative),
                        candidate,
                        module.function(candidate),
                    )
                }) {
                    replacements.insert(candidate, representative);
                } else {
                    representatives.push(candidate);
                }
            }
        }
        if replacements.is_empty() {
            break;
        }

        total += replacements.len();
        merged_instructions += replacements
            .keys()
            .map(|&duplicate| module.function(duplicate).instructions().count())
            .sum::<usize>();
        // Functions some entry reaches by calls now, before the duplicates' callers are redirected.
        let entered = functions_reached_from(module, &roots);
        // The first entered duplicate gives an unentered representative its label; later ones
        // merge into it.
        let mut labeled = DenseBitSet::new_empty(module.functions.len());
        let mut ordered = replacements.iter().collect::<Vec<_>>();
        ordered.sort_unstable();
        for (&duplicate, &representative) in ordered {
            merge_function_debug_origins(
                module,
                duplicate,
                representative,
                entered.contains(duplicate),
                entered.contains(representative) || labeled.contains(representative),
            );
            if entered.contains(duplicate) {
                labeled.insert(representative);
            }
            merged.insert(duplicate);
        }
        redirect_calls(module, &replacements);
    }

    if total != 0 {
        tracing::debug!(
            target: "solar::codegen::function_compaction",
            merged_functions = total,
            merged_instructions,
            "merged equivalent internal functions"
        );
    }
    total
}

/// Returns the functions that `roots` reach through calls, roots included.
fn functions_reached_from(
    module: &Module,
    roots: &DenseBitSet<FunctionId>,
) -> DenseBitSet<FunctionId> {
    let mut reached = roots.clone();
    let mut worklist = roots.iter().collect::<Vec<_>>();
    while let Some(func_id) = worklist.pop() {
        worklist.extend(
            direct_callees(module.function(func_id)).filter(|&callee| reached.insert(callee)),
        );
    }
    reached
}

/// Unions metadata of bodies already proven instruction-for-instruction equivalent.
/// `duplicate_entered` is whether an entry reaches the duplicate through calls that now go to the
/// representative, and `representative_entered` whether an entry reaches the representative or an
/// earlier duplicate already gave it a label.
fn merge_function_debug_origins(
    module: &mut Module,
    duplicate: FunctionId,
    representative: FunctionId,
    duplicate_entered: bool,
    representative_entered: bool,
) {
    let source = module.function(duplicate);
    let origins = source
        .blocks
        .iter()
        .map(|block| {
            (
                block
                    .instructions
                    .iter()
                    .map(|&id| source.inst(id).metadata.debug_context())
                    .collect::<Vec<_>>(),
                block.terminator_metadata.debug_context(),
                block.label_metadata.debug_context(),
            )
        })
        .collect::<Vec<_>>();
    let target = module.function_mut(representative);
    // duplicate body -> representative body !metadata(origins of all bodies, none if one has none)
    for (block, (instructions, terminator, label)) in target.blocks.indices().zip(origins) {
        for (index, metadata) in instructions.into_iter().enumerate() {
            let inst = target.blocks[block].instructions[index];
            target.inst_mut(inst).metadata.merge_debug_locs([&metadata]);
        }
        target.blocks[block].terminator_metadata.merge_debug_locs([&terminator]);
        // NOTE: A label origin says where control entered; a block or function nothing enters adds
        // no origin. Calls to a duplicate now land on the representative's labels, so they take
        // the duplicate's origins.
        if duplicate_entered {
            let target_label = &mut target.blocks[block].label_metadata;
            if representative_entered {
                // representative label !metadata(origins of both labels)
                target_label.merge_debug_locs([&label]);
            } else {
                // representative label !metadata(duplicate label)
                target_label.preserve_debug_loc(&label);
            }
        }
    }
}

/// Cheaply partitions functions before the exact pairwise alpha-equivalence check.
fn equivalence_bucket(func: &Function) -> u64 {
    let mut key = FxHasher::default();
    let values = CanonValues::new(func);
    func.params.hash(&mut key);
    func.return_components().hash(&mut key);
    func.internal_frame_size.hash(&mut key);
    func.external_static_return_size.hash(&mut key);
    func.blocks.len().hash(&mut key);
    for block in &func.blocks {
        block.instructions.len().hash(&mut key);
        for &inst_id in &block.instructions {
            let inst = func.inst(inst_id);
            inst.kind.mnemonic().hash(&mut key);
            inst.result_ty.hash(&mut key);
            inst.kind.visit_operands(|operand| {
                values.value(operand).hash(&mut key);
            });
        }
        block.terminator.as_ref().map_or("none", Terminator::mnemonic).hash(&mut key);
        if let Some(term) = &block.terminator {
            term.visit_operands(|operand| {
                values.value(operand).hash(&mut key);
            });
        }
    }
    key.finish()
}

fn equivalent_functions(
    lhs_id: FunctionId,
    lhs: &Function,
    rhs_id: FunctionId,
    rhs: &Function,
) -> bool {
    if lhs.params != rhs.params
        || lhs.return_components() != rhs.return_components()
        || lhs.internal_frame_size != rhs.internal_frame_size
        || lhs.external_static_return_size != rhs.external_static_return_size
        || lhs.blocks.len() != rhs.blocks.len()
        || !equivalent_attributes(lhs, rhs)
        || !lhs
            .arg_indices()
            .map(|index| lhs.arg_ty(index))
            .eq(rhs.arg_indices().map(|index| rhs.arg_ty(index)))
    {
        return false;
    }

    let lhs_values = CanonValues::new(lhs);
    let rhs_values = CanonValues::new(rhs);
    for (lhs_block, rhs_block) in lhs.blocks.iter().zip(&rhs.blocks) {
        if lhs_block.instructions.len() != rhs_block.instructions.len()
            || lhs_block.cold_hint != rhs_block.cold_hint
        {
            return false;
        }
        for (&lhs_inst, &rhs_inst) in lhs_block.instructions.iter().zip(&rhs_block.instructions) {
            let lhs_inst = lhs.inst(lhs_inst);
            let rhs_inst = rhs.inst(rhs_inst);
            if lhs_inst.result_ty != rhs_inst.result_ty
                || !equivalent_operands(
                    &lhs_values,
                    lhs_inst.kind.operands(),
                    &rhs_values,
                    rhs_inst.kind.operands(),
                )
                || !equivalent_inst_payload(lhs_id, &lhs_inst.kind, rhs_id, &rhs_inst.kind)
                || lhs_inst.metadata.memory_region() != rhs_inst.metadata.memory_region()
                || lhs_inst.metadata.effect() != rhs_inst.metadata.effect()
                || lhs_inst.metadata.unchecked() != rhs_inst.metadata.unchecked()
                || lhs_inst.metadata.deferred_alloc() != rhs_inst.metadata.deferred_alloc()
                || lhs_inst.metadata.preserves_fmp() != rhs_inst.metadata.preserves_fmp()
                || lhs_inst.metadata.disjoint() != rhs_inst.metadata.disjoint()
                // A length load's bound would cover a load of any other word.
                || lhs_inst.metadata.object_len() != rhs_inst.metadata.object_len()
                || !equivalent_storage_aliases(
                    &lhs_values,
                    lhs_inst.metadata.storage_alias(),
                    &rhs_values,
                    rhs_inst.metadata.storage_alias(),
                )
            {
                return false;
            }
        }

        let (lhs_term, rhs_term) = match (&lhs_block.terminator, &rhs_block.terminator) {
            (None, None) => continue,
            (Some(lhs), Some(rhs)) => (lhs, rhs),
            _ => return false,
        };
        if !equivalent_operands(&lhs_values, lhs_term.operands(), &rhs_values, rhs_term.operands())
            || !equivalent_terminator_payload(lhs_id, lhs_term, rhs_id, rhs_term)
        {
            return false;
        }
    }
    true
}

fn equivalent_operands(
    lhs: &CanonValues<'_>,
    lhs_operands: impl IntoIterator<Item = ValueId>,
    rhs: &CanonValues<'_>,
    rhs_operands: impl IntoIterator<Item = ValueId>,
) -> bool {
    let mut rhs_operands = rhs_operands.into_iter();
    for operand in lhs_operands {
        if !matches!(
            (lhs.value(operand), rhs_operands.next().and_then(|value| rhs.value(value))),
            (Some(lhs), Some(rhs)) if lhs == rhs
        ) {
            return false;
        }
    }
    rhs_operands.next().is_none()
}

fn equivalent_storage_aliases(
    lhs: &CanonValues<'_>,
    lhs_alias: Option<StorageAlias>,
    rhs: &CanonValues<'_>,
    rhs_alias: Option<StorageAlias>,
) -> bool {
    match (lhs_alias, rhs_alias) {
        (None, None) => true,
        (Some(lhs_alias), Some(rhs_alias)) => matches!(
            (lhs.storage_alias(lhs_alias), rhs.storage_alias(rhs_alias)),
            (Some(lhs_alias), Some(rhs_alias)) if lhs_alias == rhs_alias
        ),
        _ => false,
    }
}

fn equivalent_attributes(lhs: &Function, rhs: &Function) -> bool {
    lhs.attributes.may_return_memory == rhs.attributes.may_return_memory
        && lhs.attributes.is_function_pointer_dispatcher
            == rhs.attributes.is_function_pointer_dispatcher
        && lhs.attributes.no_inline == rhs.attributes.no_inline
        && lhs.attributes.always_inline == rhs.attributes.always_inline
        && lhs.attributes.inline_hint == rhs.attributes.inline_hint
        && lhs.attributes.cold_hint == rhs.attributes.cold_hint
        && lhs.attributes.optimization == rhs.attributes.optimization
        // A proved element width is part of what callers rely on: merging a body
        // whose address array is proved canonical into one that is not would make
        // its callers re-clean every returned element.
        && lhs.attributes.array_element_bits == rhs.attributes.array_element_bits
        && lhs.attributes.array_return_element_bits == rhs.attributes.array_return_element_bits
}

/// Compares the non-operand fields of two instructions. Operands are zeroed because their
/// alpha-equivalent identities were compared separately.
fn equivalent_inst_payload(
    lhs_id: FunctionId,
    lhs: &InstKind,
    rhs_id: FunctionId,
    rhs: &InstKind,
) -> bool {
    let lhs = lhs.clone_without_operands();
    let mut rhs = rhs.clone_without_operands();
    if let (
        InstKind::ICall { function: Callee::Function(lhs_target), .. },
        InstKind::ICall { function: Callee::Function(rhs_target), .. },
    ) = (&lhs, &mut rhs)
        && (*lhs_target == lhs_id || *lhs_target == rhs_id)
        && (*rhs_target == lhs_id || *rhs_target == rhs_id)
    {
        *rhs_target = *lhs_target;
    }
    lhs == rhs
}

/// Compares CFG targets and other non-operand terminator fields.
fn equivalent_terminator_payload(
    lhs_id: FunctionId,
    lhs: &Terminator,
    rhs_id: FunctionId,
    rhs: &Terminator,
) -> bool {
    let mut lhs = lhs.clone();
    let mut rhs = rhs.clone();
    for term in [&mut lhs, &mut rhs] {
        term.visit_operands_mut(|value| *value = ValueId::from_usize(0));
    }
    if let (
        Terminator::TailCall { function: lhs_target, .. },
        Terminator::TailCall { function: rhs_target, .. },
    ) = (&lhs, &mut rhs)
        && (*lhs_target == lhs_id || *lhs_target == rhs_id)
        && (*rhs_target == lhs_id || *rhs_target == rhs_id)
    {
        *rhs_target = *lhs_target;
    }
    lhs == rhs
}

fn redirect_calls(module: &mut Module, replacements: &FxHashMap<FunctionId, FunctionId>) {
    for func in &mut module.functions {
        func.for_each_instruction_mut(|_, inst| {
            if let InstKind::ICall { function: Callee::Function(function), .. } = &mut inst.kind
                && let Some(&replacement) = replacements.get(function)
            {
                *function = replacement;
            }
        });
        for block in &mut func.blocks {
            if let Some(Terminator::TailCall { function, .. }) = &mut block.terminator
                && let Some(&replacement) = replacements.get(function)
            {
                *function = replacement;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BlockId, parser::parse_module};
    use solar_interface::{ColorChoice, Session};

    /// A load of an array's length and a load of a struct's first word are the same instruction,
    /// but only the first has the length's bound, so their functions must not merge.
    #[test]
    fn object_len_loads_do_not_merge_with_other_loads() {
        let text = "@module Loads

fn @length(arg0: ptr<memory>) -> i256 {
  bb0:
    v0 = mload arg0
    ret v0
}

fn @first(arg0: ptr<memory>) -> i256 {
  bb0:
    v0 = mload arg0
    ret v0
}
";
        let sess = Session::builder().with_buffer_emitter(ColorChoice::Never).build();
        sess.enter(|| {
            let mut module = parse_module(&sess, text).expect("the loads parse");
            let ids: Vec<_> = module.functions.indices().collect();
            let (length, first) = (ids[0], ids[1]);
            assert!(equivalent_functions(
                length,
                &module.functions[length],
                first,
                &module.functions[first],
            ));
            let func = &mut module.functions[length];
            let load = func.blocks[BlockId::ENTRY].instructions[0];
            func.inst_mut(load).metadata.set_object_len();
            assert!(!equivalent_functions(
                length,
                &module.functions[length],
                first,
                &module.functions[first],
            ));
        });
    }
}
