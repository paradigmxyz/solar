"""Find the first MIR loop call and instantiate symbolic call preparation."""

from check_caller_loop import Cursor, Cut, Value, explore, put
from check_caller_mir import creation_switch
from validator.common import Unsupported
from validator.mir_state import operands


def first_request_source(model, continuation):
    function, _, _, _, _, plain, _ = creation_switch(model)
    fn = next(fn for fn in model["functions"] if fn["id"] == function)
    blocks = fn["blocks"]
    store_block = blocks[plain]["terminator"]["target"]
    start = Cut(Cursor(store_block, len(blocks[store_block]["instructions"]), True), {})
    routes = explore(blocks, start, {"gas", "mstore"})
    reached = []
    for prefix, cut, _ in routes:
        block = blocks[cut.cursor.block]
        instructions = block["instructions"]
        pos = cut.cursor.instruction
        if (
            instructions[pos]["operation"].get("name") == "gas"
            and pos + 1 < len(instructions)
            and instructions[pos + 1]["operation"].get("name") == "staticcall"
        ):
            reached.append((prefix, block, cut, instructions[pos + 1]))
    if len(reached) != 1:
        raise Unsupported("no unique first MIR STATICCALL after creation")
    prefix, block, cut, call = reached[0]
    gas_index = cut.cursor.instruction + len(block["phis"])
    fuel = sum(1 + work for _, work in prefix) + 2
    gas_result = block["instructions"][cut.cursor.instruction]["result"]
    pc = continuation["first_iteration"]["pcs"][-1]
    sampled = Cut(
        cut.cursor.next(),
        put(cut.locals, gas_result, Value(256, "(BitVec.ofNat 256 requested)")),
    )
    stages = [old for old, _ in prefix] + [cut, sampled]
    moves = [work for _, work in prefix] + [0]
    stage_definitions = "".join(
        stage_source(index, function, stage) for index, stage in enumerate(stages)
    )
    advance_definitions, reductions = path_steps(moves, fuel, pc, gas_index)
    last_stage = len(stages) - 1
    source = f"""import CallerMarkMIR
open SolarTV EvmRules Execution EVM.State
open EVM.Transaction.Reservoir (Meter)
open MIR.PricedEntry (toMessage toMessage_step toMessage_work toMessage_sample toMessage_atCall)
open MIR.State (Machine)
open CallerRootMIR (config)
set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 6000000
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
attribute [local irreducible] readWord wordBytes

namespace FirstLoopMIR

{stage_definitions}
{advance_definitions}
def callOperands : List MIR.State.Operand := {operands(call["operation"]["args"])}

abbrev firstMachine := stage{last_stage}

theorem reached (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (remaining requested : Nat) (created first selector : Word) :
    ∃ cut : MIR.PricedEntry.MessageCut,
      toMessage (config env) functions (remaining+{fuel}) (stage0 frame predecessor owner requested)
        [({pc},requested+2)] = .ok cut ∧
      cut.machine = firstMachine frame predecessor owner requested ∧
      cut.fuel = remaining ∧
      cut.samples = [⟨{function},{cut.cursor.block},{gas_index},{pc},requested+2⟩] ∧
      MIR.TransferFromEntry.instAt functions cut.machine.cursor =
        some ⟨some {call["result"]},.word 1,some 250,.external (.raw 250),callOperands⟩ ∧
      cut.machine.frame.world = frame.world ∧ cut.machine.frame.memory = frame.memory ∧
      cut.machine.frame.returnData = frame.returnData ∧
      MIR.State.messageArguments (config env) cut.machine.frame (.raw 250) callOperands =
        .ok (250,((firstStaticCall env frame.memory frame.returnData (BitVec.ofNat 256 requested)
          created first selector).stack.take 6).drop 1,cut.machine.frame,some (BitVec.ofNat 256 requested)) := by
  let machine := stage{last_stage} frame predecessor owner requested
  refine ⟨⟨machine,remaining,[⟨{function},{cut.cursor.block},{gas_index},{pc},requested+2⟩]⟩,
    ?_,rfl,rfl,rfl,rfl,rfl,rfl,rfl,?_⟩
  · {reductions}
    rw [toMessage_atCall (config env) functions remaining _
      (some {call["result"]}) (some 250) (.word 1) (.raw 250) callOperands rfl]
    rfl
  · unfold machine stage{last_stage}
    rfl

def logicalCall (env : World.Environment) (cut : MIR.PricedEntry.MessageCut) (meter : Meter) := do
  let (opcode,args,logical,request) ←
    MIR.State.messageArguments (config env) cut.machine.frame (.raw 250) callOperands
  let gas ← MIR.State.required request "missing explicit MIR call request"
  Amsterdam.instruction cfg logical.world
    {{environment := (config env).environment, code := [BitVec.ofNat 8 opcode],
      stack := gas :: args, memory := logical.memory, returnData := logical.returnData,
      gas := meter.execution}} meter

theorem prepared (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (remaining : Nat) (meter : Meter)
    (created first selector : Word) (zero : env.value = 0#256) :
    let requested := BitVec.ofNat 256 meter.execution
    let physical := firstStaticCall env frame.memory frame.returnData requested created first selector
    ∃ cut : MIR.PricedEntry.MessageCut,
      toMessage (config env) functions (remaining+{fuel}) (stage0 frame predecessor owner meter.execution)
        [({pc},meter.execution+2)] = .ok cut ∧
      Amsterdam.MessageAgreement cfg
        (Amsterdam.instruction cfg frame.world physical meter) (logicalCall env cut meter) := by
  let requested := BitVec.ofNat 256 meter.execution
  let physical := firstStaticCall env frame.memory frame.returnData requested created first selector
  obtain ⟨cut, trace, _, _, _, _, world, memory, data, args⟩ :=
    reached env frame predecessor owner remaining meter.execution created first selector
  have envEq : (config env).environment = env := by cases env; simp_all [config]
  refine ⟨cut,trace,Amsterdam.MessageAgreement.of_boundary cfg _ _ ?_⟩
  unfold logicalCall
  exact MIR.AmsterdamCaller.call_boundary (config env) cfg cut.machine.frame cut.machine.frame (.raw 250)
    callOperands ((physical.stack.take 6).drop 1) 250 ⟨frame.world,physical,meter⟩ requested
    (Or.inr (Or.inr (Or.inr rfl))) args rfl rfl rfl
    (of_decide_eq_true rfl) (of_decide_eq_true rfl) rfl envEq world memory data

#print axioms reached
#print axioms prepared
{funded_store_source(fuel, pc)}
end FirstLoopMIR
"""
    site = {"function": function, "block": cut.cursor.block}
    return source, {
        **site,
        "gas": gas_index,
        "call": gas_index + 1,
        "fuel": fuel,
        "last_stage": last_stage,
    }


def stage_source(index, function, stage):
    cursor = stage.cursor
    bindings = "frame.locals"
    for key, value in reversed(stage.locals.items()):
        bindings = (
            f"MIR.State.put ({bindings}) {key} (.scalar ⟨{value.bits},{value.term}⟩)"
        )
    predecessor = "predecessor" if index == 0 else f"some {cursor.predecessor}"
    return f"""
def stage{index} (frame : MIR.State.Frame) (predecessor owner : Option Nat) (requested : Nat) : Machine :=
  ⟨⟨{function},{cursor.block},{cursor.instruction},{str(cursor.entered).lower()},{predecessor},owner⟩,[],
    {{frame with locals := {bindings}}}⟩
"""


def path_steps(moves, fuel, pc, gas_index):
    advances, rewrites = [], []
    current = fuel
    for index, work in enumerate(moves):
        after = current - 1 - work
        gas = index == len(moves) - 1
        config = "CallerRootMIR.priced env (requested+2)" if gas else "config env"
        tactic = f"""
  first
  | rfl
  | have available : 90 ∈ (config env).available :=
      List.mem_filter.mpr ⟨List.mem_range.mpr (by decide),rfl⟩
    have funded : ¬ requested+2 < 2 := by omega
    simp (config := {{maxSteps := 20000}}) [stage{index}, stage{index + 1}, functions,
      MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.read,
      MIR.State.readBits, MIR.State.readValue, MIR.State.Value.word, MIR.State.Value.fits,
      MIR.State.Scalar.ofWord, MIR.State.Scalar.word, MIR.State.ValueType.width,
      MIR.State.ValueType.same, MIR.State.enter, MIR.State.put, MIR.State.instruction,
      MIR.State.operation, MIR.State.value, MIR.State.assign, MIR.State.assignValue,
      MIR.State.effect, MIR.State.next, MIR.State.advance, MIR.State.branch,
      MIR.State.wordBits, MIR.State.widenBits, MIR.eval, MIR.compare,
      MIR.State.layoutOperation, CallerRootMIR.priced, available, funded,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl
"""
        advances.append(f"""
theorem advance{index} (env : World.Environment) (frame : MIR.State.Frame)
    (predecessor owner : Option Nat) (remaining requested : Nat) :
    MIR.State.transition (remaining+{current - 1}) ({config}) functions
      (stage{index} frame predecessor owner requested) =
        .ok (.next {work} (stage{index + 1} frame predecessor owner requested)) := by{tactic}
""")
        advance = f"(advance{index} env frame predecessor owner remaining requested)"
        if gas:
            rewrites.append(
                f"  rw [toMessage_sample (config env) functions (remaining+{after}) _ _ [] "
                f"{pc} (requested+2) {gas_index} _ _ rfl rfl {advance}]"
            )
        elif work:
            rewrites.append(
                f"  rw [toMessage_work (config env) functions (remaining+{after}) {work} "
                f"_ _ _ rfl rfl {advance}]"
            )
        else:
            rewrites.append(
                f"  rw [toMessage_step (config env) functions (remaining+{after}) "
                f"_ _ _ rfl rfl {advance}]"
            )
        current = after
    return "".join(advances), "\n    ".join(rw.strip() for rw in rewrites)


def funded_store_source(fuel, pc):
    return f"""
theorem throughFundedStore (journal : Journal) (env : World.Environment) (request last : Nat)
    (called : Journal × Frame × Meter) (plain : Bool)
    (world : Journal) (frame : Frame) (creationMeter storeMeter : Meter) (budget remaining : Nat)
    (after : Amsterdam.CallerTrace.Point)
    (accesses : List EVM.Transaction.BlockAccess.Access) (zero : env.value = 0#256)
    (action : Amsterdam.instruction cfg world
      (BeforeStore.endpoint env frame.memory frame.returnData (BitVec.ofNat 256 (budget-2))
        (frame.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)) storeMeter =
      .ok (.next after.world after.frame after.meter,accesses))
    (funded : AfterStore.cost + 2 ≤ after.meter.execution) :
    let created := frame.stack.headD 0
    let first := called.2.1.stack.headD 0
    let selector := readWord env.input 0
    let mark := BitVec.ofNat 256 (budget-2)
    let site := CreationMIR.atSite journal env request last called plain
    let resumed := CreationMIR.assigned site plain (world,frame,creationMeter)
    let entered := CreationMIR.enterMark (CreationMIR.arriveMark resumed plain) created
    let marked := CreationMIR.sampledMark entered (budget-2)
    let direct := {{marked.frame with world := {{after.world with refund := marked.frame.world.refund}}}}
    let next := {{marked with
      cursor := MIR.State.advance marked.cursor
      frame := {{marked.frame with world := after.world}}}}
    let loopMeter := {{after.meter with execution := after.meter.execution-AfterStore.cost}}
    let callMeter := {{loopMeter with execution := loopMeter.execution-2}}
    let call := firstStaticCall env frame.memory frame.returnData (BitVec.ofNat 256 callMeter.execution)
      created first selector
    MIR.State.transition 0 (config env) functions marked =
      .ok (.next 0 {{marked with cursor := MIR.State.advance marked.cursor,frame := direct}}) ∧
    Amsterdam.ExecutionPrefix cfg after.world {{after.frame with gas := 0}} after.world
      (AfterStore.endpoint env frame.memory frame.returnData created first selector)
      AfterStore.steps AfterStore.cost ∧
    Amsterdam.instruction cfg after.world
      (AfterStore.endpoint env frame.memory frame.returnData created first selector) loopMeter =
      .ok (.next after.world {{call with gas := callMeter.execution}} callMeter,[]) ∧
    ∃ cut : MIR.PricedEntry.MessageCut,
      toMessage (config env) functions (remaining+{fuel}) next [({pc},loopMeter.execution)] = .ok cut ∧
      Amsterdam.MessageAgreement cfg
        (Amsterdam.instruction cfg after.world call callMeter) (logicalCall env cut callMeter) := by
  dsimp only
  let created := frame.stack.headD 0
  let first := called.2.1.stack.headD 0
  let selector := readWord env.input 0
  let mark := BitVec.ofNat 256 (budget-2)
  let site := CreationMIR.atSite journal env request last called plain
  let resumed := CreationMIR.assigned site plain (world,frame,creationMeter)
  let entered := CreationMIR.enterMark (CreationMIR.arriveMark resumed plain) created
  let marked := CreationMIR.sampledMark entered (budget-2)
  let next := {{marked with
    cursor := MIR.State.advance marked.cursor
    frame := {{marked.frame with world := after.world}}}}
  let loopMeter := {{after.meter with execution := after.meter.execution-AfterStore.cost}}
  let callMeter := {{loopMeter with execution := loopMeter.execution-2}}
  have enough : 2 ≤ loopMeter.execution := by dsimp [loopMeter]; omega
  have budgetEq : callMeter.execution + 2 = loopMeter.execution := by dsimp [callMeter]; omega
  have gas := requestToFirstCall after.world env frame.memory frame.returnData created first selector loopMeter
  simp only [Nat.not_lt.mpr enough, ite_false] at gas
  have stored := CreationMIR.throughStore journal env request last called plain world frame creationMeter
    storeMeter budget after accesses zero action
  have physical := storeToRequest world env frame.memory frame.returnData mark created first selector storeMeter
    (.next after.world after.frame after.meter) accesses action
  refine ⟨stored.1,physical,gas,?_⟩
  obtain ⟨cut,trace,agreement⟩ := prepared env next.frame next.cursor.predecessor next.cursor.returnOwner
    remaining callMeter created first selector zero
  have start : stage0 next.frame next.cursor.predecessor next.cursor.returnOwner callMeter.execution = next := by
    cases plain <;> rfl
  have layout : next.frame.memory = frame.memory ∧ next.frame.returnData = frame.returnData ∧
      next.frame.world = after.world := ⟨rfl,rfl,rfl⟩
  rw [start,budgetEq] at trace
  rw [layout.1, layout.2.1, layout.2.2] at agreement
  exact ⟨cut,trace,agreement⟩

#print axioms throughFundedStore
"""
