"""Recover the emitted output-store cuts from the checked loop exit."""

from itertools import pairwise

from check_caller_loop import explore, loop_entries
from check_caller_paths import Word, path_source
from check_caller_root import Frame, as_path, propose
from check_caller_terminal import mir_shape
from validator.common import Unsupported
from validator.mir_state import operands


def derive_terminal_stores(
    image, decoded, opcodes, last_call_exit, terminal_entry, extent
):
    start = Frame(
        last_call_exit,
        (
            Word.constant(0),
            *(Word(name) for name in ("first", "created", "reply", "selector")),
        ),
        "mem",
        extent,
    )
    before = propose(image, decoded, opcodes, start, {0x54})
    if len(before) != 1 or before[0].guard is not None:
        raise Unsupported("the loop exit has no straight-line segment to SLOAD")
    (before,) = before
    read = before.frames[-1]
    if (
        not read.stack
        or read.stack[0].literal is None
        or [word.expression for word in read.stack[1:]] != ["reply", "selector"]
    ):
        raise Unsupported("SLOAD does not preserve the expected loop outputs")
    following = dict(pairwise(decoded))
    resumed = Frame(
        following[read.pc], (Word("loaded"), *read.stack[1:]), "mem", read.extent
    )
    after = propose(image, decoded, opcodes, resumed, set(), stop_pc=terminal_entry)
    if len(after) != 1 or after[0].guard is not None:
        raise Unsupported("the output stores do not lead straight to the terminal test")
    (after,) = after
    if after.frames[-1].stack != (Word("selector"),):
        raise Unsupported(
            "the output stores must leave the selector at the terminal cut"
        )
    return before, after


def output_source(
    image, decoded, opcodes, model, exit_pc, terminal, loop_guard, exit_work
):
    entries = list(loop_entries(model))
    if len(entries) != 1:
        raise Unsupported("no unique MIR call loop for the terminal output")
    fn, entry, _, _ = entries[0]
    blocks = fn["blocks"]
    call = blocks[entry.cursor.block]["instructions"][entry.cursor.instruction - 1]
    windows = call["operation"]["args"][2:]
    if len(windows) != 4 or any(arg["kind"] != "constant" for arg in windows):
        raise Unsupported("expected constant loop call memory windows")
    incoming, length, outgoing, capacity = (int(arg["value"]) for arg in windows)
    extent = (
        (
            max(
                incoming + length if length else 0,
                outgoing + capacity if capacity else 0,
            )
            + 31
        )
        // 32
        * 32
    )
    start = terminal["paths"]["returns"]["pcs"][0]
    _, _, _, _, _, _, shift, _, _ = mir_shape(model, terminal["size"])
    before, after = derive_terminal_stores(
        image, decoded, opcodes, exit_pc, start, extent
    )
    read = before.frames[-1]
    result = after.frames[-1]
    if result.extent != terminal["size"]:
        raise Unsupported("output stores do not build the resident terminal extent")
    key = read.stack[0].literal
    offsets = [
        f.stack[0].literal
        for f in after.frames
        if image[f.pc] == 0x52 and f.stack[1].expression == "loaded"
    ]
    if len(offsets) != 1 or offsets[0] is None:
        raise Unsupported("expected one fixed output word for the storage read")
    (offset,) = offsets
    prefix = path_source(
        "BeforeExitLoad",
        as_path(before, "returndata"),
        image,
        opcodes,
        ("first", "created", "reply", "selector"),
        memory_extent=extent,
    )
    suffix = path_source(
        "AfterExitLoad",
        as_path(after, "returndata"),
        image,
        opcodes,
        ("loaded", "reply", "selector"),
        memory_extent=read.extent,
    )
    terminal_guard = terminal["condition"]
    logical, live = mir_output_source(model, entries[0], terminal, image, before, after)
    joined = join_source(live, extent, terminal_guard, shift)
    from_reply = reply_source(live, extent, loop_guard, exit_work)
    return (
        HEADER
        + prefix
        + suffix
        + PHYSICAL.replace("@KEY@", str(key))
        .replace("@INPUT_EXTENT@", str(extent))
        .replace("@LOAD_EXTENT@", str(read.extent))
        .replace("@OUTPUT_EXTENT@", str(result.extent))
        .replace("@BEFORE_LAST@", f"BeforeExitLoad.stage{len(before.frames) - 1}")
        .replace("@AFTER_LAST@", f"AfterExitLoad.stage{len(after.frames) - 1}")
        .replace("@GUARD@", terminal_guard)
        + logical
        + joined
        + from_reply
        + "\nend OutputTail\n",
        {
            "before_load": [f.pc for f in before.frames],
            "after_load": [f.pc for f in after.frames],
            "before_charge": before.amount,
            "after_charge": after.amount,
            "slot": key,
            "loaded_output_offset": offset,
            "entry_memory": extent,
            "output_memory": result.extent,
            "mir_live": live,
        },
    )


HEADER = """import CallerTerminal
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix executionStep executionOnly settleRoot)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

private theorem length_word (value : Word) : (wordBytes value).length = 32 := wordBytes_length value
attribute [local irreducible] wordBytes readWord

namespace OutputTail
"""


PHYSICAL = """
open EVM.State.Amsterdam (Outcome)

def loadedWord (env : World.Environment) (world : Journal) : Word :=
  slotsRead (account world env.address).storage @KEY@#256

def warmed (env : World.Environment) (world : Journal) : Journal := warmSlot world env.address @KEY@#256

def loadCost (env : World.Environment) (world : Journal) : Nat :=
  Storage.readPrice .amsterdam (world.warmSlots.contains (env.address,@KEY@#256))

def totalCost (env : World.Environment) (world : Journal) (selector : Word) : Nat :=
  BeforeExitLoad.cost + loadCost env world + AfterExitLoad.cost +
    (if @GUARD@ = 0#256 then Returns.cost else Reverts.cost)

def tailFuel (selector : Word) : Nat :=
  (if @GUARD@ = 0#256 then 1+Returns.steps else 1+Reverts.steps) +
    AfterExitLoad.steps + 1 + BeforeExitLoad.steps

def finalMemory (env : World.Environment) (world : Journal) (mem : List Byte)
    (first created reply selector : Word) : List Byte :=
  let before := BeforeExitLoad.endpoint env mem [] first created reply selector
  (AfterExitLoad.endpoint env before.memory [] (loadedWord env world) reply selector).memory

private theorem loadStep (env : World.Environment) (world : Journal) (mem returndata : List Byte)
    (first created reply selector : Word) (meter : Meter) :
    let before := BeforeExitLoad.endpoint env mem returndata first created reply selector
    let after := AfterExitLoad.stage0 env before.memory returndata (loadedWord env world) reply selector
    Amsterdam.instruction cfg world before meter =
      if meter.execution < loadCost env world then Amsterdam.fail world meter .outOfGas
      else .ok (.next (warmed env world) {after with gas := meter.execution-loadCost env world}
        {meter with execution := meter.execution-loadCost env world},[⟨env.address,some @KEY@#256⟩]) := by
  dsimp only
  rw [Amsterdam.sload_instruction cfg world _ meter @KEY@#256 [reply,selector] rfl rfl rfl rfl rfl (by change 3 ≤ 1024; decide)]
  have owner : (BeforeExitLoad.endpoint env mem returndata first created reply selector).environment.address =
      env.address := rfl
  have price : Storage.readPrice .amsterdam (world.warmSlots.contains (env.address,@KEY@#256)) =
      loadCost env world := rfl
  simp only [owner, price, Meter.spendExecution]
  by_cases short : meter.execution < loadCost env world <;> simp only [short, ite_true, ite_false] <;> rfl

private theorem loadMemory (env : World.Environment) (mem returndata : List Byte)
    (first created reply selector : Word) (extent : mem.length = @INPUT_EXTENT@) :
    (BeforeExitLoad.endpoint env mem returndata first created reply selector).memory.length = @LOAD_EXTENT@ := by
  simp [BeforeExitLoad.endpoint, @BEFORE_LAST@, extent, EVM.SpillLayout.length_put]

theorem memoryLength (env : World.Environment) (world : Journal) (mem : List Byte)
    (first created reply selector : Word) (extent : mem.length = @INPUT_EXTENT@) :
    (finalMemory env world mem first created reply selector).length = @OUTPUT_EXTENT@ := by
  simp [finalMemory, AfterExitLoad.endpoint, @AFTER_LAST@, loadMemory _ _ _ _ _ _ _ extent,
    EVM.SpillLayout.length_put]

def observation (checkpoint : Journal) (outcome : Outcome) : Stop × List Byte × Journal × Meter :=
  let result := settleRoot checkpoint outcome
  (result.result.stop,result.result.data,result.result.world,result.meter)

def exhausted (checkpoint : Journal) (meter : Meter) : Stop × List Byte × Journal × Meter :=
  (.outOfGas,[],checkpoint,{meter.rollback with execution := 0})

private theorem payPrefix {world nextWorld checkpoint : Journal} {before after : Frame}
    {count price : Nat} (path : ExecutionPrefix cfg world before nextWorld after count price)
    (fuel : Nat) (meter : Meter) (funded : price ≤ meter.execution) :
    (Amsterdam.run cfg (fuel+count) world before meter).map (observation checkpoint) =
      (Amsterdam.run cfg fuel nextWorld after {meter with execution := meter.execution-price}).map
        (observation checkpoint) := by
  rw [path.paid fuel meter funded]
  cases Amsterdam.run cfg fuel nextWorld after {meter with execution := meter.execution-price} <;> rfl

private theorem shortPrefix {world nextWorld checkpoint : Journal} {before after : Frame}
    {count price : Nat} (path : ExecutionPrefix cfg world before nextWorld after count price)
    (fuel : Nat) (meter : Meter) (short : meter.execution < price) :
    (Amsterdam.run cfg (fuel+count) world before meter).map (observation checkpoint) =
      .ok (exhausted checkpoint meter) := by
  obtain ⟨outcome,ran,stop,data,meterEq,_⟩ := path.unpaid fuel meter short
  rw [ran]
  simp [Except.map, observation, exhausted, settleRoot, stop, data, meterEq, Amsterdam.exitKind,
    EVM.Transaction.Reservoir.FrameMeter.settle, Meter.rollback]

private theorem observeRun (checkpoint : Journal) (raw : Except String Outcome) (settled : Outcome)
    (ran : raw.map (settleRoot checkpoint) = .ok settled) :
    raw.map (observation checkpoint) = .ok (settled.result.stop,settled.result.data,settled.result.world,settled.meter) := by
  cases raw <;> simp_all [Except.map, observation]

private theorem observeTerminal (checkpoint world : Journal) (env : World.Environment)
    (mem returndata : List Byte) (selector : Word) (meter : Meter)
    (extent : mem.length = @OUTPUT_EXTENT@) :
    let cost := if @GUARD@ = 0#256 then Returns.cost else Reverts.cost
    let fuel := if @GUARD@ = 0#256 then 1+Returns.steps else 1+Reverts.steps
    let predicted := if @GUARD@ = 0#256 then Returns.outcome world mem (meter.execution-cost)
      else Reverts.outcome world mem (meter.execution-cost)
    (Amsterdam.run cfg fuel world (Returns.stage0 env mem returndata selector) meter).map
      (observation checkpoint) =
      if cost ≤ meter.execution then
        .ok (observation checkpoint ⟨predicted,{meter with execution := meter.execution-cost},[]⟩)
      else .ok (exhausted checkpoint meter) := by
  have aligned : 32 * (mem.length/32) = mem.length := by simp [extent]
  have modeled : mem.length ≤ memoryLimit := by rw [extent]; decide
  have resident : @OUTPUT_EXTENT@ ≤ mem.length := Nat.le_of_eq extent.symm
  dsimp only
  by_cases edge : @GUARD@ = 0#256
  · simp only [edge, ite_true]
    have ran := Returns.settled world checkpoint env mem returndata selector meter aligned resident modeled edge
    by_cases funded : Returns.cost ≤ meter.execution
    · simp only [funded, ite_true] at ran ⊢
      have observed := observeRun checkpoint _ _ ran
      exact observed
    · simp only [funded, ite_false] at ran ⊢
      obtain ⟨outcome,ran,stop,data,restored,_,meterEq⟩ := ran
      simpa only [stop,data,restored,meterEq,exhausted] using observeRun checkpoint _ outcome ran
  · simp only [edge, ite_false]
    rw [show Returns.stage0 env mem returndata selector = Reverts.stage0 env mem returndata selector from rfl]
    have ran := Reverts.settled world checkpoint env mem returndata selector meter aligned resident modeled edge
    by_cases funded : Reverts.cost ≤ meter.execution
    · simp only [funded, ite_true] at ran ⊢
      have observed := observeRun checkpoint _ _ ran
      exact observed
    · simp only [funded, ite_false] at ran ⊢
      obtain ⟨outcome,ran,stop,data,restored,_,meterEq⟩ := ran
      simpa only [stop,data,restored,meterEq,exhausted] using observeRun checkpoint _ outcome ran

#print axioms loadStep
#print axioms observeTerminal

private theorem observeNext {checkpoint world nextWorld : Journal} {before after : Frame}
    {meter charged : Meter} {accesses : List EVM.Transaction.BlockAccess.Access}
    (fuel : Nat) (step : Amsterdam.instruction cfg world before meter = .ok (.next nextWorld after charged,accesses)) :
    (Amsterdam.run cfg (fuel+1) world before meter).map (observation checkpoint) =
      (Amsterdam.run cfg fuel nextWorld after charged).map (observation checkpoint) := by
  rw [Amsterdam.run.eq_def]
  dsimp only
  rw [step]
  simp only [Bind.bind, Except.bind]
  cases Amsterdam.run cfg fuel nextWorld after charged <;> rfl

theorem runFromLoopExit (env : World.Environment) (world checkpoint : Journal) (mem returndata : List Byte)
    (first created reply selector index previous : Word) (meter : Meter) (extent : mem.length = @INPUT_EXTENT@) :
    let enough := totalCost env world selector ≤ meter.execution
    let cost := totalCost env world selector
    let data := finalMemory env world mem first created reply selector
    let ready := warmed env world
    let predicted := if @GUARD@ = 0#256 then Returns.outcome ready data (meter.execution-cost)
      else Reverts.outcome ready data (meter.execution-cost)
    let physical := repeatCallFallthrough.endpoint env mem returndata reply index previous created first selector
    (Amsterdam.run cfg (tailFuel selector) world physical meter).map (observation checkpoint) =
      if enough then .ok (observation checkpoint ⟨predicted,{meter with execution := meter.execution-cost},[]⟩)
      else .ok (exhausted checkpoint meter) := by
  dsimp only
  let terminalSteps := if @GUARD@ = 0#256 then 1+Returns.steps else 1+Reverts.steps
  let terminalCost := if @GUARD@ = 0#256 then Returns.cost else Reverts.cost
  let suffixFuel := terminalSteps + AfterExitLoad.steps
  let middle := BeforeExitLoad.endpoint env mem returndata first created reply selector
  let next := AfterExitLoad.stage0 env middle.memory returndata (loadedWord env world) reply selector
  let afterStores := AfterExitLoad.endpoint env middle.memory returndata (loadedWord env world) reply selector
  let afterBefore := {meter with execution := meter.execution-BeforeExitLoad.cost}
  let afterLoad := {afterBefore with execution := afterBefore.execution-loadCost env world}
  let afterAfter := {afterLoad with execution := afterLoad.execution-AfterExitLoad.cost}
  let cost := totalCost env world selector
  have costEq : cost = BeforeExitLoad.cost + loadCost env world + AfterExitLoad.cost + terminalCost := rfl
  have planned := BeforeExitLoad.checked world env mem returndata first created reply selector extent
  change (Amsterdam.run cfg (suffixFuel+1+BeforeExitLoad.steps) world
    (BeforeExitLoad.stage0 env mem returndata first created reply selector) meter).map _ = _
  by_cases firstShort : meter.execution < BeforeExitLoad.cost
  · have short : ¬ cost ≤ meter.execution := by omega
    rw [ite_eq_right short]
    exact shortPrefix planned (suffixFuel+1) meter firstShort
  have beforePaid : BeforeExitLoad.cost ≤ meter.execution := by omega
  rw [payPrefix planned (suffixFuel+1) meter beforePaid]
  change (Amsterdam.run cfg (suffixFuel+1) world middle afterBefore).map _ = _
  have load := loadStep env world mem returndata first created reply selector afterBefore
  by_cases loadShort : afterBefore.execution < loadCost env world
  · have beforeBalance : afterBefore.execution = meter.execution-BeforeExitLoad.cost := rfl
    have short : ¬ cost ≤ meter.execution := by omega
    have step : Amsterdam.instruction cfg world middle afterBefore = Amsterdam.fail world afterBefore .outOfGas := by
      simpa only [loadShort, ite_true] using load
    rw [ite_eq_right short, Amsterdam.run.eq_def]
    dsimp only
    rw [step]
    simp [Amsterdam.fail, Except.bind, Bind.bind, Pure.pure, Except.pure, Except.map,
      observation, settleRoot, Amsterdam.exitKind, exhausted, EVM.Transaction.Reservoir.FrameMeter.settle,
      Meter.rollback, afterBefore]
  have step : Amsterdam.instruction cfg world middle afterBefore =
      .ok (.next (warmed env world) {next with gas := afterLoad.execution} afterLoad,[⟨env.address,some @KEY@#256⟩]) := by
    simpa only [loadShort, ite_false] using load
  rw [observeNext suffixFuel step, Amsterdam.run_gas_eq]
  have right := AfterExitLoad.checked (warmed env world) env middle.memory returndata (loadedWord env world)
    reply selector (loadMemory env mem returndata first created reply selector extent)
  by_cases storesShort : afterLoad.execution < AfterExitLoad.cost
  · have beforeBalance : afterBefore.execution = meter.execution-BeforeExitLoad.cost := rfl
    have loadBalance : afterLoad.execution = afterBefore.execution-loadCost env world := rfl
    have short : ¬ cost ≤ meter.execution := by omega
    rw [ite_eq_right short, shortPrefix right terminalSteps afterLoad storesShort]
    rfl
  have storesPaid : AfterExitLoad.cost ≤ afterLoad.execution := by omega
  rw [payPrefix right terminalSteps afterLoad storesPaid]
  have terminalFrame : afterStores = Returns.stage0 env
      (finalMemory env world mem first created reply selector) returndata selector := rfl
  change (Amsterdam.run cfg terminalSteps (warmed env world) afterStores afterAfter).map _ = _
  rw [terminalFrame, observeTerminal checkpoint (warmed env world) env _ returndata selector afterAfter
    (memoryLength env world mem first created reply selector extent)]
  have beforeBalance : afterBefore.execution = meter.execution-BeforeExitLoad.cost := rfl
  have loadBalance : afterLoad.execution = afterBefore.execution-loadCost env world := rfl
  have storeBalance : afterAfter.execution = afterLoad.execution-AfterExitLoad.cost := rfl
  have funded : terminalCost ≤ afterAfter.execution ↔ cost ≤ meter.execution := by omega
  have completeGas : afterAfter.execution-terminalCost = meter.execution-cost := by omega
  by_cases finalPaid : cost ≤ meter.execution
  · have finalPaid' := funded.mpr finalPaid
    have meterEq : {afterAfter with execution := afterAfter.execution-terminalCost} =
      {meter with execution := meter.execution-cost} := by
      cases meter
      dsimp only [afterAfter,afterLoad,afterBefore] at completeGas ⊢
      rw [completeGas]
    change (if terminalCost ≤ afterAfter.execution then _ else _) = _
    rw [ite_eq_left finalPaid', ite_eq_left finalPaid, meterEq, completeGas]
  · have finalShort : ¬ terminalCost ≤ afterAfter.execution := fun h => finalPaid (funded.mp h)
    change (if terminalCost ≤ afterAfter.execution then _ else _) = _
    rw [ite_eq_right finalShort, ite_eq_right finalPaid]
    rfl

#print axioms runFromLoopExit
"""


def mir_output_source(model, block_entry, terminal, image, before, after):
    fn, entry, _, _ = block_entry
    function, block, position, selector, *_ = mir_shape(model, terminal["size"])
    blocks = fn["blocks"]
    exits = [
        route
        for route in explore(blocks, entry, {"gas", "mstore"})
        if len(route[2]) == 1 and not route[2][0][1]
    ]
    if len(exits) != 1:
        raise Unsupported("expected a unique MIR loop exit")
    ((_, exit_cut, _),) = exits
    start = exit_cut.cursor
    if fn["id"] != function or start.block != block or not start.entered:
        raise Unsupported("terminal stores are not in the reached MIR exit block")
    write_steps = [
        (stage.stack, next_stage.extent)
        for path in (before, after)
        for stage, next_stage in pairwise(path.frames)
        if image[stage.pc] == 0x52
    ]
    if len(write_steps) != 4 or position - start.instruction != 5:
        raise Unsupported("expected four reached output stores and one storage read")
    (
        (first_stack, first_size),
        (creation_stack, created_size),
        (read_stack, read_size),
        (reply_stack, reply_size),
    ) = write_steps
    if tuple(
        word.expression
        for word in (first_stack[1], creation_stack[1], read_stack[1], reply_stack[1])
    ) != ("first", "created", "loaded", "reply"):
        raise Unsupported("output stores use a different live stack order")
    instructions = blocks[block]["instructions"][start.instruction : position]
    if [inst["operation"].get("name") for inst in instructions] != [
        "mstore",
        "mstore",
        "sload",
        "mstore",
        "mstore",
    ]:
        raise Unsupported("captured MIR does not reach the same output effects")
    first, creation, load, stored, reply = instructions
    first_id, created_id, reply_id = (
        inst["operation"]["args"][1].get("index") for inst in (first, creation, reply)
    )
    load_id = load["result"]
    if (
        first_id not in entry.locals
        or entry.locals[first_id].term != "first"
        or created_id is None
        or reply_id not in exit_cut.locals
        or exit_cut.locals[reply_id].term != "(reply.setWidth 256)"
        or load_id is None
        or stored["operation"]["args"][1].get("index") != load_id
    ):
        raise Unsupported("could not derive live MIR output operands")
    key = before.frames[-1].stack[0].literal
    extent = before.frames[0].extent
    output_extent = after.frames[-1].extent
    stages = [
        f"""
namespace TailMIR
open MIR.State (Machine)

private def stage0 (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (first created reply : Word) : Machine :=
  ⟨⟨{function},{block},{start.instruction},true,predecessor,owner⟩,[],frame⟩
"""
    ]
    paths = [
        (first, "first", first_stack[0].literal, first_size),
        (creation, "created", creation_stack[0].literal, created_size),
        (load, None, key, None),
        (stored, "(loadedWord env frame.world)", read_stack[0].literal, read_size),
        (reply, "reply", reply_stack[0].literal, reply_size),
    ]
    binders = "(env : World.Environment) (frame : MIR.State.Frame) (predecessor owner : Option Nat) (first created reply : Word)"
    args = "env frame predecessor owner first created reply"
    live = "\n".join(
        f"    ({name}Live : frame.locals.find? (fun x => x.1 == {ident}) = some ({ident},.scalar ⟨256,{name}⟩))"
        for name, ident in (
            ("first", first_id),
            ("created", created_id),
            ("reply", reply_id),
        )
    )
    for i, (inst, name, offset, size) in enumerate(paths):
        if offset is None:
            raise Unsupported("output memory address must be constant")
        cur = f"(stage{i} {args})"
        new = f"(stage{i + 1} {args})"
        if name is None:
            update = f"""{{state.frame with
      world := warmed env frame.world
      locals := MIR.State.put state.frame.locals {load_id} (.scalar ⟨256,loadedWord env frame.world⟩)}}"""
            signature = f"⟨some {load_id},.word 256,some 84,.storage false false,{operands(inst['operation']['args'])}⟩"
            expr = f"MIR.State.storageOperation (CallerRootMIR.config env) {cur}.frame false false [{offset}#256]"
            words = f"[{offset}#256]"
            computed = "rfl"
        else:
            update = f"{{state.frame with memory := EVM.SpillLayout.put state.frame.memory {size} {offset} {name}}}"
            signature = f"⟨none,.word 0,some 82,.memory .store,{operands(inst['operation']['args'])}⟩"
            expr = f"MIR.State.memoryOperation (CallerRootMIR.config env) {cur}.frame .store [{offset}#256,{name}]"
            words = f"[{offset}#256,{name}]"
            simplify = ", ".join(f"stage{k}" for k in range(i + 1))
            computed = f"""have sized : 32 * requiredWords {cur}.frame.memory ({offset}#256).toNat 32 = {size} := by
      simp (config := {{maxDischargeDepth := 8}}) [{simplify}, extent, requiredWords, memoryWords,
        EVM.SpillLayout.length_put]
    exact CallerRootMIR.storeAt (CallerRootMIR.config env) {cur}.frame {offset}#256 {size} {name} sized (by decide)"""
        printed_value = (
            "none" if name is not None else "some (loadedWord env frame.world)"
        )
        simplify = ", ".join(f"stage{k}" for k in range(i + 1))
        frame_before_assignment = (
            f"{new}.frame"
            if name is not None
            else f"{{{cur}.frame with world := warmed env frame.world}}"
        )
        stages.append(f"""
private def stage{i + 1} {binders} : Machine :=
  let state := stage{i} {args}
  {{state with
    cursor := MIR.State.advance state.cursor
    frame := {update}}}

private theorem step{i} {binders} (fuel : Nat) (extent : frame.memory.length = {extent})
{live} :
    MIR.State.transition fuel (CallerRootMIR.config env) functions {cur} = .ok (.next 0 {new}) := by
  let inst : MIR.State.Instruction := {signature}
  have decoded : inst.operands.mapM (MIR.State.read {cur}.frame) = .ok {words} := by
    simp [inst, {simplify}, MIR.State.read, MIR.State.readValue, MIR.State.required,
      MIR.State.Value.word, MIR.State.Value.fits, MIR.State.ValueType.width, MIR.State.Scalar.word,
      MIR.State.find_put, firstLive, createdLive, replyLive, Bind.bind, Except.bind, Pure.pure, Except.pure,
      List.mapM, List.mapM.loop] <;> rfl
  have effect : {expr} =
      .ok (.returned ({printed_value},{frame_before_assignment})) := by
    {computed}
  have execute : MIR.State.instruction (CallerRootMIR.config env) {cur}.frame inst =
      .ok (.returned (none,{new}.frame)) := by
    change (do
      let words ← inst.operands.mapM (MIR.State.read {cur}.frame)
      let action ← MIR.State.operation (CallerRootMIR.config env) {cur}.frame inst.operation words
      match action with
      | .returned (value,next) => MIR.State.assign next inst.result inst.ty value
      | .reverted data => return .reverted data
      | .invalid => return .invalid) = _
    rw [decoded]
    simp only [Bind.bind, Except.bind]
    change (do
      let action ← {expr}
      match action with
      | .returned (value,next) => MIR.State.assign next inst.result inst.ty value
      | .reverted data => return .reverted data
      | .invalid => return .invalid) = _
    rw [effect]
    rfl
  change (do
    let result ← MIR.State.instruction (CallerRootMIR.config env) {cur}.frame inst
    match result with
    | .returned (_,next) => MIR.State.next (MIR.State.advance {cur}.cursor) [] next
    | .reverted data => MIR.State.stop (.reverted (MIR.State.failureData data)) {cur}.frame
    | .invalid => MIR.State.stop .invalid {cur}.frame) = _
  rw [execute]
  rfl
""")
    trace = f".done (stage{len(paths)} {args})"
    for i in reversed(range(len(paths))):
        trace = f".step (fun fuel _ => step{i} {args} fuel extent firstLive createdLive replyLive) ({trace})"
    stages.append(f"""
abbrev start := stage0
abbrev endpoint := stage{len(paths)}

theorem walked {binders} (extent : frame.memory.length = {extent})
{live} :
    MIR.State.Prefix (CallerRootMIR.config env) functions (start {args}) (endpoint {args}) {len(paths)} :=
  {trace}

#print axioms walked

end TailMIR
""")
    return "".join(stages), (
        first_id,
        created_id,
        reply_id,
        selector,
        len(paths),
        output_extent,
    )


def join_source(live, extent, condition, shift):
    first, created, reply, selector, work, size = live
    return f"""
private def fromLogical (checkpoint : Journal) (meter : Meter) :
    MIR.State.Completion × Journal → Except String (Stop × List Byte × Journal × Meter)
  | (.success data,world) => .ok (observation checkpoint ⟨⟨.success,data,world,meter.execution,0⟩,meter,[]⟩)
  | (.reverted data,world) => .ok (observation checkpoint ⟨⟨.reverted,data,world,meter.execution,0⟩,meter,[]⟩)
  | _ => .error "expected a terminal MIR return or revert"

theorem matched (env : World.Environment) (frame : MIR.State.Frame) (checkpoint : Journal)
    (predecessor owner : Option Nat) (first created reply selector index previous : Word)
    (meter : Meter) (extent : frame.memory.length = {extent})
    (firstLive : frame.locals.find? (fun x => x.1 == {first}) = some ({first},.scalar ⟨256,first⟩))
    (createdLive : frame.locals.find? (fun x => x.1 == {created}) = some ({created},.scalar ⟨256,created⟩))
    (replyLive : frame.locals.find? (fun x => x.1 == {reply}) = some ({reply},.scalar ⟨256,reply⟩))
    (selectorLive : frame.locals.find? (fun x => x.1 == {selector}) = some ({selector},.scalar ⟨256,selector⟩)) :
    let price := totalCost env frame.world selector
    let physical := repeatCallFallthrough.endpoint env frame.memory frame.returnData reply index previous created first selector
    let logical := TailMIR.start env frame predecessor owner first created reply
    (Amsterdam.run cfg (tailFuel selector) frame.world physical meter).map (observation checkpoint) =
      if price ≤ meter.execution then
        ((MIR.State.run (8+{work}) (CallerRootMIR.config env) functions logical).map
          (fun result => (result.completion,result.world))).bind
          (fromLogical checkpoint {{meter with execution := meter.execution-price}})
      else .ok (exhausted checkpoint meter) := by
  dsimp only
  rw [runFromLoopExit env frame.world checkpoint frame.memory frame.returnData first created reply selector
    index previous meter extent]
  by_cases enough : totalCost env frame.world selector ≤ meter.execution
  · simp only [enough, ite_true]
    let reached := TailMIR.endpoint env frame predecessor owner first created reply
    have direct := TailMIR.walked env frame predecessor owner first created reply extent firstLive createdLive replyLive
    rw [direct.resume 8]
    have atTerminal : TerminalMIR.before reached.frame predecessor owner = reached := rfl
    have selected : reached.frame.locals.find? (fun x => x.1 == {selector}) = some ({selector},.scalar ⟨256,selector⟩) := by
      simp [reached, TailMIR.endpoint, {", ".join(f"TailMIR.stage{i}" for i in range(work + 1))},
        MIR.State.find_put, selectorLive]
    have memoryEq : reached.frame.memory = finalMemory env frame.world frame.memory first created reply selector := rfl
    have reachedSize : reached.frame.memory.length = {size} := by
      rw [memoryEq, memoryLength env frame.world frame.memory first created reply selector extent]
    have terminal := TerminalMIR.logical env reached.frame predecessor owner selector selected
      (by simp [reachedSize]) (Nat.le_of_eq reachedSize.symm) (by rw [reachedSize]; decide)
    have guards : Evm.shr {shift} selector = {condition} := rfl
    rw [atTerminal, guards] at terminal
    rw [terminal]
    have worldEq : reached.frame.world = warmed env frame.world := rfl
    rw [memoryEq, worldEq]
    by_cases edge : {condition} = 0#256 <;>
      simp only [edge, ite_true, ite_false, fromLogical, Except.bind, Returns.outcome, Reverts.outcome]
  · simp only [enough, ite_false]

#print axioms matched
"""


def reply_source(live, extent, loop_guard, exit_work):
    first, created, reply, selector, work, _ = live
    return f"""
def exitResult (env : World.Environment) (base : MIR.State.Frame) (predecessor owner : Option Nat)
    (index selector : Word) (world checkpoint : Journal) (frame : Frame) (meter : Meter) :
    Except String (Stop × List Byte × Journal × Meter) :=
  let price := repeatCallFallthrough.cost + totalCost env world selector
  let logical := LoopReply.Again.start (LoopReply.afterReply base world frame meter) predecessor owner
    ((frame.stack.headD 0).setWidth 1) index
  if price ≤ meter.execution then
    ((MIR.State.run (8+{work}+{exit_work}) (CallerRootMIR.config env) functions logical).map
      (fun result => (result.completion,result.world))).bind
      (fromLogical checkpoint {{meter with execution := meter.execution-price}})
  else .ok (exhausted checkpoint meter)

theorem exitFromReply (env : World.Environment) (base : MIR.State.Frame) (predecessor owner : Option Nat)
    (index previous created first selector : Word) (world checkpoint : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) (continued : LoopReply.Continues env base predecessor owner index previous created first selector
      world frame meter work) (exit : {loop_guard} = 0#256) (bounded : base.memory.length ≤ {extent})
    (firstLive : base.locals.find? (fun x => x.1 == {first}) = some ({first},.scalar ⟨256,first⟩))
    (createdLive : base.locals.find? (fun x => x.1 == {created}) = some ({created},.scalar ⟨256,created⟩))
    (selectorLive : base.locals.find? (fun x => x.1 == {selector}) = some ({selector},.scalar ⟨256,selector⟩)) :
    (Amsterdam.run cfg (tailFuel selector+repeatCallFallthrough.steps) world {{frame with gas := 0}} meter).map
      (observation checkpoint) =
      exitResult env base predecessor owner index selector world checkpoint frame meter := by
  unfold exitResult
  dsimp only
  unfold LoopReply.Continues at continued
  simp only [exit, ite_true] at continued
  obtain ⟨_,_,memory,_,_,direct,path⟩ := continued
  have extent : frame.memory.length = {extent} := by
    rw [memory, Nat.max_eq_right bounded]
  by_cases short : meter.execution < repeatCallFallthrough.cost
  · have unpaid : ¬ repeatCallFallthrough.cost + totalCost env world selector ≤ meter.execution := by omega
    rw [ite_eq_right unpaid]
    exact shortPrefix path (tailFuel selector) meter short
  have enough : repeatCallFallthrough.cost ≤ meter.execution := by omega
  rw [payPrefix path (tailFuel selector) meter enough]
  let retained := LoopReply.afterReply base world frame meter
  let bit := (frame.stack.headD 0).setWidth 1
  let reply := bit.setWidth 256
  let reached := LoopReply.Exit.endpoint retained predecessor owner bit index
  let available := {{meter with execution := meter.execution-repeatCallFallthrough.cost}}
  have firstReached : reached.frame.locals.find? (fun x => x.1 == {first}) = some ({first},.scalar ⟨256,first⟩) := by
    rw [LoopReply.Exit.keeps retained predecessor owner bit index {first} (by decide)]
    exact firstLive
  have createdReached : reached.frame.locals.find? (fun x => x.1 == {created}) = some ({created},.scalar ⟨256,created⟩) := by
    rw [LoopReply.Exit.keeps retained predecessor owner bit index {created} (by decide)]
    exact createdLive
  have selectorReached : reached.frame.locals.find? (fun x => x.1 == {selector}) = some ({selector},.scalar ⟨256,selector⟩) := by
    rw [LoopReply.Exit.keeps retained predecessor owner bit index {selector} (by decide)]
    exact selectorLive
  have replyReached : reached.frame.locals.find? (fun x => x.1 == {reply}) = some ({reply},.scalar ⟨256,reply⟩) := by rfl
  have exactStart : TailMIR.start env reached.frame reached.cursor.predecessor reached.cursor.returnOwner first created reply = reached := rfl
  have tail := matched env reached.frame checkpoint reached.cursor.predecessor reached.cursor.returnOwner
    first created reply selector index previous available extent firstReached createdReached replyReached selectorReached
  dsimp only at tail
  rw [exactStart] at tail
  change (Amsterdam.run cfg (tailFuel selector) reached.frame.world
    (repeatCallFallthrough.endpoint env reached.frame.memory reached.frame.returnData reply index previous created first selector)
    available).map _ = _
  rw [tail, direct.resume (8+{work})]
  have tailFunded : totalCost env reached.frame.world selector ≤ available.execution ↔
      repeatCallFallthrough.cost + totalCost env world selector ≤ meter.execution := by
    change totalCost env world selector ≤ meter.execution-repeatCallFallthrough.cost ↔ _
    omega
  simp only [tailFunded]
  have debit : available.execution - totalCost env reached.frame.world selector =
      meter.execution - (repeatCallFallthrough.cost + totalCost env world selector) := by
    change meter.execution-repeatCallFallthrough.cost-totalCost env world selector = _
    omega
  rw [debit]
  rfl

#print axioms exitFromReply

theorem exitRun (env : World.Environment) (base : MIR.State.Frame) (predecessor owner : Option Nat)
    (index previous created first selector : Word) (world checkpoint : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) (continued : LoopReply.Continues env base predecessor owner index previous created first selector
      world frame meter work) (exit : {loop_guard} = 0#256) (bounded : base.memory.length ≤ {extent}) :
    ∃ outcome, Amsterdam.run cfg (tailFuel selector+repeatCallFallthrough.steps)
      world {{frame with gas := 0}} meter = .ok outcome := by
  unfold LoopReply.Continues at continued
  simp only [exit, ite_true] at continued
  obtain ⟨_,_,memory,_,_,_,path⟩ := continued
  by_cases short : meter.execution < repeatCallFallthrough.cost
  · obtain ⟨outcome,ran,_,_,_,_⟩ := path.unpaid (tailFuel selector) meter short
    exact ⟨outcome,ran⟩
  let available := {{meter with execution := meter.execution-repeatCallFallthrough.cost}}
  let reply := ((frame.stack.headD 0).setWidth 1).setWidth 256
  let next := repeatCallFallthrough.endpoint env frame.memory frame.returnData reply index previous created first selector
  have extent : frame.memory.length = {extent} := by rw [memory, Nat.max_eq_right bounded]
  have terminal := runFromLoopExit env world checkpoint frame.memory frame.returnData
    first created reply selector index previous available extent
  dsimp only at terminal
  rw [path.paid (tailFuel selector) meter (by omega)]
  change ∃ outcome, (Amsterdam.run cfg (tailFuel selector) world next available).map _ = .ok outcome
  cases ran : Amsterdam.run cfg (tailFuel selector) world next available with
  | ok outcome => exact ⟨_,rfl⟩
  | error reason =>
    change (Amsterdam.run cfg (tailFuel selector) world next available).map _ = _ at terminal
    rw [ran] at terminal
    split at terminal <;> contradiction

theorem shortRepeat (env : World.Environment) (base : MIR.State.Frame) (predecessor owner : Option Nat)
    (index previous created first selector : Word) (world checkpoint : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) (continued : LoopReply.Continues env base predecessor owner index previous created first selector
      world frame meter work) (backedge : {loop_guard} ≠ 0#256)
    (short : meter.execution < repeatCallTaken.cost + 2) :
    (Amsterdam.run cfg (1+repeatCallTaken.steps) world {{frame with gas := 0}} meter).map
      (observation checkpoint) = .ok (exhausted checkpoint meter) := by
  unfold LoopReply.Continues at continued
  simp only [backedge, ite_false] at continued
  obtain ⟨_,_,_,_,_,_,path⟩ := continued
  by_cases prefixShort : meter.execution < repeatCallTaken.cost
  · exact shortPrefix path 1 meter prefixShort
  have paid : repeatCallTaken.cost ≤ meter.execution := by omega
  rw [payPrefix path 1 meter paid]
  let available := {{meter with execution := meter.execution-repeatCallTaken.cost}}
  let reply := ((frame.stack.headD 0).setWidth 1).setWidth 256
  let sample := repeatCallTaken.endpoint env frame.memory frame.returnData reply index previous created first selector
  have noSample : available.execution < 2 := by dsimp [available]; omega
  have next := Amsterdam.CallerTrace.gas_sample cfg world sample available rfl rfl (of_decide_eq_true rfl)
  have step : Amsterdam.instruction cfg world sample available =
      .ok (.done ⟨.outOfGas,[],world,0,0⟩ {{available with execution := 0}},[]) := by
    simpa only [noSample, ite_true] using next
  change (Amsterdam.run cfg 1 world sample available).map _ = _
  rw [Amsterdam.run.eq_def]
  dsimp only
  rw [step]
  simp [Bind.bind, Except.bind, Except.map, Pure.pure, Except.pure, observation, exhausted,
    settleRoot, Amsterdam.exitKind, EVM.Transaction.Reservoir.FrameMeter.settle, Meter.rollback, available]

#print axioms shortRepeat
"""
