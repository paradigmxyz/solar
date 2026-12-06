"""Check the recursive spill save/restore protocol and its two MIR return edges."""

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
from validator.call_budget import decode_runtime
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.ContinuationLayout"
PLACEMENT = "SolarTV.EVMIR.Transforms.SymbolicPlacement"
FRAME = "SolarTV.EVMIR.State.StackFrame"
SELECTOR = bytes.fromhex("d28fd5c4")
RETURN_SLOT, VALUE_SLOT = 1824, 1216
SAVE, SAVED, RESUME, JUMP = 582, 590, 664, 683


def trace(image, catalog, *, save):
    """Propose symbolic states only. Lean checks each actual emitted opcode."""
    start, end = (SAVE, SAVED) if save else (RESUME, JUMP)
    pc = start
    stack = [] if save else ["result", "value", "ret"]
    memory = "memory"
    definitions = []
    steps = []
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    binders = "(env : World.Environment) (journal : Journal) (memory : List Byte) (ret value result : Word) (tail : List Word)"
    args = "env journal memory ret value result tail"
    requirements = """(align : memory.length % 32 = 0) (bound : memory.length ≤ memoryLimit)
    (active : 1856 ≤ memory.length) (height : tail.length ≤ 1018)"""
    requirements_args = "align bound active height"
    if save:
        requirements += f"\n    (savedRet : readWord memory {RETURN_SLOT} = ret) (savedValue : readWord memory {VALUE_SLOT} = value)"
        requirements_args += " savedRet savedValue"

    def frame(at):
        return f"atCut env {at} ([{', '.join(stack)}] ++ tail) {memory}"

    beginning = frame(start)
    while pc != end:
        at, before = pc, frame(pc)
        height = len(stack)
        opcode = image[pc]
        row = opcodes[opcode]
        price = row["forks"][FORK]["base_gas"]
        inputs, outputs = row["stack"]
        locals_ = []
        simp = []
        pc += 1
        if 0x60 <= opcode <= 0x7F:
            width = opcode - 0x5F
            immediate = int.from_bytes(image[pc : pc + width])
            pc += width
            stack.insert(0, str(immediate))
            locals_.append(
                f"  have imm : code.immediate {at} {width} = {immediate} := rfl"
            )
            simp.append("imm")
        elif 0x90 <= opcode <= 0x9F:
            index = opcode - 0x8F
            stack[0], stack[index] = stack[index], stack[0]
        elif opcode == 0x5B:
            pass
        elif opcode == 1:
            left, right, *stack = stack
            stack.insert(0, f"(Evm.add {left} {right})")
        elif opcode in (0x51, 0x52):
            address = int(stack.pop(0))
            assert address in (RETURN_SLOT, VALUE_SLOT)
            locals_.append(
                f"  have ⟨expanded, free⟩ := active_word {memory} {address} (by simpa using align) (by simpa using bound) (by simpa using (show {address} + 32 ≤ memory.length by omega))"
            )
            simp.extend(["withMemory", "expanded", "free", "Bind.bind", "Except.bind"])
            if opcode == 0x52:
                value = stack.pop(0)
                assert (address, value) in ((RETURN_SLOT, "ret"), (VALUE_SLOT, "value"))
                if address == VALUE_SLOT:
                    locals_.append("  simp only [firstWrite] at expanded free")
                memory = (
                    "(firstWrite memory ret)"
                    if address == RETURN_SLOT
                    else "(restored memory ret value)"
                )
                simp.extend(["firstWrite", "restored"])
            else:
                value = "ret" if address == RETURN_SLOT else "value"
                stack.insert(0, value)
                if save:
                    simp.append("savedRet" if address == RETURN_SLOT else "savedValue")
                else:
                    simp.append(
                        "restoredRet _ _ _ active"
                        if address == RETURN_SLOT
                        else "restoredValue _ _ _ active"
                    )
        else:
            raise ValueError(f"unexpected physical spill opcode {opcode:#x} at {at}")
        wanted = ", ".join(
            [
                "atCut",
                "imageSize",
                "fork",
                "schema",
                "instructionWithImage",
                "pureOp",
                "EVM.step",
                "next",
                "List.getElem?_cons_zero",
                "List.getElem?_cons_succ",
                "Nat.add_assoc",
                "inputFits",
                "outputFits",
                "sub",
                *simp,
            ]
        )
        definitions.append(f"""theorem step{at} {binders} {requirements} (balance : Nat) :
    instruction cfg journal {{({before}) with gas := balance}} =
      if balance < {price} then stepExhausted journal
      else .ok (.next journal {{({frame(pc)}) with gas := balance - {price}}}) := by
  have schema : available cfg {opcode} = ⟨true,{price},0,{inputs},{outputs}⟩ := by decide +kernel
  have inputFits : ¬tail.length + {height} < {inputs} := by omega
  have outputFits : ¬1024 < tail.length + {height - inputs + outputs} := by omega
  have sub : tail.length + {height} - {inputs} = tail.length + {height - inputs} := by omega
{chr(10).join(locals_)}
  refine CodeChunks.meteredStep _ _ _ code _ _ {opcode} {price} rfl rfl ?_ balance
  intro gas
  simp [{wanted}] <;> rfl
""")
        steps.append((at, price))

    name = "save" if save else "restore"
    cost = sum(price for _, price in steps)
    proof = "(.done _ _)"
    for at, price in reversed(steps):
        proof = f"(.step (charge := {price}) (step{at} {args} {requirements_args})\n    {proof})"
    definitions.append(f"""theorem {name} {binders} {requirements} :
    MeteredPrefix cfg journal ({beginning}) journal ({frame(end)}) {len(steps)} {cost} :=
  {proof}

#print axioms {name}
""")
    return "\n".join(definitions), (len(steps), cost)


LAYOUT = f"""
open SolarTV EvmRules Execution EVM.State EVM.SymbolicPlacement
set_option autoImplicit false
set_option Elab.async false
set_option maxHeartbeats 2000000
set_option maxRecDepth 4096
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false

def atCut (env : World.Environment) (pc : Nat) (stack : List Word) (memory : List Byte) : Frame :=
  ⟨env,image,pc,stack,memory,[],0⟩

def firstWrite (memory : List Byte) (ret : Word) : List Byte :=
  writeBytes memory {RETURN_SLOT} (wordBytes ret)

def restored (memory : List Byte) (ret value : Word) : List Byte :=
  writeBytes (firstWrite memory ret) {VALUE_SLOT} (wordBytes value)

@[simp] theorem firstLength (memory : List Byte) (ret : Word) :
    (firstWrite memory ret).length = memory.length := by simp [firstWrite]

@[simp] theorem restoredLength (memory : List Byte) (ret value : Word) :
    (restored memory ret value).length = memory.length := by simp [restored]

theorem restoredRet (memory : List Byte) (ret value : Word) (active : 1856 ≤ memory.length) :
    readWord (restored memory ret value) {RETURN_SLOT} = ret := by
  unfold restored
  rw [readWord_writeBytes_disjoint _ _ _ _ (by simp), firstWrite]
  exact readWord_writeWord _ _ _ active

theorem restoredValue (memory : List Byte) (ret value : Word) (active : 1856 ≤ memory.length) :
    readWord (restored memory ret value) {VALUE_SLOT} = value := by
  apply readWord_writeWord
  rw [firstLength]
  omega
"""


def mir_routes(model, catalog, paid_save, paid_restore, text):
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    bodies = ",\n".join(
        mir_state.function_body(body, opcodes) for body in model["functions"]
    )
    return f"""open EVM.ContinuationLayout

def mirFunctions : MIR.State.Functions := [{bodies}]
def mirEntry : Nat := {model["dispatch_entry"]}
{source_mir.binding(text, model, functions="mirFunctions", entry="mirEntry")}
def mirConfig (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}}, available := [], entry := false}}

def outerRoute : Route := ⟨560, {{function := 3, block := 2, next := 1, entered := true}}⟩
def innerRoute : Route := ⟨664, {{function := 2, block := 2, next := 2, entered := true}}⟩
def routes : List Route := [outerRoute,innerRoute]

theorem emittedCallKeys : code.get? 99 = some 0x61 ∧ code.get? 658 = some 0x61 ∧
    code.immediate 99 2 = 560 ∧ code.immediate 658 2 = 664 := by decide +kernel

theorem routeCoverage : covers code {JUMP} [⟨{JUMP},[some 560],none⟩,
    ⟨{JUMP},[some 664],none⟩] routes = true := by decide +kernel

theorem missingRoute : covers code {JUMP} [⟨{JUMP},[some 560],none⟩,
    ⟨{JUMP},[some 664],none⟩] [outerRoute] = false := by decide +kernel

theorem unexpectedRoute : (code.jumps 0).contains 684 = true ∧
    lookup routes 684 = none := by decide +kernel

theorem validRoute (ret : Word) (route : Route)
    (selected : lookup routes ret.toNat = some route) : validJump image ret = true := by
  have targets : ret.toNat = 560 ∨ ret.toNat = 664 := by
    have member := List.mem_of_find?_eq_some (show routes.find? (·.pc == ret.toNat) = _ from selected)
    have atPc := lookup_pc selected
    simp only [routes, List.mem_cons, List.mem_nil_iff, or_false] at member
    rcases member with rfl | rfl <;> simp_all [outerRoute, innerRoute]
  rw [show image = code.bytes from rfl, ← CodeChunks.jump_eq]
  rcases targets with zero | positive
  · rw [zero]; decide +kernel
  · rw [positive]; decide +kernel

/-- The middle path may enter the same compiled helper any number of times.
It may overwrite both slots. Its return stack must still carry the saved suffix. -/
theorem suspendAndResume (env : World.Environment) (journal childWorld : Journal)
    (memory childMemory : List Byte) (ret value result : Word) (suffix : List Word)
    (align : memory.length % 32 = 0) (bound : memory.length ≤ memoryLimit)
    (active : 1856 ≤ memory.length) (height : suffix.length ≤ 1018)
    (retSlot : readWord memory {RETURN_SLOT} = ret) (valueSlot : readWord memory {VALUE_SLOT} = value)
    (childAlign : childMemory.length % 32 = 0) (childBound : childMemory.length ≤ memoryLimit)
    (childActive : 1856 ≤ childMemory.length) (count price : Nat)
    (child : MeteredPrefix cfg journal (atCut env {SAVED} (value :: ret :: suffix) memory)
      childWorld (atCut env {RESUME} (result :: value :: ret :: suffix) childMemory) count price)
    (route : Route) (selected : lookup routes ret.toNat = some route) :
    MeteredPrefix cfg journal (atCut env {SAVE} suffix memory) childWorld
      (atCut env route.pc (Evm.add value result :: suffix) (restored childMemory ret value))
      ({paid_save[0]} + count + {paid_restore[0]} + 1) ({paid_save[1]} + price + {paid_restore[1]} + 8) ∧
    readWord (restored childMemory ret value) {RETURN_SLOT} = ret ∧
    readWord (restored childMemory ret value) {VALUE_SLOT} = value := by
  refine ⟨?_, restoredRet _ _ _ childActive, restoredValue _ _ _ childActive⟩
  have head := save env journal memory ret value result suffix align bound active height retSlot valueSlot
  have tail := restore env childWorld childMemory ret value result suffix childAlign childBound childActive height
  have jumpPath : MeteredPrefix cfg childWorld
    (atCut env {JUMP} (ret :: Evm.add value result :: suffix) (restored childMemory ret value)) childWorld
    (atCut env route.pc (Evm.add value result :: suffix) (restored childMemory ret value)) 1 8 := by
    refine .step (charge := 8) (fun gas => ?_) (.done _ _)
    have edge := jump cfg childWorld
      {{atCut env {JUMP} (ret :: Evm.add value result :: suffix) (restored childMemory ret value) with gas}}
      ret (Evm.add value result :: suffix) 8 0 (by decide +kernel) rfl rfl (by simp; omega)
      (validRoute ret route selected)
    simpa [atCut, lookup_pc selected] using edge
  exact ((head.append child).append tail).append jumpPath

#print axioms suspendAndResume
#print axioms emittedCallKeys
#print axioms missingRoute
#print axioms unexpectedRoute

def resultSlot (route : Route) : Nat := if route.pc = 560 then 37 else 56

def sourceCall (route : Route) : Option (Nat × Nat) := do
  let cursor := route.cursor
  let entry ← mirFunctions.find? (·.1 == cursor.function)
  let block ← entry.2.blocks[cursor.block]?
  let inst ← block.instructions[cursor.next - 1]?
  match inst.operation with
  | .call callee =>
    if cursor.entered && cursor.next != 0 && inst.ty.same (.word 256) then
      (callee, ·) <$> inst.result
    else none
  | _ => none

theorem sourceCallKeys : sourceCall outerRoute = some (2,resultSlot outerRoute) ∧
    sourceCall innerRoute = some (2,resultSlot innerRoute) := by decide +kernel

#print axioms sourceCallKeys

def caller (route : Route) (frame : MIR.State.Frame) : MIR.State.Continuation :=
  ⟨route.cursor,frame,some (resultSlot route),.word 256⟩

def returning (frame : MIR.State.Frame) (word : Word) (route : Route)
    (parent : MIR.State.Frame) (stack : List MIR.State.Continuation) : MIR.State.Machine :=
  ⟨{{function := 2, block := 2, next := 3, entered := true}}, caller route parent :: stack,
    {{frame with locals := [(57,.scalar ⟨256,word⟩)]}}⟩

def resumed (frame : MIR.State.Frame) (word : Word) (route : Route)
    (parent : MIR.State.Frame) (stack : List MIR.State.Continuation) : MIR.State.Machine :=
  ⟨route.cursor,stack,{{parent with
    world := frame.world
    memory := frame.memory
    returnData := frame.returnData
    creationIndex := frame.creationIndex
    builtinIndex := frame.builtinIndex
    messageGas := frame.messageGas
    locals := MIR.State.put parent.locals (resultSlot route) (.scalar ⟨256,word⟩)}}⟩

theorem mirReturn (env : World.Environment) (frame parent : MIR.State.Frame)
    (word : Word) (route : Route) (stack : List MIR.State.Continuation) :
    MIR.State.transition 1 (mirConfig env) mirFunctions (returning frame word route parent stack) =
      .ok (.next 0 (resumed frame word route parent stack)) := by
  simp [MIR.State.transition, returning, resumed, mirFunctions, MIR.State.function,
    MIR.State.required, MIR.State.readValue, MIR.State.Value.fits, MIR.State.typedWords,
    MIR.State.publishReturns, mirConfig, caller, MIR.State.assignValue, MIR.State.effect, MIR.State.next,
    MIR.State.ValueType.same, List.mapM, List.mapM.loop,
    Bind.bind, Except.bind, Pure.pure, Except.pure]

theorem mappedReturn (env : World.Environment) (journal : Journal) (memory : List Byte)
    (gas : Nat) (ret value result : Word) (suffix : List Word)
    (frame parent : MIR.State.Frame) (stack : List MIR.State.Continuation)
    (fits : suffix.length ≤ 1018) (route : Route)
    (selected : lookup routes ret.toNat = some route) :
    let physical := {{atCut env {JUMP} (ret :: Evm.add value result :: suffix) memory with gas}}
    let logical := returning frame (Evm.add value result) route parent stack
    if gas < 8 then instruction cfg journal physical = stepExhausted journal else
    ∃ next nextMir work,
      instruction cfg journal physical = .ok (.next journal next) ∧
      MIR.State.transition 1 (mirConfig env) mirFunctions logical = .ok (.next work nextMir) ∧
      next.pc = route.pc ∧ nextMir.cursor = route.cursor ∧
      next.stack = Evm.add value result :: suffix ∧
      nextMir.frame.locals = (resumed frame (Evm.add value result) route parent stack).frame.locals := by
  dsimp only
  exact corresponds cfg (mirConfig env) mirFunctions journal
    {{atCut env {JUMP} (ret :: Evm.add value result :: suffix) memory with gas}}
    (returning frame (Evm.add value result) route parent stack) ret
    (Evm.add value result :: suffix) 8 0 1 routes route selected (by decide +kernel) rfl rfl
    (by simp; omega) (validRoute ret route selected)
    (fun _ next nextMir => next.stack = Evm.add value result :: suffix ∧
      nextMir.frame.locals = (resumed frame (Evm.add value result) route parent stack).frame.locals)
    ⟨_, 0, mirReturn _ _ _ _ _ _, rfl, rfl, rfl⟩

#print axioms mappedReturn
"""


def computed_routes(catalog):
    image = bytes.fromhex("5f35565b60015f5260205ff35b60025f5260205ff3")
    return f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.IndexedEntry EVM.ContinuationLayout
set_option Elab.async false

{entry_proof.image_definitions(image)}
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
def roots : List Point := [⟨0,[],some ⟨[],some 0⟩⟩]
def cuts : List Nat := [2]
def points := (candidatesMerged code cfg true cuts roots).getD []
def routes : List Route := [⟨3,{{function := 0, block := 1}}⟩,⟨12,{{function := 0, block := 2}}⟩]

theorem covered : covers code 2 points routes = true := by decide +kernel
theorem noOmission : covers code 2 points (routes.take 1) = false := by decide +kernel
theorem closed : Closed code cfg true cuts roots points [] = true := by decide +kernel

theorem resolvesComputed (frame : Frame) (target : Word)
    (path : FramePrefix cfg (code.bytes ++ []) cuts roots frame) (atCut : frame.pc = 2)
    (stack : frame.stack[0]? = some target) (valid : validJump code.bytes target = true) :
    ∃ route, lookup routes target.toNat = some route := by
  refine resolves code cfg cuts roots points routes 2 closed covered ?_ frame path atCut target stack valid
  intro opcode jump
  simp [isJump] at jump
  rcases jump with rfl | rfl <;> decide +kernel

#print axioms resolvesComputed
#print axioms noOmission
"""


def helper_paths(image, catalog):
    definitions = {row["name"]: row for row in catalog["evmir"]}
    decoded = decode_runtime(image, definitions)

    def between(start, end):
        assert start in decoded and end in decoded
        return [pc for pc in decoded if start <= pc <= end]

    head = between(102, 182)
    return {
        "basePcs": head + between(183, 559),
        "callPcs": head + between(570, 663),
        "childEntryPcs": between(SAVED, 663),
        "restorePcs": between(RESUME, JUMP),
    }


def recursive_suffix(paths):
    pcs = "\n".join(f"def {name} : List Nat := {pcs}" for name, pcs in paths.items())
    return (
        pcs
        + """

namespace RecursiveSuffix
open StackFrame

theorem baseShape : endHeight cfg code basePcs 18 = some 1 := by decide +kernel
theorem callShape : endHeight cfg code callPcs 18 = some 20 := by decide +kernel
theorem resumeShape : endHeight cfg code restorePcs 3 = some 1 := by decide +kernel
theorem childEntryShape : endHeight cfg code childEntryPcs 0 = some 18 := by decide +kernel
theorem undersizedEntry : endHeight cfg code callPcs 17 = none := by decide +kernel

/-- A well-bracketed successful execution of the decoded helper. The paths
are sequences of actual interpreter steps and can carry arbitrary values. -/
inductive Helper : Frame → Frame → Prop where
  | base {before after} : Path cfg code basePcs before after → Helper before after
  | recursive {before entering child after} :
      Path cfg code callPcs before entering → Helper entering child →
      Path cfg code restorePcs child after → Helper before after

theorem suspendedSuffix {before after : Frame} (path : Helper before after) :
    after.stack.drop 1 = before.stack.drop 18 := by
  induction path with
  | base path => exact path.suffix 18 1 baseShape
  | @recursive before entering child after entered _ resumed ih =>
    rw [resumed.suffix 3 1 resumeShape]
    have childStack := congrArg (List.drop 2) ih
    rw [List.drop_drop, List.drop_drop] at childStack
    exact childStack.trans (entered.suffix 18 20 callShape)

theorem savedStack {saved childEntry returned : Frame} (value ret : Word) (tail : List Word)
    (slot : saved.stack = value :: ret :: tail)
    (entry : Path cfg code childEntryPcs saved childEntry)
    (inner : Helper childEntry returned) :
    ∃ result, returned.stack = result :: value :: ret :: tail := by
  have suffix := (suspendedSuffix inner).trans (entry.suffix 0 18 childEntryShape)
  simp only [List.drop_zero] at suffix
  rw [slot] at suffix
  cases stack : returned.stack with
  | nil => simp [stack] at suffix
  | cons result rest =>
    have saved : rest = value :: ret :: tail := by
      simpa only [stack, List.drop_succ_cons, List.drop_zero] using suffix
    exact ⟨result, congrArg (List.cons result) saved⟩

end RecursiveSuffix

#print axioms RecursiveSuffix.suspendedSuffix
#print axioms RecursiveSuffix.savedStack
#print axioms RecursiveSuffix.undersizedEntry
"""
    )


def replay(args, image, text, paths):
    rows = []
    inputs = [[depth, *range(1, 17)] for depth in (0, 1, 4, 12)]
    for words, initial in zip(
        inputs, fixtures(args.output, str(args.solar), SELECTOR, inputs), strict=True
    ):
        depth = words[0]
        raw = heap_entry.observe(image, initial, FORK, args.replay, TIMEOUT)
        mir_world = args.output / "mir-world.json"
        mir_world.write_text(
            json.dumps(
                {"version": 1, "calldata": "0x" + bytes(initial["calldata"]).hex()}
            )
        )
        mir = replay_mir(
            text, world.read(mir_world, str(args.solar), None, kind="mir"), args.replay
        )
        assert raw[0] == mir["outcome"] == "success" and raw[1] == mir["data"]
        outer = heap_entry.observe(image, initial, FORK, args.replay, TIMEOUT, pc=560)
        helper = outer["pcs"][outer["pcs"].index(102) :]
        assert (
            helper
            == paths["callPcs"] * depth + paths["basePcs"] + paths["restorePcs"] * depth
        )
        row = {"depth": depth, "data": raw[1], "helper_steps": len(helper)}
        if depth:
            saved = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=SAVED
            )
            assert list(map(int, saved["stack"][:2])) == [16, 560]
            restored = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=JUMP
            )
            assert restored["pcs"].count(SAVE) == depth
            assert (
                int.from_bytes(bytes(restored["memory"][VALUE_SLOT : VALUE_SLOT + 32]))
                == 16
            )
            row["saved"] = saved["stack"][:2]
            row["first_return_pc"] = int(restored["stack"][0])
            assert row["first_return_pc"] == (560 if depth == 1 else 664)
        rows.append(row)
    return rows


def replay_changed_return(args, image):
    # Replace only the entry's encoded continuation with the valid revert label.
    mutated = image[:100] + (684).to_bytes(2, "big") + image[102:]
    (initial,) = fixtures(args.output, str(args.solar), SELECTOR, [[0, *range(1, 17)]])
    raw = heap_entry.observe(mutated, initial, FORK, args.replay, TIMEOUT)
    assert raw[0] == "revert" and raw[1] == []
    return {"target": 684, "outcome": raw[0], "runtime_sha256": digest(mutated)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("solar", "replay", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    for name in ("solar", "replay", "output"):
        setattr(args, name, getattr(args, name).resolve())
    args.output.mkdir(parents=True)
    for module in (MODULE, PLACEMENT, FRAME):
        entry_proof.success(build_model(TIMEOUT, module), module)
    catalog = native.catalog(args.replay, TIMEOUT)
    contract, compiler = compile_fixture(
        str(args.solar), args.output, FIXTURES / "RecursiveSpill.sol"
    )
    image = bytes.fromhex(contract["bin-runtime"])
    text = captured_mir(args.output, "RecursiveSpill")
    model = type_prune.export(text, str(args.replay), TIMEOUT)
    header = (
        f"""import {MODULE}
import {PLACEMENT}
import {FRAME}
import SolarTV.EVMIR.State.MeteredPrefix
open SolarTV EvmRules Execution EVM.State
{entry_proof.image_definitions(image)}
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem fork : cfg.fork = .cancun := rfl
theorem imageSize : code.size = {len(image)} := rfl
"""
        + LAYOUT
    )
    save, paid_save = trace(image, catalog, save=True)
    restore, paid_restore = trace(image, catalog, save=False)
    paths = helper_paths(image, catalog)
    source = (
        header
        + save
        + restore
        + mir_routes(model, catalog, paid_save, paid_restore, text)
        + recursive_suffix(paths)
    )
    axioms = checked_module(args.output, "RecursivePlacement", source, 11, timeout=180)
    axioms += checked_module(args.output, "ComputedRoutes", computed_routes(catalog), 2)
    rows = replay(args, image, text, paths)
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "runtime_sha256": digest(image),
        "mir_sha256": digest(text.encode()),
        "proof_sha256": digest(source.encode()),
        "capture_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "axioms": axioms,
        "save_steps_gas": paid_save,
        "restore_steps_gas": paid_restore,
        "replays": rows,
        "changed_return": replay_changed_return(args, image),
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
