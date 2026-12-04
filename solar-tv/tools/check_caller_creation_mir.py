"""Follow the captured creation reply through its phi and the first GAS."""

import json

from check_caller_mir import creation_switch
from validator.common import Unsupported
from validator.mir_state import operands


def mark_mir_source(model, continuation):
    function, _, _, _, _, plain, salted = creation_switch(model)
    fn = next(fn for fn in model["functions"] if fn["id"] == function)
    blocks = fn["blocks"]
    left, right = (blocks[arm] for arm in (plain, salted))
    if (
        any(b["phis"] or len(b["instructions"]) != 1 for b in (left, right))
        or left["terminator"]["kind"] != "jump"
        or left["terminator"] != right["terminator"]
    ):
        raise Unsupported("creation arms do not share a single MIR continuation")
    mark_block = left["terminator"]["target"]
    left_inst, right_inst = left["instructions"][0], right["instructions"][0]
    group = blocks[mark_block]
    if len(group["phis"]) != 1 or len(group["instructions"]) != 2:
        raise Unsupported("expected one creation result phi and one metered store")
    phi = group["phis"][0]
    incoming = {edge: operand.get("index") for edge, operand in phi["incoming"]}
    mark, store = group["instructions"]
    slot = continuation["store"]["slot"]
    if (
        incoming != {plain: left_inst["result"], salted: right_inst["result"]}
        or mark["operation"].get("name") != "gas"
        or store["operation"].get("name") != "sstore"
        or store["operation"]["args"][0].get("value") != str(slot)
        or store["operation"]["args"][1].get("index") != mark["result"]
        or fn["return_buffer"] is None
    ):
        raise Unsupported(
            "creation result or mark does not reach the expected MIR store"
        )
    owner = json.dumps(fn["return_buffer"])
    plain_operands = operands(left_inst["operation"]["args"])
    salted_operands = operands(right_inst["operation"]["args"])
    source = f"""import CallerResumeMIR
import CallerAfterCreation
open SolarTV EvmRules Execution EVM.State
open MIR.AmsterdamCaller (resumeMessage)
open MIR.State (Machine)
open MIR.CallerCut (observe)
open EVM.Transaction.Reservoir (Meter)
open CallerRootMIR (config)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 1200000
attribute [local irreducible] readWord

namespace CreationMIR

def creationInst (plain : Bool) : MIR.State.Instruction :=
  if plain then ⟨some {left_inst["result"]},.word 256,some 240,.external (.raw 240),{plain_operands}⟩
  else ⟨some {right_inst["result"]},.word 256,some 245,.external (.raw 245),{salted_operands}⟩

def assigned (machine : Machine) (plain : Bool) (settled : Journal × Frame × Meter) : Machine :=
  let (world,frame,meter) := settled
  {{machine with
    cursor := MIR.State.advance machine.cursor
    frame := {{machine.frame with
      world
      memory := frame.memory
      returnData := frame.returnData
      creationIndex := machine.frame.creationIndex + 1
      messageGas := machine.frame.messageGas ++ [meter.execution]
      locals := MIR.State.put machine.frame.locals (if plain then {left_inst["result"]} else {right_inst["result"]})
        (.scalar (MIR.State.Scalar.ofWord 256 (frame.stack.headD 0)))}}}}

def arriveMark (state : Machine) (plain : Bool) : Machine :=
  {{state with cursor := ⟨{function},{mark_block},0,false,some (if plain then {plain} else {salted}),state.cursor.returnOwner⟩}}

def enterMark (state : Machine) (created : Word) : Machine :=
  {{state with
    cursor := {{state.cursor with entered := true}}
    frame := {{state.frame with
      locals := MIR.State.put state.frame.locals {phi["result"]} (.scalar (MIR.State.Scalar.ofWord 256 created))}}}}

def sampledMark (state : Machine) (gas : Nat) : Machine :=
  {{state with
    cursor := MIR.State.advance state.cursor
    frame := {{state.frame with
      locals := MIR.State.put state.frame.locals {mark["result"]} (.scalar (MIR.State.Scalar.ofWord 256 (BitVec.ofNat 256 gas)))}}}}

def sample (budget : Nat) : MIR.State.GasSample := ⟨{owner},{mark_block},1,budget⟩

def atSite (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool) : Machine :=
  let initial := AfterCallMIR.returned (AfterCallMIR.entryMachine journal env sample request) called
  AfterCallMIR.creationMachine initial (called.2.1.stack.headD 0) (readWord env.input 0) plain

theorem atMark (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool)
    (world : Journal) (frame : Frame) (meter : Meter) (work : Nat)
    (head : frame.stack.head? = some (frame.stack.headD 0)) :
    let site := atSite journal env sample request called plain
    let inst := creationInst plain
    let opcode := if plain then 240 else 245
    let resumed := assigned site plain (world,frame,meter)
    let arriving := arriveMark resumed plain
    let entered := enterMark arriving (frame.stack.headD 0)
    MIR.TransferFromEntry.instAt functions site.cursor = some inst ∧
    resumeMessage site inst opcode work (world,frame,meter) = .ok (.next work resumed) ∧
    MIR.State.transition 4 (config env) functions resumed = .ok (.next 0 arriving) ∧
    MIR.State.transition 3 (config env) functions arriving = .ok (.next 1 entered) := by
  cases plain <;> refine ⟨rfl,?_,rfl,?_⟩
  case false.refine_1 =>
    unfold resumeMessage
    dsimp only
    rw [head]
    rfl
  case true.refine_1 =>
    unfold resumeMessage
    dsimp only
    rw [head]
    rfl
  case false.refine_2 =>
    let state := arriveMark (assigned (atSite journal env sample request called false) false (world,frame,meter)) false
    change (do
      let newFrame ← MIR.State.enter (some {salted})
        [⟨{phi["result"]},.word 256,[({plain},⟨.local {left_inst["result"]},.word 256⟩),
          ({salted},⟨.local {right_inst["result"]},.word 256⟩)]⟩] state.frame
      pure (MIR.State.Transition.next 1 ⟨{{state.cursor with entered := true}},state.stack,newFrame⟩)) =
      .ok (.next 1 (enterMark state (frame.stack.headD 0)))
    have value : MIR.State.readValue state.frame ⟨.local {right_inst["result"]},.word 256⟩ =
        .ok (.scalar (MIR.State.Scalar.ofWord 256 (frame.stack.headD 0))) := by rfl
    dsimp [state, arriveMark] at value
    have enteredFrame : MIR.State.enter state.cursor.predecessor
        [⟨{phi["result"]},.word 256,[({plain},⟨.local {left_inst["result"]},.word 256⟩),
          ({salted},⟨.local {right_inst["result"]},.word 256⟩)]⟩] state.frame =
        .ok (enterMark state (frame.stack.headD 0)).frame := by
      simp [MIR.State.enter, state, arriveMark, value, enterMark, MIR.State.ValueType.same,
        List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure]
    rw [show state.cursor.predecessor = some {salted} by rfl] at enteredFrame
    rw [enteredFrame]
    rfl
  case true.refine_2 =>
    let state := arriveMark (assigned (atSite journal env sample request called true) true (world,frame,meter)) true
    change (do
      let newFrame ← MIR.State.enter (some {plain})
        [⟨{phi["result"]},.word 256,[({plain},⟨.local {left_inst["result"]},.word 256⟩),
          ({salted},⟨.local {right_inst["result"]},.word 256⟩)]⟩] state.frame
      pure (MIR.State.Transition.next 1 ⟨{{state.cursor with entered := true}},state.stack,newFrame⟩)) =
      .ok (.next 1 (enterMark state (frame.stack.headD 0)))
    have value : MIR.State.readValue state.frame ⟨.local {left_inst["result"]},.word 256⟩ =
        .ok (.scalar (MIR.State.Scalar.ofWord 256 (frame.stack.headD 0))) := by rfl
    dsimp [state, arriveMark] at value
    have enteredFrame : MIR.State.enter state.cursor.predecessor
        [⟨{phi["result"]},.word 256,[({plain},⟨.local {left_inst["result"]},.word 256⟩),
          ({salted},⟨.local {right_inst["result"]},.word 256⟩)]⟩] state.frame =
        .ok (enterMark state (frame.stack.headD 0)).frame := by
      simp [MIR.State.enter, state, arriveMark, value, enterMark, MIR.State.ValueType.same,
        List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure]
    rw [show state.cursor.predecessor = some {plain} by rfl] at enteredFrame
    rw [enteredFrame]
    rfl

theorem throughMark (journal : Journal) (env : World.Environment) (request last : Nat)
    (called : Journal × Frame × Meter) (plain : Bool)
    (world : Journal) (frame : Frame) (meter : Meter) (budget : Nat) :
    let site := atSite journal env request last called plain
    let resumed := assigned site plain (world,frame,meter)
    let arriving := arriveMark resumed plain
    let entered := enterMark arriving (frame.stack.headD 0)
    let next := sampledMark entered (budget-2)
    if budget < 2 then
      MIR.State.gasTraceStep 1 (config env) functions entered [sample budget] =
        .ok (.finished (MIR.State.finish .outOfGas entered.frame),[])
    else
      MIR.State.gasTraceStep 1 (config env) functions entered [sample budget] = .ok (.next 0 next,[]) ∧
      observe (config env) functions [85] 1 next = .ok (physical world
        (BeforeStore.endpoint env frame.memory frame.returnData (BitVec.ofNat 256 (budget-2))
          (frame.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)) 2) := by
  dsimp only
  let site := atSite journal env request last called plain
  let resumed := assigned site plain (world,frame,meter)
  let arriving := arriveMark resumed plain
  let entered := enterMark arriving (frame.stack.headD 0)
  have ready : 90 ∈ (config env).available := by
    exact List.mem_filter.mpr ⟨List.mem_range.mpr (by decide),rfl⟩
  obtain ⟨body,markSite,ownerEq⟩ : ∃ body, MIR.State.gasSite functions entered.cursor =
      some (body,1,⟨some {mark["result"]}, .word 256, some 90, .context .gasSample, []⟩) ∧
      body.returnBuffer = some {owner} := by
    cases plain <;> exact ⟨_,rfl,rfl⟩
  have block : entered.cursor.block = {mark_block} := by cases plain <;> rfl
  by_cases short : budget < 2
  · simp only [short, ↓reduceIte]
    change MIR.State.gasTraceStep 1 (config env) functions entered [sample budget] = _
    unfold MIR.State.gasTraceStep
    rw [markSite]
    simp [ownerEq, block, sample, ready, short] <;> rfl
  · simp only [short, ↓reduceIte]
    constructor
    · change MIR.State.gasTraceStep 1 (config env) functions entered [sample budget] = _
      unfold MIR.State.gasTraceStep
      rw [markSite]
      simp [ownerEq, block, sample, short]
      have priced : MIR.State.transition 1 (CallerRootMIR.priced env budget) functions entered =
            .ok (.next 0 (sampledMark entered (budget-2))) := by
        let op : MIR.State.Instruction := ⟨some {mark["result"]},.word 256,some 90,.context .gasSample,[]⟩
        let pricedCfg := CallerRootMIR.priced env budget
        have instruction : MIR.State.instruction pricedCfg entered.frame op =
              .ok (.returned (none,(sampledMark entered (budget-2)).frame)) := by
          change (do
            let result ← MIR.State.layoutOperation pricedCfg entered.frame .gasSample []
            match result with
            | .returned (word,frame) => MIR.State.assign frame (some {mark["result"]}) (.word 256) word
            | .reverted data => return .reverted data
            | .invalid => return .invalid) = _
          simp [pricedCfg, MIR.State.layoutOperation, CallerRootMIR.priced, short,
            MIR.State.required, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl
        change (do
          let result ← MIR.State.instruction pricedCfg entered.frame op
          match result with
          | .returned (_,frame) => MIR.State.next (MIR.State.advance entered.cursor) [] frame
          | .reverted data => MIR.State.stop (.reverted (MIR.State.failureData data)) entered.frame
          | .invalid => MIR.State.stop .invalid entered.frame) = _
        rw [instruction]
        rfl
      change Except.map (fun a => (a, ([] : List MIR.State.GasSample)))
        (MIR.State.transition 1 (CallerRootMIR.priced env budget) functions entered) = _
      have head : frame.stack.head?.getD (0#256) = frame.stack.headD 0 := by
        cases frame.stack <;> rfl
      rw [priced]
      simp only [Except.map, head] <;> rfl
    · cases plain <;> rw [MIR.CallerCut.observe.eq_def] <;> rfl

private theorem configEnvironment (env : World.Environment) (zero : env.value = 0#256) :
    (config env).environment = env := by
  cases env
  simp_all [config]

theorem throughStore (journal : Journal) (env : World.Environment) (request last : Nat)
    (called : Journal × Frame × Meter) (plain : Bool)
    (world : Journal) (frame : Frame) (meter storeMeter : Meter) (budget : Nat)
    (after : EVM.State.Amsterdam.CallerTrace.Point)
    (accesses : List EVM.Transaction.BlockAccess.Access) (zero : env.value = 0#256)
    (action : Amsterdam.instruction cfg world
      (BeforeStore.endpoint env frame.memory frame.returnData (BitVec.ofNat 256 (budget-2))
        (frame.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)) storeMeter =
      .ok (.next after.world after.frame after.meter,accesses)) :
    let site := atSite journal env request last called plain
    let resumed := assigned site plain (world,frame,meter)
    let entered := enterMark (arriveMark resumed plain) (frame.stack.headD 0)
    let marked := sampledMark entered (budget-2)
    let direct := {{marked.frame with world := {{after.world with refund := marked.frame.world.refund}}}}
    MIR.State.transition 0 (config env) functions marked =
      .ok (.next 0 {{marked with cursor := MIR.State.advance marked.cursor,frame := direct}}) ∧
    after.frame.memory = marked.frame.memory := by
  dsimp only
  let site := atSite journal env request last called plain
  let resumed := assigned site plain (world,frame,meter)
  let entered := enterMark (arriveMark resumed plain) (frame.stack.headD 0)
  let marked := sampledMark entered (budget-2)
  let mark := BitVec.ofNat 256 (budget-2)
  let before := BeforeStore.endpoint env frame.memory frame.returnData mark
    (frame.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)
  let direct := {{marked.frame with world := {{after.world with refund := marked.frame.world.refund}}}}
  have aligned := MIR.AmsterdamCaller.sstore_resumed (config env) cfg marked.frame
    ⟨world,before,storeMeter⟩ after {slot}#256 mark [frame.stack.headD 0,called.2.1.stack.headD 0,readWord env.input 0]
    accesses rfl rfl rfl rfl rfl (by change 3 ≤ 1024; decide) (configEnvironment env zero) rfl rfl action
  refine ⟨?_,aligned.2⟩
  let inst : MIR.State.Instruction :=
    ⟨none,.word 0,some 85,.storage false true,{operands(store["operation"]["args"])}⟩
  have store : MIR.State.instruction (config env) marked.frame inst = .ok (.returned (none,direct)) := by
    change (do
      let result ← MIR.State.storageOperation (config env) marked.frame false true [{slot}#256,mark]
      match result with
      | .returned (word,frame) => MIR.State.assign frame none (.word 0) word
      | .reverted data => return .reverted data
      | .invalid => return .invalid) = _
    rw [aligned.1]
    rfl
  change (do
    let result ← MIR.State.instruction (config env) marked.frame inst
    match result with
    | .returned (_,frame) => MIR.State.next (MIR.State.advance marked.cursor) [] frame
    | .reverted data => MIR.State.stop (.reverted (MIR.State.failureData data)) marked.frame
    | .invalid => MIR.State.stop .invalid marked.frame) = _
  rw [store]
  rfl

#print axioms atMark
#print axioms throughMark
#print axioms throughStore

end CreationMIR
"""
    return source, {"function": function, "block": mark_block, "gas": 1, "store": 2}
