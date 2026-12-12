"""Check the pinned solidity-lean and EthLib adapters for the ABI fixtures."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from check_abi_bytecode import FORK, ROOT, TIMEOUT, digest
from check_artifact_import import (
    IMPORTS,
    abi_source,
    changed_byte,
    finalized_capture,
    graph_source,
    layout_source,
    mutation_source,
)
from check_spill_layout import captured_mir, compile_fixture
from check_symbolic_abi import (
    FIXTURES,
    GUARDS,
    Frame,
    branches,
    compile_proof,
    leaves,
    replay_inputs,
    value_replay,
)
from validator import (
    entry_proof,
    heap_entry,
    native,
    type_prune,
    world,
)

SOURCE_PIN = "16728c1ade1dd0733a358dcf874dd12ef193b11f"
ETHLIB_PIN = "2cd5d14a6a2f6fd22ef6b68423e45cfa3a21001a"
TOOLCHAIN = "leanprover/lean4:v4.35.0"
PROOFS = ROOT / "solar-tv/tools/proofs/BackendAdapter"

NAMES = {"SolarTV": "SolarTVBackend", "EvmRules": "BackendRules"}
RENAME = re.compile(r"\b(?:SolarTV|EvmRules)\b")


def renamed(text):
    return RENAME.sub(lambda match: NAMES[match[0]], text)


def stage_backend(directory):
    # The upstream package already defines SolarTV and EvmRules. Give the
    # local compiler certificate an independent namespace in the joint kernel.
    for folder, name in (
        ("solar-tv", "SolarTV"),
        ("scripts/evm-rules/lean", "EvmRules"),
    ):
        original = ROOT / folder
        staged = directory / folder
        paths = [
            *original.joinpath(name).rglob("*.lean"),
            original / f"{name}.lean",
            original / "lakefile.toml",
            original / "lake-manifest.json",
        ]
        for file in paths:
            target = staged / renamed(file.relative_to(original).as_posix())
            target.parent.mkdir(parents=True, exist_ok=True)
            source = renamed(file.read_text())
            if not target.exists() or target.read_text() != source:
                target.write_text(source)
        (staged / "lean-toolchain").write_text(TOOLCHAIN + "\n")
    return directory / "solar-tv"


SCOPE = """
namespace BackendAdapter
open SolarTVBackend.Execution (Journal readWord wordBytes)
open SolarTVBackend.EVM.State (Stop)
open SolarTVBackend.EVM.State.BackendEntry (funded)
open SolarTVBackend.EVM.State.BudgetedPath
open SolarTVBackend.EVM.State.SymbolicEntry
open BackendRules
open EthLib.Base EthLib.Execution.State EthLib.Execution.Evm
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 6000000
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option linter.unusedTactic false
set_option linter.unreachableTactic false
set_option linter.unnecessarySeqFocus false
"""

PATH_DEFINITIONS = """
def runtime : ByteArray := pack code.bytes

def initial (msg : Message .dencun) (state : TransactionState) (substate : Substate) :
    EthFrame :=
  startFrame {msg with code := runtime} state substate 0

def stage : SolarTV.MIR.Lowered.Module :=
  (Mir.translate functions entry).getD ⟨[], 0⟩

theorem stage_bound : Mir.translate sourceFunctions entry = some stage := rfl

theorem fundedStop (journal : Journal) (exit : Exit) : (funded journal exit).stop = exit.stop := by
  unfold funded settle
  split <;> rfl

theorem fundedData (journal : Journal) (exit : Exit) : (funded journal exit).data = exit.data := by
  unfold funded settle
  split <;> rfl
"""

OPCODES = {
    0x01: (
        "add",
        "binaryOp OPCODE_ADD EthLib.Execution.Evm.add",
        "binaryOp, OPCODE_ADD, EthLib.Execution.Evm.add, Evm.add",
    ),
    0x03: (
        "sub",
        "binaryOp OPCODE_SUB EthLib.Execution.Evm.sub",
        "binaryOp, OPCODE_SUB, EthLib.Execution.Evm.sub, Evm.sub",
    ),
    0x10: (
        "lt",
        "binaryOp OPCODE_LT lessThan",
        "binaryOp, OPCODE_LT, lessThan, Evm.lt, BitVec.ult_eq_decide, cond_eq_ite, decide_eq_true_eq",
    ),
    0x11: (
        "gt",
        "binaryOp OPCODE_GT greaterThan",
        "binaryOp, OPCODE_GT, greaterThan, Evm.gt, BitVec.ult_eq_decide, cond_eq_ite, decide_eq_true_eq",
    ),
    0x14: (
        "eq",
        "binaryOp OPCODE_EQ equal",
        "binaryOp, OPCODE_EQ, equal, Evm.eq, cond_eq_ite, beq_iff_eq",
    ),
    0x15: (
        "iszero",
        "unaryOp OPCODE_ISZERO isZero",
        "unaryOp, OPCODE_ISZERO, isZero, Evm.iszero, cond_eq_ite, beq_iff_eq",
    ),
    0x17: (
        "or",
        "binaryOp OPCODE_OR bitwiseOr",
        "binaryOp, OPCODE_OR, bitwiseOr, Evm.or",
    ),
    0x18: (
        "xor",
        "binaryOp OPCODE_XOR bitwiseXor",
        "binaryOp, OPCODE_XOR, bitwiseXor, Evm.xor",
    ),
    0x1C: (
        "shr",
        "binaryOp OPCODE_SHR bitwiseShr",
        (
            "binaryOp, OPCODE_SHR, bitwiseShr, Evm.shr, BitVec.ult_eq_decide, "
            "cond_eq_ite, decide_eq_true_eq, BitVec.ushiftRight_ofNat_eq, "
            "show (256 : Word).toNat = 256 from rfl"
        ),
    ),
    0x34: (
        "callvalue",
        "readFrame OPCODE_CALLVALUE (fun e => e.message.value)",
        "readFrame, OPCODE_CALLVALUE, environment",
    ),
    0x35: (
        "calldataload",
        "calldataloadStep",
        "calldataloadStep, OPCODE_CALLDATALOAD, loadWord_eq, environment",
    ),
    0x36: (
        "calldatasize",
        "readFrame OPCODE_CALLDATASIZE (fun e => BitVec.ofNat 256 e.message.data.size)",
        "readFrame, OPCODE_CALLDATASIZE, environment, length_bytes",
    ),
    0x50: ("pop", "popStep", "popStep, OPCODE_POP"),
    0x52: (
        "mstore",
        "mstoreStep",
        "mstoreStep, chargeGasAndMemory, OPCODE_MSTORE_BASE, growth, writeWord_zero",
    ),
    0x56: ("jump", "jumpStep", "jumpStep, OPCODE_JUMP, destination"),
    0x57: ("jumpi", "jumpiStep", "jumpiStep, OPCODE_JUMPI, branch, destination"),
    0x5B: ("jumpdest", "jumpdestStep", "jumpdestStep, OPCODE_JUMPDEST"),
    0xF3: (
        "«return»",
        "returnStep",
        "returnStep, haltWithOutput, chargeGasAndMemory, growth, memoryExtend_zero, readWord_zero",
    ),
    0xFD: (
        "revert",
        "revertStep",
        "revertStep, haltWithOutput, chargeGasAndMemory, growth, memoryExtend_zero, memoryReadBytes",
    ),
}

CONTEXT = """(msg : Message .dencun) (state : TransactionState) (substate : Substate)"""
ARGUMENTS = "msg state substate"


def ext_frame(frame):
    if frame == Frame(0):
        return f"(initial {ARGUMENTS})"
    memory = (
        f"(EthLib.Execution.Evm.wordBytes {frame.stored})" if frame.stored else ".empty"
    )
    return (
        f"(frameAt (initial {ARGUMENTS}) {frame.pc} "
        f"⟨[{', '.join(frame.stack)}], by change {len(frame.stack)} ≤ 1024; decide⟩ {memory})"
    )


def exit_stack(exit):
    before = exit.frame
    return Frame(before.pc, before.stack[2:], before.stored)


def exit_frame(exit):
    before = exit.frame
    data = (
        f"(EthLib.Execution.Evm.wordBytes {before.stored})"
        if exit.opcode == 0xF3
        else ".empty"
    )
    error = "none" if exit.opcode == 0xF3 else "(some .revert)"
    return f"(ended {ext_frame(exit_stack(exit))} {data} {error})"


def step_check(name, before, after, opcode, fee, condition=None, taken=False):
    checks = []
    if 0x5F <= opcode <= 0x7F:
        n = f"⟨{opcode - 0x5F}, by decide⟩"
        op, impl, rules = (
            f"push {n}",
            f"pushN {n}",
            "pushN, OPCODE_PUSH0, OPCODE_PUSH, immediate",
        )
        checks.append(
            f"  have immediate : pushData runtime {before.pc} {opcode - 0x5F} = "
            f"{after.stack[0]} := rfl"
        )
    elif 0x80 <= opcode <= 0x8F:
        n = f"⟨{opcode - 0x80}, by decide⟩"
        op, impl, rules = f"dup {n}", f"dupN {n}", "dupN, OPCODE_DUP"
    elif 0x90 <= opcode <= 0x9F:
        n = f"⟨{opcode - 0x90}, by decide⟩"
        op, impl, rules = f"swap {n}", f"swapN {n}", "swapN, OPCODE_SWAP"
    else:
        op, impl, rules = OPCODES[opcode]
    if rules.startswith(
        ("binaryOp,", "unaryOp,", "readFrame,", "calldataloadStep,", "pushN,", "dupN,")
    ):
        checks.append(
            f"  have room : ({len(after.stack) - 1} : Nat) ≠ 1024 := by decide"
        )
        rules += ", room"
    binder = ""
    if condition:
        binder = f" (branch : {condition} {'≠' if taken else '='} 0#256)"
        compare = "≠" if taken else "="
        checks.append(f"  have branchWord : {condition} {compare} (0 : Word) := branch")
        rules = rules.replace(", branch", ", branchWord")
    if opcode == 0x56 or taken:
        checks.append(
            "  have destination : isValidJumpDest "
            f"(validJumpDestinations runtime) {after.pc} = true := rfl"
        )
    else:
        rules = rules.replace(", destination", "")
    if opcode in (0x52, 0xF3, 0xFD):
        previous = 32 if before.stored else 0
        size = {0x52: "32", 0xF3: "32#256", 0xFD: "0#256"}[opcode]
        growth = "⟨3, 32⟩" if opcode == 0x52 and not before.stored else "⟨0, 0⟩"
        checks.append(
            f"  have growth : extendMemory {previous} [(0#256, {size})] = {growth} := rfl"
        )
    post = ext_frame(after) if isinstance(after, Frame) else exit_frame(after)
    terms = " ".join((*before.stack, before.stored or "", post))
    loads = sorted(
        {int(offset) for offset in re.findall(r"readWord env\.input (\d+)", terms)}
    )
    if opcode == 0x35:
        load = int(before.stack[0].removesuffix("#256"))
        loads = [offset for offset in loads if offset != load]
    generalize = "\n".join(
        f"  generalize readWord (environment msg).input {offset} = calldata{offset}"
        + (" at branchWord ⊢" if condition else "")
        for offset in loads
    )
    return f"""
open GasCosts in
theorem {name} {CONTEXT}{binder} :
    Transition {ext_frame(before)} {post} {fee} := by
  intro gas
  let env := environment msg
  have inCode : {before.pc} < runtime.size := by decide
  have decoded : Op.ofByte .dencun runtime[{before.pc}] = some (.{op}) := rfl
  have selected : instruction (Meter := Nat) .dencun (.{op}) = some ({impl}) := rfl
{chr(10).join(checks)}
  rw [stepAt (frame := {{{ext_frame(before)} with gas}}) inCode decoded selected]
{generalize}
  by_cases short : gas < {fee}
  iterate 3
    all_goals simp (config := {{failIfUnchanged := false}}) only [short, {rules}, frameAt, initial, ended, startFrame,
      chargeGas, GasMeter.charge, popWord, pushWord, Stack.pop, Stack.push, STACK_LIMIT,
      advance, Functor.map, Except.map, Bind.bind, Except.bind, Pure.pure, Except.pure,
      BASE, VERY_LOW, MID, HIGH, size_wordBytes, ByteArray.size_empty, List.length_cons,
      List.length_nil, List.getElem?_cons_zero, List.getElem?_cons_succ,
      Nat.reduceLT, Nat.reduceEqDiff, Nat.reduceAdd, Nat.reduceSucc, Nat.not_lt_zero, Nat.sub_zero,
      BitVec.toNat_ofNat, Nat.reduceMod, Nat.reducePow, eq_self, ite_true, ite_false,
      dite_true, dite_false, ite_eq_left, ite_eq_right, dite_eq_left, dite_eq_right]
  all_goals rfl
"""


def hypotheses_binders(hypotheses):
    return " ".join(
        f"(h{i} : {term} {'≠' if nonzero else '='} 0#256)"
        for i, (term, nonzero) in enumerate(hypotheses)
    )


def path_check(index, record, step_names, terminal_name):
    steps, hypotheses, exit = record
    binders = hypotheses_binders(hypotheses)
    costs = [step.cost for step in steps] + [0]
    source = ""
    arguments = " ".join(f"h{i}" for i in range(len(hypotheses)))
    # Short suffix lemmas keep the proof terms shallow.
    chunk_size = 8
    offsets = list(range(0, len(steps) + 1, chunk_size))
    for start in reversed(offsets):
        tag = f"ethPath{index}" if start == 0 else f"ethPath{index}_{start}"
        before = steps[start].before if start < len(steps) else exit.frame
        source += f"\ntheorem {tag} {CONTEXT} {binders} :\n"
        source += (
            f"    Path {ext_frame(before)} {costs[start:]} {exit_frame(exit)} := by\n"
        )
        end = start + chunk_size
        source += path_steps(steps[start:end], hypotheses, step_names)
        if end in offsets:
            source += f"  exact ethPath{index}_{end} {ARGUMENTS} {arguments}\n"
        else:
            source += (
                f"  exact Path.next (before := {ext_frame(exit.frame)})"
                f" (after := {exit_frame(exit)}) (fee := 0)"
                f" (Eq.refl true) ({terminal_name} {ARGUMENTS})"
                f" (Eq.refl state) (Eq.refl substate) (.done (Eq.refl false))\n"
            )
    return source


def path_steps(steps, hypotheses, step_names):
    source = ""
    for step in steps:
        proof = f"{step_names[(step.before, step.after, step.taken)]} {ARGUMENTS}"
        if step.condition:
            proof += f" h{hypotheses.index((step.condition, step.taken))}"
        source += (
            f"  refine Path.next (before := {ext_frame(step.before)})"
            f" (after := {ext_frame(step.after)}) (fee := {step.cost})"
            f" (Eq.refl true) ({proof}) (Eq.refl state) (Eq.refl substate) ?_\n"
        )
    return source


NORMALIZE_GUARDS = GUARDS + ", and_comm, or_comm"
NESTED_GUARDS = (
    GUARDS + ", and_assoc, and_left_comm, and_comm, or_assoc, or_left_comm, or_comm, "
    "Decidable.imp_iff_not_or"
)
MIR_REDUCE = """
  simp [stage, Mir.translate, Mir.function, Mir.block, Mir.instruction, Mir.terminator,
    Mir.operand, functions, entry, List.range_succ, SolarTVBackend.MIR.State.Scalar.word,
    SolarTVBackend.MIR.State.widenBits, SolarTV.MIR.Lowered.Module.run,
    SolarTV.MIR.Lowered.Module.startState, SolarTV.MIR.Lowered.Function.start,
    SolarTV.Machine.iterate, SolarTV.MIR.Lowered.moduleBlock, SolarTV.MIR.Lowered.segment,
    SolarTV.MIR.Lowered.splitCall, SolarTV.MIR.Lowered.bindPhis, SolarTV.MIR.Lowered.bindParams,
    SolarTV.MIR.Lowered.execInsts, SolarTV.MIR.Lowered.switchTarget,
    SolarTV.MIR.Lowered.evalPure, SolarTV.MIR.Lowered.Env.set, SolarTV.MIR.Lowered.Operand.eval,
    SolarTV.MIR.Lowered.halt, SolarTV.Machine.Effect.apply, SolarTV.EVM.step,
    EvmRules.Evm.lt, EvmRules.Evm.gt, EvmRules.Evm.ne, EvmRules.Evm.or,
    EvmRules.Evm.shr, EvmRules.Evm.add, EvmRules.Evm.sub, EvmRules.Evm.xor, BitVec.add_comm,
    mir_load, environment, callOf, length_bytes, readStored, readEmpty,
    completion, *, BitVec.ult_iff_toNat_lt]
"""


def mir_check(index, record):
    _, hypotheses, exit = record
    binders = hypotheses_binders(hypotheses)
    hnames = " ".join(f"h{i}" for i in range(len(hypotheses)))
    normalization = (
        NESTED_GUARDS
        if any(term.count("Evm.or") > 1 for term, _ in hypotheses)
        else NORMALIZE_GUARDS
    )
    guards = (
        f"  simp [environment, length_bytes, {normalization}] at {hnames}\n"
        if hnames
        else ""
    )
    reduce = MIR_REDUCE.replace(
        "completion, *", f"{normalization}, completion, mirStateView, *"
    )
    if "Evm.add" in exit.data:
        reduce = reduce.replace("BitVec.add_comm", "Evm.add, BitVec.add_comm")
    # Rejection paths may split a combined ABI guard before reducing both branches.
    return f"""
set_option maxHeartbeats 18000000 in
theorem mirPath{index} (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) {binders} :
    (stage.run oracle (callOf msg storage) 8).map mirStateView =
      some ((Stop.{exit.stop}, {exit.data.replace("wordBytes ", "SolarTVBackend.Execution.wordBytes ")}),
        (SolarTV.Machine.State.initial (callOf msg storage)).storage,
        (SolarTV.Machine.State.initial (callOf msg storage)).transient,
        (SolarTV.Machine.State.initial (callOf msg storage)).world) := by
{guards}
{reduce}
  all_goals try (split_mir_guard <;> simp_all)
  all_goals try{reduce.replace(chr(10), chr(10) + "  ")}
  all_goals first | rfl | (exfalso; omega)
"""


MIR_VIEW = """
def mirStateView (result : SolarTV.Machine.Halt × SolarTV.Machine.State) :=
  (completion result.1, result.2.storage, result.2.transient, result.2.world)

noncomputable def sourceResult (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) :=
  SolarTV.Machine.Layer.result SolarTV.MIR.Lowered.moduleLayer oracle stage (callOf msg storage)

theorem result_of_checked (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (view : (Stop × List Byte) ×
      (Word → Word) × (Word → Word) × List SolarTV.Machine.Event)
    (h : (stage.run oracle (callOf msg storage) 8).map mirStateView = some view) :
    (sourceResult msg oracle storage).map mirStateView = some view := by
  obtain ⟨result, ran, eq⟩ := Option.map_eq_some_iff.mp h
  have ends : SolarTV.MIR.Lowered.moduleLayer.Ends oracle stage (callOf msg storage) result :=
    ⟨8, ran⟩
  rw [sourceResult, SolarTV.Machine.Layer.result_of_ends _ ends]
  exact congrArg some eq
"""


def mirror_leaf(index, names):
    facts = ", ".join(
        ["terminal", *names, "ite_true", "ite_false", "fundedStop", "fundedData"]
    )
    return f"""simpa only [{facts}] using
  (result_of_checked msg oracle storage _ (mirPath{index} msg oracle storage {" ".join(names)}))"""


def eth_run_leaf(index, names):
    facts = ", ".join(
        [
            "fees",
            "terminal",
            *names,
            "ite_true",
            "ite_false",
            "observe_ended",
            "stopOf",
            "wordBytes_eq",
            "bytes_pack",
            "bytes_empty",
            "required_exact",
            "required_nil",
            "charged",
            "List.map_cons",
            "List.map_nil",
            "List.sum_cons",
            "List.sum_nil",
            "Debit.cost",
            "Nat.reduceAdd",
            "fundedStop",
            "fundedData",
        ]
    )
    return f"""obtain ⟨exit, executed, unchanged, accrued, observed⟩ :=
  (ethPath{index} msg state substate {" ".join(names)}).run limit children gas fits
refine ⟨exit, executed, unchanged, accrued, ?_⟩
simpa only [{facts}] using! observed"""


def adapter_source(image, tree):
    paths = list(leaves(tree))
    source = (
        "import SymbolicAbi\nimport BackendAdapter.Eth\n" + SCOPE + PATH_DEFINITIONS
    )
    source += f"""
theorem runtime_bound : runtime.toList.map UInt8.toNat = {list(image)} := by decide +kernel
"""
    step_names, terminals = {}, {}
    for index, (steps, _, exit) in enumerate(paths):
        for step in steps:
            key = step.before, step.after, step.taken
            if key not in step_names:
                name = step_names[key] = f"ethStep{len(step_names)}"
                source += step_check(
                    name,
                    step.before,
                    step.after,
                    step.opcode,
                    step.cost,
                    step.condition,
                    step.taken,
                )
        name = terminals[index] = f"ethEnd{index}"
        source += step_check(name, exit.frame, exit, exit.opcode, 0)
    instructions = (
        source
        + "\n#print axioms runtime_bound\n#print axioms stage_bound\nend BackendAdapter\n"
    )
    source = "import ModelSteps\n" + SCOPE
    for index, record in enumerate(paths):
        source += path_check(index, record, step_names, terminals[index])
    source += MIR_VIEW
    for index, record in enumerate(paths):
        source += mir_check(index, record)
    source += f"""
theorem mir_adapter (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (journal : Journal) :
    (sourceResult msg oracle storage).map mirStateView =
      some (((terminal (environment msg) journal).stop, (terminal (environment msg) journal).data),
        (SolarTV.Machine.State.initial (callOf msg storage)).storage,
        (SolarTV.Machine.State.initial (callOf msg storage)).transient,
        (SolarTV.Machine.State.initial (callOf msg storage)).world) := by
{branches(tree, iter(range(len(paths))), mirror_leaf)}
"""
    source += f"""
theorem eth_adapter {CONTEXT} (journal : Journal) (limit gas : Nat)
    (children : MessageRunner .dencun Nat limit) (fits : gas ≤ limit) :
    ∃ exit, run limit children {{(initial {ARGUMENTS}) with gas}} fits = .ok exit ∧
      exit.state = state ∧ exit.substate = substate ∧
      observe exit = if gas < required (fees (environment msg)) then ⟨.outOfGas, [], 0⟩
      else ⟨(terminal (environment msg) journal).stop, (terminal (environment msg) journal).data,
        gas - charged (fees (environment msg))⟩ := by
{branches(tree, iter(range(len(paths))), eth_run_leaf)}
"""
    source += """
#print axioms mir_adapter
#print axioms eth_adapter
end BackendAdapter
"""
    return tuple(
        module.replace("env.", "(environment msg).").replace(
            "  let env := environment msg\n", ""
        )
        for module in (instructions, source)
    )


COMPOSITION = """
theorem mirTerminal (r : SolarTVBackend.MIR.State.Run) (exit : Exit)
    (h : SolarTVBackend.EVM.State.BackendEntry.observeMir r = some exit) :
    exit.stop = .success ∨ exit.stop = .reverted := by
  cases r with
  | error => simp [SolarTVBackend.EVM.State.BackendEntry.observeMir, Except.toOption] at h
  | ok result =>
    cases hint : result.completion <;>
      simp [SolarTVBackend.EVM.State.BackendEntry.observeMir, Except.toOption, hint] at h
    all_goals subst exit <;> simp

theorem ignoresWork (r : SolarTVBackend.EVM.State.Run) :
    (r.map project).toOption = ((r.map (fun result => {result with work := 0})).map project).toOption := by
  cases r <;> rfl

noncomputable def meterSource (msg : Message .dencun) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (gas : Nat) : Option Observation :=
  (sourceResult msg oracle storage).map fun r =>
    if gas < required (fees (environment msg)) then ⟨.outOfGas, [], 0⟩
    else ⟨(completion r.1).1, (completion r.1).2, gas - charged (fees (environment msg))⟩

theorem bytecode_to_mir (msg : Message .dencun) (codeBound : msg.code = runtime)
    (state : TransactionState) (substate : Substate) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (journal : Journal) (limit gas fuel : Nat)
    (children : MessageRunner .dencun Nat limit) (fits : gas ≤ limit) :
    ((run limit children (startFrame msg state substate gas) fits).map observe).toOption =
      ((SolarTVBackend.EVM.State.execute (fuel + work) cfg journal
        {(physical (environment msg) 0 [] []) with gas}).map project).toOption ∧
    ((SolarTVBackend.EVM.State.execute (fuel + work) cfg journal
        {(physical (environment msg) 0 [] []) with gas}).map project).toOption =
      meterSource msg oracle storage gas := by
  obtain ⟨exit, executed, _, _, observed⟩ :=
    eth_adapter msg state substate journal limit gas children fits
  have sameMsg : {msg with code := runtime} = msg := by rw [← codeBound]
  have sameRun := congrArg
    (fun message : Message .dencun =>
      run limit children {startFrame message state substate 0 with gas} fits)
    sameMsg
  have nativeRun : run limit children (startFrame msg state substate gas) fits = .ok exit :=
    sameRun.symm.trans executed
  have mir := mir_adapter msg oracle storage journal
  obtain ⟨result, sourceRan, sourceView⟩ := Option.map_eq_some_iff.mp mir
  have sourceCompletion := congrArg Prod.fst sourceView
  have mirObservation := firstObserves (environment msg) journal
  have validStop := mirTerminal _ _ mirObservation
  have observation : ((SolarTVBackend.EVM.State.execute (fuel + work) cfg journal
        {(physical (environment msg) 0 [] []) with gas}).map project).toOption =
      some (if gas < required (fees (environment msg)) then ⟨.outOfGas, [], 0⟩
        else ⟨(terminal (environment msg) journal).stop, (terminal (environment msg) journal).data,
          gas - charged (fees (environment msg))⟩) := by
    rw [ignoresWork, backend]
    unfold SolarTVBackend.EVM.State.BackendEntry.metered
    rw [mirObservation]
    by_cases short : gas < required (fees (environment msg))
    · simp [expected, project, Except.map, Except.toOption, short]
    · rcases validStop with h | h <;>
        simp [expected, project, Except.map, Except.toOption, Exit.result, short, h]
  rw [observation, nativeRun]
  constructor
  · exact congrArg some observed
  · simp only [mirStateView, Prod.fst] at sourceCompletion
    simp only [meterSource, sourceRan, Option.map_some, sourceCompletion]

theorem full_composition (msg : Message .dencun) (codeBound : msg.code = runtime)
    (state : TransactionState) (substate : Substate) (oracle : SolarTV.Machine.Oracle)
    (storage : List (Nat × Nat)) (journal : Journal) (limit gas : Nat)
    (children : MessageRunner .dencun Nat limit) (fits : gas ≤ limit) :
    ((run limit children (startFrame msg state substate gas) fits).map observe).toOption =
      meterSource msg oracle storage gas := by
  obtain ⟨native, source⟩ :=
    bytecode_to_mir msg codeBound state substate oracle storage journal limit gas 0 children fits
  exact native.trans source

#print axioms full_composition
end BackendAdapter
"""


HANDOFF = f"""
theorem artifact_composition {CONTEXT} (codeBound : msg.code = runtime)
    (oracle : SolarTV.Machine.Oracle) (storage : List (Nat × Nat)) (journal : Journal)
    (limit gas : Nat) (children : MessageRunner .dencun Nat limit) (fits : gas ≤ limit) :
    (SolarTVBackend.EVM.ArtifactLayout.assemble finalizedParts).map Prod.fst = some code.bytes ∧
    finalizedExport = finalizedSource ∧ functions = sourceFunctions ∧
    Mir.translate sourceFunctions entry = some stage ∧
    physicalRoutes.map Prod.fst = logicalRoutes.map Prod.fst ∧
    ((run limit children (startFrame msg state substate gas) fits).map observe).toOption =
      meterSource msg oracle storage gas :=
  ⟨layout_bound, evm_import_bound, sourceFunctions_bound, stage_bound, abi_routes_bound.2.1,
    full_composition msg codeBound state substate oracle storage journal limit gas children fits⟩

#print axioms artifact_composition
"""


def layout_binding(args, folder, source, name, artifact, mir, model, image, catalog):
    finalized = finalized_capture(
        folder, args.solar, source, name, artifact, FORK, "gas"
    )
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    changed = changed_byte(image, len(image) - 1, 0xF3, 0xFD)
    proof = (
        "import SymbolicAbi\n"
        + IMPORTS
        + "open SolarTV EvmRules Execution EVM.ArtifactLayout\nset_option Elab.async false\n"
        + graph_source(finalized, opcodes, FORK, args.replay)
        + layout_source(finalized, changed, "code.bytes", opcodes, FORK)
        + mutation_source(mir, model, "sub v3, v4", "add v3, v4", "inst.opcode")
        + abi_source(model)
    )
    file = folder / "ArtifactBinding.lean"
    file.write_text(renamed(proof))
    return file, {
        "evmir_sha256": digest(finalized.encode()),
        "layout_proof_sha256": digest(file.read_bytes()),
    }


def replay_adapter(args, folder, name, mir, image, lean, search):
    def measure(proposal):
        file = folder / "ReplayBudgets.lean"
        file.write_text(renamed(proposal))
        return lean(file, folder, search)

    records = replay_inputs(
        folder, name, args.solar, args.replay, mir, image, measure=measure
    )
    fixture = world.read(folder / "xor.world.json", str(args.solar), "exact")
    gas = records["xor"]["required"]
    altered = changed_byte(image, len(image) - 1, 0xF3, 0xFD)
    actual = heap_entry.observe(
        altered, {**fixture, "gas": gas}, FORK, args.replay, TIMEOUT
    )
    original = records["xor"]["runtime"][gas]
    entry_proof.require(
        original[0] == "success" and actual[:3] == ["revert", original[1], 0],
        "changed runtime did not alter the reached outcome",
    )
    return {
        "inputs": records,
        "value_calls": value_replay(
            folder, args.solar, args.replay, image, payable="a75967e4"
        ),
        "changed_runtime": {"sha256": digest(altered), "observation": actual},
    }


def checked(command, folder, log, *, env=None):
    with log.open("w") as output:
        result = subprocess.run(
            command,
            cwd=folder,
            stdout=output,
            stderr=subprocess.STDOUT,
            env=env,
            check=False,
        )
    if result.returncode:
        raise SystemExit(f"{command[0]} failed. See {log}")
    return log.read_text()


def at_pin(repo, pin):
    root = subprocess.check_output(
        ["git", "-C", repo, "rev-parse", "--show-toplevel"], text=True
    ).strip()
    if Path(root).resolve() != Path(repo).resolve():
        return False
    head = subprocess.check_output(
        ["git", "-C", repo, "rev-parse", "HEAD"], text=True
    ).strip()
    return head == pin and not subprocess.check_output(
        ["git", "-C", repo, "status", "--porcelain", "--untracked-files=no"], text=True
    )


def snapshot_executable(source, destination):
    shutil.copyfile(source, destination)
    destination.chmod(0o500)
    with destination.open("rb") as snapshot:
        return hashlib.file_digest(snapshot, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("solar", "replay", "solidity-lean", "output", "backend-cache"):
        parser.add_argument(
            f"--{name}", required=True, type=lambda path: Path(path).resolve()
        )
    parser.add_argument(
        "--fixture", choices=("Entry", "Routes", "AdapterRoutes"), action="append"
    )
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    upstream = args.solidity_lean
    if (
        not at_pin(upstream, SOURCE_PIN)
        or (upstream / "lean-toolchain").read_text().strip() != TOOLCHAIN
    ):
        parser.error("solidity-lean must be clean at the recorded Lean 4.35.0 pin")
    with tempfile.TemporaryDirectory(prefix="solar-tv-adapter-tools-") as tmp:
        directory = Path(tmp)
        suffix = ".exe" if os.name == "nt" else ""
        solar = directory / f"solar{suffix}"
        replay = directory / f"solar-tv-replay{suffix}"
        compiler_sha256 = snapshot_executable(args.solar, solar)
        replay_sha256 = snapshot_executable(args.replay, replay)
        args.solar = solar
        args.replay = replay
        check_adapters(args, compiler_sha256, replay_sha256)


def check_adapters(args, compiler_sha256, replay_sha256):
    upstream = args.solidity_lean
    os.environ["LEAN_NUM_THREADS"] = "1"
    os.environ["ELAN_TOOLCHAIN"] = TOOLCHAIN
    backend = stage_backend(args.backend_cache)
    checked(
        [
            "lake",
            "build",
            "+SolarTVBackend.EVMIR.State.SymbolicEntry",
            "+SolarTVBackend.EVMIR.State.ArtifactLayout",
            "+SolarTVBackend.EVMIR.SourceGraph",
        ],
        backend,
        args.output / "backend-build.log",
    )
    checked(
        [
            "lake",
            "build",
            "+SolarTV.MIR.Program",
            "+SolidCore.Refinement.Solar.AssembleSim",
        ],
        upstream,
        args.output / "upstream-build.log",
    )
    if not at_pin(upstream / ".lake/packages/EthLib", ETHLIB_PIN):
        raise SystemExit("EthLib must be clean at the recorded pin")
    local_path = subprocess.check_output(
        ["lake", "env", "printenv", "LEAN_PATH"], cwd=backend, text=True
    ).strip()
    proof_path = args.output / "proofs"
    common = proof_path / "BackendAdapter"
    common.mkdir(parents=True)

    def lean(file, root, search, *, axioms=None):
        env = {**os.environ, "LEAN_PATH": os.pathsep.join(str(path) for path in search)}
        output = checked(
            [
                "lake",
                "env",
                "lean",
                "-j1",
                "--tstack=65536",
                "--memory=4096",
                f"--root={root}",
                "-o",
                file.with_suffix(".olean"),
                file,
            ],
            upstream,
            file.with_suffix(".log"),
            env=env,
        )
        if axioms is not None:
            entry_proof.check_axioms(output.splitlines(), axioms)
        return output

    for name in ("Bytes", "Mir", "Eth"):
        file = common / f"{name}.lean"
        file.write_bytes((PROOFS / file.name).read_bytes())
        lean(file, proof_path, (proof_path, local_path))
    catalog = native.catalog(args.replay, TIMEOUT)
    for name in args.fixture or ("Entry", "Routes", "AdapterRoutes"):
        folder = args.output / name
        folder.mkdir()
        fixture = FIXTURES / f"{name}.sol"
        artifact, compiler = compile_fixture(
            args.solar, folder, fixture, optimization="gas"
        )
        image = bytes.fromhex(artifact["bin-runtime"])
        mir = captured_mir(folder, name)
        model = type_prune.export(mir, args.replay, TIMEOUT)
        source, tree, paths, _ = compile_proof(image, model, catalog, mir)
        file = folder / "SymbolicAbi.lean"
        file.write_text(renamed(source))
        lean(file, folder, (folder, local_path), axioms=1)
        steps, paths_source = adapter_source(image, tree)
        steps_file = folder / "ModelSteps.lean"
        steps_file.write_text(steps)
        search = (folder, proof_path, local_path)
        checks = lean(steps_file, folder, search, axioms=2)
        paths_file = folder / "ModelPaths.lean"
        paths_file.write_text(paths_source)
        checks += lean(paths_file, folder, search, axioms=2)
        binding = {}
        extra, suffix, count = "", "", 1
        if name == "AdapterRoutes":
            bound_file, binding = layout_binding(
                args, folder, fixture, name, artifact, mir, model, image, catalog
            )
            checks += lean(bound_file, folder, search, axioms=7)
            extra, suffix, count = (
                "import ArtifactBinding\n",
                SCOPE + HANDOFF + "\nend BackendAdapter\n",
                2,
            )
        adapter = folder / "ModelAdapters.lean"
        adapter.write_text("import ModelPaths\n" + extra + SCOPE + COMPOSITION + suffix)
        output = lean(adapter, folder, search, axioms=count)
        report = {
            "lean": TOOLCHAIN,
            "solidity_lean": SOURCE_PIN,
            "ethlib": ETHLIB_PIN,
            "compiler": compiler,
            "compiler_sha256": compiler_sha256,
            "replay_sha256": replay_sha256,
            "runtime_sha256": digest(image),
            "creation_sha256": digest(bytes.fromhex(artifact["bin"])),
            "source_sha256": digest(fixture.read_bytes()),
            "capture_neutral": True,
            "first_lowered_mir_sha256": digest(mir.encode()),
            "model_steps_sha256": digest(steps_file.read_bytes()),
            "model_paths_sha256": digest(paths_file.read_bytes()),
            "adapter_proof_sha256": digest(adapter.read_bytes()),
            "paths": len(paths),
            "axioms": (checks + output).splitlines(),
            **binding,
        }
        if name == "AdapterRoutes":
            report["rust_replay"] = replay_adapter(
                args, folder, name, mir, image, lean, search
            )
        (folder / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"{name}: checked both model adapters and full composition", flush=True)


if __name__ == "__main__":
    main()
