//! Final relocation and EVM byte encoding.
//!
//! The assembler handles:
//! - Deferred immediate and immutable materialization.
//! - Label relocation.
//! - Exact PUSH-width relaxation to a least fixed point.
//! - Opaque program-data placement.
//! - Byte emission.

use crate::{
    backend::evm::{
        DebugFunction, DebugFunctionExit, DebugInfo, DebugInfoBuilder, DebugSpans, SourceOrigins,
        ir, op, op::WORD_BYTES,
    },
    debugify::Origins,
    link::{EmbeddedBytecodes, LibraryRelocation, LibraryTable, Trailer},
    mir::{ImmutableId, TypeSize},
    solar_tv::indexed,
};
use alloy_primitives::U256;
use solar_data_structures::{bit_set::GrowableBitSet, map::FxHashMap};
use solar_evmir::debug::DebugLocKind;
use solar_interface::{Symbol, config::OptimizationMode, sym};
use solar_sema::Gcx;
use std::collections::hash_map::Entry;

pub(crate) mod assembly;

mod id_counter;
pub(in crate::backend) use id_counter::IdCounter;

pub(super) use assembly::{AsmInst, AsmInstKind, DeferredAlloc, ImmutablePushId, PushValueId};
pub(crate) use assembly::{DeferredConst, Label};

mod local_interner;
pub(in crate::backend) use local_interner::LocalInterner;

use assembly::Program as AssemblyProgram;

const _: () = assert!(size_of::<AsmInst>() == 4);

/// An immutable placeholder emitted into the assembled bytecode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImmutableRef {
    /// The immutable identifier.
    pub id: ImmutableId,
    /// Byte offset of the `PUSH<N>` opcode in the assembled bytecode.
    /// The placeholder bytes start one byte later.
    pub code_offset: usize,
    /// Type size encoded by the placeholder.
    pub type_size: TypeSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::backend) struct ImmutablePush {
    // Unlike a deferred constant, this value is unknown until the constructor runs.
    // Assembly must therefore retain its fixed width and emit a patch relocation.
    id: ImmutableId,
    type_size: TypeSize,
}

/// Result of assembly.
#[derive(Debug)]
pub(crate) struct AssembledCode {
    /// The final bytecode.
    pub bytecode: Vec<u8>,
    /// All immutable placeholders, in emission order.
    pub immutable_refs: Vec<ImmutableRef>,
    /// Byte offsets of library addresses, including embedded program data.
    pub library_relocations: Vec<LibraryRelocation>,
    /// Contracts' trailing runtime data, including embedded program data.
    pub trailers: Vec<Trailer>,
    /// The program data in the bytecode: each one's ID, offset and length.
    pub data: Vec<(ir::DataId, usize, usize)>,
    /// With `-Zemit-lean-stages`, where each data entry of the EVM IR before linking is in the
    /// bytecode: its Lean stage key, offset and length.
    pub data_places: Vec<(String, usize, usize)>,
    /// Final EVM IR captured immediately before byte emission.
    pub evm_ir: Option<ir::Module>,
    /// Final instruction offsets and source spans.
    pub debug_info: Option<DebugInfo>,
}

/// The bytecode artifact currently being assembled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ArtifactKind {
    /// Deployed runtime bytecode.
    #[default]
    Runtime,
    /// Creation bytecode that runs during deployment.
    Constructor,
}

impl ArtifactKind {
    /// Returns this artifact's name in EVM IR output.
    pub(in crate::backend) const fn name(self) -> Symbol {
        match self {
            Self::Runtime => sym::runtime,
            Self::Constructor => sym::deployment,
        }
    }
}

/// Final EVM IR lowered to primitive assembly.
#[derive(Debug, Default)]
pub(in crate::backend) struct PreparedAssembly {
    pub(in crate::backend) program: AssemblyProgram,
    pub(in crate::backend) evm_ir: Option<ir::Module>,
    /// With `-Zemit-lean-stages`, each data entry before linking: its key, the entry and offset it
    /// is at in `program`, and its length.
    pub(in crate::backend) data_keys: Vec<(String, ir::DataRef, usize)>,
    pub(in crate::backend) indexed_audit: Option<indexed::Capture>,
}

/// Relocating assembler for finalized EVM IR.
#[derive(Debug)]
pub(crate) struct Assembler<'gcx> {
    pub(in crate::backend) gcx: Gcx<'gcx>,
    /// Artifact whose labels are being laid out.
    pub(in crate::backend) artifact_kind: ArtifactKind,
    /// EVM IR emitted directly by MIR lowering.
    pub(in crate::backend) program: ir::Module,
    /// Whether `program` already has explicit EVM IR terminators.
    pub(in crate::backend) program_is_finalized: bool,
    /// Block currently receiving emitted instructions.
    pub(in crate::backend) current_block: Option<ir::BlockId>,
    /// Comment for the next block that code creates, set while none is open.
    pub(in crate::backend) pending_comment: Option<String>,
    /// Source span attached to newly emitted EVM IR operations.
    pub(in crate::backend) current_source_spans: DebugSpans,
    /// Whether the current source origins all hold, instead of being alternatives.
    pub(in crate::backend) current_all_source_spans: bool,
    /// Why new EVM IR operations have no source origin, when they have none.
    pub(in crate::backend) current_debug_loc_kind: DebugLocKind,
    /// Legacy source-map modifier nesting depth attached to new EVM IR operations.
    pub(in crate::backend) current_modifier_depth: u32,
    /// Source origins and location kind of the jump that falls through at the end of an EVM IR
    /// block.
    pub(in crate::backend) fallthrough_origins: FxHashMap<ir::BlockId, ir::Metadata>,
    /// Original assembler label attached to each EVM IR block.
    pub(in crate::backend) block_labels: Vec<Option<Label>>,
    /// Defined assembler labels and their EVM IR blocks.
    pub(in crate::backend) label_blocks: FxHashMap<Label, ir::BlockId>,
    /// Labels marked cold before or after their definition.
    pub(in crate::backend) cold_labels: GrowableBitSet<Label>,
    /// Labels whose blocks run once per loop iteration.
    pub(in crate::backend) loop_labels: GrowableBitSet<Label>,
    /// Whether the code being emitted may run more than once, as the creation code that a loop
    /// calls does: its blocks are marked `repeats`.
    pub(in crate::backend) repeating_code: bool,
    /// The objective of the function being emitted when it differs from the module's: its blocks
    /// are marked with it.
    pub(in crate::backend) block_optimization: Option<OptimizationMode>,
    /// Unresolved block references emitted as push operands.
    /// Ordered by (block, instruction); EVM IR construction uses binary search.
    pub(in crate::backend) label_relocations: Vec<(ir::BlockId, usize, Label)>,
    /// Unresolved deferred constants emitted as push operands.
    pub(in crate::backend) deferred_relocations: Vec<(ir::BlockId, usize, DeferredConst)>,
    /// Indexed jumps whose possible targets are assembler labels, ordered by source block.
    pub(in crate::backend) indexed_jump_relocations: Vec<(ir::BlockId, Vec<Label>, ir::Metadata)>,
    /// Interned push immediates too large for inline storage.
    pub(in crate::backend) push_values: LocalInterner<U256, PushValueId>,
    /// Interned immutable placeholders.
    pub(in crate::backend) immutable_pushes: LocalInterner<ImmutablePush, ImmutablePushId>,
    /// Next label ID.
    pub(in crate::backend) next_label: IdCounter<Label>,
    /// Next deferred constant ID.
    pub(in crate::backend) next_deferred: IdCounter<DeferredConst>,
    /// Resolved values for deferred constants.
    pub(in crate::backend) deferred_values: FxHashMap<DeferredConst, U256>,
    /// Unresolved deferred allocations emitted as push operands.
    pub(in crate::backend) alloc_relocations: Vec<(ir::BlockId, usize, DeferredAlloc)>,
    /// Next deferred allocation ID.
    pub(in crate::backend) next_deferred_alloc: IdCounter<DeferredAlloc>,
    /// Final placement of deferred allocations.
    pub(in crate::backend) deferred_allocations: FxHashMap<DeferredAlloc, DeferredAllocResolution>,
    /// EVM IR after its pipeline, waiting to be linked and lowered.
    pub(in crate::backend) optimized: Option<OptimizedProgram>,
}

/// EVM IR after its pipeline and legalization, before lowering to primitive assembly.
#[derive(Debug)]
pub(in crate::backend) struct OptimizedProgram {
    pub(in crate::backend) program: ir::Module,
    pub(in crate::backend) labels: Vec<Option<Label>>,
    /// Whether the pipeline reported an error.
    pub(in crate::backend) failed: bool,
}

/// A program as stack scheduling emitted it, before the EVM IR pipeline.
pub(in crate::backend) struct ScheduledProgram {
    /// A copy of the program, when captured.
    pub(in crate::backend) evm_ir: Option<ir::Module>,
    /// The origins of the program, when auditing.
    pub(in crate::backend) origins: Option<Origins>,
}

/// Final lowering selected for a deferred allocation.
#[derive(Clone, Copy, Debug)]
pub(in crate::backend) enum DeferredAllocResolution {
    Static(U256),
    Dynamic(U256),
}

impl<'gcx> Assembler<'gcx> {
    /// Creates a new assembler.
    #[must_use]
    pub(crate) fn new(gcx: Gcx<'gcx>) -> Self {
        Self {
            gcx,
            artifact_kind: ArtifactKind::Runtime,
            program: ir::Module::new(sym::asm),
            program_is_finalized: false,
            current_block: None,
            pending_comment: None,
            current_source_spans: DebugSpans::new(),
            current_all_source_spans: false,
            current_debug_loc_kind: DebugLocKind::Normal,
            current_modifier_depth: 0,
            fallthrough_origins: FxHashMap::default(),
            block_labels: Vec::new(),
            label_blocks: FxHashMap::default(),
            cold_labels: GrowableBitSet::new_empty(),
            loop_labels: GrowableBitSet::new_empty(),
            repeating_code: false,
            block_optimization: None,
            label_relocations: Vec::new(),
            deferred_relocations: Vec::new(),
            indexed_jump_relocations: Vec::new(),
            push_values: LocalInterner::new(),
            immutable_pushes: LocalInterner::new(),
            next_label: IdCounter::new(),
            next_deferred: IdCounter::new(),
            deferred_values: FxHashMap::default(),
            alloc_relocations: Vec::new(),
            next_deferred_alloc: IdCounter::new(),
            deferred_allocations: FxHashMap::default(),
            optimized: None,
        }
    }

    /// Sets the objective the program's code is optimized for.
    pub(crate) fn set_optimization(&mut self, optimization: OptimizationMode) {
        self.program.optimization = optimization;
    }

    /// Clears all emitted instructions and local identifiers.
    pub(crate) fn clear(&mut self) {
        self.artifact_kind = ArtifactKind::Runtime;
        self.program.clear();
        self.program_is_finalized = false;
        self.current_block = None;
        self.pending_comment = None;
        self.current_source_spans.clear();
        self.current_debug_loc_kind = DebugLocKind::Normal;
        self.current_modifier_depth = 0;
        self.fallthrough_origins.clear();
        self.block_labels.clear();
        self.label_blocks.clear();
        self.cold_labels.clear();
        self.loop_labels.clear();
        self.repeating_code = false;
        self.block_optimization = None;
        self.label_relocations.clear();
        self.deferred_relocations.clear();
        self.indexed_jump_relocations.clear();
        self.push_values.clear();
        self.immutable_pushes.clear();
        self.next_label.clear();
        self.next_deferred.clear();
        self.deferred_values.clear();
        self.alloc_relocations.clear();
        self.next_deferred_alloc.clear();
        self.deferred_allocations.clear();
        self.optimized = None;
    }

    /// Sets the artifact context used by conservative layout estimates.
    pub(crate) fn set_artifact_kind(&mut self, kind: ArtifactKind) {
        self.artifact_kind = kind;
        // Creation code is followed by the runtime artifact it deploys.
        self.program.code_follows = matches!(kind, ArtifactKind::Constructor);
    }

    /// Sets the source module name carried by emitted EVM IR.
    pub(crate) fn set_evm_ir_name(&mut self, name: Symbol) {
        self.program.set_name(Symbol::intern(&format!("{name}_{}", self.artifact_kind.name())));
    }

    /// Returns the conservative indexed-jump target width for this artifact.
    pub(crate) fn indexed_jump_target_width_bound(&self) -> usize {
        assembly::indexed_jump_target_width_bound(
            self.gcx.sess.opts.evm_version,
            self.artifact_kind == ArtifactKind::Constructor,
        )
    }

    pub(in crate::backend) fn push_inst(&mut self, value: U256) -> AsmInst {
        if let Ok(value) = u32::try_from(value)
            && let Some(inst) = AsmInst::push_inline(value)
        {
            return inst;
        }

        AsmInst::push(self.push_values.intern(value))
    }

    pub(in crate::backend) fn immutable_push_inst(
        &mut self,
        id: ImmutableId,
        type_size: TypeSize,
    ) -> AsmInst {
        AsmInst::push_immutable(self.immutable_pushes.intern(ImmutablePush { id, type_size }))
    }

    pub(super) fn push_value(&self, index: PushValueId) -> U256 {
        *self.push_values.get(index)
    }

    fn immutable_push(&self, index: ImmutablePushId) -> ImmutablePush {
        *self.immutable_pushes.get(index)
    }

    /// Links embedded contract bytecode into the optimized program, then lowers and
    /// assembles it and clears the assembler.
    pub(in crate::backend) fn assemble_linked(
        &mut self,
        bytecodes: &EmbeddedBytecodes,
        libraries: &mut LibraryTable,
        capture_evm_ir: bool,
        capture_debug_info: bool,
    ) -> AssembledCode {
        let prepared =
            self.prepare_linked(bytecodes, libraries, capture_evm_ir, capture_debug_info);
        let result = self.assemble_owned(prepared);
        self.clear();
        result
    }

    #[tracing::instrument(name = "assemble", level = "debug", skip_all)]
    fn assemble_owned(&mut self, prepared: PreparedAssembly) -> AssembledCode {
        let PreparedAssembly { program, evm_ir, data_keys, indexed_audit } = prepared;

        // Label-free constructor and deployment snippets need neither offset
        // discovery nor push-width relaxation.
        if !program.instructions.iter().any(|inst| {
            matches!(
                inst.kind(),
                AsmInstKind::Label(_)
                    | AsmInstKind::PushLabel(_)
                    | AsmInstKind::PushLabelFixed(_, _)
                    | AsmInstKind::PushPackedLabels(_)
                    | AsmInstKind::PushData(_)
            )
        }) {
            let mut result = self.emit_bytecode(
                &program,
                FxHashMap::default(),
                FxHashMap::default(),
                &FxHashMap::default(),
                None,
            );
            result.evm_ir = evm_ir;
            result.data_places = data_places(&result.data, data_keys);
            return result;
        }

        let (label_offsets, data_offsets, push_widths) = self.resolve_offsets(&program);
        let mut emitted_offsets =
            indexed_audit.as_ref().map(|_| Vec::with_capacity(program.instructions.len()));
        let mut result = self.emit_bytecode(
            &program,
            label_offsets,
            data_offsets,
            &push_widths,
            emitted_offsets.as_mut(),
        );
        if let (Some(capture), Some(offsets)) = (indexed_audit, emitted_offsets) {
            self.audit_indexed_tables(capture, &program, &offsets, &result.bytecode);
        }
        result.evm_ir = evm_ir;
        result.data_places = data_places(&result.data, data_keys);
        result
    }

    fn audit_indexed_tables(
        &self,
        capture: indexed::Capture,
        program: &AssemblyProgram,
        offsets: &[usize],
        bytecode: &[u8],
    ) {
        // Measure label definitions in the emitted stream. The offsets used to encode the table
        // relocations must not supply the expected destinations.
        let mut code_end = bytecode.len();
        let mut labels = Vec::new();
        for (inst, &pc) in program.instructions.iter().zip(offsets) {
            match inst.kind() {
                AsmInstKind::Label(label) => {
                    if let Some(&block) = capture.original_labels.get(&label) {
                        labels.push((block, pc));
                    }
                }
                AsmInstKind::Data(_) => {
                    code_end = pc;
                    break;
                }
                _ => {}
            }
        }
        capture.audit(self.gcx, bytecode, code_end, &labels, offsets);
    }

    /// Resolves all ordinary label pushes against the complete assembly
    /// program. Indexed-jump table entries are fixed-width instructions by the
    /// time this runs; their widths are refined by EVM-IR lowering first.
    pub(in crate::backend) fn resolve_label_offsets(
        &self,
        program: &AssemblyProgram,
    ) -> (FxHashMap<Label, usize>, FxHashMap<Label, Option<u8>>) {
        let (label_offsets, _, push_widths) = self.resolve_offsets(program);
        // A relaxed transfer push and a fixed outlined stub can target the same label with
        // different widths. Keep one class only when every push agrees; otherwise record the
        // label as ambiguous so callers can refuse it.
        let mut label_widths: FxHashMap<Label, Option<u8>> = FxHashMap::default();
        for (idx, inst) in program.instructions.iter().enumerate() {
            let (label, width) = match inst.kind() {
                AsmInstKind::PushLabel(label) => {
                    let Some(&width) = push_widths.get(&idx) else { continue };
                    (label, width)
                }
                AsmInstKind::PushLabelFixed(label, width) => (label, width),
                _ => continue,
            };
            match label_widths.entry(label) {
                Entry::Vacant(entry) => {
                    entry.insert(Some(width));
                }
                Entry::Occupied(mut entry) => {
                    if entry.get().is_some_and(|previous| previous != width) {
                        entry.insert(None);
                    }
                }
            }
        }
        (label_offsets, label_widths)
    }

    fn resolve_offsets(
        &self,
        program: &AssemblyProgram,
    ) -> (FxHashMap<Label, usize>, FxHashMap<ir::DataId, usize>, FxHashMap<usize, u8>) {
        // Start from the narrowest possible label pushes. Widening pushes can
        // only increase later label offsets, so required widths grow
        // monotonically to the least fixed point.
        let mut push_widths: FxHashMap<usize, u8> = FxHashMap::default();
        for (idx, inst) in program.instructions.iter().enumerate() {
            if matches!(inst.kind(), AsmInstKind::PushLabel(_) | AsmInstKind::PushData(_)) {
                push_widths.insert(idx, 0);
            }
        }

        loop {
            let (label_offsets, data_offsets, new_widths) =
                self.compute_offsets(program, &push_widths);
            if new_widths == push_widths {
                return (label_offsets, data_offsets, push_widths);
            }

            debug_assert!(new_widths.iter().all(|(idx, width)| {
                push_widths.get(idx).is_some_and(|previous| width >= previous)
            }));
            push_widths = new_widths;
        }
    }

    /// Computes label offsets given current PUSH widths.
    fn compute_offsets(
        &self,
        program: &AssemblyProgram,
        push_widths: &FxHashMap<usize, u8>,
    ) -> (FxHashMap<Label, usize>, FxHashMap<ir::DataId, usize>, FxHashMap<usize, u8>) {
        let mut offset = 0usize;
        let mut label_offsets = FxHashMap::default();
        let mut data_offsets = FxHashMap::default();
        let mut new_widths = FxHashMap::default();
        let out = BytecodeAssembler::new(self.gcx, false);

        for (idx, inst) in program.instructions.iter().enumerate() {
            match inst.kind() {
                AsmInstKind::Op(_) => {
                    offset += 1;
                }
                AsmInstKind::OpImmediate(_, _) => {
                    offset += 2;
                }
                AsmInstKind::PushInline(value) => {
                    offset += out.encoded_push_len(U256::from(value));
                }
                AsmInstKind::Push(index) => {
                    offset += out.encoded_push_len(self.push_value(index));
                }
                AsmInstKind::PushLabel(_) | AsmInstKind::PushData(_) => {
                    // Use current estimated width
                    let width = push_widths.get(&idx).copied().unwrap_or(2);
                    offset += out.fixed_push_len(width);
                }
                AsmInstKind::PushLabelFixed(_, width) => {
                    offset += out.fixed_push_len(width);
                }
                AsmInstKind::PushPackedLabels(labels) => {
                    let labels = &program.packed_labels[labels];
                    let width = usize::from(labels.label_width) * labels.labels.len();
                    offset += out.fixed_push_len(width as u8);
                }
                AsmInstKind::PushLibrary(_) => offset += 21,
                AsmInstKind::PushImmutable(id) => {
                    offset += 1 + usize::from(self.immutable_push(id).type_size.bytes());
                }
                AsmInstKind::Label(label) => {
                    label_offsets.insert(label, offset);
                    offset += 1;
                }
                AsmInstKind::Data(data) => {
                    data_offsets.insert(data, offset);
                    offset += program.data[data].bytes.linked().len();
                }
            }
        }

        // Compute new widths based on resolved offsets
        for (idx, inst) in program.instructions.iter().enumerate() {
            if let AsmInstKind::PushLabel(label) = inst.kind()
                && let Some(&target_offset) = label_offsets.get(&label)
            {
                let width = out.push_width(U256::from(target_offset));
                new_widths.insert(idx, width);
            } else if let AsmInstKind::PushData(data) = inst.kind() {
                let target_offset = resolve_data_offset(program, &data_offsets, data);
                let width = out.push_width(U256::from(target_offset));
                new_widths.insert(idx, width);
            }
        }

        (label_offsets, data_offsets, new_widths)
    }

    /// Emits the final bytecode.
    fn emit_bytecode(
        &self,
        program: &AssemblyProgram,
        label_offsets: FxHashMap<Label, usize>,
        data_offsets: FxHashMap<ir::DataId, usize>,
        push_widths: &FxHashMap<usize, u8>,
        mut emitted_offsets: Option<&mut Vec<usize>>,
    ) -> AssembledCode {
        let mut out = BytecodeAssembler::new(self.gcx, program.source_spans.is_some());
        for (idx, inst) in program.instructions.iter().enumerate() {
            if let Some(offsets) = &mut emitted_offsets {
                offsets.push(out.bytecode.len());
            }
            let origins =
                program.source_spans.as_ref().map_or_else(SourceOrigins::default, |origins| {
                    SourceOrigins { spans: origins[idx].spans.as_slice(), all: origins[idx].all }
                });
            let function_invoke =
                program.function_invokes.as_ref().and_then(|invokes| invokes[idx]);
            let function_exit = program.function_exits.as_ref().and_then(|exits| exits[idx]);
            let modifier_depth = program.modifier_depths.as_ref().map_or(0, |depths| depths[idx]);
            out.set_function_events(function_invoke, function_exit);
            out.set_modifier_depth(modifier_depth);
            match inst.kind() {
                AsmInstKind::Op(opcode) => {
                    out.emit_op(opcode, origins);
                }
                AsmInstKind::OpImmediate(opcode, immediate) => {
                    out.emit_op_immediate(opcode, immediate, origins);
                }
                AsmInstKind::PushInline(value) => {
                    out.emit_push_value(U256::from(value), origins);
                }
                AsmInstKind::Push(index) => {
                    out.emit_push_value(self.push_value(index), origins);
                }
                AsmInstKind::PushLibrary(id) => {
                    out.library_relocations
                        .push(LibraryRelocation { offset: out.bytecode.len() + 1, library: id });
                    out.emit_push_fixed_width(U256::ZERO, 20, origins);
                }
                AsmInstKind::PushLabel(label) => {
                    let target_offset = label_offsets
                        .get(&label)
                        .copied()
                        .unwrap_or_else(|| panic!("label {label:?} was never defined"));
                    let width = push_widths.get(&idx).copied().unwrap_or(2);
                    out.emit_push_fixed_width(U256::from(target_offset), width, origins);
                }
                AsmInstKind::PushLabelFixed(label, width) => {
                    let target_offset = label_offsets
                        .get(&label)
                        .copied()
                        .unwrap_or_else(|| panic!("label {label:?} was never defined"));
                    out.emit_push_fixed_width(U256::from(target_offset), width, origins);
                }
                AsmInstKind::PushPackedLabels(labels) => {
                    let labels = &program.packed_labels[labels];
                    let base_offset = labels.base.map_or(0, |base| {
                        label_offsets
                            .get(&base)
                            .copied()
                            .unwrap_or_else(|| panic!("label {base:?} was never defined"))
                    });
                    let mut value = U256::ZERO;
                    for (index, &label) in labels.labels.iter().enumerate() {
                        let target_offset = label_offsets
                            .get(&label)
                            .copied()
                            .unwrap_or_else(|| panic!("label {label:?} was never defined"));
                        let target = U256::from(
                            target_offset
                                .checked_sub(base_offset)
                                .expect("packed label must not precede its base"),
                        );
                        assert!(
                            target.byte_len() <= usize::from(labels.label_width),
                            "label offset does not fit packed labels entry"
                        );
                        value |= target << (index * usize::from(labels.label_width) * 8);
                    }
                    let width = labels.labels.len() * usize::from(labels.label_width);
                    out.emit_push_fixed_width(value, width as u8, origins);
                }
                AsmInstKind::PushData(data) => {
                    let target_offset = resolve_data_offset(program, &data_offsets, data);
                    let width = push_widths.get(&idx).copied().unwrap_or(2);
                    out.emit_push_fixed_width(U256::from(target_offset), width, origins);
                }
                AsmInstKind::PushImmutable(id) => {
                    out.emit_push_immutable(self.immutable_push(id), origins);
                }
                AsmInstKind::Label(_) => {
                    out.emit_op(op::JUMPDEST, origins);
                }
                AsmInstKind::Data(id) => {
                    let data = &program.data[id];
                    let base = out.bytecode.len();
                    let bytes = data.bytes.linked();
                    out.data.push((id, base, bytes.len()));
                    out.library_relocations.extend(data.library_relocations.iter().map(|reloc| {
                        LibraryRelocation { offset: base + reloc.offset, library: reloc.library }
                    }));
                    out.trailers.extend(data.trailers.iter().map(|trailer| trailer.shifted(base)));
                    out.bytecode.extend_from_slice(bytes);
                }
            }
        }
        out.finish()
    }
}

fn resolve_data_offset(
    program: &AssemblyProgram,
    data_offsets: &FxHashMap<ir::DataId, usize>,
    data_ref: assembly::DataRefId,
) -> usize {
    let data = program.data_refs[data_ref];
    let data_size = program.data[data.id].bytes.linked().len();
    assert!(
        data.offset as usize <= data_size,
        "program data offset {} exceeds data size {data_size}",
        data.offset
    );
    data_offsets
        .get(&data.id)
        .copied()
        .unwrap_or_else(|| panic!("program data {:?} was never emitted", data.id))
        .checked_add(data.offset as usize)
        .expect("program data offset overflow")
}

#[derive(Debug)]
struct BytecodeAssembler<'gcx> {
    gcx: Gcx<'gcx>,
    bytecode: Vec<u8>,
    immutable_refs: Vec<ImmutableRef>,
    library_relocations: Vec<LibraryRelocation>,
    trailers: Vec<Trailer>,
    data: Vec<(ir::DataId, usize, usize)>,
    debug_info: Option<DebugInfoBuilder>,
    function_invoke: Option<DebugFunction>,
    function_exit: Option<DebugFunctionExit>,
    modifier_depth: u32,
}

impl<'gcx> BytecodeAssembler<'gcx> {
    fn new(gcx: Gcx<'gcx>, capture_debug_info: bool) -> Self {
        Self {
            gcx,
            bytecode: Vec::new(),
            immutable_refs: Vec::new(),
            library_relocations: Vec::new(),
            trailers: Vec::new(),
            data: Vec::new(),
            debug_info: capture_debug_info.then(DebugInfoBuilder::default),
            function_invoke: None,
            function_exit: None,
            modifier_depth: 0,
        }
    }

    fn set_function_events(
        &mut self,
        invoke: Option<DebugFunction>,
        exit: Option<DebugFunctionExit>,
    ) {
        self.function_invoke = invoke;
        self.function_exit = exit;
    }

    fn set_modifier_depth(&mut self, depth: u32) {
        self.modifier_depth = depth;
    }

    fn emit_op(&mut self, opcode: u8, origins: SourceOrigins<'_>) {
        let offset = self.bytecode.len();
        self.bytecode.push(opcode);
        self.record_instruction(offset, origins);
    }

    fn emit_op_immediate(&mut self, opcode: u8, immediate: u8, origins: SourceOrigins<'_>) {
        let offset = self.bytecode.len();
        self.bytecode.extend([opcode, immediate]);
        self.record_instruction(offset, origins);
    }

    fn emit_push_immutable(&mut self, push: ImmutablePush, origins: SourceOrigins<'_>) {
        let offset = self.bytecode.len();
        self.immutable_refs.push(ImmutableRef {
            id: push.id,
            code_offset: offset,
            type_size: push.type_size,
        });
        let byte_width = push.type_size.bytes();
        self.bytecode.push(op::push(byte_width));
        self.bytecode.extend(std::iter::repeat_n(0, usize::from(byte_width)));
        self.record_instruction(offset, origins);
    }

    fn encoded_push_len(&self, value: U256) -> usize {
        self.fixed_push_len(self.push_width(value))
    }

    /// Emits a PUSH instruction with automatically sized width.
    fn emit_push_value(&mut self, value: U256, origins: SourceOrigins<'_>) {
        self.emit_push_fixed_width(value, self.push_width(value), origins);
    }

    /// Emits a PUSH instruction with a specific width.
    fn emit_push_fixed_width(&mut self, value: U256, width: u8, origins: SourceOrigins<'_>) {
        assert!(self.push_width(value) <= width, "value does not fit fixed PUSH width");
        let offset = self.bytecode.len();
        if width == 0 {
            self.emit_push_zero();
        } else {
            self.bytecode.push(op::push(width));

            let bytes = value.to_be_bytes::<WORD_BYTES>();
            let start = WORD_BYTES - width as usize;
            self.bytecode.extend_from_slice(&bytes[start..]);
        }
        self.record_instruction(offset, origins);
    }

    fn emit_push_zero(&mut self) {
        if self.gcx.sess.opts.evm_version.has_push0() {
            self.bytecode.push(op::PUSH0);
        } else {
            self.bytecode.push(op::PUSH1);
            self.bytecode.push(0);
        }
    }

    fn fixed_push_len(&self, width: u8) -> usize {
        if width == 0 { self.zero_push_len() } else { 1 + width as usize }
    }

    fn zero_push_len(&self) -> usize {
        if self.gcx.sess.opts.evm_version.has_push0() { 1 } else { 2 }
    }

    /// Returns the minimum immediate width needed to push a value for this EVM version.
    fn push_width(&self, value: U256) -> u8 {
        op::push_width(self.gcx.sess.opts.evm_version, value)
    }

    fn finish(self) -> AssembledCode {
        AssembledCode {
            bytecode: self.bytecode,
            immutable_refs: self.immutable_refs,
            library_relocations: self.library_relocations,
            trailers: self.trailers,
            data: self.data,
            data_places: Vec::new(),
            evm_ir: None,
            debug_info: self.debug_info.map(DebugInfoBuilder::finish),
        }
    }

    fn record_instruction(&mut self, offset: usize, origins: SourceOrigins<'_>) {
        let Some(debug_info) = &mut self.debug_info else { return };
        debug_info.record(
            offset,
            self.bytecode[offset],
            origins,
            self.function_invoke,
            self.function_exit,
            self.modifier_depth,
        );
    }
}

/// Where each data entry of `keys` is in bytecode whose data is `data`: its key, offset and length.
fn data_places(
    data: &[(ir::DataId, usize, usize)],
    keys: Vec<(String, ir::DataRef, usize)>,
) -> Vec<(String, usize, usize)> {
    keys.into_iter()
        .filter_map(|(key, at, len)| {
            let &(_, base, _) = data.iter().find(|&&(id, ..)| id == at.id)?;
            Some((key, base + at.offset as usize, len))
        })
        .collect()
}
