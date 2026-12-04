"""Bind the emitted terminal branch to the lowered MIR and root settlement."""

from check_caller_mir import creation_switch
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.State.Transactions.TerminalPrefix"


def terminal_entry(image, decoded, first_store):
    store = None
    for pc in decoded:
        if pc < first_store:
            continue
        opcode = image[pc]
        if opcode in {0xF3, 0xFD, 0x56}:
            break
        if opcode == 0x52:
            store = pc
        if opcode == 0x57 and store is not None:
            return next(candidate for candidate in decoded if candidate > store)
    raise Unsupported("no terminal branch after the loop stores")


def halt_source(name, code, path):
    pc = path.stages[-1].pc
    count = path.stages[-1].stack[1].literal
    if path.stages[-1].stack[0].literal != 0 or count is None:
        raise Unsupported("expected resident output slice at offset zero")
    opcode = code[pc]
    stop = ".reverted" if opcode == 0xFD else ".success"
    return f"""
namespace {name}
def outcome (journal : Journal) (mem : List Byte) (gas : Nat) : Result :=
  ⟨{stop},readBytes mem 0 {count},journal,gas,0⟩

theorem halt (journal : Journal) (environment : World.Environment)
    (mem returndata : List Byte) (selector : Word)
    (aligned : 32 * (mem.length / 32) = mem.length) (resident : {count} ≤ mem.length)
    (modeled : mem.length ≤ memoryLimit) (meter : Meter) :
    EVM.State.Amsterdam.instruction cfg journal (endpoint environment mem returndata selector) meter =
      .ok (.done (outcome journal mem meter.execution) meter,[]) := by
  have memory := returnMemory mem {count} aligned resident modeled
  have ordinary : ∀ gas, EVM.State.instruction cfg journal {{endpoint environment mem returndata selector with gas}} =
      .ok (.done (outcome journal mem gas)) := by
    intro gas
    have input := code.instruction_eq cfg journal {{endpoint environment mem returndata selector with gas}}
    have stable : ({{endpoint environment mem returndata selector with gas,code := code.bytes}} : Frame) =
        {{endpoint environment mem returndata selector with gas}} := rfl
    rw [stable] at input
    rw [input]
    have opcode : code.get? {pc} = some ({opcode}#8) := rfl
    have spec : available cfg {opcode} = ⟨true,0,0,2,0⟩ := rfl
    simp [endpoint, stage{len(path.stages) - 1}, instructionWithImage, imageSize, cfgFork,
      opcode, spec, pureOp, withMemory, memory.1, memory.2, outcome, Bind.bind, Except.bind,
      Pure.pure, Except.pure]
  have keep : ({{meter with execution := meter.execution}} : Meter) = meter := by cases meter; rfl
  simpa only [outcome, keep] using executionReturn cfg journal (endpoint environment mem returndata selector)
    {opcode} rfl (Or.{"inr" if stop == ".reverted" else "inl"} rfl) (outcome journal mem) ordinary meter

theorem settled (world checkpoint : Journal) (environment : World.Environment)
    (mem returndata : List Byte) (selector : Word) (meter : Meter)
    (aligned : 32 * (mem.length / 32) = mem.length) (resident : {count} ≤ mem.length)
    (modeled : mem.length ≤ memoryLimit)
    (edge : {path.condition.expression} {"≠" if path.taken else "="} 0#256) :
    if cost ≤ meter.execution then
      (EVM.State.Amsterdam.run cfg (1+steps) world (stage0 environment mem returndata selector) meter).map
        (settleRoot checkpoint) =
        .ok (settleRoot checkpoint
          ⟨{{outcome world mem (meter.execution-cost) with work := 1+steps}},
            {{meter with execution := meter.execution-cost}},[]⟩)
    else
      ∃ result, (EVM.State.Amsterdam.run cfg (1+steps) world (stage0 environment mem returndata selector) meter).map
          (settleRoot checkpoint) = .ok result ∧
        result.result.stop = .outOfGas ∧ result.result.data = [] ∧
        result.result.world = checkpoint ∧ result.result.work ≤ steps ∧
        result.meter = {{meter.rollback with execution := 0}} := by
  let trace := checked world environment mem returndata selector edge
  split
  · rename_i enough
    exact trace.settledHalt checkpoint meter (outcome world mem)
      (fun available => by
        have keep : ({{available with execution := available.execution}} : Meter) = available := by
          cases available; rfl
        simpa only [outcome, keep] using halt world environment mem returndata selector aligned resident modeled available) enough
  · rename_i short
    exact trace.settledShort checkpoint meter (Nat.lt_of_not_ge short)

end {name}
#print axioms {name}.settled
"""


def mir_shape(model, count):
    function, _, _, local, *_ = creation_switch(model)
    fn = next(fn for fn in model["functions"] if fn["id"] == function)
    blocks = fn["blocks"]

    def terminal(start, operation):
        for _ in range(2):
            block = blocks[start]
            if block["phis"] or block["instructions"]:
                return False
            inst = block["terminator"]
            if inst["kind"] == operation:
                return [arg.get("value") for arg in inst["args"]] == ["0", str(count)]
            if inst["kind"] != "jump":
                return False
            start = inst["target"]
        return False

    candidates = []
    for block_id, block in enumerate(blocks):
        end = block["terminator"]
        instructions = block["instructions"]
        if end["kind"] != "branch" or len(instructions) < 3:
            continue
        store, shift, check = instructions[-3:]
        shifted = shift["operation"]
        compared = check["operation"]
        if (
            store["operation"].get("name") == "mstore"
            and shifted.get("name") == "shr"
            and len(shifted["args"]) == 2
            and shifted["args"][0]["kind"] == "constant"
            and shifted["args"][1].get("index") == local
            and compared["kind"] == "ne"
            and len(compared["args"]) == 2
            and compared["args"][0].get("index") == shift["result"]
            and compared["args"][1].get("value") == "0"
            and end["args"][0].get("index") == check["result"]
            and terminal(end["then"], "revert")
            and terminal(end["else"], "returndata")
        ):
            candidates.append(
                (
                    function,
                    block_id,
                    len(instructions) - 2,
                    local,
                    shift["result"],
                    check["result"],
                    int(shifted["args"][0]["value"]),
                    end["then"],
                    end["else"],
                )
            )
    if len(candidates) != 1:
        raise Unsupported("no unique lowered MIR return and revert branch")
    return candidates[0]


def logical_source(model, count, condition):
    (
        function,
        block,
        position,
        local,
        shift_result,
        check_result,
        shift,
        reverts,
        returns,
    ) = mir_shape(model, count)
    return f"""
namespace TerminalMIR

def before (frame : MIR.State.Frame) (predecessor owner : Option Nat) : Machine :=
  ⟨⟨{function},{block},{position},true,predecessor,owner⟩,[],frame⟩

def shifted (machine : Machine) (word : Word) : Machine :=
  {{machine with cursor := MIR.State.advance machine.cursor, frame := {{machine.frame with
    locals := MIR.State.put machine.frame.locals {shift_result} (.scalar ⟨256,word⟩)}}}}

def tested (machine : Machine) (bit : BitVec 1) : Machine :=
  {{machine with cursor := MIR.State.advance machine.cursor, frame := {{machine.frame with
    locals := MIR.State.put machine.frame.locals {check_result} (.scalar ⟨1,bit⟩)}}}}

private theorem shiftStep (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (selector : Word)
    (live : frame.locals.find? (fun x => x.1 == {local}) = some ({local},.scalar ⟨256,selector⟩)) :
    MIR.State.transition 7 (CallerRootMIR.config env) functions (before frame predecessor owner) =
    .ok (.next 0 (shifted (before frame predecessor owner) (Evm.shr {shift} selector))) := by
  have available28 : 28 ∈ (CallerRootMIR.config env).available :=
    RepeatedMIR.inCatalog 28 (by decide) rfl
  simp (config := {{maxSteps := 20000}}) [MIR.State.transition, MIR.State.function, MIR.State.required,
    functions, before, shifted, MIR.State.instruction, MIR.State.readBits, MIR.State.readValue, live,
    MIR.State.assignValue, MIR.State.effect, MIR.State.Value.fits, MIR.State.ValueType.width,
    MIR.State.next, MIR.shift, Word.shift, Evm.shr, available28, Bind.bind, Except.bind, Pure.pure, Except.pure]

private theorem testStep (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (word : Word) :
    let atTest := shifted (before frame predecessor owner) word
    MIR.State.transition 6 (CallerRootMIR.config env) functions atTest =
      .ok (.next 0 (tested atTest (if word = 0#256 then 0#1 else 1#1))) := by
  simp (config := {{maxSteps := 20000}}) [MIR.State.transition, MIR.State.function, MIR.State.required,
    functions, before, shifted, tested, MIR.State.instruction, MIR.State.advance,
    MIR.State.read, MIR.State.readValue, MIR.State.Value.word, MIR.State.Scalar.word,
    MIR.State.assignValue, MIR.State.effect, MIR.State.Value.fits, MIR.State.ValueType.width,
    MIR.State.next, MIR.State.find_put, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl

private theorem chooseStep (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (word : Word) (reverted : Bool) :
    let atBranch := tested (shifted (before frame predecessor owner) word)
      (if reverted then 1#1 else 0#1)
    MIR.State.transition 5 (CallerRootMIR.config env) functions atBranch = .ok (.next 0
      {{atBranch with cursor := MIR.State.branch atBranch.cursor (if reverted then {reverts} else {returns})}}) := by
  cases reverted <;> rfl

private theorem terminates (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (word : Word) (reverted : Bool)
    (expanded : expand frame.memory 0 {count} = .ok frame.memory) :
    let atBranch := tested (shifted (before frame predecessor owner) word)
      (if reverted then 1#1 else 0#1)
    let entry := {{atBranch with cursor := MIR.State.branch atBranch.cursor (if reverted then {reverts} else {returns})}}
    MIR.State.run 5 (CallerRootMIR.config env) functions entry = .ok
      (MIR.State.finish (if reverted then .reverted (readBytes frame.memory 0 {count}) else .success (readBytes frame.memory 0 {count}))
        entry.frame) := by
  cases reverted <;>
    simp (config := {{maxSteps := 20000}}) [MIR.State.run.eq_def, MIR.State.transition,
      MIR.State.function, MIR.State.required, functions, before, shifted, tested, MIR.State.advance,
      MIR.State.enter, MIR.State.read, MIR.State.readValue, MIR.State.Value.word, MIR.State.Scalar.word,
      MIR.State.Value.fits, MIR.State.ValueType.width, MIR.State.branch, MIR.State.next,
      MIR.State.stop, expanded, Bind.bind, Except.bind, Pure.pure, Except.pure]

theorem logical (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (selector : Word)
    (live : frame.locals.find? (fun x => x.1 == {local}) = some ({local},.scalar ⟨256,selector⟩))
    (aligned : 32 * (frame.memory.length / 32) = frame.memory.length)
    (resident : {count} ≤ frame.memory.length) (modeled : frame.memory.length ≤ memoryLimit) :
    let report := (MIR.State.run 8 (CallerRootMIR.config env) functions (before frame predecessor owner)).map
      (fun result => (result.completion,result.world))
    report =
      if Evm.shr {shift} selector = 0#256 then .ok (.success (readBytes frame.memory 0 {count}),frame.world)
      else .ok (.reverted (readBytes frame.memory 0 {count}),frame.world) := by
  let word := Evm.shr {shift} selector
  have memory := (EVM.State.Amsterdam.returnMemory frame.memory {count} aligned resident modeled).2
  dsimp only
  rw [MIR.State.run_next 7 (shiftStep env frame predecessor owner selector live)]
  simp only [Nat.not_lt_zero, ite_false, Nat.sub_zero]
  rw [MIR.State.run_next 6 (testStep env frame predecessor owner word)]
  simp only [Nat.not_lt_zero, ite_false, Nat.sub_zero]
  by_cases zero : word = 0#256
  · have zero' : Evm.shr {shift} selector = 0#256 := zero
    simp only [zero, zero', ite_true]
    have selection := chooseStep env frame predecessor owner 0#256 false
    simp only [Bool.false_eq_true, ite_false] at selection
    rw [MIR.State.run_next 5 selection]
    simp only [Nat.not_lt_zero, ite_false, Nat.sub_zero]
    have endPath := terminates env frame predecessor owner 0#256 false memory
    simp only [Bool.false_eq_true, ite_false] at endPath
    rw [endPath]
    rfl
  · have nonzero : Evm.shr {shift} selector ≠ 0#256 := zero
    simp only [zero, nonzero, ite_false]
    have selection := chooseStep env frame predecessor owner word true
    simp only [ite_true] at selection
    rw [MIR.State.run_next 5 selection]
    simp only [Nat.not_lt_zero, ite_false, Nat.sub_zero]
    have endPath := terminates env frame predecessor owner word true memory
    simp only [ite_true] at endPath
    rw [endPath]
    rfl

#print axioms logical

def checkpointed (checkpoint : Journal) (observed : MIR.State.Completion × Journal) :
    MIR.State.Completion × Journal :=
  (observed.1, match observed.1 with
    | .success _ => EVM.State.Amsterdam.finalize observed.2
    | _ => checkpoint)

theorem matched (checkpoint : Journal) (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (selector : Word) (meter : Meter)
    (live : frame.locals.find? (fun x => x.1 == {local}) = some ({local},.scalar ⟨256,selector⟩))
    (aligned : 32 * (frame.memory.length / 32) = frame.memory.length)
    (resident : {count} ≤ frame.memory.length) (modeled : frame.memory.length ≤ memoryLimit)
    (funded : (if {condition} = 0#256 then Returns.cost else Reverts.cost) ≤ meter.execution) :
    let physical := Returns.stage0 env frame.memory frame.returnData selector
    let fuel := if {condition} = 0#256 then 1+Returns.steps else 1+Reverts.steps
    let logical := (MIR.State.run 8 (CallerRootMIR.config env) functions (before frame predecessor owner)).map
      (fun result => (result.completion,result.world))
    ∃ outcome, (EVM.State.Amsterdam.run cfg fuel frame.world physical meter).map (settleRoot checkpoint) =
      .ok outcome ∧
      logical.map (checkpointed checkpoint) = .ok
        ((if {condition} = 0#256 then MIR.State.Completion.success outcome.result.data
          else .reverted outcome.result.data),outcome.result.world) := by
  dsimp only
  by_cases edge : {condition} = 0#256
  · simp only [edge, ite_true] at funded ⊢
    have executed := Returns.settled frame.world checkpoint env frame.memory frame.returnData selector meter
      aligned resident modeled edge
    simp only [funded, ite_true] at executed
    refine ⟨_,executed,?_⟩
    rw [logical env frame predecessor owner selector live aligned resident modeled]
    simp [edge, checkpointed, Returns.outcome, settleRoot, EVM.State.Amsterdam.exitKind,
      EVM.Transaction.Reservoir.FrameMeter.settle, Except.map, Pure.pure, Except.pure]
  · simp only [edge, ite_false] at funded ⊢
    have executed := Reverts.settled frame.world checkpoint env frame.memory frame.returnData selector meter
      aligned resident modeled edge
    simp only [funded, ite_true] at executed
    refine ⟨_,executed,?_⟩
    rw [logical env frame predecessor owner selector live aligned resident modeled]
    simp [edge, checkpointed, Reverts.outcome, settleRoot, EVM.State.Amsterdam.exitKind,
      EVM.Transaction.Reservoir.FrameMeter.settle, Except.map, Pure.pure, Except.pure]

#print axioms matched
end TerminalMIR
"""
