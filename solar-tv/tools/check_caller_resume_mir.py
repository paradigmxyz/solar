"""Discover the captured MIR slice from the first CALL to both creation sites."""

from check_caller_mir import creation_switch
from check_caller_root_mir import propose
from validator.common import Unsupported
from validator.mir_state import operands as lean_operands


def resume_mir_source(model, entry, condition):
    gas_pcs = (entry["first_gas"]["pc"], entry["second_gas"]["pc"])
    stages, _, _, call = propose(model, gas_pcs)
    reached = stages[-1]
    fn, block, index, _, guard, ordinary, salted = creation_switch(model)
    if (fn, block) != (reached.function, reached.block):
        raise Unsupported(
            "first value call does not lead directly to the MIR creation switch"
        )
    function = next(item for item in model["functions"] if item["id"] == fn)
    instructions = function["blocks"][block]["instructions"][
        reached.position + 1 : index
    ]
    if len(instructions) != 2:
        raise Unsupported(
            "expected a call result conversion and an initcode store before creation"
        )
    cast, store = instructions
    if (
        call["type"]["bits"] != 1
        or cast["type"]["bits"] != 256
        or cast["operation"]["kind"] != "word"
        or cast["operation"]["args"][0].get("index") != call["result"]
        or store["operation"].get("name") != "mstore"
    ):
        raise Unsupported("MIR call-resume slice has an unexpected operation")
    addr, value = store["operation"]["args"]
    if any(
        operand["kind"] != "constant" or operand["type"]["bits"] != 256
        for operand in (addr, value)
    ):
        raise Unsupported("MIR initcode store needs a fixed address and word")
    addr, value = int(addr["value"]), int(value["value"])
    size = entry["call"]["resumed_memory"]
    if addr + 32 > size:
        raise Unsupported("MIR initcode store extends resumed call memory")
    stored = lean_operands(store["operation"]["args"])
    source = f"""import CallerResume
import CallerRootMIR
import CallerCutsMIR
open SolarTV EvmRules Execution EVM.State
open EVM.Transaction.Reservoir (Meter)
open MIR.CallerCut (observe observeNext)
open MIR.PricedEntry (toMessage toMessage_step)
open MIR.AmsterdamCaller (resumeMessage resumeMessage_boundary)
open MIR.State (Machine)
open CallerRootMIR (config)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 1000000
attribute [local irreducible] readWord

namespace AfterCallMIR

def inst : MIR.State.Instruction := ⟨some {call["result"]},.word 1,some 241,.external (.raw 241),CallerRootMIR.callOperands⟩
abbrev entryMachine := CallerRootMIR.stage{len(stages) - 1}

def returned (before : Machine) (settled : Journal × Frame × Meter) : Machine :=
  let (world,frame,meter) := settled
  {{before with
    cursor := MIR.State.advance before.cursor
    frame := {{before.frame with
      world
      memory := frame.memory
      returnData := frame.returnData
      messageGas := before.frame.messageGas ++ [meter.execution]
      locals := MIR.State.put before.frame.locals {call["result"]} (.scalar (MIR.State.Scalar.ofWord 1 (frame.stack.headD 0)))}}}}

theorem boundReply (journal : Journal) (env : World.Environment) (sample request work : Nat)
    (world : Journal) (frame : Frame) (meter : Meter)
    (head : frame.stack.head? = some (frame.stack.headD 0)) :
    let before := entryMachine journal env sample request
    MIR.TransferFromEntry.instAt functions before.cursor = some inst ∧
      resumeMessage before inst 241 work (world,frame,meter) =
        .ok (.next work (returned before (world,frame,meter))) := by
  refine ⟨rfl,?_⟩
  unfold resumeMessage
  dsimp only
  rw [head]
  rfl

def castResult (state : Machine) (value : Word) : Machine :=
  {{state with
    cursor := MIR.State.advance state.cursor
    frame := {{state.frame with
      locals := MIR.State.put state.frame.locals {cast["result"]} (.scalar (MIR.State.Scalar.ofWord 256 (MIR.State.widenBits (value.setWidth 1))))}}}}

def storeCode (state : Machine) : Machine :=
  {{state with
    cursor := MIR.State.advance state.cursor
    frame := {{state.frame with
      memory := EVM.SpillLayout.put state.frame.memory {size} {addr} {value}#256}}}}

def maskSelector (state : Machine) (selector : Word) : Machine :=
  {{state with
    cursor := MIR.State.advance state.cursor
    frame := {{state.frame with
      locals := MIR.State.put state.frame.locals {guard} (.scalar ⟨256,Evm.and selector 1⟩)}}}}

def creationMachine (initial : Machine) (first selector : Word) (plain : Bool) : Machine :=
  let masked := maskSelector (storeCode (castResult initial first)) selector
  let branched := MIR.State.branch masked.cursor (if plain then {ordinary} else {salted})
  {{masked with cursor := {{branched with entered := true}}}}

theorem reachedCreation (journal : Journal) (env : World.Environment) (sample request : Nat)
    (world : Journal) (frame : Frame) (meter : Meter)
    (extent : frame.memory.length = {size}) (plain : Bool)
    (key : if plain then Evm.and (readWord env.input 0) 1 = 0#256
      else Evm.and (readWord env.input 0) 1 ≠ 0#256) :
    let first := frame.stack.headD 0
    let selector := readWord env.input 0
    let state := returned (entryMachine journal env sample request) (world,frame,meter)
    let mem := (AfterCall.endpoint env frame.memory frame.returnData first selector).memory
    toMessage (config env) functions 6 state [] = .ok ⟨creationMachine state first selector plain,0,[]⟩ ∧
    observe (config env) functions [240,245] 6 state =
      if plain then .ok (CreationMIR.physical world
        (chooseCreationFallthrough.endpoint env mem frame.returnData first selector) 3)
      else .ok (CreationMIR.physical world
        (chooseCreationTaken.endpoint env mem frame.returnData first selector) 4) := by
  dsimp only
  let first := frame.stack.headD 0
  let selector := readWord env.input 0
  let initial := returned (entryMachine journal env sample request) (world,frame,meter)
  let cast := castResult initial first
  let stored := storeCode cast
  let masked := maskSelector stored selector
  have stepCast : MIR.State.transition 5 (config env) functions initial = .ok (.next 0 cast) := by rfl
  have stepStore : MIR.State.transition 4 (config env) functions cast = .ok (.next 0 stored) := by
    let inst : MIR.State.Instruction := ⟨none,.word 0,some 82,.memory .store,{stored}⟩
    have length : 32 * requiredWords cast.frame.memory ({addr}#256).toNat 32 = {size} := by
      change 32 * requiredWords frame.memory ({addr}#256).toNat 32 = {size}
      simp [requiredWords, memoryWords, extent]
    have write := CallerRootMIR.storeAt (config env) cast.frame ({addr}#256) {size} ({value}#256) length (by decide)
    have acted : MIR.State.instruction (config env) cast.frame inst =
        .ok (.returned (none,stored.frame)) := by
      change (do
        let result ← MIR.State.memoryOperation (config env) cast.frame .store [{addr}#256,{value}#256]
        match result with
        | .returned (word,next) => MIR.State.assign next none (.word 0) word
        | .reverted data => return .reverted data
        | .invalid => return .invalid) = _
      rw [write]
      rfl
    change (do
      let result ← MIR.State.instruction (config env) cast.frame inst
      match result with
      | .returned (_,frame) => MIR.State.next (MIR.State.advance cast.cursor) [] frame
      | .reverted data => MIR.State.stop (.reverted (MIR.State.failureData data)) cast.frame
      | .invalid => MIR.State.stop .invalid cast.frame) = _
    rw [acted]
    rfl
  have stepMask : MIR.State.transition 3 (config env) functions stored = .ok (.next 0 masked) := by rfl
  let target := if plain then {ordinary} else {salted}
  let branched : Machine := {{masked with cursor := MIR.State.branch masked.cursor target}}
  let entered : Machine := {{branched with cursor := {{branched.cursor with entered := true}}}}
  have stepBranch : MIR.State.transition 2 (config env) functions masked = .ok (.next 0 branched) := by
    change (do
      let target ← (if 0#256 = Evm.and selector 1 then .ok {ordinary} else .ok {salted} : Except String Nat)
      MIR.State.next (MIR.State.branch masked.cursor target) [] masked.frame) = _
    cases plain
    · have nonzero : ¬ (0#256 = Evm.and selector 1) := Ne.symm key
      rw [ite_eq_right nonzero]
      rfl
    · have zero : 0#256 = Evm.and selector 1 := Eq.symm key
      rw [ite_eq_left zero]
      rfl
  have stepEnter : MIR.State.transition 1 (config env) functions branched = .ok (.next 0 entered) := by
    cases plain <;> rfl
  have noSite : ((MIR.TransferFromEntry.instAt functions branched.cursor).bind (·.opcode)).all
      (fun opcode => ![240,245].contains opcode) = true := by cases plain <;> rfl
  constructor
  · change toMessage (config env) functions 6 initial [] = _
    rw [toMessage_step _ _ 5 _ _ _ rfl rfl stepCast]
    rw [toMessage_step _ _ 4 _ _ _ rfl rfl stepStore]
    rw [toMessage_step _ _ 3 _ _ _ rfl rfl stepMask]
    rw [toMessage_step _ _ 2 _ _ _ rfl rfl stepBranch]
    cases plain <;> rw [toMessage_step _ _ 1 _ _ _ rfl rfl stepEnter] <;> rfl
  · change observe (config env) functions [240,245] 6 initial = _
    rw [observeNext (config env) functions [240,245] 5 initial cast rfl 0 (Nat.zero_le _) stepCast]
    rw [observeNext (config env) functions [240,245] 4 cast stored rfl 0 (Nat.zero_le _) stepStore]
    rw [observeNext (config env) functions [240,245] 3 stored masked rfl 0 (Nat.zero_le _) stepMask]
    rw [observeNext _ _ [240,245] 2 _ _ rfl 0 (Nat.zero_le _) stepBranch]
    rw [observeNext _ _ [240,245] 1 _ _ noSite 0 (Nat.zero_le _) stepEnter]
    cases plain <;> rw [MIR.CallerCut.observe.eq_def] <;> rfl

def Joined (journal : Journal) (env : World.Environment) (sample request work : Nat)
    (settled : Journal × Frame × Meter) : Prop :=
  let (world,frame,_) := settled
  let first := frame.stack.headD 0
  let selector := readWord env.input 0
  let logical := entryMachine journal env sample request
  let next := returned logical settled
  let mem := (AfterCall.endpoint env frame.memory frame.returnData first selector).memory
  MIR.TransferFromEntry.instAt functions logical.cursor = some inst ∧
  resumeMessage logical inst 241 work settled = .ok (.next work next) ∧
  AfterCall.reachesCreation world env frame ∧
  if {condition} = 0#256 then
    toMessage (config env) functions 6 next [] = .ok ⟨creationMachine next first selector true,0,[]⟩ ∧
    observe (config env) functions [240,245] 6 next = .ok (CreationMIR.physical world
      (chooseCreationFallthrough.endpoint env mem frame.returnData first selector) 3)
  else
    toMessage (config env) functions 6 next [] = .ok ⟨creationMachine next first selector false,0,[]⟩ ∧
    observe (config env) functions [240,245] 6 next = .ok (CreationMIR.physical world
      (chooseCreationTaken.endpoint env mem frame.returnData first selector) 4)

private theorem join (journal : Journal) (env : World.Environment) (sample request work : Nat)
    (world : Journal) (frame : Frame) (meter : Meter) (extent : frame.memory.length = {size})
    (layout : frame.stack = [frame.stack.headD 0,readWord env.input 0])
    (path : AfterCall.reachesCreation world env frame) :
    Joined journal env sample request work (world,frame,meter) := by
  have head : frame.stack.head? = some (frame.stack.headD 0) := by rw [layout] <;> rfl
  have call := boundReply journal env sample request work world frame meter head
  refine ⟨call.1,call.2,path,?_⟩
  let selector := readWord env.input 0
  have splitKey : Evm.sub 0 (Evm.and selector 1) = 0#256 ↔ Evm.and selector 1 = 0#256 := by
    simp [Evm.sub, BitVec.neg_eq_zero_iff]
  split
  · rename_i edge
    exact reachedCreation journal env sample request world frame meter extent true (splitKey.mp edge)
  · rename_i edge
    exact reachedCreation journal env sample request world frame meter extent false (fun value => edge (splitKey.mpr value))

theorem fromCall (journal : Journal) (env : World.Environment) (sample request : Nat)
    (meter : Meter) (step : Amsterdam.Step) (accesses : List EVM.Transaction.BlockAccess.Access)
    (action : Amsterdam.instruction cfg journal
      (callFrame env (BitVec.ofNat 256 sample) (BitVec.ofNat 256 request)) meter = .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame meter => Joined journal env sample request 0 (world,frame,meter)
    | .child child => ∀ outcome, Joined journal env sample request outcome.result.work (child.finish outcome) := by
  let first := BitVec.ofNat 256 sample
  let second := BitVec.ofNat 256 request
  have path := AfterCall.fromCall journal env first second meter step accesses action
  have memory := callMemory journal env first second meter step accesses action
  have layout := callContinuation journal env first second meter step accesses action
  cases step with
  | done => trivial
  | next world frame after =>
    exact join journal env sample request 0 world frame after memory.1 layout.2.2.2 path.1
  | child child =>
    intro outcome
    rcases settled : child.finish outcome with ⟨world,frame,after⟩
    have extent := (memory outcome).1
    have stack := (layout outcome).2.2.2
    have branch := (path outcome).1
    change AfterCall.reachesCreation (child.finish outcome).1 env (child.finish outcome).2.1 at branch
    rw [settled] at extent stack branch
    exact join journal env sample request outcome.result.work world frame after
      extent stack branch

theorem throughMatchedChild (journal : Journal) (env : World.Environment)
    (sample request fuel : Nat) (meter : Meter)
    (physical logical : Amsterdam.Child) (accesses logicalAccesses : List EVM.Transaction.BlockAccess.Access)
    (logicalAction : Amsterdam.Action)
    (physicalEntry : Amsterdam.instruction cfg journal
      (callFrame env (BitVec.ofNat 256 sample) (BitVec.ofNat 256 request)) meter =
        .ok (.child physical,accesses))
    (logicalEntry : logicalAction = .ok (.child logical,logicalAccesses))
    (agreement : Amsterdam.MessageAgreement cfg
      (Amsterdam.instruction cfg journal
        (callFrame env (BitVec.ofNat 256 sample) (BitVec.ofNat 256 request)) meter) logicalAction) :
    physical.run cfg fuel = logical.run cfg fuel ∧
    ∀ outcome, Joined journal env sample request outcome.result.work (physical.finish outcome) ∧
      resumeMessage (entryMachine journal env sample request) inst 241 outcome.result.work
          (logical.finish outcome) =
        .ok (.next outcome.result.work (returned (entryMachine journal env sample request) (physical.finish outcome))) := by
  obtain ⟨execution,settlements⟩ := agreement.child fuel physical logical accesses logicalAccesses physicalEntry logicalEntry
  refine ⟨execution,?_⟩
  intro outcome
  have joined := fromCall journal env sample request meter (.child physical) accesses physicalEntry outcome
  have boundary := settlements outcome
  have resumed :
      resumeMessage (entryMachine journal env sample request) inst 241 outcome.result.work (physical.finish outcome) =
        resumeMessage (entryMachine journal env sample request) inst 241 outcome.result.work (logical.finish outcome) := by
    rcases before : physical.finish outcome with ⟨world,frame,pool⟩
    rcases after : logical.finish outcome with ⟨nextWorld,nextFrame,nextPool⟩
    rw [before,after] at boundary
    exact resumeMessage_boundary _ _ _ _ _ _ _ _ _ _ boundary
  refine ⟨joined,resumed.symm.trans ?_⟩
  rcases settled : physical.finish outcome with ⟨world,frame,pool⟩
  change Joined journal env sample request outcome.result.work (physical.finish outcome) at joined
  rw [settled] at joined
  exact joined.2.1

#print axioms boundReply
#print axioms fromCall
#print axioms throughMatchedChild
end AfterCallMIR
"""
    return source, {
        "function": fn,
        "block": block,
        "call": reached.position,
        "switch": index + 1,
    }
