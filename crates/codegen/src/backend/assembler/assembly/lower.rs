//! Lowering from block EVM IR to its finalized layout-linear form.

use super::{AsmInst, AsmInstKind, Program, TablePacking, indexed_jump};
use crate::{
    backend::{
        assembler::{
            ArtifactKind, Assembler, Label, OptimizedProgram, PreparedAssembly, ScheduledProgram,
        },
        evm::{
            DebugFunction,
            ir::{self, BlockId},
            op,
        },
    },
    debugify::Origins,
    link::{EmbeddedBytecodes, LibraryTable},
    solar_tv::indexed,
};
use solar_data_structures::{bit_set::DenseBitSet, index::IndexVec, map::FxHashMap};

impl Assembler<'_> {
    /// Runs the EVM IR pipeline over the emitted program and keeps the result for
    /// [`Self::prepare_linked`]. Returns the origins of the program as stack scheduling emitted
    /// it when auditing.
    pub(in crate::backend) fn optimize(&mut self) -> Option<Origins> {
        self.optimize_capturing(false).origins
    }

    /// Runs [`Self::optimize`], first returning a copy of the program as stack scheduling emitted
    /// it when `capture_scheduled` is set.
    #[tracing::instrument(
        name = "evm_ir_pipeline",
        level = "debug",
        skip_all,
        fields(program = %self.program.name()),
    )]
    pub(in crate::backend) fn optimize_capturing(
        &mut self,
        capture_scheduled: bool,
    ) -> ScheduledProgram {
        let audit = crate::debugify::enabled(self.gcx);
        let Some((mut program, labels)) = self.finish_evm_ir() else {
            return ScheduledProgram { evm_ir: None, origins: audit.then(Origins::default) };
        };
        let evm_ir = capture_scheduled.then(|| program.clone());
        let origins = audit.then(|| Origins::evm_after(&mut program));
        let failed = crate::lean_stages::scheduled(self.gcx, &program).is_err()
            || !self.run_pipeline(&mut program, true);
        self.optimized = Some(OptimizedProgram { program, labels, failed });
        ScheduledProgram { evm_ir, origins }
    }

    /// Legalizes the emitted program for the target without the EVM IR pipeline, which already
    /// ran on it, and keeps the result for [`Self::prepare_linked`].
    pub(in crate::backend) fn legalize(&mut self) {
        let Some((mut program, labels)) = self.finish_evm_ir() else { return };
        let failed = crate::lean_stages::scheduled(self.gcx, &program).is_err()
            || !self.run_pipeline(&mut program, false);
        self.optimized = Some(OptimizedProgram { program, labels, failed });
    }

    /// Runs the EVM IR pipeline when `passes` is set, then legalization, returning whether neither
    /// reported an error.
    fn run_pipeline(&mut self, program: &mut ir::Module, passes: bool) -> bool {
        let errors_before = self.gcx.dcx().err_count();
        let gcx = self.gcx;
        let succeeded = || gcx.dcx().err_count() == errors_before;
        if passes {
            let _changed = ir::run_pipeline(self.gcx, program, None);
        }
        if !succeeded() {
            return false;
        }
        let _legalized = ir::legalize_revert(self.gcx, program);
        if !succeeded() {
            return false;
        }
        if crate::lean_stages::evm_pass(self.gcx, "legalize-revert", 0, program).is_err() {
            return false;
        }
        ir::verifier(self.gcx).verify_after_legalization(program);
        succeeded()
    }

    /// Links embedded contract bytecode into the optimized program's deferred data, interning
    /// its libraries into `libraries`, and lowers the program to primitive assembly.
    #[tracing::instrument(name = "link_and_lower", level = "debug", skip_all)]
    pub(in crate::backend) fn prepare_linked(
        &mut self,
        bytecodes: &EmbeddedBytecodes,
        libraries: &mut LibraryTable,
        capture_evm_ir: bool,
        capture_debug_info: bool,
    ) -> PreparedAssembly {
        let Some(OptimizedProgram { program: mut ir_program, mut labels, failed }) =
            self.optimized.take()
        else {
            return PreparedAssembly::default();
        };
        if failed {
            return failed_preparation(ir_program, capture_evm_ir);
        }
        // NOTE: Lean stages name data by what it holds, which linking fills in and packing shares:
        // record each entry's name before linking and its length after.
        let mut data = (self.gcx.sess.opts.unstable.emit_lean_stages.is_some()).then(|| {
            ir_program
                .data
                .iter()
                .map(|data| (crate::lean_stages::data_key(data), 0))
                .collect::<Vec<_>>()
        });
        let linked = ir_program.link(bytecodes, libraries);
        for ((_, len), entry) in data.iter_mut().flatten().zip(&ir_program.data) {
            *len = entry.bytes.known().map_or(0, |bytes| bytes.len());
        }
        let mut remap = None;
        if linked {
            ir_program.fold_data_sizes();
            // With literal sizes, linked bytes can share storage with other data.
            remap = ir::pack_linked_data(&mut ir_program);
        }
        let data_keys = data_keys(data.unwrap_or_default(), remap.as_ref());
        let errors_before = self.gcx.dcx().err_count();
        let (program, indexed_audit) =
            lower_evm_ir(self, &mut ir_program, &mut labels, capture_debug_info);
        validate_program_evm_version(self, &program);
        if self.gcx.dcx().err_count() != errors_before {
            return failed_preparation(ir_program, capture_evm_ir);
        }
        let evm_ir = if capture_evm_ir {
            Some(ir_program)
        } else {
            self.program = ir_program;
            self.program.clear();
            None
        };
        self.block_labels = labels;
        PreparedAssembly { evm_ir, program, data_keys, indexed_audit }
    }
}

/// Where packing put each data entry, named and with its length: the same entry unless it moved.
fn data_keys(
    data: Vec<(String, usize)>,
    remap: Option<&FxHashMap<ir::DataId, ir::DataRef>>,
) -> Vec<(String, ir::DataRef, usize)> {
    data.into_iter()
        .enumerate()
        .filter_map(|(id, (key, len))| {
            let id = ir::DataId::new(id);
            let at =
                remap.map_or(Some(ir::DataRef::new(id, 0)), |remap| remap.get(&id).copied())?;
            Some((key, at, len))
        })
        .collect()
}

fn failed_preparation(ir_program: ir::Module, capture_evm_ir: bool) -> PreparedAssembly {
    PreparedAssembly { evm_ir: capture_evm_ir.then_some(ir_program), ..Default::default() }
}

fn validate_program_evm_version(assembler: &Assembler<'_>, program: &Program) {
    let evm_version = assembler.gcx.sess.opts.evm_version;
    for inst in &program.instructions {
        let (opcode, immediate) = match inst.kind() {
            AsmInstKind::Op(opcode) => (opcode, None),
            AsmInstKind::OpImmediate(opcode, immediate) => (opcode, Some(immediate)),
            _ => continue,
        };
        let name = op::mnemonic(opcode).unwrap_or("unknown");
        if !op::is_available(opcode, evm_version) {
            assembler
                .gcx
                .dcx()
                .err(format!(
                    "final assembly opcode `{name}` is unavailable for `{evm_version}` EVM"
                ))
                .emit();
            continue;
        }
        let Some(immediate) = immediate else { continue };
        let valid = match opcode {
            op::DUPN | op::SWAPN => op::decode_stack_depth(immediate).is_some(),
            op::EXCHANGE => op::decode_exchange(immediate).is_some(),
            _ => false,
        };
        if !valid {
            assembler
                .gcx
                .dcx()
                .err(format!(
                    "final assembly opcode `{name}` has invalid immediate `0x{immediate:02x}`"
                ))
                .emit();
        }
    }
}

/// Lowers finalized EVM IR into the linear label-bearing assembly stream.
pub(in crate::backend) fn lower_evm_ir(
    assembler: &mut Assembler<'_>,
    module: &mut ir::Module,
    labels: &mut Vec<Option<Label>>,
    capture_debug_info: bool,
) -> (Program, Option<indexed::Capture>) {
    // Finalized EVM IR represents every control-flow reference as a `BlockId`; the builder's
    // assembler-label table is no longer authoritative. Rebuild it for the final module so a
    // transform that deletes a block and reuses its sparse textual label cannot inherit the
    // deleted block's assembler label.
    reset_assembler_labels(labels);
    let indexed_source = indexed::enabled(assembler.gcx, module)
        .then(|| (module.to_text().to_string(), module.blocks.len()));
    let (mut indexed_jump_lowerings, mut tables) = indexed_jump::materialize_tables_with_metadata(
        module,
        assembler.gcx.sess.opts.evm_version,
        TablePacking::new(assembler.gcx, module.optimization),
    );
    indexed_jump::initialize_indexed_jump_widths(
        &mut indexed_jump_lowerings,
        &tables,
        assembler.gcx.sess.opts.evm_version,
        TablePacking::new(assembler.gcx, module.optimization),
    );
    let data_layout_is_observable = ir::data_layout_is_observable(module);
    for _ in 0..=32 {
        let mut sites = Vec::new();
        let program = lower_evm_ir_once(
            assembler,
            module,
            labels,
            &indexed_jump_lowerings,
            data_layout_is_observable,
            capture_debug_info,
            indexed_source.as_ref().map(|_| (&tables[..], &mut sites)),
        );
        // Without indexed tables, only final bytecode emission needs resolved offsets.
        if tables.is_empty() {
            return (program, None);
        }
        let (label_offsets, _) = assembler.resolve_label_offsets(&program);
        if !indexed_jump::refine_indexed_jump_widths(
            module,
            &mut tables,
            &mut indexed_jump_lowerings,
            labels,
            &label_offsets,
            assembler.gcx.sess.opts.evm_version,
            TablePacking::new(assembler.gcx, module.optimization),
        ) {
            let indexed_audit = indexed_source.map(|(source, original_blocks)| {
                let original_labels = module
                    .blocks
                    .iter()
                    .take(original_blocks)
                    .filter_map(|block| {
                        labels
                            .get(block.label as usize)
                            .copied()
                            .flatten()
                            .map(|label| (label, block.label))
                    })
                    .collect();
                indexed::Capture {
                    source,
                    module: module.name().to_string(),
                    artifact: assembler.artifact_kind.name().to_string(),
                    original_labels,
                    sites,
                }
            });
            return (program, indexed_audit);
        }
    }
    panic!("indexed jump widths did not reach a fixed point")
}

fn lower_evm_ir_once(
    assembler: &mut Assembler<'_>,
    module: &mut ir::Module,
    labels: &mut Vec<Option<Label>>,
    indexed_jump_lowerings: &IndexVec<BlockId, indexed_jump::IndexedJumpLowering>,
    data_layout_is_observable: bool,
    capture_debug_info: bool,
    indexed_audit: Option<(&[indexed_jump::IndexedJumpTable], &mut Vec<indexed::Site>)>,
) -> Program {
    allocate_referenced_labels(assembler, module, labels, indexed_jump_lowerings);

    let mut referenced_data = DenseBitSet::new_empty(module.data.len());
    for (id, data) in module.data.iter_enumerated() {
        if data.emit_in_runtime {
            referenced_data.insert(id);
        }
    }
    for block in &module.blocks {
        for inst in &block.instructions {
            if let Some(data) = inst.pushed_data() {
                referenced_data.insert(data.id);
            }
        }
    }
    let mut program = Program::with_debug_info(capture_debug_info);
    let valid_lent_invokes = module.valid_lent_invokes();
    let mut pending_block_invoke = None;
    let (audit_tables, mut audit_sites) = match indexed_audit {
        Some((tables, sites)) => (tables, Some(sites)),
        None => (&[][..], None),
    };
    let mut audit_tables = audit_tables.iter().peekable();
    for (block_id, block) in module.blocks.iter_enumerated() {
        let table = audit_tables.next_if(|table| table.source == block_id);
        let mask_index = table.and_then(|_| indexed::mask_producer(block));
        let mut mask_start = None;
        program.set_source_span(None);
        let block_modifier_depth = block.instructions.first().map_or_else(
            || block.terminator.as_ref().map_or(0, |term| term.metadata.modifier_depth()),
            |inst| inst.metadata.modifier_depth(),
        );
        program.set_modifier_depth(block_modifier_depth);
        let original = block.label as usize;
        // A lent function entry depends on its exclusive-edge check. Sharing may revoke it without
        // affecting a native block entry.
        let lent =
            valid_lent_invokes.contains(block_id).then_some(block.metadata.lent_invoke).flatten();
        let own_invoke = block.metadata.function_invoke.or(lent);
        if let Some(function) = own_invoke {
            // NOTE: Empty blocks that fall through can chain, so one instruction can enter two
            // functions. The last block of the chain marks the entry.
            pending_block_invoke = Some(function);
        }
        if let Some(label) = labels.get(original).copied().flatten() {
            // The label's own origin.
            if block.label_metadata.has_source_spans() {
                program.set_source_origins(&block.label_metadata);
                program.set_modifier_depth(block.label_metadata.modifier_depth());
            }
            program.define_label(label);
            // NOTE: A marker carried from an earlier byte-free block names only the fallthrough
            // entry. A referenced label has other entries, so it must not take the marker.
            let invoke = pending_block_invoke.take();
            program.mark_last_function_invoke(invoke.filter(|_| own_invoke.is_some()));
        }

        let instructions = &block.instructions;
        let mut index = 0;
        while index < instructions.len() {
            let inst = &instructions[index];
            let mask_start_index = mask_index == Some(index);
            // push id; coverage -> coverage; push id
            // The instrumenting EVM reads the counter from the push and skips it, so a probe
            // costs no gas or stack, and JUMPDEST analysis still sees a whole push.
            let order = match instructions.get(index + 1) {
                Some(next) if next.opcode == op::COVERAGE && inst.keeps_with_next() => {
                    [Some(next), Some(inst)]
                }
                _ => [Some(inst), None],
            };
            index += order.iter().flatten().count();
            for inst in order.into_iter().flatten() {
                if mask_start_index && inst.opcode != op::COVERAGE {
                    mask_start = Some(program.instructions.len());
                }
                lower_block_instruction(
                    assembler,
                    &mut program,
                    &mut pending_block_invoke,
                    inst,
                    module,
                    labels,
                );
            }
        }

        if let Some(terminator) = &block.terminator {
            program.set_source_origins(&terminator.metadata);
            program.set_modifier_depth(terminator.metadata.modifier_depth());
            let first = program.instructions.len();
            if let Some(table) = table
                && let Some(sites) = &mut audit_sites
            {
                sites.push(indexed::Site {
                    block: block.label,
                    start: first,
                    mask_start,
                    jumps: if table.entries.is_empty() { 1 } else { 2 },
                });
            }
            lower_terminator(
                assembler,
                &mut program,
                block_id,
                &terminator.kind,
                module,
                labels,
                indexed_jump_lowerings[block_id],
            );
            // NOTE: A fallthrough emits no instruction. Its activation event is
            // unknown, not an event on the preceding instruction. Do not retain
            // a jump or change layout just to preserve this debug information.
            if first < program.instructions.len() {
                if let Some(function) = pending_block_invoke.take() {
                    program.set_function_invoke(first, Some(function));
                }
                if let Some(function) = terminator.metadata.function_invoke() {
                    program.set_function_invoke(first, Some(function));
                }
                program.mark_last_function_exit(terminator.metadata.function_exit());
            }
        }
    }
    // An observable layout keeps every data entry in place; otherwise only referenced data goes.
    let mut emitted_data = if data_layout_is_observable {
        module.data.indices().collect::<Vec<_>>()
    } else {
        referenced_data.iter().collect()
    };
    // The trailers of the runtime code end the program, whatever order the data was interned in.
    emitted_data.sort_by_key(|&id| module.data[id].emit_in_runtime);
    // Keep opaque data unreachable from physical fallthrough, including malformed internal IR.
    let ends_with_terminal = program.instructions.last().is_some_and(
        |inst| matches!(inst.kind(), AsmInstKind::Op(opcode) if op::is_terminal(opcode)),
    );
    if !emitted_data.is_empty() && !ends_with_terminal {
        let last_terminator = module.blocks.last().and_then(|block| block.terminator.as_ref());
        match last_terminator {
            Some(term) => program.set_source_origins(&term.metadata),
            None => program.set_source_span(None),
        }
        program
            .set_modifier_depth(last_terminator.map_or(0, |term| term.metadata.modifier_depth()));
        program.push_op(op::STOP);
    }
    program.data.clone_from(&module.data);
    program.set_source_span(None);
    for data in emitted_data {
        program.append_data(data);
    }
    program
}

fn allocate_referenced_labels(
    assembler: &mut Assembler<'_>,
    module: &ir::Module,
    labels: &mut Vec<Option<Label>>,
    indexed_jump_lowerings: &IndexVec<BlockId, indexed_jump::IndexedJumpLowering>,
) {
    let mut referenced = DenseBitSet::new_empty(module.blocks.len());
    for (block_id, block) in module.blocks.iter_enumerated() {
        for inst in &block.instructions {
            if let Some(target) = inst.pushed_block() {
                referenced.insert(target);
            }
        }
        if let Some(terminator) = &block.terminator {
            let next = indexed_jump_lowerings[block_id]
                .outlined_entry_width
                .is_none()
                .then(|| module.next_block(block_id))
                .flatten();
            terminator.kind.visit_label_targets(next, |target| {
                referenced.insert(target);
            });
        }
    }
    for (block_id, block) in module.blocks.iter_enumerated() {
        let original = block.label as usize;
        if !referenced.contains(block_id)
            && let Some(label) = labels.get_mut(original)
        {
            *label = None;
        }
    }
    for block in referenced.iter() {
        label_for_block(assembler, module, block, labels);
    }
}

fn reset_assembler_labels(labels: &mut [Option<Label>]) {
    labels.fill(None);
}

/// Lowers a block instruction with its source origins and function events.
fn lower_block_instruction(
    assembler: &mut Assembler<'_>,
    program: &mut Program,
    pending_block_invoke: &mut Option<DebugFunction>,
    inst: &ir::Instruction,
    module: &ir::Module,
    labels: &mut Vec<Option<Label>>,
) {
    program.set_source_origins(&inst.metadata);
    program.set_modifier_depth(inst.metadata.modifier_depth());
    let first = program.instructions.len();
    lower_instruction(assembler, program, inst, module, labels);
    if first < program.instructions.len() {
        if let Some(function) = pending_block_invoke.take() {
            program.set_function_invoke(first, Some(function));
        }
        if let Some(function) = inst.metadata.function_invoke() {
            program.set_function_invoke(first, Some(function));
        }
        program.mark_last_function_exit(inst.metadata.function_exit());
    }
}

fn lower_instruction(
    assembler: &mut Assembler<'_>,
    program: &mut Program,
    inst: &ir::Instruction,
    module: &ir::Module,
    labels: &mut Vec<Option<Label>>,
) {
    let inst = if let Some(id) = inst.immutable_push() {
        let type_size = inst.immutable_type_size().expect("validated immutable width");
        assembler.immutable_push_inst(id, type_size)
    } else if inst.is_encoded_push() {
        // push_library source:library | push immediate
        if let Some(library) = inst.pushed_library() {
            AsmInst::push_library(library)
        } else if let Some(value) = inst.pushed_value() {
            assembler.push_inst(value)
        } else if let Some(block) = inst.pushed_block() {
            AsmInst::push_label(label_for_block(assembler, module, block, labels))
        } else if let Some(data) = inst.pushed_data() {
            AsmInst::push_data(program.push_data_ref(data))
        } else {
            unreachable!(
                "push must have one immediate, block, or data operand; sizes are linked first"
            )
        }
    } else if let Some(stack_op) = inst.as_stack_op() {
        match stack_op
            .lowering(assembler.gcx.sess.opts.evm_version)
            .expect("stack operation must support the target EVM version")
        {
            op::StackOpLowering::Direct(opcode, immediate) => {
                program.push(immediate.map_or_else(
                    || AsmInst::op(opcode),
                    |value| AsmInst::op_immediate(opcode, value),
                ))
            }
            op::StackOpLowering::SwapSequence(opcodes) => {
                for opcode in opcodes {
                    program.push_op(opcode);
                }
            }
        }
        return;
    } else {
        AsmInst::op(inst.opcode)
    };
    program.push(inst);
}

fn lower_terminator(
    assembler: &mut Assembler<'_>,
    program: &mut Program,
    block_id: BlockId,
    kind: &ir::TerminatorKind,
    module: &ir::Module,
    labels: &mut Vec<Option<Label>>,
    indexed_jump: indexed_jump::IndexedJumpLowering,
) {
    match kind {
        ir::TerminatorKind::Jump(target) => {
            if let Some(table_target_width) = indexed_jump.outlined_entry_width {
                let label = label_for_block(assembler, module, *target, labels);
                program.push(AsmInst::push_label_fixed(label, table_target_width));
                program.push_op(op::JUMP);
                return;
            }
            if module.jump_falls_through(block_id, *target) {
                // NOTE: Fallthrough emits no instruction for this edge's source span.
                // If the successor is shared, its unique source location stays unknown.
                // Do not retain a jump or duplicate code for it, or move the span onto an
                // instruction that also runs on another path.
                return;
            }
            let label = label_for_block(assembler, module, *target, labels);
            program.push_label(label);
            program.push_op(op::JUMP);
        }
        ir::TerminatorKind::JumpI { then_block, else_block } => {
            let next = module.next_block(block_id);
            if next == Some(*else_block) {
                let label = label_for_block(assembler, module, *then_block, labels);
                program.push_label(label);
                program.push_op(op::JUMPI);
            } else if next == Some(*then_block) {
                program.push_op(op::ISZERO);
                let label = label_for_block(assembler, module, *else_block, labels);
                program.push_label(label);
                program.push_op(op::JUMPI);
            } else {
                let then_label = label_for_block(assembler, module, *then_block, labels);
                program.push_label(then_label);
                program.push_op(op::JUMPI);
                let else_label = label_for_block(assembler, module, *else_block, labels);
                program.push_label(else_label);
                program.push_op(op::JUMP);
            }
        }
        ir::TerminatorKind::IndexedJump(targets) => {
            indexed_jump::lower(assembler, program, targets, module, labels, indexed_jump);
        }
        ir::TerminatorKind::Op(opcode) => {
            // A creation prefix is followed by runtime code and constructor arguments.
            // Its final STOP must halt before those bytes instead of falling into them.
            if *opcode != op::STOP
                || module.next_block(block_id).is_some()
                || module.code_follows
                || assembler.artifact_kind == ArtifactKind::Constructor
            {
                program.push_op(*opcode);
            }
        }
    }
}

pub(super) fn label_for_block(
    assembler: &mut Assembler<'_>,
    module: &ir::Module,
    block: BlockId,
    labels: &mut Vec<Option<Label>>,
) -> Label {
    let original = module.blocks[block].label as usize;
    if original >= labels.len() {
        labels.resize_with(original + 1, || None);
    }
    *labels[original].get_or_insert_with(|| assembler.new_label())
}
