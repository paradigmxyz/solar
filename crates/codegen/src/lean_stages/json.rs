//! The schema documents of the stages: `solar-certify-schema`'s `stage`, `stage_manifest` and
//! `schedule` documents, built from the compiler's own data structures.
//!
//! Each hook of the Lean exporter (the parent module) also builds the stage as a
//! [`Stage`] and keeps it pending in this compilation until the manifest is written. A value the
//! backend fixes late (an entry heap, a heap floor, an allocation's placement, a published return
//! buffer, a data offset or size) is a [`Late`] patch of the pending stage, by function, block
//! and instruction, applied by [`backend_words`] and [`program_data`]; [`documents`]
//! refuses a stage with a patch left, so a document never holds a placeholder.
//!
//! A stage is new exactly when the Lean exporter's is: the pending stage, patches included, is
//! compared with the last one of its family as the Lean term is, and a disagreement between the
//! two is an error rather than a different numbering.

use super::{ENV_READS, data_key, immediate_word, log_topics, mir_params, multi_returns};
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use solar_certify_schema::{
    self as schema, Envelope, Hex, Word,
    manifest::{
        Bytecode, Compiler, DataEntry, ImmutablePlaceholder, Schedule, ScheduledBlock,
        ScheduledCall, ScheduledFunction, Slot, SourceFile, StageEntry, StageKind, StageManifest,
    },
    stage::{
        Program, Stage,
        evm::{self, Instr, MemoryOp, Op},
        machine::{CallKind, Effect, ImmutableRead},
        mir::{self, Inst, Operand, Placement, Terminator as MirTerm},
    },
};
use solar_data_structures::{index::IndexVec, map::FxHashMap};
use solar_evmir::{
    ir::{self, PushValue, TerminatorKind},
    op::{self, StackOp},
};
use solar_mir::{
    AllocationPlacement, AllocationSemantics, BlockId, Callee, Data, DataId, DataRef, DataSize,
    Function, FunctionId, InstId, InstKind, MirType, Module, Semantics, Terminator, Value, ValueId,
};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use crate::backend::evm::schedule_map::{Location, ScheduleMap};

/// Where a late value goes in a pending stage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Site {
    /// Argument `arg` of MIR instruction `inst` of block `block` of function `function`
    /// (`arg` 0 of a `word`).
    MirArg { function: u32, block: u32, inst: u32, arg: u32 },
    /// The push at instruction `instr` of EVM IR block `block`.
    EvmPush { block: u32, instr: u32 },
}

/// A value of a pending stage the backend fixes late, which the stage holds as zero until then.
/// Each names the compiler's numbers the Lean exporter's placeholder names, so that two pending
/// stages are equal exactly when their Lean terms are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Late {
    /// The free memory pointer function `function` stores when it starts as a runtime entry, if
    /// any (`⟪entry N⟫`).
    EntryHeap { function: u32 },
    /// The heap floor of the `heapFloor` at `inst` of `block` of `function`
    /// (`⟪floor N⟫`).
    HeapFloor { function: u32, block: u32, inst: u32 },
    /// Where the `alloc` at `inst` of `block` lives, MIR instruction `mir_inst` of
    /// `function` (`⟪alloc N I⟫`).
    Alloc { function: u32, block: u32, inst: u32, mir_inst: u32 },
    /// The return buffer the call at `inst` of `block` publishes to, if any, MIR instruction
    /// `mir_inst` of `function` (`⟪call N I⟫`).
    Publish { function: u32, block: u32, inst: u32, mir_inst: u32 },
    /// The offset of program data `key`, plus `offset` (`⟪dataoffset K O⟫`).
    DataOffset { site: Site, key: String, offset: u64 },
    /// The length of program data `key` plus `addend`, rounded down to a word when `aligned`
    /// (`⟪datasize K A L⟫`).
    DataSize { site: Site, key: String, addend: u64, aligned: bool },
}

/// A stage whose late values may not all be known yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Pending {
    /// The program, with zero for every late value.
    pub(super) program: Program,
    /// The late values still to place.
    pub(super) late: Vec<Late>,
}

impl Pending {
    /// Whether two pending stages are the same program with the same late values, whatever
    /// their kinds: the scheduled EVM IR and the EVM IR after a pass are compared as programs.
    fn same(&self, other: &Self) -> bool {
        fn program(p: &Program) -> Option<&evm::Program> {
            match p {
                Program::Sched(p) | Program::Evm(p) => Some(p),
                Program::Mir(_) => None,
            }
        }
        let programs = match (program(&self.program), program(&other.program)) {
            (Some(a), Some(b)) => a == b,
            _ => self.program == other.program,
        };
        programs && self.late == other.late
    }
}

/// One stage of a contract's export.
#[derive(Debug)]
struct Exported {
    kind: StageKind,
    index: u32,
    pass: String,
    pass_run: u32,
    previous: Option<String>,
    pending: Pending,
}

impl Exported {
    fn file(&self) -> String {
        format!("{}.json", stem(self.kind, self.index))
    }
}

/// The file name of a stage, without its extension, as the Lean exporter names it.
fn stem(kind: StageKind, index: u32) -> String {
    match (kind, index) {
        (StageKind::Mir, 0) => "Stage0".to_string(),
        (StageKind::Mir, n) => format!("Mir{n}"),
        (StageKind::Sched, _) => "Sched".to_string(),
        (StageKind::Evm, n) => format!("Evm{n}"),
    }
}

/// What this compilation exported of one contract so far.
#[derive(Debug, Default)]
struct Contract {
    stages: Vec<Exported>,
    /// The invocations of each pass since the module reached the lowered phase.
    runs: FxHashMap<String, u32>,
    schedule: Option<Schedule>,
}

/// The contracts whose stages are pending, by their stage directory.
// NOTE: the hooks run in codegen, possibly on several threads at once for different contracts,
// and the driver writes the manifest after codegen, so the pending stages live beside both.
static CONTRACTS: Mutex<Option<FxHashMap<PathBuf, Contract>>> = Mutex::new(None);

fn with_contract<R>(dir: &Path, f: impl FnOnce(&mut Contract) -> R) -> R {
    let mut guard = CONTRACTS.lock().unwrap_or_else(PoisonError::into_inner);
    let map = guard.get_or_insert_with(FxHashMap::default);
    f(map.entry(dir.to_path_buf()).or_default())
}

/// Forgets what an earlier compilation left pending for the contract of `dir`.
pub(super) fn start(dir: &Path) {
    with_contract(dir, |contract| *contract = Contract::default());
}

/// Records the output of an invocation of `pass` as a stage of kind `kind` when it differs
/// from the last stage of its family. `lean` is the index the Lean exporter gave it, or `None`
/// when it added no stage: the two must agree.
pub(super) fn stage(
    dir: &Path,
    kind: StageKind,
    pass: &str,
    lean: Option<usize>,
    pending: Pending,
) -> Result<(), String> {
    with_contract(dir, |contract| {
        let runs = contract.runs.entry(pass.to_string()).or_insert(0);
        let pass_run = *runs;
        *runs += 1;
        let last_of = |kinds: &[StageKind]| {
            contract
                .stages
                .iter()
                .filter(|s| kinds.contains(&s.kind))
                .max_by_key(|s| (s.kind, s.index))
        };
        let (index, previous) = match kind {
            StageKind::Mir if lean == Some(0) => (Some(0), None),
            StageKind::Mir | StageKind::Evm => {
                let family: &[StageKind] = if kind == StageKind::Mir {
                    &[StageKind::Mir]
                } else {
                    &[StageKind::Sched, StageKind::Evm]
                };
                let Some(last) = last_of(family) else {
                    return Err(format!("no stage before the output of `{pass}`"));
                };
                let next = if last.kind == kind { last.index + 1 } else { 1 };
                ((!last.pending.same(&pending)).then_some(next), Some(last.file()))
            }
            StageKind::Sched => (Some(0), last_of(&[StageKind::Mir]).map(Exported::file)),
        };
        if index.map(|i| i as usize) != lean {
            let name = |i: Option<u32>| i.map_or("unchanged".to_string(), |i| stem(kind, i));
            return Err(format!(
                "the JSON stage after `{pass}` is {}, the Lean stage {}",
                name(index),
                name(lean.map(u32_of)),
            ));
        }
        let Some(index) = index else { return Ok(()) };
        let exported =
            Exported { kind, index, pass: pass.to_string(), pass_run, previous, pending };
        // NOTE: scheduling the runtime code again replaces its scheduled stage, as the Lean
        // exporter rewrites `Sched.lean`.
        match contract.stages.iter_mut().find(|s| s.kind == kind && s.index == index) {
            Some(old) => *old = exported,
            None => contract.stages.push(exported),
        }
        Ok(())
    })
}

/// Keeps the schedule map of a contract for its `schedule.json`.
pub(super) fn schedule(dir: &Path, contract_name: &str, map: &ScheduleMap) {
    let slot = |l: &Location| match l {
        Location::Value(v) => Slot::Value(u32_of(v.index())),
        Location::Ret => Slot::Ret,
        Location::Junk => Slot::Junk,
    };
    let functions = map
        .functions
        .iter()
        .map(|f| ScheduledFunction {
            function: u32_of(f.function.index()),
            entry: f.entry.map(|b| u32_of(b.index())),
            returns: f.returns,
            rebuilt: f.rebuilt.is_some(),
            unsupported: f.unsupported.map(ToOwned::to_owned),
            blocks: f
                .blocks
                .iter_enumerated()
                .filter_map(|(block, info)| {
                    let info = info.as_ref()?;
                    Some(ScheduledBlock {
                        block: u32_of(block.index()),
                        start: info.start.map(|(b, i)| (u32_of(b.index()), u32_of(i))),
                        layout: info.layout.iter().map(slot).collect(),
                        floating: info.floating,
                        continues: info.continues.map(|b| u32_of(b.index())),
                    })
                })
                .collect(),
            calls: f
                .calls
                .iter()
                .map(|call| ScheduledCall {
                    block: u32_of(call.from.index()),
                    return_block: call.block.map(|b| u32_of(b.index())),
                    below: call.below.iter().map(slot).collect(),
                })
                .collect(),
        })
        .collect();
    let schedule = Schedule { contract: contract_name.to_string(), functions };
    with_contract(dir, |contract| contract.schedule = Some(schedule));
}

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).expect("a compiler number fits in 32 bits")
}

fn w(value: U256) -> Word {
    Word(value)
}

// ---------------------------------------------------------------------------------------------
// MIR.

/// The Lean `EVM.Op` of a pure opcode.
fn pure_op(name: &str) -> Option<Op> {
    Some(match name {
        "add" => Op::Add,
        "sub" => Op::Sub,
        "mul" => Op::Mul,
        "div" => Op::Div,
        "sdiv" => Op::Sdiv,
        "mod" => Op::Mod,
        "smod" => Op::Smod,
        "addmod" => Op::Addmod,
        "mulmod" => Op::Mulmod,
        "exp" => Op::Exp,
        "signextend" => Op::Signextend,
        "and" => Op::And,
        "or" => Op::Or,
        "xor" => Op::Xor,
        "not" => Op::Not,
        "byte" => Op::Byte,
        "shl" => Op::Shl,
        "shr" => Op::Shr,
        "sar" => Op::Sar,
        "lt" => Op::Lt,
        "gt" => Op::Gt,
        "slt" => Op::Slt,
        "sgt" => Op::Sgt,
        "eq" => Op::Eq,
        "iszero" => Op::Iszero,
        "calldatasize" => Op::Calldatasize,
        "returndatasize" => Op::Returndatasize,
        _ => return None,
    })
}

/// The Lean `Effect` of an opcode the parent module's `EFFECTS` or `EVM_EFFECTS` lists.
fn effect(name: &str) -> Option<Effect> {
    Some(match name {
        "mload" => Effect::Mload,
        "mstore" => Effect::Mstore,
        "mstore8" => Effect::Mstore8,
        "msize" => Effect::Msize,
        "sload" => Effect::Sload,
        "sstore" => Effect::Sstore,
        "tload" => Effect::Tload,
        "tstore" => Effect::Tstore,
        "calldataload" => Effect::Calldataload,
        "calldatasize" => Effect::Calldatasize,
        "callvalue" => Effect::Callvalue,
        "caller" => Effect::Caller,
        "address" => Effect::Address,
        "returndatasize" => Effect::Returndatasize,
        "keccak256" => Effect::Keccak256,
        "calldatacopy" => Effect::Calldatacopy,
        "mcopy" => Effect::Mcopy,
        "returndatacopy" => Effect::Returndatacopy,
        "gas" => Effect::Gas,
        "codecopy" => Effect::Codecopy,
        "create" => Effect::Create,
        "create2" => Effect::Create2,
        _ => return None,
    })
}

/// The Lean `CallKind` of an external call.
fn call_kind(name: &str) -> Option<CallKind> {
    Some(match name {
        "call" => CallKind::Call,
        "callcode" => CallKind::Callcode,
        "delegatecall" => CallKind::Delegatecall,
        "staticcall" => CallKind::Staticcall,
        _ => return None,
    })
}

fn operand(func: &Function, value: ValueId) -> Result<Operand, String> {
    Ok(match func.value(value) {
        Value::Inst(_) | Value::Arg(_) => Operand::Value { id: u32_of(value.index()) },
        Value::Immediate(immediate) => Operand::Const { word: w(immediate_word(immediate)) },
        Value::Undef(_) => return Err(format!("operand v{} is undefined", value.index())),
        Value::Error(_) => return Err(format!("operand v{} is an error", value.index())),
    })
}

fn operands(func: &Function, values: &[ValueId]) -> Result<Vec<Operand>, String> {
    values.iter().map(|&v| operand(func, v)).collect()
}

fn call_args(
    module: &Module,
    func: &Function,
    callee: FunctionId,
    args: &[ValueId],
) -> Result<Vec<Operand>, String> {
    let params = mir_params(module.function(callee));
    if params.len() != args.len() {
        return Err(format!(
            "a call of `@{}` with {} arguments for {} parameters",
            module.function(callee).name,
            args.len(),
            params.len()
        ));
    }
    let mut out = Vec::new();
    for (values, &arg) in params.iter().zip(args) {
        let operand = operand(func, arg)?;
        out.extend(std::iter::repeat_n(operand, values.len()));
    }
    Ok(out)
}

/// The value number of an instruction's result, checking its type as the Lean exporter does.
fn result(
    ty: Option<MirType>,
    result: Option<ValueId>,
    i1: bool,
    i160: bool,
) -> Result<u32, String> {
    super::mir_result(ty, result, i1, i160).map(u32_of)
}

/// The pending stage of lowered MIR `module`.
pub(super) fn mir_module(module: &Module, shifts: bool) -> Result<Pending, String> {
    let entry = module.dispatch_entry().ok_or("the module has no runtime entry")?;
    let reachable = module.runtime_reachable_functions();
    let mut late = Vec::new();
    let mut functions = Vec::new();
    for (id, func) in module.functions.iter_enumerated() {
        if !reachable.contains(id) {
            // NOTE: the Lean term of a function the runtime entry cannot reach is
            // `{ blocks := [] }`, every other field its default.
            functions.push(mir::Function {
                name: func.name.to_string(),
                blocks: Vec::new(),
                params: Vec::new(),
                entry_heap: None,
            });
            continue;
        }
        let function = mir_function(module, id, func, shifts, &mut late)
            .map_err(|message| format!("in `@{}`: {message}", func.name))?;
        functions.push(function);
    }
    let program = Program::Mir(mir::Module { functions, entry: u32_of(entry.index()) });
    Ok(Pending { program, late })
}

fn mir_function(
    module: &Module,
    fn_id: FunctionId,
    func: &Function,
    shifts: bool,
    late: &mut Vec<Late>,
) -> Result<mir::Function, String> {
    let function = u32_of(fn_id.index());
    let params = mir_params(func).into_iter().flatten().map(u32_of).collect();
    let (projections, elided) = multi_returns(module, func)?;
    let mut blocks = Vec::new();
    for (id, block) in func.blocks.iter_enumerated() {
        let at = |message: String| format!("bb{}: {message}", id.index());
        let block_no = u32_of(id.index());
        let mut phis = Vec::new();
        let mut insts = Vec::new();
        for &inst in &block.instructions {
            if elided.contains(&inst) {
                continue;
            }
            let here = u32_of(insts.len());
            let instruction = func.inst(inst);
            let kind = &instruction.kind;
            let unsupported =
                || at(format!("instruction `{}` has no Lean semantics", kind.mnemonic()));
            let res = func.inst_result_value(inst);
            if let InstKind::LoadImmutable(immutable) = *kind {
                let dst = result(instruction.result_ty, res, true, true)
                    .map_err(|m| at(format!("`loadimmutable`: {m}")))?;
                let (bytes, read) = super::immutable_decoding(module, immutable, shifts)
                    .map_err(|m| at(format!("`loadimmutable`: {m}")))?;
                let read = match read {
                    super::ImmutableDecoding::Word => ImmutableRead::Word,
                    super::ImmutableDecoding::SignExtend(byte) => {
                        ImmutableRead::SignExtend { byte: Word::from_u64(byte.into()) }
                    }
                    super::ImmutableDecoding::ShiftLeft(bits) => {
                        ImmutableRead::ShiftLeft { bits: Word::from_u64(bits.into()) }
                    }
                };
                insts.push(Inst::Effect {
                    dst: Some(dst),
                    effect: Effect::Immutable {
                        id: u32_of(immutable.index()),
                        bytes: u32::from(bytes),
                        read,
                    },
                    args: Vec::new(),
                });
                continue;
            }
            if let InstKind::DataSize(size) = *kind {
                let dst = result(instruction.result_ty, res, false, false)
                    .map_err(|m| at(format!("`datasize`: {m}")))?;
                late.push(data_size(
                    &module.data,
                    size,
                    Site::MirArg { function, block: block_no, inst: here, arg: 0 },
                ));
                insts.push(Inst::Word { dst, arg: Operand::Const { word: Word::default() } });
                continue;
            }
            match kind.semantics() {
                Some(Semantics::Allocate(_, semantics)) => {
                    if semantics != AllocationSemantics::INTERNAL {
                        return Err(at(format!(
                            "`alloc` with {semantics:?} has no Lean semantics"
                        )));
                    }
                    let dst = result(instruction.result_ty, res, false, false)
                        .map_err(|m| at(format!("`alloc`: {m}")))?;
                    late.push(Late::Alloc {
                        function,
                        block: block_no,
                        inst: here,
                        mir_inst: u32_of(inst.index()),
                    });
                    insts.push(Inst::Alloc {
                        dst,
                        placement: Placement::Static { address: Word::default() },
                    });
                }
                Some(Semantics::HeapFloor) => {
                    let dst = result(instruction.result_ty, res, false, false)
                        .map_err(|m| at(format!("`heap_floor`: {m}")))?;
                    late.push(Late::HeapFloor { function, block: block_no, inst: here });
                    insts.push(Inst::HeapFloor { dst, floor: Word::default() });
                }
                Some(Semantics::Phi(incoming)) => {
                    if !insts.is_empty() {
                        return Err(at("a phi after another instruction".to_string()));
                    }
                    if id == BlockId::ENTRY {
                        return Err(at("a phi in the entry block".to_string()));
                    }
                    // NOTE: a phi copies its word, whatever the width of its integer type.
                    let ty = instruction
                        .result_ty
                        .map(|ty| if matches!(ty, MirType::Int(_)) { MirType::I256 } else { ty });
                    let dst =
                        result(ty, res, false, false).map_err(|m| at(format!("`phi`: {m}")))?;
                    let arms = incoming
                        .iter()
                        .map(|&(block, value)| Ok((u32_of(block.index()), operand(func, value)?)))
                        .collect::<Result<Vec<_>, String>>()
                        .map_err(at)?;
                    phis.push((dst, arms));
                }
                Some(Semantics::DataCopy(data, dest, size)) => {
                    let dest = operand(func, dest).map_err(at)?;
                    let size = operand(func, size).map_err(at)?;
                    late.push(data_offset(
                        &module.data,
                        data,
                        Site::MirArg { function, block: block_no, inst: here, arg: 1 },
                    ));
                    insts.push(Inst::Effect {
                        dst: None,
                        effect: Effect::Codecopy,
                        args: vec![dest, Operand::Const { word: Word::default() }, size],
                    });
                }
                Some(Semantics::NotEqual(a, b)) => {
                    let dst = result(instruction.result_ty, res, true, false)
                        .map_err(|m| at(format!("`ne`: {m}")))?;
                    let a = operand(func, a).map_err(at)?;
                    let b = operand(func, b).map_err(at)?;
                    insts.push(Inst::Ne { dst, a, b });
                }
                Some(Semantics::Word(value)) => {
                    let dst = result(instruction.result_ty, res, true, true)
                        .map_err(|m| at(format!("`{}`: {m}", kind.mnemonic())))?;
                    let arg = operand(func, value).map_err(at)?;
                    insts.push(Inst::Word { dst, arg });
                }
                Some(Semantics::LowBits(value, bits)) => {
                    let dst = result(instruction.result_ty, res, bits == 1, bits == 160)
                        .map_err(|m| at(format!("`{}`: {m}", kind.mnemonic())))?;
                    let arg = operand(func, value).map_err(at)?;
                    if bits >= 256 {
                        insts.push(Inst::Word { dst, arg });
                    } else {
                        insts.push(Inst::Low { dst, bits: u32::from(bits), arg });
                    }
                }
                Some(Semantics::Select(condition, yes, no)) => {
                    let dst = result(instruction.result_ty, res, true, true)
                        .map_err(|m| at(format!("`select`: {m}")))?;
                    insts.push(Inst::Select {
                        dst,
                        condition: operand(func, condition).map_err(at)?,
                        yes: operand(func, yes).map_err(at)?,
                        no: operand(func, no).map_err(at)?,
                    });
                }
                Some(Semantics::Call(Callee::Function(callee), args)) => {
                    let dst = match res {
                        Some(_) => Some(
                            result(instruction.result_ty, res, true, true)
                                .map_err(|m| at(format!("`icall`: {m}")))?,
                        ),
                        None => None,
                    };
                    let args = call_args(module, func, *callee, args).map_err(at)?;
                    let extras = match projections.get(&inst) {
                        Some(extras) => {
                            late.push(Late::Publish {
                                function,
                                block: block_no,
                                inst: here,
                                mir_inst: u32_of(inst.index()),
                            });
                            extras.iter().map(|e| e.map(|v| u32_of(v.index()))).collect()
                        }
                        None => Vec::new(),
                    };
                    insts.push(Inst::Call {
                        dst,
                        callee: u32_of(callee.index()),
                        args,
                        extras,
                        publish: None,
                    });
                }
                Some(Semantics::Opcode(name, values)) => {
                    let args = operands(func, &values).map_err(at)?;
                    if let Some(&(_, arity, i1)) = super::PURE_OPS.iter().find(|op| op.0 == name) {
                        let op = pure_op(name).ok_or_else(unsupported)?;
                        if args.len() != arity {
                            return Err(unsupported());
                        }
                        let dst = result(instruction.result_ty, res, i1, false)
                            .map_err(|m| at(format!("`{name}`: {m}")))?;
                        insts.push(Inst::Pure { dst, op, args });
                    } else if let Some(&(_, arity, has_result, i160)) =
                        super::EFFECTS.iter().find(|effect| effect.0 == name)
                    {
                        if args.len() != arity || res.is_some() != has_result {
                            return Err(unsupported());
                        }
                        let dst = if has_result {
                            Some(
                                result(instruction.result_ty, res, false, i160)
                                    .map_err(|m| at(format!("`{name}`: {m}")))?,
                            )
                        } else {
                            None
                        };
                        let effect = effect(name).ok_or_else(unsupported)?;
                        insts.push(Inst::Effect { dst, effect, args });
                    } else if let Some(&(_, arity)) = super::CALLS.iter().find(|c| c.0 == name) {
                        if args.len() != arity {
                            return Err(unsupported());
                        }
                        let dst = result(instruction.result_ty, res, true, false)
                            .map_err(|m| at(format!("`{name}`: {m}")))?;
                        let kind = call_kind(name).ok_or_else(unsupported)?;
                        insts.push(Inst::Effect {
                            dst: Some(dst),
                            effect: Effect::Call { kind },
                            args,
                        });
                    } else if let Some(&(_, arity, i160)) =
                        ENV_READS.iter().find(|read| read.0 == name)
                    {
                        if args.len() != arity {
                            return Err(unsupported());
                        }
                        let dst = result(instruction.result_ty, res, false, i160)
                            .map_err(|m| at(format!("`{name}`: {m}")))?;
                        insts.push(Inst::Effect {
                            dst: Some(dst),
                            effect: Effect::Env { name: name.to_string() },
                            args,
                        });
                    } else if let Some(topics) = log_topics(name) {
                        if args.len() != topics + 2 || res.is_some() {
                            return Err(unsupported());
                        }
                        insts.push(Inst::Effect {
                            dst: None,
                            effect: Effect::Log { topics: u32_of(topics) },
                            args,
                        });
                    } else {
                        return Err(unsupported());
                    }
                }
                _ => return Err(unsupported()),
            }
        }
        let term = mir_terminator(module, func, block.terminator.as_ref()).map_err(at)?;
        blocks.push(mir::Block { phis, insts, term });
    }
    late.push(Late::EntryHeap { function });
    Ok(mir::Function { name: func.name.to_string(), blocks, params, entry_heap: None })
}

fn mir_terminator(
    module: &Module,
    func: &Function,
    terminator: Option<&Terminator>,
) -> Result<MirTerm, String> {
    let op = |value| operand(func, value);
    let block = |b: BlockId| u32_of(b.index());
    Ok(match terminator.ok_or("the block has no terminator")? {
        Terminator::Jump(target) => MirTerm::Jump { target: block(*target) },
        Terminator::Branch { condition, then_block, else_block } => MirTerm::Branch {
            condition: op(*condition)?,
            yes: block(*then_block),
            no: block(*else_block),
        },
        Terminator::Switch { value, default, cases } => MirTerm::Switch {
            key: op(*value)?,
            default: block(*default),
            cases: cases
                .iter()
                .map(|&(case, target)| Ok((op(case)?, block(target))))
                .collect::<Result<_, String>>()?,
        },
        Terminator::ReturnData { offset, size } => {
            MirTerm::Ret { offset: op(*offset)?, size: op(*size)? }
        }
        Terminator::Revert { offset, size } => {
            MirTerm::Revert { offset: op(*offset)?, size: op(*size)? }
        }
        Terminator::Stop => MirTerm::Stop,
        Terminator::Invalid => MirTerm::Invalid,
        Terminator::TailCall { function, args } => MirTerm::TailCall {
            callee: u32_of(function.index()),
            args: call_args(module, func, *function, args)?,
        },
        Terminator::Return { values } => MirTerm::Leave { values: operands(func, values)? },
        other => return Err(format!("terminator `{}` has no Lean semantics", other.mnemonic())),
    })
}

fn data_offset(data: &IndexVec<DataId, Data>, at: DataRef, site: Site) -> Late {
    Late::DataOffset { site, key: data_key(&data[at.id]), offset: u64::from(at.offset) }
}

fn data_size(data: &IndexVec<DataId, Data>, size: DataSize, site: Site) -> Late {
    Late::DataSize {
        site,
        key: data_key(&data[size.data]),
        addend: size.addend,
        aligned: size.aligned,
    }
}

// ---------------------------------------------------------------------------------------------
// EVM IR.

/// The pending stage of an EVM IR program, as stack scheduling emits it when `sched` is set
/// and after a pass otherwise.
pub(super) fn evm_program(program: &ir::Module, sched: bool) -> Result<Pending, String> {
    let mut late = Vec::new();
    let mut blocks = Vec::new();
    let push = |value: Word| Instr::Op { op: MemoryOp::Stack { op: Op::Push { value } } };
    for (id, block) in program.blocks.iter_enumerated() {
        let at = |message: String| format!("bb{} (block {}): {message}", block.label, id.index());
        let block_no = u32_of(id.index());
        let mut instrs = Vec::new();
        let mut iter = block.instructions.iter().peekable();
        while let Some(inst) = iter.next() {
            let here = u32_of(instrs.len());
            if let Some(value) = &inst.value {
                if let Some(immutable) = inst.immutable_push() {
                    let bytes = inst.immutable_type_size().map_or(0, |size| size.bytes());
                    if !(1..=32).contains(&bytes) {
                        return Err(at(format!(
                            "an immutable placeholder of {bytes} bytes has no Lean semantics"
                        )));
                    }
                    instrs.push(Instr::Effect {
                        effect: Effect::Immutable {
                            id: u32_of(immutable.index()),
                            bytes: u32::from(bytes),
                            read: ImmutableRead::Word,
                        },
                        arity: 0,
                    });
                    continue;
                }
                match value {
                    PushValue::Immediate(value) => instrs.push(push(w(*value))),
                    PushValue::Block(target) => {
                        let jump = iter
                            .peek()
                            .filter(|next| next.value.is_none() && next.as_stack_op().is_none())
                            .and_then(|next| op::mnemonic(next.opcode))
                            .filter(|name| matches!(*name, "jump" | "jumpi"));
                        let target = u32_of(target.index());
                        match jump {
                            Some(name) => {
                                iter.next();
                                instrs.push(if name == "jump" {
                                    Instr::Jump { target }
                                } else {
                                    Instr::Jumpi { target }
                                });
                            }
                            None => instrs.push(Instr::PushLabel { target }),
                        }
                    }
                    PushValue::Data(data) => {
                        let site = Site::EvmPush { block: block_no, instr: here };
                        late.push(data_offset(&program.data, *data, site));
                        instrs.push(push(Word::default()));
                    }
                    PushValue::DataSize(size) => {
                        let site = Site::EvmPush { block: block_no, instr: here };
                        late.push(data_size(&program.data, *size, site));
                        instrs.push(push(Word::default()));
                    }
                    other => return Err(at(format!("push of {other:?} has no Lean semantics"))),
                }
                continue;
            }
            if let Some(stack_op) = inst.as_stack_op() {
                let op = match stack_op {
                    StackOp::Dup(n @ 1..=16) => Op::Dup { index: n - 1 },
                    StackOp::Swap(n @ 1..=16) => Op::Swap { index: n - 1 },
                    StackOp::Pop => Op::Pop,
                    other => return Err(at(format!("`{other:?}` has no Lean semantics"))),
                };
                instrs.push(Instr::Op { op: MemoryOp::Stack { op } });
                continue;
            }
            let name = op::mnemonic(inst.opcode)
                .ok_or_else(|| at(format!("raw opcode 0x{:02x}", inst.opcode)))?;
            let unsupported = || at(format!("instruction `{name}` has no Lean semantics"));
            let instr = if super::STACK_OPS.contains(&name) {
                Instr::Op { op: MemoryOp::Stack { op: pure_op(name).ok_or_else(unsupported)? } }
            } else if let Some((_, lean)) = super::MEMORY_OPS.iter().find(|op| op.0 == name) {
                let op = match *lean {
                    "load" => MemoryOp::Load,
                    "store" => MemoryOp::Store,
                    "storeByte" => MemoryOp::StoreByte,
                    "size" => MemoryOp::Size,
                    _ => return Err(unsupported()),
                };
                Instr::Op { op }
            } else if let Some((_, arity)) = super::EVM_EFFECTS.iter().find(|e| e.0 == name) {
                let effect = effect(name).ok_or_else(unsupported)?;
                Instr::Effect { effect, arity: u32_of(*arity) }
            } else if let Some((_, arity, _)) = ENV_READS.iter().find(|read| read.0 == name) {
                Instr::Effect {
                    effect: Effect::Env { name: name.to_string() },
                    arity: u32_of(*arity),
                }
            } else if let Some((_, arity)) = super::CALLS.iter().find(|call| call.0 == name) {
                let kind = call_kind(name).ok_or_else(unsupported)?;
                Instr::Effect { effect: Effect::Call { kind }, arity: u32_of(*arity) }
            } else if let Some(topics) = log_topics(name) {
                Instr::Effect {
                    effect: Effect::Log { topics: u32_of(topics) },
                    arity: u32_of(topics + 2),
                }
            } else if name == "jump" {
                Instr::JumpDyn
            } else if name == "jumpi" {
                Instr::JumpiDyn
            } else if let Some(halt) = halt(name) {
                halt
            } else {
                return Err(unsupported());
            };
            instrs.push(instr);
        }
        if let Some(terminator) = &block.terminator {
            match &terminator.kind {
                TerminatorKind::Jump(target) => {
                    instrs.push(Instr::Jump { target: u32_of(target.index()) });
                }
                TerminatorKind::JumpI { then_block, else_block } => {
                    instrs.push(Instr::Jumpi { target: u32_of(then_block.index()) });
                    instrs.push(Instr::Jump { target: u32_of(else_block.index()) });
                }
                TerminatorKind::IndexedJump(targets) => instrs.push(Instr::JumpTable {
                    targets: targets.iter().map(|t| u32_of(t.index())).collect(),
                }),
                TerminatorKind::Op(opcode) if op::mnemonic(*opcode) == Some("jump") => {
                    instrs.push(Instr::JumpDyn);
                }
                TerminatorKind::Op(opcode) => {
                    let name = op::mnemonic(*opcode).unwrap_or("raw");
                    let Some(halt) = halt(name) else {
                        return Err(at(format!("terminator `{name}` has no Lean semantics")));
                    };
                    instrs.push(halt);
                }
            }
        }
        blocks.push(evm::Block { label: block.label, instrs });
    }
    let program = evm::Program { blocks };
    let program = if sched { Program::Sched(program) } else { Program::Evm(program) };
    Ok(Pending { program, late })
}

fn halt(name: &str) -> Option<Instr> {
    Some(match name {
        "stop" => Instr::Stop,
        "return" => Instr::Ret,
        "revert" => Instr::Revert,
        "invalid" => Instr::Invalid,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// Late values.

/// The MIR instruction at `function`, `block`, `inst` of a pending stage.
fn mir_inst(program: &mut Program, function: u32, block: u32, inst: u32) -> Option<&mut Inst> {
    let Program::Mir(module) = program else { return None };
    module
        .functions
        .get_mut(function as usize)?
        .blocks
        .get_mut(block as usize)?
        .insts
        .get_mut(inst as usize)
}

fn function_id(function: u32) -> FunctionId {
    FunctionId::from_usize(function as usize)
}

/// Places the words codegen fixed into the pending MIR stages of the contract of `dir`, as the
/// parent module's `backend_words` does into the Lean stages.
pub(super) fn backend_words(
    dir: &Path,
    module: &Module,
    entry_heaps: &FxHashMap<FunctionId, U256>,
    heap_floors: &FxHashMap<FunctionId, U256>,
    allocations: &FxHashMap<(FunctionId, InstId), AllocationPlacement>,
    returns: &super::MultiReturns<'_>,
) -> Result<(), String> {
    let name = |f: u32| {
        module.functions.get(function_id(f)).map_or_else(String::new, |f| f.name.to_string())
    };
    with_contract(dir, |contract| {
        for stage in &mut contract.stages {
            let file = stage.file();
            let program = &mut stage.pending.program;
            let mut kept = Vec::new();
            for late in std::mem::take(&mut stage.pending.late) {
                let malformed = || format!("`{file}` has a late value at no instruction");
                match late {
                    Late::EntryHeap { function } => {
                        let Program::Mir(m) = program else { return Err(malformed()) };
                        let f = m.functions.get_mut(function as usize).ok_or_else(malformed)?;
                        f.entry_heap = entry_heaps.get(&function_id(function)).map(|h| w(*h));
                    }
                    Late::HeapFloor { function, block, inst } => {
                        let Some(floor) = heap_floors.get(&function_id(function)) else {
                            return Err(format!(
                                "in `{file}`: codegen placed no heap floor for `@{}`",
                                name(function)
                            ));
                        };
                        match mir_inst(program, function, block, inst) {
                            Some(Inst::HeapFloor { floor: slot, .. }) => *slot = w(*floor),
                            _ => return Err(malformed()),
                        }
                    }
                    Late::Alloc { function, block, inst, mir_inst: id } => {
                        let site = (function_id(function), InstId::from_usize(id as usize));
                        let Some(placement) = allocations.get(&site) else {
                            return Err(format!(
                                "in `{file}`: codegen placed no allocation for instruction {id} \
                                 of `@{}`",
                                name(function)
                            ));
                        };
                        let placement = match placement {
                            AllocationPlacement::Static(a) => Placement::Static { address: w(*a) },
                            AllocationPlacement::Dynamic(s) => Placement::Dynamic { size: w(*s) },
                        };
                        match mir_inst(program, function, block, inst) {
                            Some(Inst::Alloc { placement: slot, .. }) => *slot = placement,
                            _ => return Err(malformed()),
                        }
                    }
                    Late::Publish { function, block, inst, mir_inst: id } => {
                        let site = (function_id(function), InstId::from_usize(id as usize));
                        let publish = if let Some(callee) = returns.published.get(&site) {
                            let Some(buffer) = returns.buffers.get(callee) else {
                                return Err(format!(
                                    "in `{file}`: codegen placed no return buffer for `@{}`",
                                    module.function(*callee).name
                                ));
                            };
                            Some(w(*buffer))
                        } else if returns.stack.contains(&site) {
                            None
                        } else {
                            return Err(format!(
                                "in `{file}`: codegen passes the results of instruction {id} of \
                                 `@{}` neither on the stack nor through its return buffer",
                                name(function)
                            ));
                        };
                        match mir_inst(program, function, block, inst) {
                            Some(Inst::Call { publish: slot, .. }) => *slot = publish,
                            _ => return Err(malformed()),
                        }
                    }
                    // NOTE: assembly fixes these after codegen (`program_data`).
                    other @ (Late::DataOffset { .. } | Late::DataSize { .. }) => kept.push(other),
                }
            }
            stage.pending.late = kept;
        }
        Ok(())
    })
}

/// The word at a data site of a pending stage.
fn site_word<'a>(program: &'a mut Program, site: &Site) -> Option<&'a mut Word> {
    match *site {
        Site::MirArg { function, block, inst, arg } => {
            match mir_inst(program, function, block, inst)? {
                Inst::Effect { args, .. } => match args.get_mut(arg as usize)? {
                    Operand::Const { word } => Some(word),
                    Operand::Value { .. } => None,
                },
                Inst::Word { arg: Operand::Const { word }, .. } if arg == 0 => Some(word),
                _ => None,
            }
        }
        Site::EvmPush { block, instr } => {
            let (Program::Sched(p) | Program::Evm(p)) = program else { return None };
            match p.blocks.get_mut(block as usize)?.instrs.get_mut(instr as usize)? {
                Instr::Op { op: MemoryOp::Stack { op: Op::Push { value } } } => Some(value),
                _ => None,
            }
        }
    }
}

/// Places the offsets and sizes of program data that assembly fixed into the pending stages, as
/// the parent module's `program_data` does into the Lean stages: `placed` is where final
/// assembly put each entry, by key, with its length.
fn program_data(contract: &mut Contract, placed: &[(String, usize, usize)]) -> Result<(), String> {
    for stage in &mut contract.stages {
        let file = stage.file();
        let mut kept = Vec::new();
        for late in std::mem::take(&mut stage.pending.late) {
            let (site, key) = match &late {
                Late::DataOffset { site, key, .. } | Late::DataSize { site, key, .. } => {
                    (site.clone(), key.clone())
                }
                _ => {
                    kept.push(late);
                    continue;
                }
            };
            let mut places = placed.iter().filter(|(data, ..)| *data == key);
            let found = places.next().filter(|first| places.all(|other| other == *first));
            let Some(&(_, at, len)) = found else {
                return Err(if placed.iter().any(|(data, ..)| *data == key) {
                    format!(
                        "in `{file}`: the runtime code has program data {key} at several offsets"
                    )
                } else {
                    format!("in `{file}`: the runtime code has no program data {key}")
                });
            };
            let value = match late {
                Late::DataSize { addend, aligned, .. } => {
                    let size = U256::from(len) + U256::from(addend);
                    if aligned { size & !U256::from(31) } else { size }
                }
                Late::DataOffset { offset, .. } => U256::from(at) + U256::from(offset),
                _ => continue,
            };
            let Some(slot) = site_word(&mut stage.pending.program, &site) else {
                return Err(format!("`{file}` has a late value at no instruction"));
            };
            *slot = w(value);
        }
        stage.pending.late = kept;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Documents.

/// What the manifest binds besides the stages, from the parent module's `write_manifest`.
pub(super) struct Binding<'a> {
    pub(super) contract: &'a str,
    pub(super) namespace: String,
    pub(super) runtime: &'a [u8],
    pub(super) code_end: usize,
    pub(super) data: &'a [(String, usize, usize)],
    pub(super) immutables: &'a [(usize, usize, usize)],
    pub(super) evm_version: String,
    pub(super) optimization: String,
}

fn digest(bytes: &[u8]) -> schema::Sha256 {
    use sha2::Digest;
    schema::Sha256(sha2::Sha256::digest(bytes).into())
}

/// The documents of the contract of `dir`, by file name, once every late value is placed: each
/// stage, `stages.json` and `schedule.json`. Forgets the contract's pending stages.
pub(super) fn documents(
    dir: &Path,
    binding: &Binding<'_>,
    info: &super::ManifestInfo<'_>,
) -> Result<Vec<(String, String)>, String> {
    let contract = {
        let mut guard = CONTRACTS.lock().unwrap_or_else(PoisonError::into_inner);
        guard.as_mut().and_then(|map| map.remove(dir))
    };
    let Some(mut contract) = contract else {
        return Err(format!("no pending stages of `{}`", binding.contract));
    };
    program_data(&mut contract, binding.data)?;
    contract.stages.sort_by_key(|s| (s.kind, s.index));
    if !contract.stages.iter().any(|s| s.kind == StageKind::Sched) {
        return Err(format!("no scheduled runtime EVM IR for `{}`", binding.contract));
    }
    let mut files = Vec::new();
    let mut entries = Vec::new();
    for stage in contract.stages {
        let file = stage.file();
        if !stage.pending.late.is_empty() {
            return Err(format!("`{file}` still has a value codegen places"));
        }
        let document = Stage {
            contract: binding.contract.to_string(),
            index: stage.index,
            pass: stage.pass.clone(),
            program: stage.pending.program,
        };
        let text = Envelope::new(document).to_json_compact();
        let mut definition = stem(stage.kind, stage.index);
        definition[..1].make_ascii_lowercase();
        entries.push(StageEntry {
            file: file.clone(),
            sha256: digest(text.as_bytes()),
            definition,
            kind: stage.kind,
            index: stage.index,
            pass: stage.pass,
            pass_run: stage.pass_run,
            previous: stage.previous,
        });
        files.push((file, text));
    }
    let mut data = binding
        .data
        .iter()
        .map(|(key, offset, size)| DataEntry {
            key: key.clone(),
            offset: *offset as u64,
            size: *size as u64,
        })
        .collect::<Vec<_>>();
    data.sort_by(|a, b| (a.offset, a.size, &a.key).cmp(&(b.offset, b.size, &b.key)));
    let build = &info.build;
    let manifest = StageManifest {
        contract: binding.contract.to_string(),
        namespace: binding.namespace.clone(),
        sources: info
            .sources
            .iter()
            .map(|(path, bytes)| SourceFile { path: path.clone(), sha256: digest(bytes) })
            .collect(),
        compiler: Compiler {
            version: info.compiler.to_string(),
            commit: build.commit.map(ToOwned::to_owned),
            tree_clean: build.tree_clean,
            binary_sha256: schema::Sha256(build.binary_sha256),
            profile: build.profile.to_string(),
        },
        arguments: info.arguments.to_vec(),
        evm_version: binding.evm_version.clone(),
        optimization: binding.optimization.clone(),
        stages: entries,
        remappings: Vec::new(),
        source_closure_sha256: None,
        bytecode: Bytecode {
            hex: Hex(binding.runtime.to_vec()),
            sha256: digest(binding.runtime),
            code_end: binding.code_end as u64,
        },
        data,
        immutables: binding
            .immutables
            .iter()
            .map(|&(id, start, bytes)| ImmutablePlaceholder {
                id: u32_of(id),
                start: start as u64,
                bytes: u32_of(bytes),
            })
            .collect(),
    };
    let schedule =
        contract.schedule.ok_or_else(|| format!("no schedule map of `{}`", binding.contract))?;
    files.push(("schedule.json".to_string(), Envelope::new(schedule).to_json()));
    files.push(("stages.json".to_string(), Envelope::new(manifest).to_json()));
    Ok(files)
}
