//! Dispatch lowering: materialize the selector switch as MIR.
//!
//! Semantic MIR initially leaves selector routing implicit. This conversion pass
//! creates an ordinary MIR function named `entry` while the module stays semantic.
//!
//! The synthesized `entry` function reads the selector from the first calldata
//! word (`shr 224`; `lower-shifts` later rewrites the shift for EVM versions
//! without `SHR`) and switches on it to one argument-free `tail_call` per
//! external wrapper. It is meant to run after [`super::lower_abi::LowerAbi`],
//! which turns external functions into the argument-free self-decoding
//! wrappers this switch routes to; that is why it only routes
//! selector-bearing functions that take no MIR arguments. Empty calldata goes
//! to `receive` when there is one, and a selector miss goes to `fallback` or
//! reverts. Calldata shorter than four bytes is zero-padded by `calldataload`,
//! so it is sent to the default target first only when some selector ends in
//! a zero byte and could match it.
//!
//! When every external entry rejects Ether, `entry` checks `callvalue` once;
//! otherwise `lower-abi` has already put the check into each rejecting
//! wrapper, and the two passes share that predicate.
//!
//! It checks that ABI entries are explicit before creating routes, and reports an error
//! if no valid entry can be formed. The final conversion verifies the complete lowered
//! representation before the backend can consume it.
//!
//! Library modules differ in two ways. Their entry never checks `callvalue`: a
//! `DELEGATECALL` sees the caller's value, so a library must accept it. And
//! every non-view route first compares `address()` against the library's own
//! deployment address (the synthetic [`Module::library_deploy_address`]
//! immutable, staged by the creation code and patched into the runtime code),
//! reverting when they are equal, so state-changing library functions only run
//! through `DELEGATECALL`. Each guarded case computes the comparison itself: a
//! value shared across the selector switch would be spilled to memory before
//! dispatch, which unguarded view and pure routes could observe through
//! a raw `mload`. In `--revert-strings debug` mode the revert
//! carries solc's "Non-view function of library called without DELEGATECALL"
//! message.
//!
//! When at least two selector wrappers all start with the same ABI head-size
//! check and there is no `receive` or `fallback`, which accept other calldata
//! shapes, this pass hoists that check into `entry` and removes the dead
//! wrapper guards. In non-debug mode the hoisted calldata check, the callvalue
//! check, and selector misses share one empty-revert block. Debug revert
//! strings retain distinct paths so each rejection keeps its diagnostic
//! payload.
//!
//! Once `entry` exists, the routing lives in its tail calls and no function keeps an entry or ABI
//! attribute: the pass clears the selector, visibility, mutability, `receive`, `fallback`, and
//! ABI wrapper markers, the ABI layouts, and the proved array element widths, and the verifier
//! rejects them from then on.
//!
//! Every instruction, terminator, and block label of `entry` takes the contract definition's span,
//! as solc places the dispatcher under the contract's location (`compileContract`'s
//! `LocationSetter` over `appendFunctionSelector`). A selector route is the exception: its case
//! label, library guard, and `tail_call` take the routed function's declaration span, as solc
//! places the function's entry tag and the code at it under that function's `LocationSetter`
//! (`ContractCompiler.cpp` L514).
//!
//! The backend only consumes the final `lowered` module.

use crate::mir::{
    BlockId, Function, FunctionBuilder, FunctionId, InstKind, MirPhase, MirType, Module,
    PtrLocation, RevertReason, Terminator, Value, ValueId, pass::MirPass,
};
use solar_config::RevertStrings;
use solar_interface::{Ident, sym};

/// Materializes selector routing through explicit ABI wrappers.
pub(crate) struct LowerDispatch;

impl MirPass for LowerDispatch {
    fn name(&self) -> &'static str {
        "lower-dispatch"
    }

    fn is_enabled(&self, _gcx: solar_sema::Gcx<'_>, module: &Module) -> bool {
        module.phase() == MirPhase::Semantic
    }

    fn is_required(&self) -> bool {
        true
    }

    fn run_pass(
        &self,
        gcx: solar_sema::Gcx<'_>,
        module: &mut Module,
        analyses: &mut crate::mir::pass::ModuleAnalyses,
    ) -> bool {
        if !module.has_explicit_abi() {
            analyses.fail(
                gcx.dcx()
                    .err("`lower-dispatch` requires explicit ABI entries; run `lower-abi` first")
                    .emit(),
            );
            return false;
        }
        let changed = lower_dispatch(module, analyses, gcx.sess.opts.revert_strings);
        // Only the guarded wrappers change; the entry is appended.
        analyses.preserve_local_summaries();
        if module.dispatch_entry().is_none() {
            analyses
                .fail(gcx.dcx().err("`lower-dispatch` cannot route this entry signature").emit());
        }
        changed
    }
}

fn lower_dispatch(
    module: &mut Module,
    analyses: &mut crate::mir::pass::ModuleAnalyses,
    revert_strings: RevertStrings,
) -> bool {
    // An existing entry already makes selector routing explicit.
    if module.dispatch_entry().is_some() {
        return false;
    }

    // Collect the routable external wrappers. After ABI lowering every
    // such wrapper is argument-free; assert that rather
    // than silently skipping, since a leftover argument-taking selector
    // function would mean the ABI invariant was violated.
    let mut routes: Vec<(u32, FunctionId)> = Vec::new();
    let mut receive = None;
    let mut fallback = None;
    let mut callvalue = super::utils::DispatchCallvalue::default();
    for (id, func) in module.functions.iter_enumerated() {
        callvalue.observe(func);
        if func.attributes.is_receive && receive.is_none() {
            receive = Some(id);
        }
        if func.attributes.is_fallback && fallback.is_none() {
            fallback = Some(id);
        }
        if let Some(selector) = func.selector {
            debug_assert!(
                func.params.is_empty(),
                "dispatch after abi phase: selector function `{}` still takes arguments",
                func.name
            );
            routes.push((u32::from_be_bytes(selector), id));
        }
    }
    routes.sort_by_key(|(selector, _)| *selector);

    // Any fallback that still takes parameters was outside the ABI pass's
    // supported wrapper shapes; bail rather than routing it incorrectly.
    for id in [receive, fallback].into_iter().flatten() {
        if !module.function(id).params.is_empty() {
            return false;
        }
    }
    // Hoist the callvalue check when every external entry rejects value.
    // When the hoist does not apply, the selector cases route unguarded:
    // `lower-abi` already injected the check into each rejecting wrapper's
    // prologue (the two passes share this predicate). Libraries never check
    // value, since a `DELEGATECALL` sees the caller's.
    let hoist_callvalue = !module.is_library && callvalue.hoists();

    let common_calldata_guard =
        common_calldata_guard(module, &routes, receive, fallback, revert_strings);
    if let Some((_, guarded)) = &common_calldata_guard {
        for &(func_id, reject, success) in guarded {
            let func = &mut module.functions[func_id];
            // bb0: jumpi calldata_too_short, reject, success
            //   => jump success
            func.blocks[BlockId::ENTRY].set_generated_terminator(Terminator::Jump(success));
            func.blocks[reject].predecessors.retain(|pred| *pred != BlockId::ENTRY);
            analyses.invalidate_local_summary(func_id);
        }
    }

    build_entry(
        module,
        &routes,
        receive,
        fallback,
        hoist_callvalue,
        common_calldata_guard.as_ref().map(|(minimum, _)| *minimum),
        revert_strings,
    );
    true
}

/// Synthesizes the `entry` routing function and appends it to the module.
///
/// It includes an optional hoisted callvalue check when every entry rejects
/// value, routes empty calldata to `receive`, rejects zero-padded short
/// selector matches, and defaults the selector switch to `fallback` or
/// revert.
fn build_entry(
    module: &mut Module,
    routes: &[(u32, FunctionId)],
    receive: Option<FunctionId>,
    fallback: Option<FunctionId>,
    hoist_callvalue: bool,
    minimum_calldata: Option<u64>,
    revert_strings: RevertStrings,
) {
    // `CALLDATALOAD(0)` right-pads short calldata with zeroes before the
    // selector extraction. A short input can therefore match a selector
    // only when its final byte is zero; guard all short inputs if any
    // route has that suffix. Solc emits this guard for every dispatch,
    // but the selective form avoids it when no route can collide.
    let needs_short_calldata_guard = routes.iter().any(|(selector, _)| selector & 0xff == 0);

    let contract_span = module.contract_span;
    let set_origin = |builder: &mut FunctionBuilder<'_>, span: solar_interface::Span| {
        builder.replace_source_span(span);
        if span.is_dummy() {
            // NOTE: Parsed MIR has no source declaration for generated dispatch code. Do not
            // invent a location from a function body or reset its explicit generated context.
            let mut context = crate::mir::InstructionMetadata::default();
            context.drop_debug_loc(solar_evmir::debug::DebugLocKind::CompilerGenerated);
            builder.set_debug_context(&context);
        }
    };
    let mut entry = Function::new(Ident::with_dummy_span(sym::entry));
    {
        let mut builder = FunctionBuilder::new(&mut entry)
            .with_revert_strings(revert_strings)
            .with_block_labels();
        builder.set_entry_label_span(contract_span);
        set_origin(&mut builder, contract_span);

        let combine_dispatch_guards =
            hoist_callvalue && minimum_calldata.is_some() && !revert_strings.is_debug();
        let calldata_size_block =
            minimum_calldata.filter(|_| !combine_dispatch_guards).map(|_| builder.create_block());
        let calldata_revert_block = minimum_calldata.map(|_| builder.create_block());
        let receive_size_block = receive.map(|_| builder.create_block());
        let selector_size_block = needs_short_calldata_guard.then(|| builder.create_block());
        let receive_block = receive.map(|target| (target, builder.create_block()));
        let select_block = builder.create_block();
        let case_blocks: Vec<_> = routes.iter().map(|_| builder.create_block()).collect();
        let fallback_block = fallback.map(|target| (target, builder.create_block()));
        let revert_block = if !revert_strings.is_debug()
            && let Some(calldata_revert_block) = calldata_revert_block
        {
            calldata_revert_block
        } else {
            builder.create_block()
        };
        // Rejected Ether and unknown selectors share one empty revert unless revert reasons are
        // encoded, in which case each gets its own message.
        let checks_callvalue = hoist_callvalue
            || fallback
                .is_some_and(|target| super::utils::rejects_callvalue(module.function(target)));
        let callvalue_revert_block = if revert_strings.is_debug() && checks_callvalue {
            builder.create_block()
        } else {
            revert_block
        };
        let default_block = fallback_block.as_ref().map_or(revert_block, |&(_, block)| block);
        let dispatch_block = receive_size_block.or(selector_size_block).unwrap_or(select_block);
        let guarded_dispatch_block = calldata_size_block.unwrap_or(dispatch_block);

        // Optional hoisted callvalue check.
        if combine_dispatch_guards {
            // value = callvalue
            // size = calldatasize
            // short = size < minimum
            // rejected = value | short
            // jumpi rejected, reject, dispatch
            let value = builder.callvalue();
            let size = builder.calldatasize();
            let minimum = builder.imm(minimum_calldata.expect("combined guard needs a minimum"));
            let short = builder.lt(size, minimum);
            let rejected = builder.or(value, short);
            builder.branch(
                rejected,
                calldata_revert_block.expect("calldata reject block must exist"),
                dispatch_block,
            );
        } else if hoist_callvalue {
            let value = builder.callvalue();
            builder.branch(value, callvalue_revert_block, guarded_dispatch_block);
        } else {
            builder.jump(guarded_dispatch_block);
        }

        if let Some(minimum) = minimum_calldata.filter(|_| !combine_dispatch_guards) {
            builder.switch_to_block(calldata_size_block.expect("calldata guard block must exist"));
            // size = calldatasize
            // short = size < minimum
            // jumpi short, reject, dispatch
            let size = builder.calldatasize();
            let minimum = builder.imm(minimum);
            let short = builder.lt(size, minimum);
            builder.branch(
                short,
                calldata_revert_block.expect("calldata reject block must exist"),
                dispatch_block,
            );
        }

        if let Some(calldata_revert_block) =
            calldata_revert_block.filter(|block| *block != revert_block)
        {
            builder.switch_to_block(calldata_revert_block);
            let zero = builder.imm(0);
            builder.revert(zero, zero);
        }

        if let Some(receive_size_block) = receive_size_block {
            builder.switch_to_block(receive_size_block);
            let size = builder.calldatasize();
            builder.branch(
                size,
                selector_size_block.unwrap_or(select_block),
                receive_block.expect("receive block must exist").1,
            );
        }

        if let Some(selector_size_block) = selector_size_block {
            builder.switch_to_block(selector_size_block);
            let size = builder.calldatasize();
            let selector_size = builder.imm(4);
            let short = builder.lt(size, selector_size);
            builder.branch(short, default_block, select_block);
        }

        // NOTE: solc maps a fallback's `callvalue` check to the contract (`ContractCompiler.cpp`
        // L485). Our fallback and receive blocks are routes that run only for that function, as
        // selector routes do, and a function's own `callvalue` check maps to its declaration, so
        // these blocks take the declaration.
        if let Some((target, receive_block)) = receive_block {
            set_origin(&mut builder, module.function(target).declaration_span);
            builder.switch_to_block(receive_block);
            builder.tail_call(target, Vec::new());
            set_origin(&mut builder, contract_span);
        }

        // Selector switch; the default goes to the fallback when present.
        builder.switch_to_block(select_block);
        if routes.is_empty() {
            builder.jump(default_block);
        } else {
            let selector = load_selector(&mut builder);
            let cases = routes
                .iter()
                .zip(&case_blocks)
                .map(|((sel, _), block)| (builder.imm(u64::from(*sel)), *block))
                .collect();
            builder.switch(selector, default_block, cases);
        }

        if let Some((target, default_block)) = fallback_block {
            set_origin(&mut builder, module.function(target).declaration_span);
            builder.switch_to_block(default_block);
            if !hoist_callvalue && super::utils::rejects_callvalue(module.function(target)) {
                let go = builder.create_block();
                let value = builder.callvalue();
                builder.branch(value, callvalue_revert_block, go);
                builder.switch_to_block(go);
            }
            builder.tail_call(target, Vec::new());
        }

        // Each case tail-calls its argument-free wrapper directly. A
        // rejecting wrapper carries its own callvalue check in its
        // prologue (injected by `lower-abi`) whenever the hoisted check
        // does not apply, so no per-case guard is needed. A non-view
        // library function first rejects calls made directly rather than
        // through `DELEGATECALL`:
        //   v0 = loadimmutable library_deploy_address
        //   v1 = address
        //   v2 = eq v0, v1
        //   jumpi v2, revert, continue
        let library_deploy_address = module.library_deploy_address();
        for ((_, target), block) in routes.iter().zip(&case_blocks) {
            set_origin(&mut builder, module.function(*target).declaration_span);
            builder.switch_to_block(*block);
            if let Some(immutable) = library_deploy_address
                && super::utils::needs_delegatecall_guard(module.function(*target))
            {
                let own = builder.load_immutable(immutable, MirType::I160);
                let this = builder.address();
                let direct_call = builder.eq(own, this);
                builder.revert_if(direct_call, RevertReason::LibraryCalledWithoutDelegatecall);
            }
            builder.tail_call(*target, Vec::new());
        }
        set_origin(&mut builder, contract_span);

        builder.switch_to_block(revert_block);
        // NOTE: Block tail merging can fuse this revert with a user `revert()`. The merged revert
        // then has two origins and no source map entry, as the merge of two different locations
        // does in LLVM, so the user's statement loses its mapping.
        // solc distinguishes a contract that can at least receive Ether from one that
        // rejects every call.
        builder.revert_with(if receive.is_some() {
            RevertReason::UnknownSelector
        } else {
            RevertReason::NoFallbackNorReceive
        });
        if callvalue_revert_block != revert_block {
            builder.switch_to_block(callvalue_revert_block);
            builder.revert_with(RevertReason::EtherSentToNonPayable);
        }
    }

    let entry = module.add_function(entry);
    module.set_dispatch_entry(entry);
    module.record_receive_and_fallback();
    for func in &mut module.functions {
        func.clear_entry_attributes();
    }
}

type GuardedEntry = (FunctionId, BlockId, BlockId);

/// Finds an identical ABI head-size guard on every selector route.
///
/// Receive and fallback entries accept calldata shapes outside selector ABI
/// decoding, so their presence prevents the hoist. The wrapper guard must be
/// the canonical empty-revert shape built by ABI lowering, which reverts with
/// a message instead under debug revert strings.
fn common_calldata_guard(
    module: &Module,
    routes: &[(u32, FunctionId)],
    receive: Option<FunctionId>,
    fallback: Option<FunctionId>,
    revert_strings: RevertStrings,
) -> Option<(u64, Vec<GuardedEntry>)> {
    if routes.len() < 2 || receive.is_some() || fallback.is_some() || revert_strings.is_debug() {
        return None;
    }

    let mut minimum = None;
    let mut guarded = Vec::with_capacity(routes.len());
    for &(_, func_id) in routes {
        let func = &module.functions[func_id];
        let entry = &func.blocks[BlockId::ENTRY];
        let Terminator::Branch { condition, then_block: reject, else_block: success } =
            entry.terminator.as_ref()?
        else {
            return None;
        };
        let Value::Inst(condition) = func.value(*condition) else { return None };
        let InstKind::Lt(size, bound) = func.inst(*condition).kind else { return None };
        let Value::Inst(size) = func.value(size) else { return None };
        if !matches!(func.inst(*size).kind, InstKind::CalldataSize) {
            return None;
        }
        let bound = func.value_u64(bound)?;
        let reject_block = &func.blocks[*reject];
        // Code before the guard or the revert must still run.
        if entry.instructions != [*size, *condition] || !reject_block.instructions.is_empty() {
            return None;
        }
        let Some(Terminator::Revert { offset, size }) = reject_block.terminator.as_ref() else {
            return None;
        };
        if func.value_u64(*offset) != Some(0) || func.value_u64(*size) != Some(0) {
            return None;
        }
        if minimum.replace(bound).is_some_and(|previous| previous != bound) {
            return None;
        }
        guarded.push((func_id, *reject, *success));
    }
    Some((minimum?, guarded))
}

/// Loads the 4-byte function selector from the first calldata word.
fn load_selector(builder: &mut FunctionBuilder<'_>) -> ValueId {
    let zero = builder.imm(0);
    let word = builder.load(zero, PtrLocation::Calldata);
    let shift = builder.imm(224);
    builder.shr(word, shift)
}
