//! Internal frame placement, address resolution, and spill memory layout.
//!
//! After function emission, scalar static frames retain only referenced words.
//! Every surviving deferred address keeps its identity while its word moves to a dense offset;
//! address-taken locals, contiguous multiword return buffers, and recursive frames keep their
//! existing layouts. External entries likewise reserve only surviving spill words.
//!
//! Static helpers overlay when their activations cannot coexist. The conservative placement
//! reserves a region above every external entry; a final call-graph relaxation can lower each
//! helper above its actual callers instead. Shared helpers take the maximum caller end, and an
//! entry's heap starts above all reachable frames. A tail call from one entry into another sets
//! no bound: the caller's memory is dead there, so an entry's helpers start above its own spill
//! area, not its dispatcher's. This refinement must converge, never increase a frame address,
//! and preserves the separate recursive-frame prefix and heap-prefix guards. All decisions use
//! executable references and are independent of debug metadata.

use std::cell::LazyCell;

use super::{
    ArgIdx, Body, CallGraphInfo, DebugFunction, DebugFunctionExit, DeferredConst, DenseBitSet,
    EvmCodegen, EvmMemoryLayout, Function, FunctionId, FxHashMap, FxHashSet, IndexVec, InstKind,
    Label, MemoryRegion, MirType, Module, RelayoutAddress, Terminator, U256, Value, ValueId,
    WORD_BYTES, immutable_staging_end, index_vec, ir, op, preserves_push_width,
};
use crate::mir::{
    BlockId, Callee, EffectKind, InstructionMetadata, PtrLocation, RawMemoryAccess,
    analysis::{AliasAnalysis, ModuleAddressInputs, absolute_address_inputs},
    utils::{eval::eval_inst, u256_to_u64},
};

/// The end of the low memory that an entry keeps its spill area and frames out of when it runs
/// code that writes memory at an address calldata computes.
const LOW_MEMORY_BOUND: u64 = EvmMemoryLayout::HEAP_START + 0x2000;

mod hazards;

#[derive(Default)]
pub(super) struct HeapPrefixOffsets {
    arguments: FxHashMap<FunctionId, FxHashMap<ArgIdx, u64>>,
    returns: FxHashMap<(FunctionId, usize), u64>,
    projections: FxHashMap<FunctionId, FxHashMap<ValueId, (FunctionId, usize)>>,
}

impl HeapPrefixOffsets {
    pub(super) fn guard(&self, func_id: FunctionId, func: &Function) -> u64 {
        EvmCodegen::heap_prefix_guard(
            func,
            self.arguments.get(&func_id),
            &self.returns,
            self.projections.get(&func_id),
        )
    }
}

/// How far a pointer can lie before its heap object, or how far it certainly lies above it when
/// negative, so that steps compose in any order. A reach is exact only while one chain of constant
/// steps defines it: merging alternatives, rounding or a call boundary makes it an upper bound.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Reach {
    back: i128,
    exact: bool,
}

impl Reach {
    const fn exact(back: i128) -> Self {
        Self { back, exact: true }
    }

    const fn bound(back: i128) -> Self {
        Self { back, exact: false }
    }

    /// The reach of a value that is either of two alternatives.
    fn join(first: Option<Self>, second: Option<Self>) -> Option<Self> {
        match (first, second) {
            (Some(first), Some(second)) => {
                Some(if first == second { first } else { Self::bound(first.back.max(second.back)) })
            }
            (reach, None) | (None, reach) => reach,
        }
    }
}

#[derive(Default)]
struct HeapPrefixCache {
    /// Each derived value's reach, with the values still being derived that the derivation
    /// reached again. It holds while those are still being derived.
    offsets: FxHashMap<ValueId, (Option<Reach>, Box<[ValueId]>)>,
    /// The values still being derived that a cycle reached again.
    cuts: Vec<ValueId>,
    /// The derivations and cut list entries visited since the root started.
    steps: usize,
}

impl<'gcx> EvmCodegen<'gcx> {
    /// Packs compiler-owned scalar words after all bodies have emitted and dead spill stores
    /// have been removed. These words have no address arithmetic or escaping pointers: every
    /// access uses its own deferred binding. Keeping the binding ID preserves aliasing between
    /// callers and callees while unused signature and spill words disappear.
    ///
    /// Address-taken locals, multiword return buffers and recursive frames retain their layouts.
    /// The constructor's spill area lies outside its frame and keeps its layout.
    pub(in crate::backend::evm::codegen) fn pack_scalar_static_frames(&mut self, module: &Module) {
        if !(self.optimization.is_gas() || self.optimization.is_size()) {
            return;
        }
        let referenced = self.asm.referenced_deferred_constants().collect::<FxHashSet<_>>();
        self.static_frame_addr_consts.retain(|_, (id, _)| referenced.contains(id));
        let mut packed = DenseBitSet::new_empty(module.functions.len());
        for func_id in self.static_frame_functions.iter() {
            let func = &module.functions[func_id];
            if !self.recursive_frame_functions.contains(func_id)
                && func.internal_frame_size == 0
                && func.return_components().len() <= 1
                && !func
                    .instructions()
                    .any(|inst| matches!(func.inst(inst).kind, InstKind::InternalFrameAddr(_)))
            {
                packed.insert(func_id);
                self.packed_static_frame_sizes.insert(func_id, 0);
            }
        }
        let mut addresses =
            std::mem::take(&mut self.static_frame_addr_consts).into_iter().collect::<Vec<_>>();
        addresses.sort_unstable_by_key(|&(key, _)| key);
        for ((func_id, offset), constant) in addresses {
            let offset = if packed.contains(func_id) {
                let size = self.packed_static_frame_sizes.get_mut(&func_id).unwrap();
                let rank = *size;
                *size += EvmMemoryLayout::WORD_SIZE;
                rank
            } else {
                offset
            };
            // load/store frame[old_offset] -> load/store frame[packed_offset]
            self.static_frame_addr_consts.insert((func_id, offset), constant);
        }
        for &entry in &self.runtime_entry_funcs {
            let size = if let Some(slots) = self.external_spill_addr_consts.get_mut(&entry) {
                slots.retain(|(id, _)| referenced.contains(id));
                slots.len() as u64 * EvmMemoryLayout::WORD_SIZE
            } else {
                0
            };
            self.function_spill_sizes.insert(entry, size);
        }
    }

    /// Records a function entry when debug output is requested. `dispatched` tells that the
    /// dispatcher or the deployment code enters `func`, not a call.
    pub(in crate::backend::evm::codegen) fn mark_debug_function_invoke(
        &mut self,
        func: &Function,
        dispatched: bool,
    ) {
        if self.capture_debug_info
            && !func.declaration_span.is_dummy()
            && let Some(identifier) = func.debug_identifier
        {
            self.asm.mark_function_invoke(DebugFunction {
                identifier,
                declaration: func.declaration_span,
                dispatched,
            });
        }
    }

    /// Gives the entry label of the external function `func` the source location of its
    /// declaration when debug output is requested, as solc places the tag under the function
    /// (`ContractCompiler::appendFunctionSelector`).
    pub(in crate::backend::evm::codegen) fn mark_debug_external_entry_label(
        &mut self,
        label: Label,
        func: &Function,
    ) {
        if self.capture_debug_info
            && !func.declaration_span.is_dummy()
            && func.debug_identifier.is_some()
        {
            self.asm.set_label_origins(label, [func.declaration_span], 0);
        }
    }

    /// Gives `label`, which starts a block of a MIR function, the origin that MIR placed the
    /// block's label under: the statement a block opens, or the function for its entry (solc's
    /// `LocationSetter` scopes). A label with several origins keeps all of them.
    pub(in crate::backend::evm::codegen) fn mark_block_label_origin(
        &mut self,
        label: Label,
        origin: &InstructionMetadata,
    ) {
        if self.capture_debug_info && origin.source_spans().next().is_some() {
            self.asm.set_label_origins(label, origin.source_spans(), origin.modifier_depth());
        }
    }

    pub(in crate::backend::evm::codegen) fn mark_debug_function_exit(
        &mut self,
        func: &Function,
        exit: DebugFunctionExit,
    ) {
        if self.capture_debug_info
            && !func.declaration_span.is_dummy()
            && func.debug_identifier.is_some()
        {
            self.asm.mark_function_exit(exit);
        }
    }

    /// Returns the exact spill area recorded for `func_id` after emission.
    pub(in crate::backend::evm::codegen) fn function_spill_size(&self, func_id: FunctionId) -> u64 {
        self.function_spill_sizes.get(&func_id).copied().unwrap_or_else(|| {
            panic!("spill size for emitted function {func_id:?} was not recorded")
        })
    }

    /// Returns whether every explicit frame address belongs to the local region above the frame
    /// header and signature slots.
    ///
    /// Fixed frames omit the header, while stack-only arguments and returns may omit signature
    /// slots. Parsed MIR can address those regions directly, without identifying the aliased
    /// component, so codegen rejects such a function.
    pub(in crate::backend::evm::codegen) fn static_frame_offsets_are_local(
        func: &Function,
    ) -> bool {
        let Some(local_start) = func
            .params
            .len()
            .checked_add(func.return_components().len())
            .and_then(EvmMemoryLayout::internal_frame_prefix)
        else {
            return false;
        };

        let Some(local_end) = local_start.checked_add(func.internal_frame_size) else {
            return false;
        };

        func.instructions().all(|inst_id| match func.inst(inst_id).kind {
            InstKind::InternalFrameAddr(offset) => offset >= local_start && offset < local_end,
            _ => true,
        })
    }

    pub(in crate::backend::evm::codegen) fn emit_constructor_args_base(&mut self) {
        let id = self
            .constructor_args_base_const
            .expect("constructor argument base used outside constructor codegen");
        self.asm.emit_push_deferred(id);
    }

    pub(in crate::backend::evm::codegen) fn emit_constructor_args_end(&mut self) {
        let offset = self
            .constructor_args_offset
            .expect("constructor argument end used outside constructor codegen");
        // base = constructor_args_base
        // end = base + (codesize - constructor_args_offset)
        self.emit_constructor_args_base();
        self.emit_constructor_args_size(offset);
        self.asm.emit_op(op::ADD);
    }

    /// Pushes the size of the constructor's ABI argument blob, which runs from `offset` to the end
    /// of the code.
    pub(in crate::backend::evm::codegen) fn emit_constructor_args_size(
        &mut self,
        offset: ir::DataRef,
    ) {
        // push offset; codesize; sub
        self.asm.emit_push_data(offset);
        self.asm.emit_op(op::CODESIZE);
        self.asm.emit_op(op::SUB);
    }

    /// Pushes the heap floor: the initial free memory pointer of the code being emitted, above
    /// every static frame and spill slot that code can reach.
    ///
    /// A runtime function can serve several external entries, so it gets the highest of their
    /// initial pointers once frame placement fixes them. A constructor recomputes its own from
    /// the copied argument blob, whose words its parameters are read back from.
    pub(in crate::backend::evm::codegen) fn emit_heap_floor(&mut self, func_id: FunctionId) {
        if !self.in_constructor {
            // push floor
            let floor = self.asm.new_deferred_const();
            self.asm.emit_push_deferred(floor);
            self.fmp_floor_consts.push((func_id, floor));
            return;
        }
        if let Some(arg_offset) = self.constructor_args_offset {
            self.emit_constructor_args_size(arg_offset);
        }
        self.emit_constructor_heap_start();
    }

    /// Address of `offset` within the current function's frame: a fixed frame for internal
    /// functions and the constructor, the bottom of the heap for an external entry.
    pub(in crate::backend::evm::codegen) fn emit_own_frame_addr(&mut self, offset: u64) {
        match self.body {
            Body::Internal(func_id) | Body::Constructor(func_id) => {
                debug_assert!(self.static_frame_functions.contains(func_id));
                let addr = self.static_frame_addr(func_id, offset);
                self.asm.emit_push_deferred(addr);
            }
            Body::External => {
                self.asm.emit_push(U256::from(EvmMemoryLayout::HEAP_START + offset));
            }
        }
    }

    /// Removes the frame header that MIR frame offsets include but fixed frames omit.
    pub(in crate::backend::evm::codegen) fn compact_static_frame_offset(&self, offset: u64) -> u64 {
        offset
            .checked_sub(EvmMemoryLayout::INTERNAL_FRAME_HEADER_SIZE)
            .expect("static frame header is still referenced")
    }

    pub(in crate::backend::evm::codegen) fn static_frame_addr(
        &mut self,
        func_id: FunctionId,
        offset: u64,
    ) -> DeferredConst {
        let offset = self.compact_static_frame_offset(offset);
        if let Some((id, references)) = self.static_frame_addr_consts.get_mut(&(func_id, offset)) {
            *references += 1;
            return *id;
        }
        let id = self.asm.new_deferred_const();
        self.static_frame_addr_consts.insert((func_id, offset), (id, 1));
        id
    }

    /// Places the referenced fixed frames of constructor code one after another from `base`,
    /// resolves their addresses, and returns their end. Constructor code runs once, so its
    /// frames are not overlaid.
    pub(in crate::backend::evm::codegen) fn place_constructor_static_frames(
        &mut self,
        module: &Module,
        base: u64,
    ) -> u64 {
        let mut placed: Vec<FunctionId> =
            self.static_frame_addr_consts.keys().map(|&(func_id, _)| func_id).collect();
        placed.sort_unstable();
        placed.dedup();
        let mut bases = FxHashMap::default();
        let mut end = base;
        for func_id in placed {
            bases.insert(func_id, end);
            end = end
                .checked_add(self.emitted_frame_size(module, func_id))
                .expect("constructor static frame span overflow");
        }
        // frame[offset] -> absolute(frame_base + offset)
        for (&(func_id, offset), &(id, _)) in &self.static_frame_addr_consts {
            self.asm.set_deferred_const(id, U256::from(bases[&func_id] + offset));
        }
        self.static_frame_addr_consts.clear();
        end
    }

    /// Total emitted frame size of `func_id`, including its exact spill area.
    pub(in crate::backend::evm::codegen) fn emitted_frame_size(
        &self,
        module: &Module,
        func_id: FunctionId,
    ) -> u64 {
        if let Some(&size) = self.packed_static_frame_sizes.get(&func_id) {
            return size;
        }
        let func = &module.functions[func_id];
        ((func.params.len() + func.return_components().len()) as u64) * EvmMemoryLayout::WORD_SIZE
            + func.internal_frame_size
            + self.function_spill_size(func_id)
    }

    /// Places every referenced static frame and resolves the address and
    /// free-memory-pointer constants recorded during this pass.
    ///
    /// Placement is an overlay: `base(f) = region_start + depth(f)`, where
    /// `depth(f)` is the longest chain of static frames that can be live below
    /// an activation of `f`. Depth propagates along every call edge — a static
    /// caller contributes its frame size, while an external entry whose locals
    /// live below the region only forwards its depth. Recursive components
    /// occupy a disjoint suffix with one frame per function; their call edges
    /// are weight-zero because a nested activation reuses the same function
    /// frame after its caller saves the words it still needs on the EVM stack.
    /// Every remaining cycle is therefore weight-zero and the relaxation
    /// converges. Functions that can never be simultaneously live end up
    /// sharing addresses; that is the point of the overlay.
    ///
    /// The heap floor moves up to `region_end`: each entry's free-pointer
    /// constant accounts for its exact spill area and every accepted static
    /// allocation, plus the overlaid helper region when one is referenced.
    pub(in crate::backend::evm::codegen) fn resolve_static_frames(&mut self, module: &Module) {
        let low_memory_end = EvmMemoryLayout::HEAP_START;
        let runtime_entries = std::mem::take(&mut self.runtime_entry_funcs);
        assert!(
            runtime_entries.iter().all(|entry| self.runtime_entry_reachability.contains_key(entry)),
            "runtime entry reachability must be recorded before frame placement"
        );
        // The functions each entry runs before control passes to another entry. The dispatcher's
        // tail calls into the external functions never return, so the routes it dispatches to do
        // not count.
        let own_reach = runtime_entries
            .iter()
            .map(|&entry| (entry, Self::entry_own_reach(module, entry, &runtime_entries)))
            .collect::<FxHashMap<_, _>>();
        // Longest live-chain depth below each function, over all call edges.
        // Only emitted callers count: an unemitted function (an internal
        // `.body` clone nobody calls, unreachable dead code) stacks no real
        // frame below its callees. The dispatch entry has no function label,
        // but it is emitted and owns its spill and constant-memory region.
        let mut emitted_callers = DenseBitSet::new_empty(module.functions.len());
        for &func_id in self.function_labels.keys() {
            emitted_callers.insert(func_id);
        }
        for &func_id in &runtime_entries {
            emitted_callers.insert(func_id);
        }
        let mut edges = Vec::new();
        for func_id in emitted_callers.iter() {
            let func = &module.functions[func_id];
            for inst_id in func.instructions() {
                if let InstKind::ICall { function: Callee::Function(function), .. } =
                    func.inst(inst_id).kind
                {
                    edges.push((func_id, function));
                }
            }
            for block in func.blocks.iter() {
                // An entry's tail call into another entry never returns and entries take no
                // arguments in the lowered phase, so nothing the caller placed reaches the
                // callee: its helpers start above its own spill area.
                if let Some(Terminator::TailCall { function, .. }) = &block.terminator
                    && !(runtime_entries.contains(&func_id) && runtime_entries.contains(function))
                {
                    edges.push((func_id, *function));
                }
            }
        }
        let mut depth: FxHashMap<FunctionId, u64> = FxHashMap::default();
        let mut depth_converged = false;
        for _ in 0..=module.functions.len() {
            let mut changed = false;
            for &(caller, callee) in &edges {
                let mut contribution = depth.get(&caller).copied().unwrap_or(0);
                if self.static_frame_functions.contains(caller)
                    && !self.recursive_frame_functions.contains(caller)
                {
                    contribution = contribution
                        .checked_add(self.emitted_frame_size(module, caller))
                        .expect("static frame depth overflow");
                }
                if contribution > depth.get(&callee).copied().unwrap_or(0) {
                    depth.insert(callee, contribution);
                    changed = true;
                }
            }
            if !changed {
                depth_converged = true;
                break;
            }
        }
        assert!(depth_converged, "static frame depth did not reach a fixed point");

        let placed: FxHashSet<FunctionId> =
            self.static_frame_addr_consts.keys().map(|&(func_id, _)| func_id).collect();
        let mut recursive_placed: Vec<_> = placed
            .iter()
            .copied()
            .filter(|&func_id| self.recursive_frame_functions.contains(func_id))
            .collect();
        recursive_placed.sort_unstable();
        let recursive_span = recursive_placed
            .iter()
            .map(|&func_id| self.emitted_frame_size(module, func_id))
            .sum::<u64>();
        let mut frame_relative = FxHashMap::default();
        let mut static_span = 0;
        for &func_id in &placed {
            let frame_size = self.emitted_frame_size(module, func_id);
            assert!(
                self.static_frame_addr_consts
                    .keys()
                    .filter(|&&(referenced, _)| referenced == func_id)
                    .all(|&(_, offset)| offset
                        .checked_add(EvmMemoryLayout::WORD_SIZE)
                        .is_some_and(|end| end <= frame_size)),
                "static frame reference exceeds emitted frame size for `{}`",
                module.functions[func_id].name
            );
            if self.recursive_frame_functions.contains(func_id) {
                continue;
            }
            let relative = *frame_relative
                .entry(func_id)
                .or_insert_with(|| depth.get(&func_id).copied().unwrap_or(0));
            let end = relative.checked_add(frame_size).expect("static frame span overflow");
            static_span = static_span.max(end);
        }
        // ordinary static frames: [region_start, ordinary_end)
        // recursive scratch frames: [ordinary_end, static_end)
        //
        // Keeping the scratch suffix after ordinary helpers prevents a large
        // recursive function from raising shared helper addresses. An entry
        // reserves the suffix only when its reachability set includes that
        // recursive function.
        for func_id in recursive_placed {
            frame_relative.insert(func_id, static_span);
            static_span = static_span
                .checked_add(self.emitted_frame_size(module, func_id))
                .expect("recursive static frame span overflow");
        }

        let reachable_static_spans: FxHashMap<FunctionId, u64> = self
            .runtime_entry_reachability
            .iter()
            .map(|(&entry, reachable)| {
                let span = placed
                    .iter()
                    .copied()
                    .filter(|&func_id| reachable.contains(func_id))
                    .map(|func_id| {
                        frame_relative[&func_id]
                            .checked_add(self.emitted_frame_size(module, func_id))
                            .expect("reachable static frame span overflow")
                    })
                    .max()
                    .unwrap_or(0);
                (entry, span)
            })
            .collect();
        let heap_prefix_guards = module
            .functions
            .iter_enumerated()
            .map(|(func_id, func)| self.heap_prefix.guard(func_id, func))
            .collect::<IndexVec<FunctionId, _>>();
        let reachable_heap_prefix_guards: FxHashMap<FunctionId, u64> = self
            .runtime_entry_reachability
            .iter()
            .map(|(&entry, reachable)| {
                let guard =
                    reachable.iter().map(|func_id| heap_prefix_guards[func_id]).max().unwrap_or(0);
                (entry, guard)
            })
            .collect();
        let entry_bases = self.entry_spill_bases(
            module,
            &runtime_entries,
            &reachable_static_spans,
            &reachable_heap_prefix_guards,
        );
        let mut entry_ends: FxHashMap<FunctionId, u64> = runtime_entries
            .iter()
            .copied()
            .map(|func_id| {
                let end = entry_bases[&func_id]
                    .checked_add(self.function_spill_size(func_id))
                    .expect("runtime entry spill area overflow");
                (func_id, end)
            })
            .collect();
        let region_start = entry_ends.values().copied().max().unwrap_or(0).max(low_memory_end);
        let gcx = self.gcx;
        let free_memory_floor = |entry: FunctionId,
                                 entry_ends: &FxHashMap<FunctionId, u64>,
                                 region_start: u64| {
            let mut floor = entry_ends.get(&entry).copied().unwrap_or(low_memory_end);
            if let Some(&span) = reachable_static_spans.get(&entry)
                && span != 0
            {
                floor = floor
                    .max(region_start.checked_add(span).expect("runtime static frame overflow"));
            }
            if let Some(&guard) = reachable_heap_prefix_guards.get(&entry) {
                floor = floor.checked_add(guard).unwrap_or_else(|| {
                    gcx.dcx().emit_err(
                        module.functions[entry].name_span,
                        "runtime heap prefix exceeds the addressable memory range",
                    );
                    floor
                });
            }
            floor.max(low_memory_end)
        };

        // Keep shared frames fixed so one entry's local allocations cannot raise another
        // entry's heap floor. Place locals before spills if that preserves their PUSH widths,
        // then after spills if they fit below shared frames, otherwise after reachable frames.
        // Entries overlay because only one runtime entry executes per call.
        let mut static_alloc_sizes: FxHashMap<FunctionId, u64> = FxHashMap::default();
        let mut post_spill_entries = FxHashSet::default();
        let mut heap_alloc_ends = FxHashMap::<FunctionId, u64>::default();
        for func_id in runtime_entries {
            let Some(allocations) = self.pending_static_allocs.remove(&func_id) else { continue };
            let guard = reachable_heap_prefix_guards.get(&func_id).copied().unwrap_or(0);
            if guard != 0 {
                // alloc = mload(FMP_SLOT)
                // mstore(FMP_SLOT, alloc + size)
                // Backward heap consumers may observe adjacency to the preceding allocation.
                for (alloc, size) in allocations {
                    self.asm.set_deferred_alloc_dynamic(alloc, U256::from(size));
                }
                continue;
            }
            for (alloc, size) in allocations {
                let current_static_size = static_alloc_sizes.get(&func_id).copied().unwrap_or(0);
                let proposed_static_size = current_static_size
                    .checked_add(size)
                    .expect("runtime static allocation size overflow");
                let current_end = entry_ends[&func_id];
                let proposed_end =
                    current_end.checked_add(size).expect("runtime static allocation overflow");
                let prefix_fits = !heap_alloc_ends.contains_key(&func_id)
                    && (placed.is_empty() || proposed_end <= region_start);
                let spills_width_neutral =
                    self.external_spill_addr_consts.get(&func_id).is_none_or(|spills| {
                        let base = entry_bases[&func_id];
                        preserves_push_width(spills.iter().enumerate().map(
                            |(rank, &(_, references))| {
                                let offset = rank as u64 * WORD_BYTES as u64;
                                RelayoutAddress {
                                    before: base + current_static_size + offset,
                                    after: base + proposed_static_size + offset,
                                    references,
                                }
                            },
                        ))
                    });

                if prefix_fits && spills_width_neutral && !post_spill_entries.contains(&func_id) {
                    let static_address = entry_bases[&func_id] + current_static_size;
                    self.asm.set_deferred_alloc_static(alloc, U256::from(static_address));
                    entry_ends.insert(func_id, proposed_end);
                    static_alloc_sizes.insert(func_id, proposed_static_size);
                } else if prefix_fits {
                    // If inserting before spills would widen one of their
                    // pushes, append after the exact spill area instead. Once
                    // an entry uses this suffix, later allocations must stay
                    // there so already-emitted static addresses never move.
                    self.asm.set_deferred_alloc_static(alloc, U256::from(current_end));
                    entry_ends.insert(func_id, proposed_end);
                    post_spill_entries.insert(func_id);
                } else {
                    // alloc = max(reachable_frame_end, previous_local_end)
                    // fmp = alloc + size
                    let address = heap_alloc_ends
                        .get(&func_id)
                        .copied()
                        .unwrap_or_else(|| free_memory_floor(func_id, &entry_ends, region_start));
                    self.asm.set_deferred_alloc_static(alloc, U256::from(address));
                    heap_alloc_ends.insert(func_id, address + size);
                }
            }
        }

        // A retained candidate should always belong to an emitted external
        // entry. Lower defensively to the dynamic form if an unusual pipeline
        // shape leaves one behind.
        for (_, allocations) in self.pending_static_allocs.drain() {
            for (alloc, size) in allocations {
                self.asm.set_deferred_alloc_dynamic(alloc, U256::from(size));
            }
        }

        let mut spill_ends = FxHashMap::default();
        for (func_id, spills) in self.external_spill_addr_consts.drain() {
            let base =
                entry_bases[&func_id] + static_alloc_sizes.get(&func_id).copied().unwrap_or(0);
            if self.capture_mir && !spills.is_empty() {
                spill_ends.insert(func_id, base + spills.len() as u64 * WORD_BYTES as u64);
            }
            for (rank, (id, _)) in spills.into_iter().enumerate() {
                self.asm.set_deferred_const(id, U256::from(base + rank as u64 * WORD_BYTES as u64));
            }
        }

        let max_entry_end = entry_ends.values().copied().max().unwrap_or(0);
        let region_start = max_entry_end.max(low_memory_end);
        let mut frame_bases = placed
            .iter()
            .map(|&func| (func, region_start + frame_relative[&func]))
            .collect::<FxHashMap<_, _>>();
        // Refine the global region after allocation placement. An unrelated entry's high
        // spill or assembly-memory bound should not raise every helper's addresses. Relax
        // absolute ends from each actual entry; shared callees must satisfy every caller.
        // Recursive scratch frames retain the established disjoint-prefix convention.
        if recursive_span == 0 {
            // frame_base(callee) >= frame_base(caller) + frame_size(caller)
            // frame_base(first_helper) >= entry_end
            let mut bounds = entry_ends.clone();
            let mut converged = false;
            for _ in 0..=module.functions.len() {
                let mut changed = false;
                for &(caller, callee) in &edges {
                    // A missing propagated caller bound retains its conservative
                    // global placement. This can only occur for an unusual
                    // emitted-but-unreachable shape; skipping the edge could
                    // otherwise lower its callee into caller-owned memory.
                    let base = bounds.get(&caller).copied().unwrap_or_else(|| {
                        region_start
                            .checked_add(depth.get(&caller).copied().unwrap_or(0))
                            .expect("static frame caller bound overflow")
                    });
                    let frame_size = if self.static_frame_functions.contains(caller)
                        && !self.recursive_frame_functions.contains(caller)
                    {
                        self.emitted_frame_size(module, caller)
                    } else {
                        0
                    };
                    let end = base
                        .max(low_memory_end)
                        .checked_add(frame_size)
                        .expect("static frame bound overflow");
                    if end > bounds.get(&callee).copied().unwrap_or(0) {
                        bounds.insert(callee, end);
                        changed = true;
                    }
                }
                if !changed {
                    converged = true;
                    break;
                }
            }
            assert!(converged, "static frame bounds did not reach a fixed point");
            if placed
                .iter()
                .all(|func| bounds.get(func).is_none_or(|base| *base <= frame_bases[func]))
            {
                for (&func, base) in &mut frame_bases {
                    if let Some(&bound) = bounds.get(&func) {
                        *base = bound.max(low_memory_end);
                    }
                }
            }

            // caller frame -> callee frame
            // [caller_base, caller_base + caller_size) <= callee_base
            for &(caller, callee) in &edges {
                let Some(&callee_base) = frame_bases.get(&callee) else { continue };
                let caller_base = entry_ends
                    .get(&caller)
                    .or_else(|| frame_bases.get(&caller))
                    .or_else(|| bounds.get(&caller))
                    .copied()
                    .unwrap_or_else(|| {
                        region_start
                            .checked_add(depth.get(&caller).copied().unwrap_or(0))
                            .expect("static frame caller base overflow")
                    });
                let caller_size = if self.static_frame_functions.contains(caller)
                    && !self.recursive_frame_functions.contains(caller)
                {
                    self.emitted_frame_size(module, caller)
                } else {
                    0
                };
                let required = caller_base
                    .max(low_memory_end)
                    .checked_add(caller_size)
                    .expect("static frame edge bound overflow");
                assert!(
                    required <= callee_base,
                    "static frame for `{}` at {:#x} overlaps emitted caller `{}` ending at {:#x}",
                    module.functions[callee].name,
                    callee_base,
                    module.functions[caller].name,
                    required
                );
            }
        }
        // frame[offset] -> absolute(frame_base + offset)
        for (&(func_id, offset), &(id, _)) in &self.static_frame_addr_consts {
            self.asm.set_deferred_const(id, U256::from(frame_bases[&func_id] + offset));
        }
        let reachable_frames_end = |entry| {
            self.runtime_entry_reachability
                .get(&entry)
                .into_iter()
                .flat_map(|reachable| reachable.iter())
                .filter_map(|func| {
                    frame_bases.get(&func).map(|base| base + self.emitted_frame_size(module, func))
                })
                .max()
        };
        let entry_frame_ends = if self.capture_mir {
            entry_ends
                .keys()
                .filter_map(|&entry| {
                    let end = reachable_frames_end(entry).max(spill_ends.get(&entry).copied());
                    Some((entry, end?))
                })
                .collect()
        } else {
            FxHashMap::default()
        };
        // Every entry has a floor, whether or not it initializes the pointer: a fresh read in a
        // function it reaches takes the floor in place of the slot.
        let mut free_memory_floors: FxHashMap<FunctionId, u64> = self
            .runtime_entry_reachability
            .keys()
            .copied()
            .map(|entry| {
                let static_end = reachable_frames_end(entry).unwrap_or(low_memory_end);
                let floor = entry_ends
                    .get(&entry)
                    .copied()
                    .unwrap_or(low_memory_end)
                    .max(static_end)
                    .checked_add(reachable_heap_prefix_guards.get(&entry).copied().unwrap_or(0))
                    .expect("runtime heap prefix overflow");
                let floor = floor
                    .max(low_memory_end)
                    .max(heap_alloc_ends.get(&entry).copied().unwrap_or(0));
                if floor > EvmMemoryLayout::MAX_HEAP_FLOOR {
                    gcx.dcx().emit_err(
                        module.functions[entry].name_span,
                        "runtime heap prefix exceeds the addressable memory range",
                    );
                }
                (entry, floor)
            })
            .collect();
        // The entries that run a function with a heap floor share one initial pointer, the highest
        // of their floors, so that a read of the slot and a read of the floor in that function
        // return the same word. Entries linked through several such functions merge.
        let mut merged = true;
        while merged {
            merged = false;
            for &(func_id, _) in &self.fmp_floor_consts {
                let entries = free_memory_floors
                    .keys()
                    .copied()
                    .filter(|entry| {
                        own_reach.get(entry).is_some_and(|reach| reach.contains(func_id))
                    })
                    .collect::<Vec<_>>();
                let Some(floor) = entries.iter().map(|entry| free_memory_floors[entry]).max()
                else {
                    continue;
                };
                for entry in entries {
                    merged |= free_memory_floors.insert(entry, floor) != Some(floor);
                }
            }
        }
        self.entry_frame_ends = entry_frame_ends;
        for (entry, id) in self.runtime_free_memory_consts.drain() {
            let floor = free_memory_floors[&entry];
            self.asm.set_deferred_const(id, U256::from(floor));
        }
        // A heap floor is the highest initial pointer of the entries that run its function before
        // control passes to another entry; one that no entry runs never executes.
        for (func_id, id) in std::mem::take(&mut self.fmp_floor_consts) {
            if self.capture_mir {
                self.heap_floor_sites.insert(func_id, id);
            }
            let floor = free_memory_floors
                .iter()
                .filter(|&(entry, _)| {
                    own_reach.get(entry).is_some_and(|reach| reach.contains(func_id))
                })
                .map(|(_, &floor)| floor)
                .max()
                .unwrap_or(low_memory_end);
            self.asm.set_deferred_const(id, U256::from(floor));
        }
        self.runtime_entry_reachability.clear();
    }

    /// Returns the functions `entry` runs before control passes to another runtime entry: its
    /// calls, and its tail calls into functions that are not entries.
    fn entry_own_reach(
        module: &Module,
        entry: FunctionId,
        entries: &[FunctionId],
    ) -> DenseBitSet<FunctionId> {
        let mut reach = DenseBitSet::new_empty(module.functions.len());
        let mut pending = vec![entry];
        while let Some(func_id) = pending.pop() {
            if !reach.insert(func_id) {
                continue;
            }
            let func = &module.functions[func_id];
            for inst_id in func.instructions() {
                if let InstKind::ICall { function: Callee::Function(callee), .. } =
                    func.inst(inst_id).kind
                {
                    pending.push(callee);
                }
            }
            for block in &func.blocks {
                if let Some(Terminator::TailCall { function, .. }) = &block.terminator
                    && !entries.contains(function)
                {
                    pending.push(*function);
                }
            }
        }
        reach
    }

    /// Places each entry's spill area above the compiler's frame and above every fixed memory
    /// range the code it runs names that the area, its static allocations, and the frames it
    /// reaches would otherwise cover.
    ///
    /// Hand-written assembly may own low memory through constant addresses, such as the
    /// ERC-6551 registry's proxy initcode at `[0x55, 0x10c)`, which it reads back after other
    /// code ran. A spill slot there would end up in the image, and a reload would read a byte of
    /// it. The local region of a function the entry runs, `HEAP_START` up to its
    /// `internal_frame_size`, is such a range when the function names it at absolute addresses,
    /// as the `.body` copy of an entry does with its promoted storage words. The entry's base,
    /// and so its heap, starts above it. An entry's region ends at the higher of its spill area
    /// with its allocations and the frames it reaches above the highest end of all entries,
    /// followed by its allocations that do not fit below them, plus its heap prefix guard. A range
    /// that starts below that end and ends above the entry's base moves the base to the range's
    /// end, which moves the end, until no range intersects: a range beyond the final region costs
    /// nothing.
    fn entry_spill_bases(
        &self,
        module: &Module,
        entries: &[FunctionId],
        static_spans: &FxHashMap<FunctionId, u64>,
        prefix_guards: &FxHashMap<FunctionId, u64>,
    ) -> FxHashMap<FunctionId, u64> {
        let allocations = entries
            .iter()
            .map(|&entry| {
                let size = self
                    .pending_static_allocs
                    .get(&entry)
                    .map_or(0, |allocations| allocations.iter().map(|&(_, size)| size).sum());
                (entry, size)
            })
            .collect::<FxHashMap<_, _>>();
        let sizes = entries
            .iter()
            .map(|&entry| {
                (entry, self.function_spill_size(entry).saturating_add(allocations[&entry]))
            })
            .collect::<FxHashMap<_, _>>();
        let mut function_ranges = index_vec![None; module.functions.len()];
        let mut owns_low_memory = index_vec![None; module.functions.len()];
        let mut address_inputs = None;
        let mut local_ends = FxHashMap::default();
        let ranges = entries
            .iter()
            .map(|&entry| {
                let mut ranges = Vec::new();
                for func_id in self.runtime_entry_reachability[&entry].iter() {
                    ranges.extend_from_slice(function_ranges[func_id].get_or_insert_with(|| {
                        Self::constant_memory_ranges(&module.functions[func_id])
                    }));
                }
                // An entry that runs code writing memory at an address calldata computes owns
                // the low memory it names until control passes to another entry. The
                // dispatcher's tail calls into the external functions never return, so the
                // routes it dispatches to do not count. Only what the compiler places for the
                // entry has to stay clear of that memory: its spill area, static allocations and
                // frames. An entry that places none of them keeps its base, so it neither raises
                // the region that every other entry's frames start at nor moves its own heap
                // above that memory.
                let own_reach = Self::entry_own_reach(module, entry, entries);
                // A function the entry runs that writes its own local region at absolute
                // addresses, as the `.body` copy of an entry does, shares that region with the
                // heap the entry places there.
                let local_end = own_reach
                    .iter()
                    .filter_map(|func_id| module.functions[func_id].absolute_local_end())
                    .max();
                local_ends.insert(entry, local_end);
                if (sizes[&entry] != 0 || static_spans[&entry] != 0)
                    && own_reach.iter().any(|func_id| {
                        *owns_low_memory[func_id].get_or_insert_with(|| {
                            Self::writes_calldata_addressed_memory(
                                module,
                                func_id,
                                &mut address_inputs,
                            )
                        })
                    })
                {
                    ranges.push((EvmMemoryLayout::HEAP_START, LOW_MEMORY_BOUND));
                }
                (entry, ranges)
            })
            .collect::<FxHashMap<_, _>>();
        let mut bases = entries
            .iter()
            .map(|&entry| {
                let func = &module.functions[entry];
                let base = EvmMemoryLayout::HEAP_START
                    + func.internal_frame_size.max(func.external_static_return_size);
                (entry, base.max(local_ends[&entry].unwrap_or(0)))
            })
            .collect::<FxHashMap<_, _>>();
        loop {
            let ends = bases
                .iter()
                .map(|(&entry, &base)| (entry, base.saturating_add(sizes[&entry])))
                .collect::<FxHashMap<_, _>>();
            let region_start =
                ends.values().copied().max().unwrap_or(0).max(EvmMemoryLayout::HEAP_START);
            let mut changed = false;
            for &entry in entries {
                let base = bases[&entry];
                let frames = static_spans[&entry];
                let mut end = ends[&entry];
                if frames != 0 {
                    // Allocations that do not fit below the frames follow them.
                    end = end.max(
                        region_start.saturating_add(frames).saturating_add(allocations[&entry]),
                    );
                }
                end = end.saturating_add(prefix_guards.get(&entry).copied().unwrap_or(0));
                // A range that ends above half of `MAX_HEAP_FLOOR` runs out of gas when executed,
                // since memory that large costs more than a transaction has, so it leaves the
                // base, and with it the heap floor, where it is.
                if let Some(raised) = ranges[&entry]
                    .iter()
                    .filter(|&&(start, range_end)| {
                        start < end
                            && range_end > base
                            && range_end <= EvmMemoryLayout::MAX_HEAP_FLOOR / 2
                    })
                    .map(|&(_, range_end)| range_end)
                    .max()
                {
                    bases.insert(
                        entry,
                        raised
                            .checked_next_multiple_of(EvmMemoryLayout::WORD_SIZE)
                            .unwrap_or(u64::MAX),
                    );
                    changed = true;
                }
            }
            if !changed {
                return bases;
            }
        }
    }

    /// Returns the working-memory prefix a hand-written heap image needs.
    ///
    /// Static frames end where the runtime heap begins. Assembly may use words
    /// immediately before an object through any memory read or write. Reserve
    /// the largest constant backward offset so those words cannot overlap the
    /// highest static-frame spill slots. Constant offsets use EVM modular arithmetic, so
    /// adding a negative constant reserves the same prefix as subtracting its magnitude.
    ///
    /// Under solc the first heap object starts at [`EvmMemoryLayout::HEAP_START`], so a program
    /// can rely only on a step back of at most that many bytes: it lands in the reserved low words,
    /// where we keep frames. A longer step lands in an earlier heap object, which has the same
    /// relative layout in both compilers, or wraps and runs out of gas under solc. An access
    /// whose net step back is longer than that reserves nothing, so the reservation never exceeds
    /// that size. Steps compose before the access is judged: a long step that a later forward step
    /// shortens still counts. Where the net step is only an upper bound, as for a merge of
    /// alternatives or a rounded pointer, a bound beyond that size reserves that size, since an
    /// alternative may stay within it.
    fn heap_prefix_guard(
        func: &Function,
        argument_offsets: Option<&FxHashMap<ArgIdx, u64>>,
        returned_offsets: &FxHashMap<(FunctionId, usize), u64>,
        projections: Option<&FxHashMap<ValueId, (FunctionId, usize)>>,
    ) -> u64 {
        let mut guard = 0;
        func.for_each_memory_range(|offset, size| {
            if size == Some(0) {
                return;
            }
            let mut visiting = DenseBitSet::new_empty(func.num_values());
            let mut memo = HeapPrefixCache::default();
            if let Some(reach) = Self::heap_prefix_reach(
                func,
                offset,
                argument_offsets,
                returned_offsets,
                projections,
                &mut visiting,
                &mut memo,
            ) {
                // An exact step back beyond the heap start reserves nothing, and one that only
                // bounds the reach, as a merge of alternatives does, reserves the heap start.
                let heap_start = i128::from(EvmMemoryLayout::HEAP_START);
                let back = reach.back.max(0);
                guard = guard.max(if back <= heap_start {
                    back as u64
                } else if reach.exact {
                    0
                } else {
                    EvmMemoryLayout::HEAP_START
                });
            }
        });
        // The padding of a word-aligned prefix keeps it within the heap start.
        guard.next_multiple_of(EvmMemoryLayout::WORD_SIZE)
    }

    /// Visits the loads of a multi-word call's extra results that follow the call before any
    /// clobber, including a partial tuple.
    fn visit_call_result_projections(
        func: &Function,
        block: BlockId,
        call_idx: usize,
        arity: usize,
        mut visit: impl FnMut(usize, ValueId),
    ) -> Option<()> {
        let tail = func.blocks[block].instructions.get(call_idx + 1..)?;

        // The first effectful instruction after the call must be the buffer
        // pointer read; nothing may intervene that could publish or clobber.
        let mut base = None;
        for (offset, &inst_id) in tail.iter().enumerate() {
            let inst = func.inst(inst_id);
            if let InstKind::Load(addr, PtrLocation::Memory) = inst.kind
                && func.value_u64(addr) == Some(EvmMemoryLayout::MULTI_RETURN_BUFFER_PTR_SLOT)
            {
                base = Some((offset, inst_id));
                break;
            }
            if inst.kind.effect_kind() != EffectKind::Pure {
                return None;
            }
        }
        let (base_offset, base_inst) = base?;
        let base_value = func.inst_result_value(base_inst)?;

        let mut addresses = FxHashMap::default();
        let mut extras = vec![None; arity - 1];
        for &inst_id in &tail[base_offset + 1..] {
            let inst = func.inst(inst_id);
            match &inst.kind {
                InstKind::Add(base, imm) if *base == base_value => {
                    let index = func
                        .value_u64(*imm)
                        .filter(|offset| offset % EvmMemoryLayout::WORD_SIZE == 0)
                        .map(|offset| (offset / EvmMemoryLayout::WORD_SIZE) as usize)?;
                    let address = func.inst_result_value(inst_id)?;
                    if !(1..arity).contains(&index) || addresses.insert(address, index).is_some() {
                        return None;
                    }
                }
                InstKind::Load(addr, PtrLocation::Memory) if addresses.contains_key(addr) => {
                    let result = func.inst_result_value(inst_id)?;
                    visit(addresses[addr], result);
                    if extras[addresses[addr] - 1].replace(result).is_some() {
                        return None;
                    }
                    if extras.iter().all(Option::is_some) {
                        break;
                    }
                }
                kind if kind.effect_kind().is_read_only() => {}
                _ => return None,
            }
        }
        Some(())
    }

    /// Propagates known heap offsets through actual arguments and helper returns.
    /// Scalar parameters acquire heap provenance only from a caller. Forward and
    /// backward propagation each need at most one round per nonrecursive call edge.
    pub(in crate::backend::evm::codegen) fn heap_prefix_offsets(
        module: &Module,
    ) -> HeapPrefixOffsets {
        let mut offsets = HeapPrefixOffsets::default();
        for (func_id, func) in module.functions.iter_enumerated() {
            for (block_id, block) in func.blocks.iter_enumerated() {
                for (index, &inst_id) in block.instructions.iter().enumerate() {
                    if let InstKind::ICall { function: Callee::Function(callee), .. } =
                        func.inst(inst_id).kind
                        && module.functions[callee].return_components().len() > 1
                    {
                        Self::visit_call_result_projections(
                            func,
                            block_id,
                            index,
                            module.functions[callee].return_components().len(),
                            |component, value| {
                                offsets
                                    .projections
                                    .entry(func_id)
                                    .or_default()
                                    .insert(value, (callee, component));
                            },
                        );
                    }
                }
            }
        }
        let HeapPrefixOffsets { arguments, returns, projections } = &mut offsets;
        let calls = module
            .functions
            .iter()
            .map(|func| {
                let tail_calls = func.blocks.iter().filter_map(|block| {
                    if let Some(Terminator::TailCall { function, args }) = &block.terminator {
                        Some((*function, &args[..]))
                    } else {
                        None
                    }
                });
                func.instructions()
                    .filter_map(|inst_id| {
                        if let InstKind::ICall { function: Callee::Function(function), args } =
                            &func.inst(inst_id).kind
                        {
                            Some((*function, &args[..]))
                        } else {
                            None
                        }
                    })
                    .chain(tail_calls)
                    .collect::<Vec<_>>()
            })
            .collect::<IndexVec<FunctionId, _>>();
        let mut callers = index_vec![Vec::new(); module.functions.len()];
        for (func_id, edges) in calls.iter_enumerated() {
            for &(callee, _) in edges {
                callers[callee].push(func_id);
            }
        }
        // A function reads only its own argument facts and its callees' return facts, so a
        // function whose inputs are unchanged since its last visit would store nothing new.
        let mut dirty = DenseBitSet::new_filled(module.functions.len());
        for _ in 0..=module.functions.len() * 2 {
            if dirty.is_empty() {
                break;
            }
            for (func_id, func) in module.functions.iter_enumerated() {
                if !dirty.remove(func_id) {
                    continue;
                }
                let mut visiting = DenseBitSet::new_empty(func.num_values());
                let mut memo = HeapPrefixCache::default();
                let mut derive = |value| {
                    Self::heap_prefix_offset(
                        func,
                        value,
                        arguments.get(&func_id),
                        returns,
                        projections.get(&func_id),
                        &mut visiting,
                        &mut memo,
                    )
                };
                let mut incoming = Vec::new();
                for &(callee, args) in &calls[func_id] {
                    for (index, &value) in args.iter().enumerate() {
                        if let Some(offset) = derive(value) {
                            incoming.push((callee, ArgIdx::new(index), offset));
                        }
                    }
                }
                let mut returned = Vec::new();
                for block in &func.blocks {
                    match &block.terminator {
                        Some(Terminator::Return { values }) => {
                            for (component, &value) in values.iter().enumerate() {
                                if let Some(offset) = derive(value) {
                                    returned.push((component, offset));
                                }
                            }
                        }
                        Some(Terminator::TailCall { function, .. }) => {
                            for component in 0..func.return_components().len() {
                                if let Some(&offset) = returns.get(&(*function, component)) {
                                    returned.push((component, offset));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for (callee, index, offset) in incoming {
                    let stored =
                        arguments.entry(callee).or_default().entry(index).or_insert_with(|| {
                            dirty.insert(callee);
                            offset
                        });
                    if offset > *stored {
                        *stored = offset;
                        dirty.insert(callee);
                    }
                }
                let mut returns_grew = false;
                for (component, offset) in returned {
                    let stored = returns.entry((func_id, component)).or_insert_with(|| {
                        returns_grew = true;
                        offset
                    });
                    if offset > *stored {
                        *stored = offset;
                        returns_grew = true;
                    }
                }
                if returns_grew {
                    for &caller in &callers[func_id] {
                        dirty.insert(caller);
                    }
                }
            }
        }
        offsets
    }

    /// Evaluates short constant expressions even when optimization is disabled.
    fn heap_prefix_constant(func: &Function, value: ValueId, depth: usize) -> Option<U256> {
        if let Some(value) = func.value_u256(value) {
            return Some(value);
        }
        if depth == 8 {
            return None;
        }
        let Value::Inst(inst_id) = func.value(value) else { return None };
        eval_inst(&func.inst(*inst_id).kind, |operand| {
            Self::heap_prefix_constant(func, operand, depth + 1).ok_or(())
        })
        .ok()
        .flatten()
    }

    /// Recognizes constant division followed by multiplication by the same factor.
    /// Shifts are the power-of-two forms of these unsigned operations.
    fn heap_prefix_alignment(func: &Function, value: ValueId) -> Option<(ValueId, u64)> {
        let constant = |value| u256_to_u64(Self::heap_prefix_constant(func, value, 0)?);
        let (quotient, factor) = match func.value_inst_kind(value)? {
            InstKind::Shl(shift, value) => {
                (*value, 1_u64.checked_shl(constant(*shift)?.try_into().ok()?)?)
            }
            InstKind::Mul(first, second) => {
                if let Some(factor) = constant(*second) {
                    (*first, factor)
                } else {
                    (*second, constant(*first)?)
                }
            }
            _ => return None,
        };
        let (base, divisor) = match func.value_inst_kind(quotient)? {
            InstKind::Shr(shift, value) => {
                (*value, 1_u64.checked_shl(constant(*shift)?.try_into().ok()?)?)
            }
            InstKind::Div(value, divisor) => (*value, constant(*divisor)?),
            _ => return None,
        };
        (factor == divisor && factor != 0).then(|| (base, factor - 1))
    }

    /// Returns how far `value` can point before its underlying heap object, never below zero.
    fn heap_prefix_offset(
        func: &Function,
        value: ValueId,
        argument_offsets: Option<&FxHashMap<ArgIdx, u64>>,
        returned_offsets: &FxHashMap<(FunctionId, usize), u64>,
        projections: Option<&FxHashMap<ValueId, (FunctionId, usize)>>,
        visiting: &mut DenseBitSet<ValueId>,
        memo: &mut HeapPrefixCache,
    ) -> Option<u64> {
        memo.offsets.clear();
        memo.steps = 0;
        let reach = Self::heap_prefix_reach(
            func,
            value,
            argument_offsets,
            returned_offsets,
            projections,
            visiting,
            memo,
        )?;
        Some(reach.back.clamp(0, i128::from(u64::MAX)) as u64)
    }

    /// Returns the [`Reach`] of `value`.
    fn heap_prefix_reach(
        func: &Function,
        value: ValueId,
        argument_offsets: Option<&FxHashMap<ArgIdx, u64>>,
        returned_offsets: &FxHashMap<(FunctionId, usize), u64>,
        projections: Option<&FxHashMap<ValueId, (FunctionId, usize)>>,
        visiting: &mut DenseBitSet<ValueId>,
        memo: &mut HeapPrefixCache,
    ) -> Option<Reach> {
        // A value derives again on each path that reaches it after a cut it depends on has
        // finished, which can repeat exponentially often, so a root that visits more than a few
        // derivations and cut list entries per value gets the most conservative reach.
        if memo.steps > 4 * func.num_values() {
            return Some(Reach::bound(i128::from(u64::MAX)));
        }
        if let Some((offset, reached)) = memo.offsets.get(&value) {
            memo.steps += reached.len();
            if reached.iter().all(|&cut| visiting.contains(cut)) {
                memo.cuts.extend_from_slice(reached);
                return *offset;
            }
        }
        if let Some(component) = projections.and_then(|values| values.get(&value))
            && let Some(&offset) = returned_offsets.get(component)
        {
            return Some(Reach::bound(i128::from(offset)));
        }
        memo.steps += 1;
        if !visiting.insert(value) {
            memo.cuts.push(value);
            return None;
        }
        let cuts = memo.cuts.len();
        let derive = |value, visiting: &mut DenseBitSet<ValueId>, memo: &mut HeapPrefixCache| {
            Self::heap_prefix_reach(
                func,
                value,
                argument_offsets,
                returned_offsets,
                projections,
                visiting,
                memo,
            )
        };
        let shifted = |base,
                       adjustment: U256,
                       visiting: &mut DenseBitSet<ValueId>,
                       memo: &mut HeapPrefixCache| {
            if Self::heap_prefix_constant(func, base, 0).is_some() {
                return None;
            }
            let reach = derive(base, visiting, memo)?;
            if reach.back >= i128::from(u64::MAX) {
                return Some(reach);
            }
            if let Some(forward) = u256_to_u64(adjustment) {
                return Some(Reach { back: reach.back - i128::from(forward), ..reach });
            }
            let back = u256_to_u64(U256::ZERO.wrapping_sub(adjustment))?;
            Some(Reach { back: reach.back + i128::from(back), ..reach })
        };
        // Rounding a pointer down moves it back by at most the padding.
        let padded = |reach: Reach, padding: u64| Reach::bound(reach.back + i128::from(padding));
        let offset = (|| match func.value(value) {
            Value::Arg(index) => argument_offsets
                .and_then(|offsets| offsets.get(index).copied().map(i128::from).map(Reach::bound))
                .or_else(|| {
                    func.value_ty(value)
                        .is_some_and(MirType::is_memory_reference)
                        .then_some(Reach::exact(0))
                }),
            Value::Inst(inst_id) => match &func.inst(*inst_id).kind {
                InstKind::Fmp | InstKind::Alloc { .. } | InstKind::HeapFloor => {
                    Some(Reach::exact(0))
                }
                InstKind::Load(address, PtrLocation::Memory)
                    if Self::heap_prefix_constant(func, *address, 0)
                        == Some(U256::from(EvmMemoryLayout::FMP_SLOT)) =>
                {
                    Some(Reach::exact(0))
                }
                InstKind::ICall { function: Callee::Function(function), .. } => {
                    returned_offsets.get(&(*function, 0)).copied().map(i128::from).map(Reach::bound)
                }
                // NOTE: `heap_prefix_constant` evaluates constant expressions, which canonical
                // order does not put on the right, so both sides are tried.
                InstKind::Add(first, second) => {
                    if let Some(amount) = Self::heap_prefix_constant(func, *second, 0) {
                        shifted(*first, amount, visiting, memo)
                    } else if let Some(amount) = Self::heap_prefix_constant(func, *first, 0) {
                        shifted(*second, amount, visiting, memo)
                    } else {
                        let first = derive(*first, visiting, memo);
                        let second = derive(*second, visiting, memo);
                        // An operand that is no heap pointer adds an unknown amount.
                        Self::unknown_unless_both(first, second)
                    }
                }
                InstKind::Sub(base, amount) => shifted(
                    *base,
                    U256::ZERO.wrapping_sub(Self::heap_prefix_constant(func, *amount, 0)?),
                    visiting,
                    memo,
                ),
                InstKind::And(first, second) => {
                    let (base, mask) =
                        if let Some(mask) = Self::heap_prefix_constant(func, *second, 0) {
                            (*first, mask)
                        } else {
                            (*second, Self::heap_prefix_constant(func, *first, 0)?)
                        };
                    if Self::heap_prefix_constant(func, base, 0).is_some() {
                        return None;
                    }
                    // Clearing low bits can move the pointer backward by at most those bits.
                    let padding = if mask == U256::from(u64::MAX - 31) {
                        // Allocation ends fit in u64, so word alignment may use this mask.
                        31
                    } else {
                        u256_to_u64(!mask)?
                    };
                    Some(padded(derive(base, visiting, memo)?, padding))
                }
                InstKind::Shl(..) | InstKind::Mul(..) => {
                    let (base, padding) = Self::heap_prefix_alignment(func, value)?;
                    Some(padded(derive(base, visiting, memo)?, padding))
                }
                InstKind::PtrToInt(base, 256) | InstKind::IntToPtr(base) => {
                    derive(*base, visiting, memo)
                }
                InstKind::Phi(incoming) => {
                    let mut reach = None;
                    let mut underived = false;
                    for &(_, incoming) in incoming {
                        let incoming = derive(incoming, visiting, memo);
                        underived |= incoming.is_none();
                        reach = Reach::join(reach, incoming);
                    }
                    // An incoming value that does not derive, as a back edge through the phi,
                    // may step back from the others, so nothing is certainly above the object.
                    reach.map(
                        |reach| {
                            if underived { Reach::bound(reach.back.max(0)) } else { reach }
                        },
                    )
                }
                InstKind::Select(_, then_value, else_value) => {
                    let then_reach = derive(*then_value, visiting, memo);
                    let else_reach = derive(*else_value, visiting, memo);
                    Self::unknown_unless_both(then_reach, else_reach)
                }
                _ if func.value_ty(value).is_some_and(MirType::is_memory_reference) => {
                    Some(Reach::exact(0))
                }
                _ => None,
            },
            _ => None,
        })();
        visiting.remove(value);
        // A cycle back to `value` misses only the steps the cycle repeats, and no pointer that
        // steps back in a loop counts as a heap pointer. A cycle back to a value still being
        // derived misses that value's other inputs, which can step back further or give a heap
        // origin, so the result holds only while that value is still being derived.
        let mut reached = memo.cuts.split_off(cuts);
        reached.retain(|&cut| cut != value);
        reached.sort_unstable();
        reached.dedup();
        memo.cuts.extend_from_slice(&reached);
        memo.offsets.insert(value, (offset, reached.into_boxed_slice()));
        offset
    }

    /// Joins two operands or alternatives, where one that does not derive may be anything, so the
    /// other's reach only bounds the result.
    fn unknown_unless_both(first: Option<Reach>, second: Option<Reach>) -> Option<Reach> {
        let both = first.is_some() && second.is_some();
        Reach::join(first, second).map(|reach| if both { reach } else { Reach::bound(reach.back) })
    }

    /// Returns the ranges of `func`'s memory accesses whose offset and size are both
    /// compile-time constants, as start and end addresses.
    ///
    /// Reads count as well as writes. The compiler's own absolute accesses, such as an external
    /// function's return buffer, lie below the base their entry places its spill area at.
    fn constant_memory_ranges(func: &Function) -> Vec<(u64, u64)> {
        let mut ranges = Vec::new();
        func.for_each_memory_range(|offset, size| {
            if let Some(start) = func.value_u64(offset)
                && let Some(size) = size.filter(|&size| size != 0)
                && let Some(end) = start.checked_add(size)
            {
                ranges.push((start, end));
            }
        });
        ranges
    }

    /// Returns whether `func` may write memory at an address that calldata computes, as Seaport
    /// lays out a basic order's hashes and event data at `0x180 + 32 * recipients`: a write whose
    /// length is not the constant zero. Its extent only the input fixes, so the function owns all
    /// low memory below `LOW_MEMORY_BOUND`. The compiler's own absolute buffers, such as the
    /// static return buffer an encoding loop fills, never depend on calldata.
    ///
    /// NOTE: Spills stored after such a write can overwrite what it laid out, wherever the area
    /// is, so layout only keeps them out of the low memory such layouts usually fit in. A layout
    /// that grows past the bound can still reach the spill area, and one indexed only by a loop
    /// counter is not recognized. See CODEGEN-010.
    fn writes_calldata_addressed_memory(
        module: &Module,
        func_id: FunctionId,
        address_inputs: &mut Option<ModuleAddressInputs>,
    ) -> bool {
        let func = &module.functions[func_id];
        let mut destinations = Vec::new();
        for inst_id in func.instructions() {
            let inst = func.inst(inst_id);
            if matches!(
                inst.metadata.memory_region(),
                Some(MemoryRegion::AbiReturn | MemoryRegion::Heap | MemoryRegion::InternalFrame)
            ) {
                continue;
            }
            inst.kind.visit_raw_memory(|access, dest, size| {
                // A copy of no bytes writes no memory, wherever its destination points.
                if access != RawMemoryAccess::Read
                    && size.constant(func) != Some(0)
                    && func.value_u64(dest).is_none()
                {
                    destinations.push(dest);
                }
            });
        }
        if destinations.is_empty() {
            return false;
        }
        let inputs =
            &address_inputs.get_or_insert_with(|| absolute_address_inputs(module))[func_id];
        destinations.into_iter().any(|dest| inputs[dest].may_be_calldata())
    }

    pub(in crate::backend::evm::codegen) fn constructor_spill_base(
        &self,
        immutable_count: usize,
    ) -> u64 {
        immutable_staging_end(self.immutable_staging_base, immutable_count)
    }

    pub(in crate::backend::evm::codegen) fn constructor_fixed_memory_end(
        &self,
        immutable_count: usize,
        spill_size: u64,
    ) -> u64 {
        self.constructor_spill_base(immutable_count)
            .checked_add(spill_size)
            .expect("constructor spill area overflow")
    }

    pub(in crate::backend::evm::codegen) fn emit_entry_free_memory_start(
        &mut self,
        module: &Module,
        call_graph: &CallGraphInfo,
        entry: FunctionId,
    ) {
        self.record_runtime_entry_reachability(call_graph, entry);
        let reachable = &self.runtime_entry_reachability[&entry];
        if !Self::entry_needs_free_memory(module, call_graph, entry, reachable.iter()) {
            return;
        }

        let id = self.asm.new_deferred_const();
        // push heap_start; push FMP_SLOT; mstore
        // NOTE: solc runs one contract-wide preamble before dispatch (`compileContract`); ours runs
        // per entry after dispatch and stores that entry's own floor, so it belongs to the entry.
        self.emit_with_origin(Some(module.functions[entry].declaration_span), |codegen| {
            codegen.asm.emit_push_deferred(id);
            codegen.asm.emit_push(U256::from(EvmMemoryLayout::FMP_SLOT));
            codegen.asm.emit_op(op::MSTORE);
        });
        self.runtime_free_memory_consts.insert(entry, id);
        if self.capture_mir {
            self.entry_heap_sites.insert(entry, id);
        }
    }

    /// Whether any of `functions` reads the free memory pointer, directly or through the frame
    /// and multi-word return conventions that allocate above it.
    pub(in crate::backend::evm::codegen) fn functions_need_free_memory(
        module: &Module,
        call_graph: &CallGraphInfo,
        mut functions: impl Iterator<Item = FunctionId>,
    ) -> bool {
        functions.any(|func_id| {
            Self::function_uses_free_memory_conventions(module, call_graph, func_id)
                || Self::function_may_observe_free_memory_slot(&module.functions[func_id])
        })
    }

    /// Whether the entry's run can read the slot's initial value, or `functions`, the functions
    /// it reaches, use it through the frame and multi-word return conventions. An observation
    /// that a full-word store to the slot precedes on every path, in its function or before the
    /// call that reaches it, sees the stored word. A read whose address
    /// [`AliasAnalysis::read_lower_bound`] puts at or above the zero slot does not observe it.
    fn entry_needs_free_memory(
        module: &Module,
        call_graph: &CallGraphInfo,
        entry: FunctionId,
        mut functions: impl Iterator<Item = FunctionId>,
    ) -> bool {
        if functions
            .any(|func_id| Self::function_uses_free_memory_conventions(module, call_graph, func_id))
        {
            return true;
        }
        let returned_bounds =
            LazyCell::new(|| Self::returned_pointer_bounds(module, call_graph, entry));
        let mut seen = DenseBitSet::new_empty(module.functions.len());
        let mut stores = FxHashMap::default();
        let mut stores_slot =
            |callee| Self::always_stores_free_memory_slot(module, callee, &mut stores);
        let mut pending = vec![entry];
        while let Some(func_id) = pending.pop() {
            if !seen.insert(func_id) {
                continue;
            }
            let func = &module.functions[func_id];
            let lower_bound = |value| {
                AliasAnalysis::read_lower_bound(
                    func,
                    value,
                    &|callee| returned_bounds.get(&callee).copied(),
                    false,
                )
            };
            let heap_addressed = |value| {
                // A constant step back from a bounded address cannot underflow it.
                let bound = match func.value(value) {
                    Value::Inst(inst) => match func.inst(*inst).kind {
                        InstKind::Sub(base, step) if let Some(back) = func.value_u64(step) => {
                            lower_bound(base).and_then(|bound| bound.checked_sub(back))
                        }
                        _ => lower_bound(value),
                    },
                    _ => lower_bound(value),
                };
                bound.is_some_and(|bound| bound >= EvmMemoryLayout::ZERO_SLOT)
            };
            let used = Self::initial_free_memory_use(func, &heap_addressed, &mut stores_slot);
            if used.observes {
                return true;
            }
            pending.extend(used.calls);
        }
        false
    }

    /// Returns the least address of the pointer each single-result function that `entry` reaches
    /// returns, for the functions whose every return [`AliasAnalysis::read_lower_bound`] bounds.
    /// A tail call leaves a function unbounded. The reached functions are not recursive, so one
    /// pass over them with callees first sees every callee's bound.
    fn returned_pointer_bounds(
        module: &Module,
        call_graph: &CallGraphInfo,
        entry: FunctionId,
    ) -> FxHashMap<FunctionId, u64> {
        let mut reached = call_graph.reachable_callees_from([entry]);
        reached.insert(entry);
        let mut order = Vec::new();
        let mut visited = DenseBitSet::new_empty(module.functions.len());
        let mut stack = vec![(entry, false)];
        while let Some((func_id, expanded)) = stack.pop() {
            if expanded {
                order.push(func_id);
            } else if visited.insert(func_id) {
                stack.push((func_id, true));
                stack.extend(
                    call_graph
                        .callees(func_id)
                        .filter(|&callee| reached.contains(callee))
                        .map(|callee| (callee, false)),
                );
            }
        }
        let mut bounds = FxHashMap::default();
        for func_id in order {
            let func = &module.functions[func_id];
            if func.return_components().len() != 1 {
                continue;
            }
            let call = |callee| bounds.get(&callee).copied();
            let mut returned = Some(u64::MAX);
            let mut returns = false;
            for block in &func.blocks {
                match &block.terminator {
                    Some(Terminator::Return { values }) => {
                        returns = true;
                        let bound = values.first().and_then(|&value| {
                            AliasAnalysis::read_lower_bound(func, value, &call, false)
                        });
                        returned = returned.zip(bound).map(|(least, bound)| least.min(bound));
                    }
                    Some(Terminator::TailCall { .. }) => returned = None,
                    _ => {}
                }
            }
            if returns && let Some(least) = returned {
                bounds.insert(func_id, least);
            }
        }
        bounds
    }

    /// Whether every path through `func_id` to its return stores the slot, memoized in `memo`. A
    /// function that calls itself, directly or not, stores nothing for this purpose.
    fn always_stores_free_memory_slot(
        module: &Module,
        func_id: FunctionId,
        memo: &mut FxHashMap<FunctionId, Option<bool>>,
    ) -> bool {
        if let Some(stores) = memo.get(&func_id) {
            return stores.unwrap_or(false);
        }
        memo.insert(func_id, None);
        let stores =
            Self::stores_free_memory_slot_on_return(&module.functions[func_id], &mut |callee| {
                Self::always_stores_free_memory_slot(module, callee, memo)
            });
        memo.insert(func_id, Some(stores));
        stores
    }

    /// Whether the frame or multi-word return convention of a function allocates above the slot.
    fn function_uses_free_memory_conventions(
        module: &Module,
        call_graph: &CallGraphInfo,
        func_id: FunctionId,
    ) -> bool {
        call_graph.is_recursive(func_id)
            || module.functions[func_id].instructions().any(|inst_id| {
                matches!(
                    module.functions[func_id].inst(inst_id).kind,
                    InstKind::ICall { function: Callee::Function(function), .. }
                        if module.function(function).return_components().len() > 1
                )
            })
    }

    /// Records every function whose memory bounds contribute to one runtime entry.
    pub(in crate::backend::evm::codegen) fn record_runtime_entry_reachability(
        &mut self,
        call_graph: &CallGraphInfo,
        entry: FunctionId,
    ) {
        if self.runtime_entry_reachability.contains_key(&entry) {
            return;
        }
        let mut reachable = call_graph.reachable_callees_from([entry]);
        reachable.insert(entry);
        self.runtime_entry_reachability.insert(entry, reachable);
    }

    /// Pushes the address of the spill slot `slot`, a word offset in the current body's spill
    /// area.
    pub(in crate::backend::evm::codegen) fn emit_spill_slot_addr(
        &mut self,
        func: &Function,
        slot: u32,
    ) {
        let offset = u64::from(slot) * EvmMemoryLayout::WORD_SIZE;
        match self.body {
            Body::Internal(_) => {
                self.emit_own_frame_addr(Self::internal_spill_area_offset(func) + offset)
            }
            Body::Constructor(_) => {
                let base = self.constructor_spill_base(self.immutable_encodings.len());
                self.asm.emit_push(U256::from(base + offset));
            }
            Body::External => {
                // Route the address through a deferred constant and count the reference;
                // `assign_ranked_spill_addrs` renumbers the body's slots hottest-first when it
                // completes.
                let (id, references) = self
                    .spill_addr_consts
                    .entry(slot)
                    .or_insert_with(|| (self.asm.new_deferred_const(), 0));
                *references += 1;
                let id = *id;
                self.asm.emit_push_deferred(id);
            }
        }
    }

    pub(in crate::backend::evm::codegen) fn emit_spill_load(&mut self, func: &Function, slot: u32) {
        self.emit_spill_slot_addr(func, slot);
        self.asm.emit_op(op::MLOAD);
    }

    /// The offset of an internal function's spill area in its frame, after its parameters,
    /// results, and frame objects.
    fn internal_spill_area_offset(func: &Function) -> u64 {
        EvmMemoryLayout::internal_frame_prefix(func.params.len() + func.return_components().len())
            .expect("MIR frame prefix overflow")
            + func.internal_frame_size
    }

    /// Ranks the external body's spill slots by reference count, hottest
    /// first, so the most reloaded slots receive the shortest addresses after
    /// final layout. The ranking is a bijection over the same slot area —
    /// every site of a slot goes through one deferred constant — so sizes and
    /// disjointness are unchanged.
    pub(in crate::backend::evm::codegen) fn assign_ranked_spill_addrs(
        &mut self,
        func_id: FunctionId,
    ) {
        if self.spill_addr_consts.is_empty() {
            return;
        }
        let mut slots: Vec<_> = self.spill_addr_consts.drain().collect();
        slots.sort_unstable_by(|a, b| b.1.1.cmp(&a.1.1).then(a.0.cmp(&b.0)));
        self.external_spill_addr_consts
            .insert(func_id, slots.into_iter().map(|(_, deferred)| deferred).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BlockId, FunctionBuilder, Instruction, LogTopics};
    use solar_interface::Ident;

    #[test]
    fn heap_prefix_modular_offsets() {
        let mut function = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut function);
        // base = fmp
        // opaque = arg0
        // offsets = base - 32, base + (-32), (-32) + base
        // mixed = (base + (-32)) - 16
        let base = builder.fmp();
        let opaque = builder.add_param(MirType::I256);
        let pointer = builder.add_param(MirType::MEMPTR);
        let pointer_word = builder.cast_word(pointer);
        let word = builder.imm(32);
        let pointer_prefix = builder.sub(pointer_word, word);
        // loaded_base = mload(32 + 32)
        let fmp_slot = builder.add(word, word);
        let loaded_base = builder.load(fmp_slot, PtrLocation::Memory);
        let negative_word = builder.imm(-32);
        let half_word = builder.imm(16);
        let negative_half_word = builder.imm(-16);
        let sub = builder.sub(base, word);
        let add = builder.add(base, negative_word);
        let commuted = builder.add(negative_word, base);
        let last_byte = builder.imm(31);
        let negative_expression = builder.not(last_byte);
        let expression = builder.add(base, negative_expression);
        let mixed = builder.sub(add, half_word);
        let forward = builder.add(mixed, half_word);
        let negative_sub = builder.sub(mixed, negative_half_word);
        let opaque_prefix = builder.add(opaque, negative_word);
        // mask = not(31)
        // aligned = add & mask
        // commuted_aligned = mask & add
        let mask = builder.not(last_byte);
        let aligned = builder.and(add, mask);
        let commuted_aligned = builder.and(mask, add);
        let aligned_opaque = builder.and(opaque, mask);
        // aligned_narrow = add & u64_word_mask
        let narrow_mask = builder.imm(u64::MAX - 31);
        let aligned_narrow = builder.and(add, narrow_mask);
        // shifted = (add >> 5) << 5
        // divided = (add / 32) * 32
        // mixed_alignment = (add >> 5) * 32
        let shift = builder.imm(5);
        let quotient = builder.shr(add, shift);
        let shifted_alignment = builder.shl(quotient, shift);
        let mixed_alignment = builder.mul(word, quotient);
        let quotient = builder.div(add, word);
        let divided_alignment = builder.mul(quotient, word);
        let commuted_divided = builder.mul(word, quotient);
        let mixed_shift = builder.shl(quotient, shift);
        // opaque_alignment = (opaque / 32) * 32
        // mismatched = (add / 32) * 16
        let opaque_quotient = builder.div(opaque, word);
        let opaque_alignment = builder.mul(opaque_quotient, word);
        let mismatched = builder.mul(quotient, half_word);
        let cases = [
            (base, 0),
            (loaded_base, 0),
            (pointer, 0),
            (pointer_word, 0),
            (pointer_prefix, 32),
            (sub, 32),
            (add, 32),
            (commuted, 32),
            (expression, 32),
            (mixed, 48),
            (forward, 32),
            (negative_sub, 32),
            (aligned, 63),
            (commuted_aligned, 63),
            (aligned_narrow, 63),
            (shifted_alignment, 63),
            (divided_alignment, 63),
            (commuted_divided, 63),
            (mixed_alignment, 63),
            (mixed_shift, 63),
        ];
        let mut visiting = DenseBitSet::new_empty(function.num_values());
        let mut memo = HeapPrefixCache::default();
        for (value, expected) in cases {
            assert_eq!(
                EvmCodegen::heap_prefix_offset(
                    &function,
                    value,
                    None,
                    &FxHashMap::default(),
                    None,
                    &mut visiting,
                    &mut memo,
                ),
                Some(expected),
            );
            assert!(visiting.is_empty());
        }
        for value in [opaque, opaque_prefix, aligned_opaque, opaque_alignment, mismatched] {
            assert_eq!(
                EvmCodegen::heap_prefix_offset(
                    &function,
                    value,
                    None,
                    &FxHashMap::default(),
                    None,
                    &mut visiting,
                    &mut memo
                ),
                None,
            );
        }
    }

    #[test]
    fn heap_prefix_guard_covers_memory_ranges() {
        let mut function = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut function);
        // base = fmp
        // prefix = base - 32
        let base = builder.fmp();
        let word = builder.imm(32);
        let prefix = builder.sub(base, word);
        let zero = builder.imm(0);
        let dynamic_size = builder.add_param(MirType::I256);
        let result = Some(MirType::I256);
        let topics = |topics: &[ValueId]| LogTopics::new(topics).unwrap();
        for size in [zero, word, dynamic_size] {
            for (kind, ty) in [
                (InstKind::Keccak256(prefix, size), result),
                (InstKind::Log { offset: prefix, size, topics: topics(&[]) }, None),
                (InstKind::Log { offset: prefix, size, topics: topics(&[zero]) }, None),
                (InstKind::Log { offset: prefix, size, topics: topics(&[zero; 4]) }, None),
                (InstKind::Copy(prefix, zero, size, PtrLocation::Calldata), None),
                (InstKind::CodeCopy(prefix, zero, size), None),
                (InstKind::Copy(prefix, zero, size, PtrLocation::Returndata), None),
                (InstKind::ExtCodeCopy(zero, prefix, zero, size), None),
                (InstKind::Copy(prefix, base, size, PtrLocation::Memory), None),
                (InstKind::Copy(base, prefix, size, PtrLocation::Memory), None),
                (
                    InstKind::Call {
                        gas: zero,
                        addr: zero,
                        value: zero,
                        args_offset: base,
                        args_size: zero,
                        ret_offset: prefix,
                        ret_size: size,
                    },
                    result,
                ),
                (
                    InstKind::CallCode {
                        gas: zero,
                        addr: zero,
                        value: zero,
                        args_offset: base,
                        args_size: zero,
                        ret_offset: prefix,
                        ret_size: size,
                    },
                    result,
                ),
                (
                    InstKind::StaticCall {
                        gas: zero,
                        addr: zero,
                        args_offset: base,
                        args_size: zero,
                        ret_offset: prefix,
                        ret_size: size,
                    },
                    result,
                ),
                (
                    InstKind::DelegateCall {
                        gas: zero,
                        addr: zero,
                        args_offset: base,
                        args_size: zero,
                        ret_offset: prefix,
                        ret_size: size,
                    },
                    result,
                ),
            ] {
                let mut consumer = function.clone();
                let name = kind.mnemonic();
                // consumer(..., prefix, size, ...)
                FunctionBuilder::new(&mut consumer).append_instruction(Instruction::new(kind, ty));
                assert_eq!(
                    EvmCodegen::heap_prefix_guard(&consumer, None, &FxHashMap::default(), None),
                    if size == zero { 0 } else { 32 },
                    "{name}",
                );
            }
            for terminator in [
                Terminator::ReturnData { offset: prefix, size },
                Terminator::Revert { offset: prefix, size },
            ] {
                let mut consumer = function.clone();
                // return_data/revert prefix, size
                consumer.blocks[BlockId::ENTRY].terminator = Some(terminator);
                assert_eq!(
                    EvmCodegen::heap_prefix_guard(&consumer, None, &FxHashMap::default(), None),
                    if size == zero { 0 } else { 32 },
                );
            }
        }
        for (kind, ty) in [
            (InstKind::Load(prefix, PtrLocation::Memory), result),
            (InstKind::Store(prefix, zero, PtrLocation::Memory), None),
            (InstKind::Store8(prefix, zero), None),
        ] {
            let mut consumer = function.clone();
            // mload/mstore/mstore8 prefix, ...
            FunctionBuilder::new(&mut consumer).append_instruction(Instruction::new(kind, ty));
            assert_eq!(
                EvmCodegen::heap_prefix_guard(&consumer, None, &FxHashMap::default(), None),
                32
            );
        }
    }

    #[test]
    fn heap_prefix_guard_stops_at_the_heap_start() {
        // A step is `(amount, forward)`.
        let guard = |steps: &[(u64, bool)]| {
            let mut function = Function::new(Ident::DUMMY);
            let mut builder = FunctionBuilder::new(&mut function);
            // address = fmp - step, or fmp + step, ...
            let mut address = builder.fmp();
            for &(step, forward) in steps {
                let step = builder.imm(step);
                address =
                    if forward { builder.add(address, step) } else { builder.sub(address, step) };
            }
            let zero = builder.imm(0);
            builder.append_instruction(Instruction::new(
                InstKind::Store(address, zero, PtrLocation::Memory),
                None,
            ));
            EvmCodegen::heap_prefix_guard(&function, None, &FxHashMap::default(), None)
        };
        let heap_start = EvmMemoryLayout::HEAP_START;
        // A net step back of at most the heap start reserves its size, a longer one nothing.
        assert_eq!(guard(&[(0x60, false)]), 0x60);
        assert_eq!(guard(&[(heap_start, false)]), heap_start);
        assert_eq!(guard(&[(heap_start + 0x20, false)]), 0);
        assert_eq!(guard(&[(1 << 32, false)]), 0);
        assert_eq!(guard(&[(0x60, false), (0x60, false)]), 0);
        // Steps compose before the access is judged, in either order.
        assert_eq!(guard(&[(0x120, false), (0x100, true)]), 0x20);
        assert_eq!(guard(&[(0x100, true), (0x120, false)]), 0x20);
        assert_eq!(guard(&[(0xa0, false), (0x80, true)]), 0x20);
    }

    #[test]
    fn heap_prefix_guard_judges_each_alternative_and_the_rounded_pointer() {
        let guard = |build: &dyn Fn(&mut FunctionBuilder<'_>, ValueId) -> ValueId| {
            let mut function = Function::new(Ident::DUMMY);
            let mut builder = FunctionBuilder::new(&mut function);
            let base = builder.fmp();
            let address = build(&mut builder, base);
            let zero = builder.imm(0);
            builder.append_instruction(Instruction::new(
                InstKind::Store(address, zero, PtrLocation::Memory),
                None,
            ));
            EvmCodegen::heap_prefix_guard(&function, None, &FxHashMap::default(), None)
        };
        // A select of a near and a far step back reserves up to the heap start, whichever runs, and
        // a later forward step that brings the far one within it keeps its reservation.
        assert_eq!(
            guard(&|builder, base| {
                let condition = builder.add_param(MirType::I1);
                let near = builder.imm(0x20);
                let far = builder.imm(0xa0);
                let near = builder.sub(base, near);
                let far = builder.sub(base, far);
                builder.select(condition, near, far)
            }),
            EvmMemoryLayout::HEAP_START
        );
        assert_eq!(
            guard(&|builder, base| {
                let condition = builder.add_param(MirType::I1);
                let near = builder.imm(0x20);
                let far = builder.imm(0x1a0);
                let near = builder.sub(base, near);
                let far = builder.sub(base, far);
                let selected = builder.select(condition, near, far);
                let forward = builder.imm(0x100);
                builder.add(selected, forward)
            }),
            EvmMemoryLayout::HEAP_START
        );
        // Rounding down a step of the heap start keeps it within the heap start.
        assert_eq!(
            guard(&|builder, base| {
                let step = builder.imm(EvmMemoryLayout::HEAP_START);
                let mask = builder.imm(u64::MAX - 31);
                let stepped = builder.sub(base, step);
                builder.and(stepped, mask)
            }),
            EvmMemoryLayout::HEAP_START
        );
        // A far step back plus an amount known only at run time is not an exact step back.
        assert_eq!(
            guard(&|builder, base| {
                let step = builder.imm(0x100);
                let amount = builder.add_param(MirType::I256);
                let stepped = builder.sub(base, step);
                builder.add(stepped, amount)
            }),
            EvmMemoryLayout::HEAP_START
        );
        // A wider mask can move the pointer further back, which only bounds the reach.
        assert_eq!(
            guard(&|builder, base| {
                let step = builder.imm(0x20);
                let mask = builder.imm(!U256::from(0xff));
                let stepped = builder.sub(base, step);
                builder.and(stepped, mask)
            }),
            EvmMemoryLayout::HEAP_START
        );
    }

    #[test]
    fn heap_prefix_merges_keep_known_paths() {
        let mut function = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut function);
        // known = fmp - 32
        // selected = select condition, opaque, known
        // merged = phi [opaque, known]
        let base = builder.fmp();
        let word = builder.imm(32);
        let known = builder.sub(base, word);
        let opaque = builder.add_param(MirType::I256);
        let condition = builder.add_param(MirType::I1);
        let selected = builder.select(condition, opaque, known);
        let merged = builder.phi(vec![(BlockId::ENTRY, opaque), (BlockId::ENTRY, known)]);
        let mut visiting = DenseBitSet::new_empty(function.num_values());
        let mut memo = HeapPrefixCache::default();
        for value in [selected, merged] {
            assert_eq!(
                EvmCodegen::heap_prefix_offset(
                    &function,
                    value,
                    None,
                    &FxHashMap::default(),
                    None,
                    &mut visiting,
                    &mut memo,
                ),
                Some(32),
            );
            assert!(visiting.is_empty());
        }
    }

    #[test]
    fn heap_prefix_helper_offsets_compose() {
        let mut module = Module::new(Ident::DUMMY);
        let mut helper = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut helper);
        builder.set_return_type(MirType::I256);
        // helper(base): return base + (-32)
        let base = builder.add_param(MirType::I256);
        let adjustment = builder.imm(-32);
        let prefix = builder.add(base, adjustment);
        builder.ret([prefix]);
        let helper = module.add_function(helper);

        let mut caller = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut caller);
        builder.set_return_type(MirType::I256);
        // caller(base): return helper(base - 16) - 16
        let base = builder.add_param(MirType::I256);
        let adjustment = builder.imm(16);
        let argument = builder.sub(base, adjustment);
        let result = builder.icall(helper, vec![argument], MirType::I256);
        let prefix = builder.sub(result, adjustment);
        builder.ret([prefix]);
        let caller = module.add_function(caller);

        let offsets = EvmCodegen::heap_prefix_offsets(&module);
        assert!(!offsets.returns.contains_key(&(helper, 0)));
        assert!(!offsets.returns.contains_key(&(caller, 0)));

        let mut root = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut root);
        builder.set_return_type(MirType::I256);
        // root(): return caller(fmp)
        let base = builder.fmp();
        let result = builder.icall(caller, vec![base], MirType::I256);
        builder.ret([result]);
        let root = module.add_function(root);

        let mut scalar = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut scalar);
        builder.set_return_type(MirType::I256);
        // scalar(pointer): return 7
        builder.add_param(MirType::I256);
        let value = builder.imm(7);
        builder.ret([value]);
        let scalar = module.add_function(scalar);
        // root(): scalar(fmp)
        FunctionBuilder::new(&mut module.functions[root]).icall(scalar, vec![base], MirType::I256);

        let offsets = EvmCodegen::heap_prefix_offsets(&module);
        assert_eq!(offsets.arguments[&caller][&ArgIdx::new(0)], 0);
        assert_eq!(offsets.arguments[&helper][&ArgIdx::new(0)], 16);
        assert_eq!(offsets.returns[&(helper, 0)], 48);
        assert_eq!(offsets.returns[&(caller, 0)], 64);
        assert_eq!(offsets.returns[&(root, 0)], 64);
        assert_eq!(offsets.arguments[&scalar][&ArgIdx::new(0)], 0);
        assert!(!offsets.returns.contains_key(&(scalar, 0)));
    }

    #[test]
    fn heap_prefix_partial_tuple_returns() {
        let mut module = Module::new(Ident::DUMMY);
        let fields = [MirType::I256; 3];
        let mut helper = Function::new(Ident::DUMMY);
        helper.set_return_abi(fields);
        let mut builder = FunctionBuilder::new(&mut helper);
        // helper(): return 7, fmp - 32, fmp - 96
        let base = builder.fmp();
        let first_offset = builder.imm(32);
        let last_offset = builder.imm(96);
        let first = builder.sub(base, first_offset);
        let last = builder.sub(base, last_offset);
        let scalar = builder.imm(7);
        builder.ret([scalar, first, last]);
        let helper = module.add_function(helper);

        let mut forward = Function::new(Ident::DUMMY);
        forward.set_return_abi(fields);
        // forward(): tail_call helper()
        FunctionBuilder::new(&mut forward).tail_call(helper, Vec::new());
        let forward = module.add_function(forward);

        let mut caller = Function::new(Ident::DUMMY);
        let mut builder = FunctionBuilder::new(&mut caller);
        builder.set_return_type(MirType::I256);
        // icall forward()
        // buffer = mload(MULTI_RETURN_BUFFER_PTR_SLOT)
        // result = mload(buffer + 64)
        // return result
        builder.icall(forward, Vec::new(), MirType::I256);
        let slot = builder.imm(EvmMemoryLayout::MULTI_RETURN_BUFFER_PTR_SLOT);
        let buffer = builder.load(slot, PtrLocation::Memory);
        let address = builder.add_offset(buffer, 64);
        let result = builder.load(address, PtrLocation::Memory);
        builder.ret([result]);
        let caller = module.add_function(caller);

        let offsets = EvmCodegen::heap_prefix_offsets(&module);
        for function in [helper, forward] {
            assert!(!offsets.returns.contains_key(&(function, 0)));
            assert_eq!(offsets.returns[&(function, 1)], 32);
            assert_eq!(offsets.returns[&(function, 2)], 96);
        }
        assert_eq!(offsets.projections[&caller][&result], (forward, 2));
        assert_eq!(offsets.returns[&(caller, 0)], 96);
    }
}
