"""Check the emitted checked allocation with symbolic cursor and extent."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import TIMEOUT, digest, replay_mir
from check_frame_layout import FIXTURES, fixtures
from check_spill_join import checked_module
from check_spill_layout import FORK, captured_mir, compile_fixture
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.SymbolicPlacement"
SELECTOR = bytes.fromhex("172cfa4c")
START, CHECK, COPY, FINISH, PANIC = 98, 123, 130, 131, 189

HEADER = """open SolarTV EvmRules Execution EVM.State EVM.SymbolicPlacement
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 2000000
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false

def overflow (base size : Word) : Prop :=
  (base + size).toNat < base.toNat ∨ (base + size).toNat > 2^64 - 1

def fillCharge (memory : List Byte) (base size : Word) : Nat :=
  3 + 3 * ((size.toNat + 31) / 32) +
    memoryCharge (reservationMemory memory base size) base.toNat size.toNat

def atCut (env : World.Environment) (pc : Nat) (stack : List Word) (memory : List Byte) : Frame :=
  ⟨env, image, pc, stack, memory, [], 0⟩
"""


def placement_path(image, opcodes, *, rejected):
    pc = START
    stack = ["size", "length"]
    memory = "memory"
    steps = []
    declarations = []
    final = PANIC if rejected else FINISH
    parameters = "(env : World.Environment) (journal : Journal) (memory : List Byte) (base size length : Word)"
    arguments = "env journal memory base size length"
    guard = "overflow base size" if rejected else "¬overflow base size"
    fit = (
        ""
        if rejected
        else "(fit : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit)"
    )
    fit_arg = "" if rejected else "fit "

    def frame(at):
        return f"atCut env {at} [{', '.join(stack)}] {memory}"

    while pc != final:
        at, before = pc, frame(pc)
        opcode = image[pc]
        row = opcodes[opcode]
        info = row["forks"][FORK]
        inputs, outputs = row["stack"]
        charge = str(info["base_gas"])
        dynamic = info.get("dynamic_gas", 0)
        schema = f"⟨true,{charge},{dynamic},{inputs},{outputs}⟩"
        pc += 1
        simp = []
        local = []
        if 0x60 <= opcode <= 0x7F:
            width = opcode - 0x5F
            value = int.from_bytes(image[pc : pc + width])
            pc += width
            stack.insert(0, f"{value}#256")
            local.append(f"  have imm : code.immediate {at} {width} = {value} := rfl")
            simp.append("imm")
        elif 0x80 <= opcode <= 0x8F:
            stack.insert(0, stack[opcode - 0x80])
        elif 0x90 <= opcode <= 0x9F:
            depth = opcode - 0x8F
            stack[0], stack[depth] = stack[depth], stack[0]
        elif opcode == 0x50:
            stack.pop(0)
        elif opcode in (0x01, 0x10, 0x11, 0x17):
            operation = {0x01: "add", 0x10: "lt", 0x11: "gt", 0x17: "or"}[opcode]
            left, right, *rest = stack
            stack[:] = [f"(Evm.{operation} {left} {right})", *rest]
        elif opcode == 0x51:
            assert stack.pop(0) == "64#256"
            stack.insert(0, "base")
            simp.extend(
                [
                    "withMemory",
                    "active",
                    "cursor",
                    "noGrowth",
                    "Bind.bind",
                    "Except.bind",
                ]
            )
        elif opcode == 0x52:
            address, value, *stack = stack
            assert address == "64#256" and value == "(Evm.add base size)"
            memory = "(reservationMemory memory base size)"
            simp.extend(
                [
                    "withMemory",
                    "active",
                    "noGrowth",
                    "reservationMemory",
                    "Evm.add",
                    "Bind.bind",
                    "Except.bind",
                ]
            )
        elif opcode == 0x36:
            stack.insert(0, "(BitVec.ofNat 256 env.input.length)")
        elif opcode == 0x37:
            assert at == COPY
            address, source, count, *stack = stack
            assert (address, source, count) == (
                "base",
                "(BitVec.ofNat 256 env.input.length)",
                "size",
            )
            charge = "(fillCharge memory base size)"
            memory = "(clearedMemory memory base size)"
            simp.extend(
                [
                    "withMemory",
                    "fillCharge",
                    "lengthNat",
                    "clear_expands _ _ _ fit",
                    "read_past_end _ _ _ (Nat.le_refl _)",
                    "clearedMemory",
                    "requiredWords",
                    "memoryWords",
                    "reservationLength",
                    "Bind.bind",
                    "Except.bind",
                ]
            )
        elif opcode == 0x57:
            assert at == CHECK
            target, condition, *stack = stack
            cmp = "≠" if rejected else "="
            local.extend(
                [
                    f"  have branch : {condition} {cmp} 0#256 := by",
                    "    simpa only [Evm.add] using checkWord base size overflowed",
                ]
            )
            if rejected:
                pc = int(target.removesuffix("#256"))
                local.append(f"  have valid : {pc} ∈ code.jumps 0 := by decide +kernel")
                simp.append("valid")
            simp.append("branch")
        else:
            raise ValueError(f"unexpected allocation opcode {opcode:#x} at {at}")
        facts = ", ".join(
            [
                "atCut",
                "instructionWithImage",
                "pureOp",
                "schema",
                "imageSize",
                "fork",
                "EVM.step",
                "next",
                *simp,
            ]
        )
        declarations.append(f"""theorem step{at} {parameters} (balance : Nat)
    (active : expand memory 64 32 = .ok memory) (cursor : readWord memory 64 = base)
    (noGrowth : memoryCharge memory 64 32 = 0)
    (lengthNat : (BitVec.ofNat 256 env.input.length).toNat = env.input.length)
    {fit}
    (overflowed : {guard}) :
    instruction cfg journal {{({before}) with gas := balance}} =
      if balance < {charge} then stepExhausted journal
      else .ok (.next journal {{({frame(pc)}) with gas := balance - {charge}}}) := by
  have schema : available cfg {opcode} = {schema} := by decide +kernel
{chr(10).join(local)}
  refine CodeChunks.meteredStep _ _ _ code _ _ {opcode} {charge} rfl rfl ?_ balance
  intro gas
  simp [{facts}] <;> rfl
""")
        steps.append((at, charge))

    before = f"atCut env {START} [size,length] memory"
    proof = "(.done _ _)"
    cost = "0"
    for at, charge in reversed(steps):
        step = f"step{at} {arguments} gas active cursor noGrowth lengthNat {fit_arg}overflowed"
        proof = f"(.step (charge := {charge}) (fun gas => {step})\n    {proof})"
        cost = f"{charge} + ({cost})"
    suffix = "Panic" if rejected else "Allocated"
    declarations.append(f"""theorem path{suffix} {parameters}
    (aligned : memory.length % 32 = 0) (bounded : memory.length ≤ memoryLimit)
    (activeFmp : 96 ≤ memory.length) (cursor : readWord memory 64 = base)
    (lengthNat : (BitVec.ofNat 256 env.input.length).toNat = env.input.length)
    {fit}
    (overflowed : {guard}) :
    MeteredPrefix cfg journal ({before}) journal ({frame(final)})
      {len(steps)} ({cost}) := by
  have active := MIR.FreshHeap.active_slot memory bounded aligned activeFmp
  have noGrowth : memoryCharge memory 64 32 = 0 := by
    have enough : 3 ≤ memory.length / 32 := by omega
    simp [memoryCharge, requiredWords, memoryWords, Nat.max_eq_left enough]
  exact {proof}

theorem corresponds{suffix} {parameters} (mir : MIR.State.Frame)
    (sameMemory : mir.memory = memory)
    (valid : MIR.Universal.MemoryValid mir) (activeFmp : 96 ≤ memory.length)
    (cursor : readWord memory 64 = base)
    (lengthNat : (BitVec.ofNat 256 env.input.length).toNat = env.input.length)
    {fit} (overflowed : {guard}) :
    MeteredPrefix cfg journal ({before}) journal ({frame(final)})
      {len(steps)} ({cost}) ∧
    MIR.State.allocate mir size true true = {".ok (.reverted (.panic 0x41))" if rejected else ".ok (.returned (some base, {mir with memory := clearedMemory memory base size}))"} := by
  have ⟨bounded,aligned⟩ := valid
  rw [sameMemory] at bounded aligned
  refine ⟨path{suffix} {arguments} aligned bounded activeFmp cursor lengthNat {fit_arg}overflowed, ?_⟩
  have step := allocate mir base size valid (sameMemory.symm ▸ activeFmp)
    (sameMemory.symm ▸ cursor) (fun admitted => {"(admitted overflowed).elim" if rejected else "sameMemory.symm ▸ fit"})
  rw [sameMemory] at step
  unfold overflow at overflowed
  simpa only [overflowed, {"ite_true" if rejected else "ite_false"}] using step

#print axioms corresponds{suffix}
""")
    return "\n".join(declarations)


def run(args):
    args.output.mkdir(parents=True)
    catalog = native.catalog(args.replay, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), "symbolic placement model")
    path = FIXTURES / "SymbolicHeap.sol"
    contract, compiler = compile_fixture(str(args.solar), args.output, path)
    image = bytes.fromhex(contract["bin-runtime"])
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    text = captured_mir(args.output, "SymbolicHeap")
    model = type_prune.export(text, str(args.replay), TIMEOUT)
    (lower_alloc,) = (
        manifest.with_name("before.mir")
        for manifest in (args.output / "captures" / "captures").glob("*/regions.jsonl")
        if any(
            row["pass"] == "lower-alloc" and row["status"] == "captured"
            for row in map(json.loads, manifest.read_text().splitlines())
        )
    )
    before = lower_alloc.read_text()
    semantic = type_prune.export(before, str(args.replay), TIMEOUT)
    definitions = entry_proof.image_definitions(image)
    prefix = (
        f"""import {MODULE}
import SolarTV.EVMIR.State.MeteredPrefix
open SolarTV EvmRules Execution EVM.State
{definitions}
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem fork : cfg.fork = .cancun := rfl
theorem imageSize : code.size = {len(image)} := rfl
"""
        + HEADER
    )
    common = """
theorem reservationLength (memory : List Byte) (base size : Word) :
    (reservationMemory memory base size).length = memory.length := by simp [reservationMemory]
"""
    common += """
theorem rejectWord (base size : Word) :
    (Evm.or (Evm.gt (base + size) 18446744073709551615#256) (Evm.lt (base + size) base) = 0#256) ↔
      ¬overflow base size := by
  simp [Evm.gt, Evm.lt, BitVec.ult, Evm.or, overflow, and_comm]
"""
    paths = []
    for rejected in (False, True):
        name = "Rejected" if rejected else "Allocated"
        check_word = (
            "theorem checkWord (base size : Word) (overflowed : overflow base size) :\n"
            "    Evm.or (Evm.gt (base + size) 18446744073709551615#256) (Evm.lt (base + size) base) ≠ 0#256 :=\n"
            "  fun h => (rejectWord base size).mp h overflowed\n"
            if rejected
            else "theorem checkWord (base size : Word) (overflowed : ¬overflow base size) :\n"
            "    Evm.or (Evm.gt (base + size) 18446744073709551615#256) (Evm.lt (base + size) base) = 0#256 :=\n"
            "  (rejectWord base size).mpr overflowed\n"
        )
        source = (
            prefix
            + common
            + check_word
            + placement_path(image, opcodes, rejected=rejected)
        )
        if not rejected:
            source += (
                source_binding(semantic, catalog, before)
                + lowered_binding(model, catalog, text)
                + FOOTPRINT
            )
        paths.append(
            {
                "proof_sha256": digest(source.encode()),
                "axioms": checked_module(
                    args.output, name, source, 1 if rejected else 4
                ),
            }
        )
    replays = replay(args, image, text)
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "runtime_sha256": digest(image),
        "mir_sha256": digest(text.encode()),
        "before_lower_alloc_sha256": digest(before.encode()),
        "capture_neutral": True,
        "import_correspondence": [
            source_mir.evidence("semanticSource", entry=False),
            source_mir.evidence("loweredSource", entry=False),
        ],
        "paths": paths,
        "replays": replays,
    }
    print(args.output / "report.json")
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


def source_binding(model, catalog, text):
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    (body,) = (
        body for body in model["functions"] if body["return_buffer"] == "allocate"
    )
    ((block, index, inst),) = (
        (block, index, inst)
        for block, row in enumerate(body["blocks"])
        for index, inst in enumerate(row["instructions"])
        if inst["operation"]["kind"] == "allocate"
    )
    (size,) = inst["operation"]["args"]
    return f"""
def callerBody : Nat × MIR.State.Function := {mir_state.function_body(body, opcodes)}
{source_mir.binding(text, {**model, "functions": [body]}, functions="[callerBody]", entry=None, label="semanticSource", selected={"allocate"})}
def allocInst : MIR.State.Instruction := {mir_state.instruction(inst, opcodes)}

theorem importedAllocation : (callerBody.2.blocks[{block}]? >>= (·.instructions[{index}]?)) =
    some allocInst := rfl

theorem capturedAllocation (cfg : MIR.State.Config) (mir : MIR.State.Frame) (size : Word)
    (live : (mir.locals.find? (·.1 == {size["index"]})).map Prod.snd = some (.scalar ⟨256,size⟩)) :
    MIR.State.instruction cfg mir allocInst =
      (do
        match ← MIR.State.allocate mir size true true with
        | .returned (word,after) => MIR.State.assign after (some {inst["result"]}) ({mir_state.value_type(inst["type"])}) word
        | .reverted data => pure (.reverted data)
        | .invalid => pure .invalid) := by
  simp [allocInst, MIR.State.instruction, MIR.State.read, MIR.State.readValue,
    MIR.State.required, MIR.State.Value.fits, MIR.State.Value.word, live,
    MIR.State.operation, List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl

#print axioms capturedAllocation
"""


def lowered_binding(model, catalog, text):
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    (body,) = (
        body for body in model["functions"] if body["return_buffer"] == "allocate"
    )
    ((block, index, inst),) = (
        (block, index, inst)
        for block, row in enumerate(body["blocks"])
        for index, inst in enumerate(row["instructions"])
        if inst["operation"].get("name") == "calldatacopy"
    )
    base, source, size = [arg["index"] for arg in inst["operation"]["args"]]
    return f"""
def loweredBody : Nat × MIR.State.Function := {mir_state.function_body(body, opcodes)}
{source_mir.binding(text, {**model, "functions": [body]}, functions="[loweredBody]", entry=None, label="loweredSource", selected={"allocate"})}
def clearInst : MIR.State.Instruction := {mir_state.instruction(inst, opcodes)}

theorem importedClear : (loweredBody.2.blocks[{block}]? >>= (·.instructions[{index}]?)) =
    some clearInst := rfl

theorem capturedClear (cfg : MIR.State.Config) (mir : MIR.State.Frame)
    (memory : List Byte) (base size : Word) (available : 0x37 ∈ cfg.available)
    (reserved : mir.memory = reservationMemory memory base size)
    (atBase : (mir.locals.find? (·.1 == {base})).map Prod.snd = some (.scalar ⟨256,base⟩))
    (atSource : (mir.locals.find? (·.1 == {source})).map Prod.snd =
      some (.scalar ⟨256,BitVec.ofNat 256 cfg.environment.input.length⟩))
    (atSize : (mir.locals.find? (·.1 == {size})).map Prod.snd = some (.scalar ⟨256,size⟩))
    (fits : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit)
    (calldataSize : (BitVec.ofNat 256 cfg.environment.input.length).toNat = cfg.environment.input.length) :
    MIR.State.instruction cfg mir clearInst =
      MIR.State.effect {{mir with memory := clearedMemory memory base size}} := by
  have done := lowered_clear cfg mir memory base size reserved fits calldataSize
  simp [clearInst, MIR.State.instruction, MIR.State.read, MIR.State.readValue,
    MIR.State.required, MIR.State.Value.fits, MIR.State.Value.word, atBase, atSource, atSize, available,
    MIR.State.operation, List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure,
    done, MIR.State.effect, MIR.State.assign]

#print axioms capturedClear
"""


FOOTPRINT = """
theorem symbolicClear (memory : List Byte) (base size left middle right : Word)
    (live : KnownSpills.matches [(0,left),(160,middle),(512,right)] (reservationMemory memory base size))
    (fits : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit)
    (low : 128 ≤ base.toNat) (high : base.toNat + size.toNat ≤ 416) :
    KnownSpills.matches [(0,left),(512,right)] (clearedMemory memory base size) := by
  have preserved := clear_retains [(0,left),(160,middle),(512,right)] ⟨128,416⟩ memory base size
    live fits (Or.inr ⟨low,high⟩)
  simpa [retain, WriteWindow.disjoint] using preserved

#print axioms symbolicClear
"""


def replay(args, image, text):
    rows = []
    samples = [(0, 0), (32, 1), (64, 33), (128, 97), (0, 1 << 64)]
    for (extra, length), initial in zip(
        samples, fixtures(args.output, str(args.solar), SELECTOR, samples), strict=True
    ):
        setup = heap_entry.observe(image, initial, FORK, args.replay, TIMEOUT, pc=29)
        raw = heap_entry.observe(image, initial, FORK, args.replay, TIMEOUT)
        mir_world = args.output / "mir-world.json"
        mir_world.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + bytes(initial["calldata"]).hex(),
                    "mir_layout": {
                        "functions": {
                            "allocate": {
                                "heap_floor": int.from_bytes(
                                    bytes(setup["memory"][64:96])
                                )
                            }
                        }
                    },
                    "memory": {
                        "data": "0x" + bytes(setup["memory"]).hex(),
                        "size": len(setup["memory"]),
                    },
                }
            )
        )
        mir = replay_mir(
            text, world.read(mir_world, str(args.solar), None, kind="mir"), args.replay
        )
        assert raw[0] == mir["outcome"] and raw[1] == mir["data"]
        row = {"extra": extra, "length": length, "raw_outcome": raw[0], "data": raw[1]}
        if raw[0] == "success":
            cut = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=FINISH
            )
            base = 128 + extra
            extent = 32 + 32 * ((length + 31) // 32)
            assert int(cut["stack"][0]) == base
            assert int.from_bytes(bytes(cut["memory"][64:96])) == base + extent
            assert cut["memory"][base : base + extent] == [0] * extent
            budget = initial["gas"] - cut["gas"]
            exact = heap_entry.observe(
                image, {**initial, "gas": budget}, FORK, args.replay, TIMEOUT, pc=FINISH
            )
            short = heap_entry.observe(
                image, {**initial, "gas": budget - 1}, FORK, args.replay, TIMEOUT
            )
            assert exact["gas"] == 0 and short[0] == "out-of-gas"
            row["allocation"] = {"base": base, "size": extent, "gas_to_resume": budget}
        else:
            heap_entry.observe(image, initial, FORK, args.replay, TIMEOUT, pc=PANIC)
            assert bytes(raw[1]).hex() == "4e487b71" + "00" * 31 + "41"
        rows.append(row)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("solar", "replay", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    for name in ("solar", "replay", "output"):
        setattr(args, name, getattr(args, name).resolve())
    run(args)


if __name__ == "__main__":
    main()
