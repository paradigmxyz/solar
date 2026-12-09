"""Check the recursive spill save/restore protocol and its two MIR return edges."""

import argparse
import json
from dataclasses import asdict, dataclass
from itertools import pairwise
from pathlib import Path

import check_backend_entry as backend
from check_abi_bytecode import TIMEOUT, digest, replay_mir
from check_frame_layout import FIXTURES, fixtures
from check_recursive_shape import (
    MirCall,
    infer_unit_rank,
    rank_source,
    recursive_sites,
    unique,
)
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
INTERNAL_CALL = "SolarTV.EVMIR.Transforms.InternalCallLayout"


@dataclass(frozen=True)
class Layout:
    helper: int
    branch: int
    outer_key: int
    outer_width: int
    outer_return: int
    recursive_entry: int
    save: int
    saved: int
    inner_key: int
    inner_return: int
    jump: int
    return_slot: int
    value_slot: int
    rejected: int

    @property
    def extent(self):
        return max(self.return_slot, self.value_slot) + 32


@dataclass(frozen=True)
class MirLayout:
    selector: int
    outer: MirCall
    recursive: MirCall
    argc: int
    return_position: int
    return_value: int


def discover_layout(image, catalog):
    """Propose the continuation and spill cuts from decoded bytecode."""
    decoded = decode_runtime(image, {row["name"]: row for row in catalog["evmir"]})
    pcs = list(decoded)
    previous = {after: before for before, after in pairwise(pcs)}
    following = dict(pairwise(pcs))
    restore = (
        "jumpdest",
        "swap2",
        "push",
        "mstore",
        "push",
        "mstore",
        "push",
        "mload",
        "add",
        "push",
        "mload",
        "jump",
    )

    def shape(points):
        return tuple(
            "push" if decoded[pc][1] is not None else decoded[pc][0] for pc in points
        )

    def pushed(pc):
        return decoded[pc][1]

    for_restore = (
        pcs[pos : pos + len(restore)]
        for pos in range(3, len(pcs))
        if shape(pcs[pos : pos + len(restore)]) == restore
    )
    candidates = []
    for points in for_restore:
        inner, *_, jump = points
        call = previous[inner]
        callee_key = previous[call]
        inner_key = previous[callee_key]
        helper = pushed(callee_key)
        if decoded[call][0] != "jump" or pushed(inner_key) != inner:
            continue
        if helper not in previous or decoded[helper][0] != "jumpdest":
            continue
        outer_key = previous[helper]
        if decoded[outer_key][0] == "jump":
            outer_callee = previous[outer_key]
            if pushed(outer_callee) != helper:
                continue
            outer_key = previous[outer_callee]
        outer = pushed(outer_key)
        rejected = following.get(jump)
        if outer not in decoded or not helper < outer < inner_key:
            continue
        if (
            decoded[outer][0] != "jumpdest"
            or decoded.get(rejected, (None,))[0] != "jumpdest"
        ):
            continue
        ret_slot, value_slot = pushed(points[2]), pushed(points[4])
        if (pushed(points[6]), pushed(points[9])) != (value_slot, ret_slot):
            continue
        if abs(ret_slot - value_slot) < 32:
            continue
        gates = [
            (pc, pushed(previous[pc]))
            for pc in pcs
            if helper < pc < outer and decoded[pc][0] == "jumpi"
        ]
        if len(gates) != 1:
            continue
        branch, nested = gates[0]
        if (
            nested not in decoded
            or not outer < nested < inner_key
            or decoded[nested][0] != "jumpdest"
        ):
            continue
        saves = []
        for i, pc in enumerate(pcs):
            window = pcs[i : i + 4]
            if (
                nested < pc < inner_key
                and shape(window) == ("push", "mload", "push", "mload")
                and (pushed(pc), pushed(window[2])) == (ret_slot, value_slot)
            ):
                saves.append((pc, following[window[3]]))
        if len(saves) == 1:
            save, saved = saves[0]
            candidates.append(
                Layout(
                    helper,
                    branch,
                    outer_key,
                    following[outer_key] - outer_key - 1,
                    outer,
                    nested,
                    save,
                    saved,
                    inner_key,
                    inner,
                    jump,
                    ret_slot,
                    value_slot,
                    rejected,
                )
            )
    return unique(candidates, "could not isolate a recursive spill save and restore")


def discover_mir(model):
    functions = {body["id"]: body for body in model["functions"]}
    outer, recursive = recursive_sites(model)
    helper = recursive.function
    block = functions[helper]["blocks"][recursive.block]
    terminal = block["terminator"]
    entry_proof.require(
        terminal["kind"] == "return"
        and len(terminal["args"]) == 1
        and terminal["args"][0]["kind"] == "local",
        "unsupported recursive MIR return",
    )
    dispatch = functions[model["dispatch_entry"]]["blocks"]
    selector = unique(
        (
            int(key["value"])
            for region in dispatch
            if region["terminator"]["kind"] == "switch"
            for key, target in region["terminator"]["cases"]
            if dispatch[target]["terminator"].get("function") == outer.function
        ),
        "could not associate a selector with the outer MIR call",
    )
    return MirLayout(
        selector,
        outer,
        recursive,
        len(functions[helper]["params"]),
        len(block["instructions"]),
        terminal["args"][0]["index"],
    )


def trace(image, catalog, layout, *, save):
    """Propose symbolic states only. Lean checks each actual emitted opcode."""
    start, end = (
        (layout.save, layout.saved) if save else (layout.inner_return, layout.jump)
    )
    pc = start
    stack = [] if save else ["result", "value", "ret"]
    memory = "memory"
    definitions = []
    steps = []
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    binders = "(env : World.Environment) (journal : Journal) (memory : List Byte) (ret value result : Word) (tail : List Word)"
    args = "env journal memory ret value result tail"
    requirements = f"""(align : memory.length % 32 = 0) (bound : memory.length ≤ memoryLimit)
    (active : {layout.extent} ≤ memory.length) (height : tail.length ≤ 1018)"""
    requirements_args = "align bound active height"
    if save:
        requirements += f"\n    (savedRet : readWord memory {layout.return_slot} = ret) (savedValue : readWord memory {layout.value_slot} = value)"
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
            assert address in (layout.return_slot, layout.value_slot)
            locals_.append(
                f"  have ⟨expanded, free⟩ := active_word {memory} {address} (by simpa using align) (by simpa using bound) (by simpa using (show {address} + 32 ≤ memory.length by omega))"
            )
            simp.extend(["withMemory", "expanded", "free", "Bind.bind", "Except.bind"])
            if opcode == 0x52:
                value = stack.pop(0)
                assert (address, value) in (
                    (layout.return_slot, "ret"),
                    (layout.value_slot, "value"),
                )
                if address == layout.value_slot:
                    locals_.append("  simp only [firstWrite] at expanded free")
                memory = (
                    "(firstWrite memory ret)"
                    if address == layout.return_slot
                    else "(restored memory ret value)"
                )
                simp.extend(["firstWrite", "restored"])
            else:
                value = "ret" if address == layout.return_slot else "value"
                stack.insert(0, value)
                if save:
                    simp.append(
                        "savedRet" if address == layout.return_slot else "savedValue"
                    )
                else:
                    simp.append(
                        "restoredRet _ _ _ active"
                        if address == layout.return_slot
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


def layout_source(layout):
    return f"""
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
  writeBytes memory {layout.return_slot} (wordBytes ret)

def restored (memory : List Byte) (ret value : Word) : List Byte :=
  writeBytes (firstWrite memory ret) {layout.value_slot} (wordBytes value)

@[simp] theorem firstLength (memory : List Byte) (ret : Word) :
    (firstWrite memory ret).length = memory.length := by simp [firstWrite]

@[simp] theorem restoredLength (memory : List Byte) (ret value : Word) :
    (restored memory ret value).length = memory.length := by simp [restored]

theorem restoredRet (memory : List Byte) (ret value : Word) (active : {layout.extent} ≤ memory.length) :
    readWord (restored memory ret value) {layout.return_slot} = ret := by
  unfold restored
  rw [readWord_writeBytes_disjoint _ _ _ _ (by simp), firstWrite]
  exact readWord_writeWord _ _ _ active

theorem restoredValue (memory : List Byte) (ret value : Word) (active : {layout.extent} ≤ memory.length) :
    readWord (restored memory ret value) {layout.value_slot} = value := by
  apply readWord_writeWord
  rw [firstLength]
  omega
"""


def mir_routes(model, catalog, layout, logical, paid_save, paid_restore, text):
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

def outerRoute : Route := ⟨{layout.outer_return}, {logical.outer.resumed()}⟩
def innerRoute : Route := ⟨{layout.inner_return}, {logical.recursive.resumed()}⟩
def routes : List Route := [outerRoute,innerRoute]

theorem emittedCallKeys :
    ((code.immediate {layout.outer_key} {layout.outer_width}) : Word).toNat = {layout.outer_return} ∧
    EVM.InternalCallLayout.CallDiscovery.callAt code {layout.inner_key} =
      some ⟨{layout.inner_key},{layout.helper},{layout.inner_return}⟩ := by decide +kernel

theorem routeCoverage : covers code {layout.jump} [⟨{layout.jump},[some {layout.outer_return}],none⟩,
    ⟨{layout.jump},[some {layout.inner_return}],none⟩] routes = true := by decide +kernel

theorem missingRoute : covers code {layout.jump} [⟨{layout.jump},[some {layout.outer_return}],none⟩,
    ⟨{layout.jump},[some {layout.inner_return}],none⟩] [outerRoute] = false := by decide +kernel

theorem unexpectedRoute : (code.jumps 0).contains {layout.rejected} = true ∧
    lookup routes {layout.rejected} = none := by decide +kernel

theorem validRoute (ret : Word) (route : Route)
    (selected : lookup routes ret.toNat = some route) : validJump image ret = true := by
  have targets : ret.toNat = {layout.outer_return} ∨ ret.toNat = {layout.inner_return} := by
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
    (active : {layout.extent} ≤ memory.length) (height : suffix.length ≤ 1018)
    (retSlot : readWord memory {layout.return_slot} = ret) (valueSlot : readWord memory {layout.value_slot} = value)
    (childAlign : childMemory.length % 32 = 0) (childBound : childMemory.length ≤ memoryLimit)
    (childActive : {layout.extent} ≤ childMemory.length) (count price : Nat)
    (child : MeteredPrefix cfg journal (atCut env {layout.saved} (value :: ret :: suffix) memory)
      childWorld (atCut env {layout.inner_return} (result :: value :: ret :: suffix) childMemory) count price)
    (route : Route) (selected : lookup routes ret.toNat = some route) :
    MeteredPrefix cfg journal (atCut env {layout.save} suffix memory) childWorld
      (atCut env route.pc (Evm.add value result :: suffix) (restored childMemory ret value))
      ({paid_save[0]} + count + {paid_restore[0]} + 1) ({paid_save[1]} + price + {paid_restore[1]} + 8) ∧
    readWord (restored childMemory ret value) {layout.return_slot} = ret ∧
    readWord (restored childMemory ret value) {layout.value_slot} = value := by
  refine ⟨?_, restoredRet _ _ _ childActive, restoredValue _ _ _ childActive⟩
  have head := save env journal memory ret value result suffix align bound active height retSlot valueSlot
  have tail := restore env childWorld childMemory ret value result suffix childAlign childBound childActive height
  have jumpPath : MeteredPrefix cfg childWorld
    (atCut env {layout.jump} (ret :: Evm.add value result :: suffix) (restored childMemory ret value)) childWorld
    (atCut env route.pc (Evm.add value result :: suffix) (restored childMemory ret value)) 1 8 := by
    refine .step (charge := 8) (fun gas => ?_) (.done _ _)
    have edge := jump cfg childWorld
      {{atCut env {layout.jump} (ret :: Evm.add value result :: suffix) (restored childMemory ret value) with gas}}
      ret (Evm.add value result :: suffix) 8 0 (by decide +kernel) rfl rfl (by simp; omega)
      (validRoute ret route selected)
    simpa [atCut, lookup_pc selected] using edge
  exact ((head.append child).append tail).append jumpPath

#print axioms suspendAndResume
#print axioms emittedCallKeys
#print axioms missingRoute
#print axioms unexpectedRoute

def resultSlot (route : Route) : Nat := if route.pc = {layout.outer_return} then {logical.outer.result} else {logical.recursive.result}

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

theorem sourceCallKeys : sourceCall outerRoute = some ({logical.recursive.function},resultSlot outerRoute) ∧
    sourceCall innerRoute = some ({logical.recursive.function},resultSlot innerRoute) := by decide +kernel

#print axioms sourceCallKeys

def caller (route : Route) (frame : MIR.State.Frame) : MIR.State.Continuation :=
  ⟨route.cursor,frame,some (resultSlot route),.word 256⟩

def returning (frame : MIR.State.Frame) (word : Word) (route : Route)
    (parent : MIR.State.Frame) (stack : List MIR.State.Continuation) : MIR.State.Machine :=
  ⟨{{function := {logical.recursive.function}, block := {logical.recursive.block}, next := {logical.return_position}, entered := true}}, caller route parent :: stack,
    {{frame with locals := [({logical.return_value},.scalar ⟨256,word⟩)]}}⟩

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
    let physical := {{atCut env {layout.jump} (ret :: Evm.add value result :: suffix) memory with gas}}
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
    {{atCut env {layout.jump} (ret :: Evm.add value result :: suffix) memory with gas}}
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


def helper_paths(image, catalog, layout):
    definitions = {row["name"]: row for row in catalog["evmir"]}
    decoded = decode_runtime(image, definitions)

    def between(start, end):
        assert start in decoded and end in decoded
        return [pc for pc in decoded if start <= pc < end]

    base_start = layout.branch + 1
    head = between(layout.helper, base_start)
    return {
        "basePcs": head + between(base_start, layout.outer_return),
        "callPcs": head + between(layout.recursive_entry, layout.inner_return),
        "childEntryPcs": between(layout.saved, layout.inner_return),
        "restorePcs": between(layout.inner_return, layout.jump + 1),
    }


def recursive_suffix(paths, argc):
    pcs = "\n".join(f"def {name} : List Nat := {pcs}" for name, pcs in paths.items())
    return (
        pcs
        + """

namespace RecursiveSuffix
open StackFrame
open EVM.InternalCallLayout

theorem baseShape : endHeight cfg code basePcs @ENTRY@ = some 1 := by decide +kernel
theorem callShape : endHeight cfg code callPcs @ENTRY@ = some @SAVED@ := by decide +kernel
theorem resumeShape : endHeight cfg code restorePcs 3 = some 1 := by decide +kernel
theorem childEntryShape : endHeight cfg code childEntryPcs 0 = some @ENTRY@ := by decide +kernel
theorem undersizedEntry : endHeight cfg code callPcs @ARGC@ = none := by decide +kernel

/-- A well-bracketed successful execution of the decoded helper. The paths
are sequences of actual interpreter steps and can carry arbitrary values. -/
inductive Helper : Frame → Frame → Prop where
  | base {before after} : Path cfg code basePcs before after → Helper before after
  | recursive {before entering child after} :
      Path cfg code callPcs before entering → Helper entering child →
      Path cfg code restorePcs child after → Helper before after

theorem checkedNesting {before after : Frame} (path : Helper before after) :
    Balanced cfg code @ENTRY@ 1 before after := by
  induction path with
  | base path => exact .leaf path baseShape
  | recursive entered _ resumed ih => exact .nested (saved := 2) entered callShape ih resumed resumeShape

theorem suspendedSuffix {before after : Frame} (path : Helper before after) :
    after.stack.drop 1 = before.stack.drop @ENTRY@ :=
  (checkedNesting path).suffix

theorem savedStack {saved childEntry returned : Frame} (value ret : Word) (tail : List Word)
    (slot : saved.stack = value :: ret :: tail)
    (entry : Path cfg code childEntryPcs saved childEntry)
    (inner : Helper childEntry returned) :
    ∃ result, returned.stack = result :: value :: ret :: tail := by
  have suffix := (suspendedSuffix inner).trans (entry.suffix 0 @ENTRY@ childEntryShape)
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
""".replace("@ENTRY@", str(argc + 1))
        .replace("@SAVED@", str(argc + 3))
        .replace("@ARGC@", str(argc))
    )


def replay(args, image, text, paths, layout, logical):
    rows = []
    inputs = [[depth, *range(1, logical.argc)] for depth in (0, 1, 4, 12)]
    for words, initial in zip(
        inputs,
        fixtures(
            args.output, str(args.solar), logical.selector.to_bytes(4, "big"), inputs
        ),
        strict=True,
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
        outer = heap_entry.observe(
            image, initial, FORK, args.replay, TIMEOUT, pc=layout.outer_return
        )
        helper = outer["pcs"][outer["pcs"].index(layout.helper) :]
        assert (
            helper
            == paths["callPcs"] * depth + paths["basePcs"] + paths["restorePcs"] * depth
        )
        row = {"depth": depth, "data": raw[1], "helper_steps": len(helper)}
        if depth:
            saved = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=layout.saved
            )
            assert list(map(int, saved["stack"][:2])) == [
                words[-1],
                layout.outer_return,
            ]
            restored = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=layout.jump
            )
            assert restored["pcs"].count(layout.save) == depth
            assert (
                int.from_bytes(
                    bytes(
                        restored["memory"][layout.value_slot : layout.value_slot + 32]
                    )
                )
                == words[-1]
            )
            row["saved"] = saved["stack"][:2]
            row["first_return_pc"] = int(restored["stack"][0])
            assert row["first_return_pc"] == (
                layout.outer_return if depth == 1 else layout.inner_return
            )
        rows.append(row)
    return rows


def checked_changed_return(args, image, layout, fixture, text, model, catalog, proof):
    # Replace only the entry's encoded continuation with the valid revert label.
    target = layout.rejected
    start = layout.outer_key + 1
    mutated = (
        image[:start]
        + target.to_bytes(layout.outer_width, "big")
        + image[start + layout.outer_width :]
    )
    raw = heap_entry.observe(mutated, fixture, FORK, args.replay, TIMEOUT)
    assert raw[0] == "revert" and raw[1] == []
    axioms = checked_module(
        args.output,
        "ChangedOuterContinuation",
        f"""import RecursivePlacement
open SolarTV EvmRules Execution EVM.State
namespace ChangedOuterContinuation
{entry_proof.image_definitions(mutated)}
theorem rejectsContinuation : code.immediate {layout.outer_key} {layout.outer_width} = {target} ∧
    EVM.ContinuationLayout.lookup routes {target} = none := by decide +kernel
#print axioms rejectsContinuation
end ChangedOuterContinuation
""",
        1,
    )
    negative = args.output / "changed-abi-entry"
    negative.mkdir()
    proposal = backend.propose(
        negative,
        backend.bindings(model, catalog, mutated, text) + backend.setup(fixture),
    )
    mismatch = "MIR completion, data or journal differs from bytecode"
    entry_proof.require(
        proposal.returncode != 0 and mismatch in proposal.stdout + proposal.stderr,
        "changed return did not fail ABI certification with an outcome mismatch",
    )
    # ExactPath logs transitions at reads, writes and jumps. A PUSH can
    # precede all of them in its segment, so compare the next stack as well.
    segment = next(
        (
            index
            for index, row in enumerate(proof["segments"])
            if row["next"] and row["next"]["pc"] > layout.outer_key
        ),
        None,
    )
    entry_proof.require(
        segment is not None, "ABI path never passes the outer return key"
    )
    axioms += checked_module(
        args.output / "abi-entry",
        "ChangedABICut",
        f"""import Certificate
open SolarTV EvmRules Execution EVM.State BackendEntry
namespace ChangedABICut
def changed : List Byte := {list(mutated)}
def stackAndCuts (segment : ExactPath.Segment) : Option (List Word) × List ExactPath.Cut :=
  ((match segment.endpoint with
    | .resume _ frame => some frame.stack
    | .halt _ => none), segment.cuts)
theorem rejectsOriginalCut :
    (ExactPath.walk cfg {backend.SEGMENT_STEPS} journal
      {{frame{segment} with code := changed}}).map stackAndCuts ≠
    some (stackAndCuts segment{segment}) := by decide +kernel
#print axioms rejectsOriginalCut
end ChangedABICut
""",
        1,
        memory=4096,
    )
    return {
        "depth": 2,
        "target": target,
        "outcome": raw[0],
        "runtime_sha256": digest(mutated),
        "rejected_abi_segment": segment,
        "rejection": mismatch,
        "axioms": axioms,
    }


def checked_spill_cuts(directory, proof, physical, words):
    segments = " ++ ".join(f"segment{i}.cuts" for i in range(len(proof["segments"])))
    value = words[-1]
    decreasing = list(range(words[0], -1, -1))
    activations = [
        [
            physical.outer_return if index == 0 else physical.inner_return,
            depth,
            *words[1:],
        ]
        for index, depth in enumerate(decreasing)
    ]
    return checked_module(
        directory,
        "SpilledABI",
        f"""import Certificate
open SolarTV EvmRules Execution EVM.State BackendEntry BudgetedPath

namespace SpilledABI

def cuts : List ExactPath.Cut := {segments}

def savedWords : List (Word × Option Word) :=
  (cuts.filter (fun cut => cut.opcode == 0x51 && decide ({physical.save} ≤ cut.pc ∧ cut.pc < {physical.saved}))).map
    (fun cut => (cut.beforeStack.headD 0, cut.memoryWord))

def restoredWords : List (Word × Option Word) :=
  (cuts.filter (fun cut => cut.opcode == 0x52 && decide ({physical.inner_return} ≤ cut.pc ∧ cut.pc < {physical.jump}))).map
    (fun cut => (cut.beforeStack.headD 0, cut.memoryWord))

def computedTargets : List (Word × Nat) :=
  (cuts.filter (fun cut => cut.pc == {physical.jump} && cut.opcode == 0x56)).map
    (fun cut => (cut.beforeStack.headD 0, cut.next))

def rankWords : List Word :=
  (cuts.filter (fun cut => cut.pc == {physical.branch} && cut.opcode == 0x57)).map
    (fun cut => cut.beforeStack[1]?.getD 0)

def entryWords : List (List Word) :=
  (cuts.filter (fun cut => cut.opcode == 0x52 && cut.beforeStack.head? == some {physical.return_slot} &&
    decide ({physical.helper} ≤ cut.pc ∧ cut.pc < {physical.branch}))).map
    (fun cut => (cut.beforeStack.drop 1).take {len(words) + 1})

abbrev Saved := savedWords = [({physical.return_slot},some {physical.outer_return}),({physical.value_slot},some {value}),
  ({physical.return_slot},some {physical.inner_return}),({physical.value_slot},some {value})]
abbrev Restored := restoredWords = [({physical.return_slot},some {physical.inner_return}),({physical.value_slot},some {value}),
  ({physical.return_slot},some {physical.outer_return}),({physical.value_slot},some {value})]
abbrev Returns := computedTargets = [({physical.inner_return},{physical.inner_return}),({physical.outer_return},{physical.outer_return})]
abbrev Descends := rankWords = {decreasing} ∧ rankWords.Pairwise (fun a b => b.toNat < a.toNat)
abbrev Placed := entryWords = {activations}

theorem stackAndSpills : Placed ∧ Saved ∧ Restored ∧ Returns ∧ Descends := by decide +kernel

theorem abiWithSpills (fuel gas : Nat) :
    (EVM.State.execute (fuel + debits0.length) cfg journal {{frame with gas}}).map
      (fun result => {{result with work := 0}}) = metered journal debits0 (runMir memory) gas ∧
    Placed ∧ Saved ∧ Restored ∧ Returns ∧ Descends :=
  ⟨abiToBytecode fuel gas,stackAndSpills⟩

#print axioms stackAndSpills
#print axioms abiWithSpills

end SpilledABI
""",
        2,
        timeout=240,
        memory=4096,
    )


def certify_abi(args, image, text, model, catalog, physical, logical):
    directory = args.output / "abi-entry"
    directory.mkdir()
    words = [2, *range(1, logical.argc)]
    calldata = logical.selector.to_bytes(4, "big") + b"".join(
        word.to_bytes(32, "big") for word in words
    )
    seed = directory / "world.json"
    seed.write_text(json.dumps({"version": 1, "calldata": "0x" + calldata.hex()}))
    fixture = world.read(seed, str(args.solar), "exact")
    proof = backend.certify(
        directory,
        backend.bindings(model, catalog, image, text) + backend.setup(fixture),
    )
    result = {
        "calldata": calldata.hex(),
        "required_gas": proof["required"],
        "axioms": proof["theorems"],
        "placement_axioms": checked_spill_cuts(directory, proof, physical, words),
        "rust": backend.replay(seed, args, text, image, proof),
    }
    changed = checked_changed_return(
        args, image, physical, fixture, text, model, catalog, proof
    )
    return result, changed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("solar", "replay", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--source", type=Path, default=FIXTURES / "RecursiveSpill.sol")
    args = parser.parse_args()
    for name in ("solar", "replay", "output"):
        setattr(args, name, getattr(args, name).resolve())
    args.output.mkdir(parents=True)
    for module in (
        MODULE,
        PLACEMENT,
        FRAME,
        INTERNAL_CALL,
        "SolarTV.EVMIR.Transforms.CallDiscovery",
        "SolarTV.MIR.Transforms.InternalCallComposition",
        backend.MODULE,
    ):
        entry_proof.success(build_model(TIMEOUT, module), module)
    catalog = native.catalog(args.replay, TIMEOUT)
    contract, compiler = compile_fixture(
        str(args.solar), args.output, args.source.resolve()
    )
    image = bytes.fromhex(contract["bin-runtime"])
    layout = discover_layout(image, catalog)
    text = captured_mir(args.output, "RecursiveSpill")
    model = type_prune.export(text, str(args.replay), TIMEOUT)
    logical = discover_mir(model)
    body = unique(
        (
            function
            for function in model["functions"]
            if function["id"] == logical.recursive.function
        ),
        "missing recursive MIR body",
    )
    rank = infer_unit_rank(body, logical.recursive)
    header = f"""import {MODULE}
import {PLACEMENT}
import {FRAME}
import {INTERNAL_CALL}
import SolarTV.EVMIR.Transforms.CallDiscovery
import SolarTV.EVMIR.State.MeteredPrefix
open SolarTV EvmRules Execution EVM.State
{entry_proof.image_definitions(image)}
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem fork : cfg.fork = .cancun := rfl
theorem imageSize : code.size = {len(image)} := rfl
""" + layout_source(layout)
    save, paid_save = trace(image, catalog, layout, save=True)
    restore, paid_restore = trace(image, catalog, layout, save=False)
    paths = helper_paths(image, catalog, layout)
    source = (
        header
        + save
        + restore
        + mir_routes(model, catalog, layout, logical, paid_save, paid_restore, text)
        + recursive_suffix(paths, logical.argc)
    )
    axioms = checked_module(args.output, "RecursivePlacement", source, 11, timeout=180)
    axioms += checked_module(args.output, "ComputedRoutes", computed_routes(catalog), 2)
    axioms += checked_module(
        args.output,
        "RecursiveRank",
        "import RecursivePlacement\nimport SolarTV.MIR.Transforms.InternalCallComposition\n"
        "open SolarTV EvmRules Execution\n"
        + rank_source(logical.recursive, rank, "mirFunctions"),
        3,
    )
    rows = replay(args, image, text, paths, layout, logical)
    abi, changed = certify_abi(args, image, text, model, catalog, layout, logical)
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
        "layout": asdict(layout),
        "mir_layout": asdict(logical),
        "rank": asdict(rank),
        "abi_entry": abi,
        "replays": rows,
        "changed_return": changed,
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
