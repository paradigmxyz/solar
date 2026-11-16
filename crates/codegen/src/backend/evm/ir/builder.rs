//! EVM IR construction through the backend assembler interface.

use super::{self as ir};
use crate::{
    backend::{
        assembler::{
            ArtifactKind, Assembler, DeferredAllocResolution, DeferredConst, Label,
            assembly::DeferredAlloc,
        },
        evm::{
            DebugFunction, DebugFunctionExit,
            op::{self, push_len},
        },
    },
    link::{LibraryId, LibraryTable},
    mir::{ImmutableId, Module as MirModule, TypeSize, memory::EvmMemoryLayout},
};
use alloy_primitives::U256;
use solar_data_structures::{bit_set::DenseBitSet, index::index_vec};
use solar_evmir::debug::DebugLocKind;
use solar_sema::Gcx;

impl<'gcx> Assembler<'gcx> {
    /// Creates an assembler with finalized EVM IR loaded into the ordinary backend pipeline.
    pub(in crate::backend) fn from_evm_ir(
        gcx: Gcx<'gcx>,
        mut module: ir::Module,
    ) -> solar_interface::Result<Self> {
        if module.data.iter().any(|data| data.bytes.known().is_none()) {
            return Err(gcx.dcx().err("cannot assemble unlinked deferred program data").emit());
        }
        debug_assert!(ir::verify::Verifier::is_valid(&module));

        // Parsed block labels may be sparse, but assembly indexes labels with a vector.
        module.comments.clear();
        for (index, block) in module.blocks.iter_mut().enumerate() {
            block.label = u32::try_from(index).expect("EVM IR block index should fit in u32");
        }
        let block_labels = vec![None; module.blocks.len()];
        Ok(Self { program: module, program_is_finalized: true, block_labels, ..Self::new(gcx) })
    }

    /// Creates a new label.
    pub(crate) fn new_label(&mut self) -> Label {
        self.next_label.next()
    }

    /// Creates a new deferred constant.
    pub(crate) fn new_deferred_const(&mut self) -> DeferredConst {
        self.next_deferred.next()
    }

    /// Emits a raw opcode.
    pub(crate) fn emit_op(&mut self, opcode: u8) {
        self.push_ir_instruction(ir::Instruction::opcode(opcode));
    }

    /// Requires the last emitted instruction to stay immediately before the next one.
    ///
    /// See [`ir::Metadata::keep_with_next`].
    pub(crate) fn keep_last_with_next(&mut self) {
        let block = self.current_block();
        self.program.blocks[block]
            .instructions
            .last_mut()
            .expect("`keep_last_with_next` needs an emitted instruction")
            .keep_with_next();
    }

    /// Emits a logical stack operation.
    pub(crate) fn emit_stack_op(&mut self, stack_op: op::StackOp) {
        self.push_ir_instruction(ir::Instruction::stack_op(stack_op));
    }

    /// Sets the source span attached to subsequently emitted operations.
    pub(crate) fn set_source_span(&mut self, span: Option<solar_interface::Span>) {
        self.set_source_spans(span);
    }

    /// Sets all retained source origins attached to subsequently emitted operations.
    pub(crate) fn set_source_spans(
        &mut self,
        spans: impl IntoIterator<Item = solar_interface::Span>,
    ) {
        self.program.track_debug_info();
        self.current_source_spans.clear();
        self.current_source_spans.extend(spans.into_iter().filter(|span| !span.is_dummy()));
        self.current_all_source_spans = false;
        self.current_debug_loc_kind = DebugLocKind::Normal;
    }

    /// Sets whether the source origins set after this call all hold, as `gather` in ETHDebug,
    /// instead of being alternatives, as `pick`. [`Self::set_source_spans`] clears it.
    pub(crate) fn set_all_source_spans(&mut self, all_spans: bool) {
        self.current_all_source_spans = all_spans;
    }

    /// Sets why subsequently emitted operations have no source origin, after the origins.
    pub(crate) fn set_debug_loc_kind(&mut self, kind: DebugLocKind) {
        self.current_debug_loc_kind = kind;
    }

    /// Sets the legacy source-map modifier nesting depth attached to new operations.
    pub(crate) fn set_modifier_depth(&mut self, depth: u32) {
        self.program.track_debug_info();
        self.current_modifier_depth = depth;
    }

    /// Returns the source origins, location kind and modifier depth attached to new operations.
    pub(crate) fn debug_origin(&self) -> ir::Metadata {
        let mut origin = ir::Metadata::default();
        origin.set_source_spans(self.current_source_spans.iter().copied());
        origin.set_all_source_spans(self.current_all_source_spans);
        origin.set_debug_loc_kind(self.current_debug_loc_kind);
        origin.set_modifier_depth(self.current_modifier_depth);
        origin
    }

    /// Restores the origins returned by [`Self::debug_origin`].
    pub(crate) fn set_debug_origin(&mut self, origin: ir::Metadata) {
        self.current_source_spans.clear();
        self.current_source_spans.extend(origin.source_spans());
        self.current_all_source_spans = origin.all_source_spans();
        self.current_debug_loc_kind = origin.debug_loc_kind();
        self.current_modifier_depth = origin.modifier_depth();
    }

    /// Attributes the jump to the next block, which ends the current block without an opcode, to
    /// the current source origins.
    // NOTE: The jump carries out the control transfer of one MIR terminator: the block's `jump`,
    // the resumption of a call's continuation into that terminator, or the `switch` that a compare
    // chain implements. Layout emits a `JUMP` opcode only when it separates the two blocks, so the
    // jump takes that terminator's origins, which the caller must have set; the origins of the
    // code before or after the terminator would name the wrong source. When layout makes the jump
    // real, it runs on exactly that edge, so we keep the origin. LLVM differs: it gives a
    // re-created pure-fallthrough branch an empty location (`MachineBasicBlock::updateTerminator`).
    // Stackify sets the origins with `set_terminator_origin` and its terminator steps never change
    // them, so they are current at every call. Without an open block nothing implements the jump,
    // so its origins are dropped: opening one would add an empty block, and debug information must
    // not change the IR. An empty open block, such as the continuation of a call that ends its MIR
    // block, still records them, since a return target keeps the block alive. When `cfg-simplify`
    // removes an empty thunk with its jump, the origins are lost with it.
    pub(crate) fn mark_fallthrough(&mut self) {
        if self.program.debug_info_is_tracked()
            && let Some(block) = self.current_block
        {
            self.fallthrough_origins.insert(block, self.debug_origin());
        }
    }

    /// Marks the current block as entering a source-language function.
    pub(crate) fn mark_function_invoke(&mut self, function: DebugFunction) {
        self.program.track_debug_info();
        let block = self.current_block();
        self.program.blocks[block].metadata.function_invoke = Some(function);
    }

    /// Marks the most recently emitted operation as closing a function activation.
    pub(crate) fn mark_function_exit(&mut self, exit: DebugFunctionExit) {
        self.program.track_debug_info();
        let block = self.current_block.expect("function exit requires an emitted operation");
        let instruction = self.program.blocks[block]
            .instructions
            .last_mut()
            .expect("function exit requires an emitted operation");
        instruction.metadata.set_function_exit(exit);
    }

    /// Adds a comment to the current block in the EVM IR text format, or to the next block that
    /// code creates when none is open, so that a comment never creates one.
    pub(crate) fn comment_block(&mut self, note: &str) {
        if let Some(block) = self.current_block {
            self.program.comments.push(self.program.blocks[block].label, note);
        } else {
            let pending = self.pending_comment.get_or_insert_default();
            if !pending.is_empty() {
                pending.push_str(" + ");
            }
            pending.push_str(note);
        }
    }

    /// Emits a push instruction with an immediate value.
    pub(crate) fn emit_push(&mut self, value: U256) {
        self.push_ir_instruction(ir::Instruction::push_value(value));
    }

    /// Loads MIR constant data into the EVM IR module with matching IDs.
    pub(crate) fn load_data(&mut self, module: &MirModule) {
        assert!(self.program.data.is_empty(), "EVM IR data must be empty before loading MIR data");
        self.program.libraries = module.libraries.clone();
        self.program.data = module.data.clone();
        // Only the runtime artifact ends with the runtime's trailing data.
        if self.artifact_kind != ArtifactKind::Runtime {
            for data in &mut self.program.data {
                data.emit_in_runtime = false;
            }
        }
    }

    /// Appends deployed runtime code as the last data entry of creation code.
    pub(crate) fn append_runtime_code(
        &mut self,
        runtime: ir::Data,
        libraries: &LibraryTable,
    ) -> ir::DataId {
        debug_assert_eq!(self.artifact_kind, ArtifactKind::Constructor);
        // Runtime relocations can name libraries that runtime linking interned.
        self.program.libraries.clone_from(libraries);
        self.program.data.push(runtime)
    }

    /// Emits a relocatable constant-data address push.
    pub(crate) fn emit_push_data(&mut self, data: ir::DataRef) {
        self.push_ir_instruction(ir::Instruction::push_data(data));
    }

    /// Emits a size derived from a data length, which final assembly supplies.
    pub(crate) fn emit_push_data_size(&mut self, size: ir::DataSize) {
        // push_data_size data, addend[, aligned]
        self.push_ir_instruction(ir::Instruction::push_data_size(size));
    }

    /// Returns optimistic and block-layout byte sizes for the entry trace through
    /// the current block.
    pub(crate) fn current_trace_size_bounds(
        &self,
        block_target_width: usize,
        deferred_value_width: usize,
    ) -> Option<(usize, usize)> {
        let current = self.current_block?;
        let mut references = index_vec![0usize; self.program.blocks.len()];
        references[ir::BlockId::ENTRY] = 1;
        for &(_, _, label) in &self.label_relocations {
            if let Some(&target) = self.label_blocks.get(&label) {
                references[target] += 1;
            }
        }
        for (_, targets, _) in &self.indexed_jump_relocations {
            for &label in targets {
                if let Some(&target) = self.label_blocks.get(&label) {
                    references[target] += 1;
                }
            }
        }
        for block in self.program.blocks.indices() {
            if self.explicit_jump_target(block).is_none()
                && !self.block_has_explicit_terminator(block)
                && block.index() + 1 < self.program.blocks.len()
            {
                references[ir::BlockId::from_usize(block.index() + 1)] += 1;
            }
        }

        let mut trace = Vec::new();
        trace.push(current);
        while trace.last().copied() != Some(ir::BlockId::ENTRY) {
            let target = *trace.last()?;
            let mut predecessors = self
                .program
                .blocks
                .indices()
                .filter(|&block| self.trace_successor(block) == Some(target));
            let predecessor = predecessors.next()?;
            if predecessors.next().is_some() || trace.contains(&predecessor) {
                return None;
            }
            trace.push(predecessor);
        }
        trace.reverse();

        let mut bounds = (0usize, 0usize);
        for (position, &block) in trace.iter().enumerate() {
            if position != 0 && references[block] > 1 {
                bounds.0 += 1;
                bounds.1 += 1;
            }

            let next = trace.get(position + 1).copied();
            let instructions = &self.program.blocks[block].instructions;
            let end = if self.explicit_jump_target(block).is_some_and(|target| Some(target) == next)
            {
                instructions.len() - 2
            } else {
                instructions.len()
            };
            for (index, inst) in instructions[..end].iter().enumerate() {
                let (min_size, layout_size) = self.instruction_size_bounds(
                    block,
                    index,
                    inst,
                    block_target_width,
                    deferred_value_width,
                );
                bounds.0 += min_size;
                bounds.1 += layout_size;
            }
        }
        Some(bounds)
    }

    fn trace_successor(&self, block: ir::BlockId) -> Option<ir::BlockId> {
        if self
            .indexed_jump_relocations
            .binary_search_by_key(&block, |&(source, _, _)| source)
            .is_ok()
        {
            None
        } else if let Some(target) = self.explicit_jump_target(block) {
            Some(target)
        } else if self.block_has_explicit_terminator(block) {
            None
        } else {
            (block.index() + 1 < self.program.blocks.len())
                .then(|| ir::BlockId::from_usize(block.index() + 1))
        }
    }

    fn debug_assert_dataflow_relocations_sorted(&self) {
        debug_assert!(self.label_relocations.is_sorted_by_key(|r| (r.0, r.1)));
        debug_assert!(self.indexed_jump_relocations.is_sorted_by_key(|r| r.0));
    }

    fn explicit_jump_target(&self, block: ir::BlockId) -> Option<ir::BlockId> {
        let instructions = &self.program.blocks[block].instructions;
        let [.., push, jump] = instructions.as_slice() else { return None };
        if !push.is_encoded_push() || jump.is_encoded_push() || jump.opcode != op::JUMP {
            return None;
        }
        let instruction = instructions.len() - 2;
        let index = self
            .label_relocations
            .binary_search_by_key(&(block, instruction), |&(source, index, _)| (source, index))
            .ok()?;
        self.label_blocks.get(&self.label_relocations[index].2).copied()
    }

    fn block_has_explicit_terminator(&self, block: ir::BlockId) -> bool {
        self.indexed_jump_relocations.binary_search_by_key(&block, |&(source, _, _)| source).is_ok()
            || self.program.blocks[block]
                .instructions
                .last()
                .is_some_and(|inst| !inst.is_encoded_push() && op::is_terminal(inst.opcode))
    }

    fn instruction_size_bounds(
        &self,
        block: ir::BlockId,
        instruction: usize,
        inst: &ir::Instruction,
        block_target_width: usize,
        deferred_value_width: usize,
    ) -> (usize, usize) {
        if inst.pushed_library().is_some() {
            (21, 21)
        } else if let Some(type_size) = inst.immutable_type_size() {
            let size = usize::from(type_size.bytes()) + 1;
            (size, size)
        } else if !inst.is_encoded_push() {
            let size = inst.as_stack_op().map_or(1, |stack_op| {
                stack_op
                    .assembled_len(self.gcx.sess.opts.evm_version)
                    .expect("stack operation must support the target EVM version")
            });
            (size, size)
        } else if let Some(value) = inst.pushed_value() {
            let size = push_len(self.gcx.sess.opts.evm_version, value);
            (size, size)
        } else if self
            .label_relocations
            .iter()
            .any(|&(source, index, _)| source == block && index == instruction)
        {
            (2, block_target_width + 1)
        } else if let Some(id) =
            self.deferred_relocations.iter().find_map(|&(source, index, id)| {
                (source == block && index == instruction).then_some(id)
            })
        {
            self.deferred_values.get(&id).map_or((1, deferred_value_width + 1), |&value| {
                let size = push_len(self.gcx.sess.opts.evm_version, value);
                (size, size)
            })
        } else if let Some(id) = self.alloc_relocations.iter().find_map(|&(source, index, id)| {
            (source == block && index == instruction).then_some(id)
        }) {
            let slot_size =
                push_len(self.gcx.sess.opts.evm_version, U256::from(EvmMemoryLayout::FMP_SLOT));
            self.deferred_allocations.get(&id).map_or((1, slot_size * 2 + 33 + 4), |resolution| {
                let size = match resolution {
                    DeferredAllocResolution::Static(address) => {
                        push_len(self.gcx.sess.opts.evm_version, *address)
                    }
                    DeferredAllocResolution::Dynamic(size) => {
                        slot_size * 2 + push_len(self.gcx.sess.opts.evm_version, *size) + 4
                    }
                };
                (size, size)
            })
        } else {
            (1, 33)
        }
    }

    /// Emits a push instruction that will be resolved to a label's offset.
    pub(crate) fn emit_push_label(&mut self, label: Label) {
        let (block, instruction) = self.push_ir_instruction(ir::Instruction::push_relocation());
        self.label_relocations.push((block, instruction, label));
        self.debug_assert_dataflow_relocations_sorted();
    }

    /// Terminates the current block with an indexed jump to one of `targets`.
    pub(crate) fn emit_indexed_jump(&mut self, targets: Vec<Label>) {
        assert!(!targets.is_empty(), "indexed jump must have at least one target");
        let block = self.current_block.take().expect("indexed jump requires a current block");
        let mut metadata = ir::Metadata::default();
        metadata.set_source_spans(self.current_source_spans.iter().copied());
        metadata.set_all_source_spans(self.current_all_source_spans);
        metadata.set_debug_loc_kind(self.current_debug_loc_kind);
        metadata.set_modifier_depth(self.current_modifier_depth);
        self.indexed_jump_relocations.push((block, targets, metadata));
        self.debug_assert_dataflow_relocations_sorted();
    }

    /// Emits a push instruction for a deferred constant.
    pub(crate) fn emit_push_deferred(&mut self, id: DeferredConst) {
        let (block, instruction) = self.push_ir_instruction(ir::Instruction::push_relocation());
        self.deferred_relocations.push((block, instruction, id));
    }

    /// Sets the value of a deferred constant.
    pub(crate) fn set_deferred_const(&mut self, id: DeferredConst, value: U256) {
        self.deferred_values.insert(id, value);
    }

    /// Emits an allocation whose static or dynamic placement is chosen after
    /// exact backend frame layout is known.
    pub(in crate::backend) fn emit_deferred_alloc(&mut self) -> DeferredAlloc {
        let id = self.next_deferred_alloc.next();
        let (block, instruction) = self.push_ir_instruction(ir::Instruction::push_relocation());
        self.alloc_relocations.push((block, instruction, id));
        id
    }

    /// Resolves an allocation to a compile-time address.
    pub(in crate::backend) fn set_deferred_alloc_static(
        &mut self,
        id: DeferredAlloc,
        address: U256,
    ) {
        self.deferred_allocations.insert(id, DeferredAllocResolution::Static(address));
    }

    /// Resolves an allocation to the ordinary free-memory-pointer bump.
    pub(in crate::backend) fn set_deferred_alloc_dynamic(&mut self, id: DeferredAlloc, size: U256) {
        self.deferred_allocations.insert(id, DeferredAllocResolution::Dynamic(size));
    }

    /// Emits a symbolic library address.
    pub(crate) fn emit_push_library(&mut self, value: LibraryId) {
        // push_library library
        self.push_ir_instruction(ir::Instruction::push_library(value));
    }

    /// Emits a `PUSH<N>` zero placeholder for the immutable identified by `id`.
    pub(crate) fn emit_push_immutable(&mut self, id: ImmutableId, type_size: TypeSize) {
        self.push_ir_instruction(ir::Instruction::push_immutable(id, type_size));
    }

    /// Defines a label and emits a `JUMPDEST` at the current position.
    pub(crate) fn define_label(&mut self, label: Label) {
        let mut block = ir::Block::new(self.program.blocks.len() as u32);
        if self.cold_labels.contains(label) {
            block.metadata.hotness = ir::Hotness::Cold;
        }
        if self.loop_labels.contains(label) {
            block.metadata.in_loop = true;
        }
        block.metadata.repeats = self.repeating_code;
        block.metadata.optimization = self.block_optimization;
        let block = self.add_current_block(block);
        self.block_labels.push(Some(label));
        self.label_blocks.insert(label, block);
    }

    /// Defines the entry label of an internal function that returns, with how a call to it
    /// returns. See [`ir::BlockMetadata::call_effect`].
    pub(crate) fn define_function_label(&mut self, label: Label, call_effect: ir::CallEffect) {
        self.define_label(label);
        let block = self.label_blocks[&label];
        self.program.blocks[block].metadata.call_effect = Some(call_effect);
    }

    /// Marks the block of `label` as the entry of an internal function.
    pub(crate) fn mark_function_entry(&mut self, label: Label) {
        let block = self.label_blocks[&label];
        self.program.blocks[block].metadata.function_entry = true;
    }

    /// Defines the entry label of an external function, which the runtime dispatch jumps to.
    pub(crate) fn define_external_entry_label(&mut self, label: Label) {
        self.define_label(label);
        let block = self.label_blocks[&label];
        self.program.blocks[block].metadata.external_entry = true;
    }

    /// Defines a hidden internal-call return label. The callee consumes its address with `JUMP`;
    /// MIR values cannot inspect the hidden word or observe the label's numeric identity.
    pub(crate) fn define_continuation_label(&mut self, label: Label) {
        // continuation: <caller resumes after callee's indirect jump>
        self.define_label(label);
        let block = self.label_blocks[&label];
        self.program.blocks[block].metadata.is_continuation = true;
        // The return tag is placed under the call's own location.
        self.set_label_origin_from_current(label);
    }

    /// Sets the source origins of the `JUMPDEST` of the block that `label` started.
    pub(crate) fn set_label_origins(
        &mut self,
        label: Label,
        spans: impl IntoIterator<Item = solar_interface::Span>,
        modifier_depth: u32,
    ) {
        let block = self.label_blocks[&label];
        let metadata = &mut self.program.blocks[block].label_metadata;
        metadata.set_source_spans(spans);
        metadata.set_modifier_depth(modifier_depth);
    }

    /// Sets the source origin of the `JUMPDEST` of the block that `label` started to the current
    /// origin, when it is a single span.
    pub(crate) fn set_label_origin_from_current(&mut self, label: Label) {
        if let [span] = self.current_source_spans[..] {
            self.set_label_origins(label, [span], self.current_modifier_depth);
        }
    }

    /// Marks a label-started block as cold for EVM IR layout passes.
    pub(in crate::backend) fn mark_label_cold(&mut self, label: Label) {
        self.cold_labels.insert(label);
        if let Some(&block) = self.label_blocks.get(&label) {
            self.program.blocks[block].metadata.hotness = ir::Hotness::Cold;
        }
    }

    /// Marks a label-started block as part of a loop.
    pub(in crate::backend) fn mark_label_loop(&mut self, label: Label) {
        // label: body => label [loop]: body
        self.loop_labels.insert(label);
        if let Some(&block) = self.label_blocks.get(&label) {
            self.program.blocks[block].metadata.in_loop = true;
        }
    }

    /// Adds `block`, makes it current, and gives it the pending comment.
    fn add_current_block(&mut self, block: ir::Block) -> ir::BlockId {
        let label = block.label;
        let block = self.program.add_block(block);
        self.current_block = Some(block);
        if let Some(note) = self.pending_comment.take() {
            self.program.comments.push(label, &note);
        }
        block
    }

    fn current_block(&mut self) -> ir::BlockId {
        if let Some(block) = self.current_block {
            return block;
        }
        let mut block = ir::Block::new(self.program.blocks.len() as u32);
        block.metadata.repeats = self.repeating_code;
        block.metadata.optimization = self.block_optimization;
        let block = self.add_current_block(block);
        self.block_labels.push(None);
        block
    }

    fn push_ir_instruction(&mut self, mut instruction: ir::Instruction) -> (ir::BlockId, usize) {
        instruction.metadata.set_source_spans(self.current_source_spans.iter().copied());
        instruction.metadata.set_all_source_spans(self.current_all_source_spans);
        instruction.metadata.set_debug_loc_kind(self.current_debug_loc_kind);
        instruction.metadata.set_modifier_depth(self.current_modifier_depth);
        let (block, index) = self.next_instruction_position();
        self.program.blocks[block].instructions.push(instruction);
        (block, index)
    }

    /// Returns the block and index the next emitted instruction will take.
    pub(crate) fn next_instruction_position(&mut self) -> (ir::BlockId, usize) {
        let block = self.current_block();
        (block, self.program.blocks[block].instructions.len())
    }

    /// Returns the block and index the next emitted instruction will take, without starting a
    /// block: a block not started yet takes the next block's ID.
    pub(crate) fn insertion_point(&self) -> (ir::BlockId, usize) {
        match self.current_block {
            Some(block) => (block, self.program.blocks[block].instructions.len()),
            None => (ir::BlockId::from_usize(self.program.blocks.len()), 0),
        }
    }

    /// Returns the block a defined label starts.
    pub(crate) fn label_block(&self, label: Label) -> Option<ir::BlockId> {
        self.label_blocks.get(&label).copied()
    }

    /// Deferred constants still referenced after instruction deletion.
    pub(crate) fn referenced_deferred_constants(&self) -> impl Iterator<Item = DeferredConst> + '_ {
        self.deferred_relocations.iter().map(|&(_, _, constant)| constant)
    }

    pub(in crate::backend) fn finish_evm_ir(&mut self) -> Option<(ir::Module, Vec<Option<Label>>)> {
        self.debug_assert_dataflow_relocations_sorted();
        let mut module = std::mem::take(&mut self.program);
        self.current_block = None;
        if module.blocks.is_empty() {
            module.clear();
            self.program = module;
            return None;
        }

        for (block, instruction, label) in self.label_relocations.drain(..) {
            let target = self
                .label_blocks
                .get(&label)
                .copied()
                .unwrap_or_else(|| panic!("label {label:?} was never defined"));
            let replacement = ir::Instruction::push_block(target);
            module.blocks[block].instructions[instruction].replace_preserving_metadata(replacement);
        }
        for (block, instruction, id) in self.deferred_relocations.drain(..) {
            let value = self
                .deferred_values
                .get(&id)
                .copied()
                .unwrap_or_else(|| panic!("deferred constant {id:?} was never resolved"));
            let replacement = ir::Instruction::push_value(value);
            module.blocks[block].instructions[instruction].replace_preserving_metadata(replacement);
        }
        // Allocation placeholders expand to more than one instruction, so they
        // splice after every in-place relocation patch above. Descending
        // instruction order keeps earlier indices in the same block valid.
        let mut alloc_relocations = std::mem::take(&mut self.alloc_relocations);
        alloc_relocations.sort_unstable_by_key(|&(block, instruction, _)| {
            std::cmp::Reverse((block, instruction))
        });
        for (block, instruction, id) in alloc_relocations.drain(..) {
            let metadata = module.blocks[block].instructions[instruction].metadata.clone();
            let resolution = self
                .deferred_allocations
                .get(&id)
                .copied()
                .unwrap_or_else(|| panic!("deferred allocation {id:?} was never resolved"));
            let push = |value: U256| ir::Instruction::push_value(value);
            let mut replacement = match resolution {
                DeferredAllocResolution::Static(address) => vec![push(address)],
                DeferredAllocResolution::Dynamic(size) => vec![
                    push(U256::from(EvmMemoryLayout::FMP_SLOT)),
                    ir::Instruction::opcode(op::MLOAD),
                    ir::Instruction::stack_op(op::StackOp::Dup(1)),
                    push(size),
                    ir::Instruction::opcode(op::ADD),
                    push(U256::from(EvmMemoryLayout::FMP_SLOT)),
                    ir::Instruction::opcode(op::MSTORE),
                ],
            };
            for inst in &mut replacement {
                inst.metadata.preserve_debug_loc(&metadata);
            }
            if let Some(function) = metadata.function_invoke()
                && let Some(inst) = replacement.last_mut()
            {
                inst.metadata.set_function_invoke(function);
            }
            if let Some(exit) = metadata.function_exit()
                && let Some(inst) = replacement.last_mut()
            {
                inst.metadata.set_function_exit(exit);
            }
            module.blocks[block].instructions.splice(instruction..=instruction, replacement);
        }
        self.deferred_allocations.clear();
        self.alloc_relocations = alloc_relocations;

        if self.program_is_finalized {
            self.program_is_finalized = false;
            debug_assert!(self.indexed_jump_relocations.is_empty());
        } else {
            self.finalize_evm_ir(&mut module);
        }

        self.label_blocks.clear();
        self.cold_labels.clear();
        self.loop_labels.clear();

        Some((module, std::mem::take(&mut self.block_labels)))
    }

    fn finalize_evm_ir(&mut self, module: &mut ir::Module) {
        let track_debug_info = module.debug_info_is_tracked();
        for block_id in module.blocks.indices() {
            let next = (block_id.index() + 1 < module.blocks.len())
                .then(|| ir::BlockId::from_usize(block_id.index() + 1));
            let block = &mut module.blocks[block_id];
            let (mut terminator, remove, metadata) = if let [.., push, jump] =
                block.instructions.as_slice()
                && !jump.is_encoded_push()
                && jump.opcode == op::JUMP
                && let Some(target) = push.pushed_block()
                && push.is_encoded_push()
            {
                (ir::Terminator::new(ir::TerminatorKind::Jump(target)), 2, jump.metadata.clone())
            } else if let Some(last) = block.instructions.last()
                && !last.is_encoded_push()
                && last.opcode == op::STOP
            {
                (ir::Terminator::new(ir::TerminatorKind::Op(op::STOP)), 1, last.metadata.clone())
            } else if let Some(last) = block.instructions.last()
                && !last.is_encoded_push()
                && op::is_terminal(last.opcode)
            {
                (ir::Terminator::new(ir::TerminatorKind::Op(last.opcode)), 1, last.metadata.clone())
            } else {
                let mut metadata = ir::Metadata::default();
                if let Some(origin) = self.fallthrough_origins.remove(&block_id) {
                    metadata.preserve_debug_loc(&origin);
                } else if track_debug_info {
                    // NOTE: A source fallthrough records its own context above. An implicit
                    // edge between assembler fragments, such as a call continuation and the
                    // next block, has no source operation: LLVM's `getCompilerGenerated`.
                    metadata.set_debug_loc_kind(DebugLocKind::CompilerGenerated);
                }
                (
                    next.map_or_else(ir::Terminator::implicit_stop, |target| {
                        ir::Terminator::new(ir::TerminatorKind::Jump(target))
                    }),
                    0,
                    metadata,
                )
            };
            block.instructions.truncate(block.instructions.len() - remove);
            terminator.metadata.preserve_debug_loc(&metadata);
            if let Some(function) = metadata.function_invoke() {
                terminator.metadata.set_function_invoke(function);
            }
            if let Some(exit) = metadata.function_exit() {
                terminator.metadata.set_function_exit(exit);
            }
            block.terminator = Some(terminator);
        }

        for (block, targets, metadata) in self.indexed_jump_relocations.drain(..) {
            let targets = targets
                .into_iter()
                .map(|label| {
                    self.label_blocks
                        .get(&label)
                        .copied()
                        .unwrap_or_else(|| panic!("label {label:?} was never defined"))
                })
                .collect::<Vec<_>>()
                .into_boxed_slice();
            let mut terminator = ir::Terminator::new(ir::TerminatorKind::IndexedJump(targets));
            terminator.metadata = metadata;
            module.blocks[block].terminator = Some(terminator);
        }

        // MIR shares data between creation and runtime. Select this artifact's data before
        // packing, which keeps the last entry of creation code last.
        let mut used = DenseBitSet::new_empty(module.data.len());
        for (id, data) in module.data.iter_enumerated() {
            if data.emit_in_runtime {
                used.insert(id);
            }
        }
        for block in &module.blocks {
            for inst in &block.instructions {
                match inst.value {
                    Some(ir::PushValue::Data(data)) => {
                        used.insert(data.id);
                    }
                    Some(ir::PushValue::DataSize(size)) => {
                        used.insert(size.data);
                    }
                    _ => {}
                }
            }
        }
        let mut remap = index_vec![None; module.data.len()];
        for (id, data) in std::mem::take(&mut module.data).into_iter_enumerated() {
            if used.contains(id) {
                remap[id] = Some(module.data.push(data));
            }
        }
        for block in &mut module.blocks {
            for inst in &mut block.instructions {
                match &mut inst.value {
                    Some(ir::PushValue::Data(data)) => data.id = remap[data.id].unwrap(),
                    Some(ir::PushValue::DataSize(size)) => size.data = remap[size.data].unwrap(),
                    _ => {}
                }
            }
        }
    }
}
