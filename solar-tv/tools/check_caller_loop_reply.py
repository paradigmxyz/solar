"""Carry a settled Amsterdam loop call through the exact captured MIR frame."""

from check_caller_loop import explore, loop_entries
from validator.common import Unsupported
from validator.mir_state import operands

HEADER = """import FirstLoopMIR
import CallerLoopMIR
import SolarTV.MIR.State.Prefix
import SolarTV.MIR.Universal
import SolarTV.EVMIR.MemoryWrites
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix)
open EVM.Transaction.Reservoir (Meter)
open MIR.State (Machine)
set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 7000000
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false

namespace LoopReply

"""

ARGS = "frame predecessor owner reply index"
BINDERS = "(frame : MIR.State.Frame) (predecessor owner : Option Nat) (reply : BitVec 1) (index : Word)"


def stages_source(fn, path, endpoint, reply_id, index_id, cond, stride, limit):
    ((guard, taken),) = cond
    branch = f"{guard.term} {'=' if taken else '≠'} 1#1"
    stages = [cut for cut, _ in path] + [endpoint]
    blocks = fn["blocks"]
    bindings = f"MIR.State.put frame.locals {reply_id} (.scalar ⟨1,reply⟩)"
    written = {reply_id}
    sources = []
    for i, stage in enumerate(stages):
        cursor = stage.cursor
        predecessor = (
            f"some {cursor.predecessor}"
            if cursor.predecessor is not None
            else "predecessor"
        )
        sources.append(f"""
private def stage{i} {BINDERS} : Machine :=
  ⟨⟨{fn["id"]},{cursor.block},{cursor.instruction},{str(cursor.entered).lower()},{predecessor},owner⟩,[],
    {{frame with locals := {bindings}}}⟩
""")
        if i < len(path):
            block = blocks[cursor.block]
            ids = (
                [phi["result"] for phi in block["phis"]]
                if not cursor.entered
                else (
                    [block["instructions"][cursor.instruction]["result"]]
                    if cursor.instruction < len(block["instructions"])
                    else []
                )
            )
            for ident in ids:
                written.add(ident)
                value = stages[i + 1].locals[ident]
                bindings = f"MIR.State.put ({bindings}) {ident} (.scalar ⟨{value.bits},{value.term}⟩)"
    for i, (_, extra) in enumerate(path):
        sources.append(f"""
private theorem advance{i} (env : World.Environment) {BINDERS} (fuel : Nat)
    (live : frame.locals.find? (fun x => x.1 == {index_id}) = some ({index_id}, .scalar ⟨256,index⟩))
    (edge : {branch}) :
    MIR.State.transition fuel (CallerRootMIR.config env) functions (stage{i} {ARGS}) =
      .ok (.next {extra} (stage{i + 1} {ARGS})) := by
  first
  | rfl
  | have add : 1 ∈ (CallerRootMIR.config env).available := RepeatedMIR.inCatalog 1 (by decide) rfl
    have lt : 16 ∈ (CallerRootMIR.config env).available := RepeatedMIR.inCatalog 16 (by decide) rfl
    simp (config := {{maxSteps := 25000}}) [stage{i}, stage{i + 1}, functions,
      MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.read,
      MIR.State.readBits, MIR.State.readValue, MIR.State.Value.word, MIR.State.Value.fits,
      MIR.State.Scalar.ofWord, MIR.State.Scalar.word, MIR.State.ValueType.width,
      MIR.State.ValueType.same, MIR.State.enter, MIR.State.instruction, MIR.State.operation,
      MIR.State.value, MIR.State.assign, MIR.State.assignValue, MIR.State.effect,
      MIR.State.next, MIR.State.advance, MIR.State.branch, MIR.State.find_put, live, add, lt, edge,
      MIR.State.wordBits, MIR.State.widenBits, MIR.eval, MIR.compare,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> first
      | rfl
      | cases test : (index + {stride}#256).ult {limit}#256 <;> simp [MIR.compare, test] at edge ⊢
""")
    length = len(stages) - 1
    sequence = f".done (stage{length} {ARGS})"
    for i in reversed(range(length)):
        sequence = f".step (fun fuel _ => advance{i} env {ARGS} fuel live edge)\n    ({sequence})"
    work = sum(extra + 1 for _, extra in path)
    sources.append(f"""
abbrev endpoint := stage{length}
abbrev start := stage0

theorem walked (env : World.Environment) {BINDERS}
    (live : frame.locals.find? (fun x => x.1 == {index_id}) = some ({index_id},.scalar ⟨256,index⟩))
    (edge : {branch}) :
    MIR.State.Prefix (CallerRootMIR.config env) functions (start {ARGS}) (endpoint {ARGS}) {work} :=
  {sequence}

#print axioms walked
""")
    updated = ", ".join(map(str, sorted(written)))
    distinct = "\n".join(
        f"  have h{ident} := untouched {ident} (by decide)" for ident in sorted(written)
    )
    facts = ", ".join(f"h{ident}" for ident in sorted(written))
    sources.append(f"""
def writes : List Nat := [{updated}]

theorem keeps {BINDERS} (slot : Nat) (fresh : slot ∉ writes) :
    (endpoint {ARGS}).frame.locals.find? (fun x => x.1 == slot) =
      frame.locals.find? (fun x => x.1 == slot) := by
  have untouched : ∀ key ∈ ([{updated}] : List Nat), key ≠ slot := by
    intro key tracked same
    exact fresh (same ▸ tracked)
{distinct}
  simp [endpoint, stage{length}, MIR.State.find_put, {facts}]
""")
    return "".join(sources)


def settled_loop_source(model, physical_paths, condition, first_iteration):
    entries = list(loop_entries(model))
    if len(entries) != 1:
        raise Unsupported("no unique MIR call loop to resume")
    fn, entry, stride, limit = entries[0]
    reply_id, index_id, first_id = entry.locals
    block = fn["blocks"][entry.cursor.block]
    position = entry.cursor.instruction - 1
    if (
        position == 0
        or block["instructions"][position - 1]["operation"].get("name") != "gas"
    ):
        raise Unsupported("expected the metered loop call to follow GAS")
    routes = explore(fn["blocks"], entry, {"gas", "mstore"})
    if len(routes) != 2 or {
        tuple(taken for _, taken in conditions) for _, _, conditions in routes
    } != {(True,), (False,)}:
        raise Unsupported("expected a single loop test with two continuations")

    sources = [HEADER]
    work, lengths = {}, {}
    for path, endpoint, steps in routes:
        label = "Again" if steps[0][1] else "Exit"
        instruction = fn["blocks"][endpoint.cursor.block]["instructions"][
            endpoint.cursor.instruction
        ]
        operation = instruction["operation"]
        if operation.get("name") != ("gas" if label == "Again" else "mstore"):
            raise Unsupported("loop branch does not reach its metered continuation")
        if label == "Exit":
            store_operands = operands(operation["args"])
        work[label] = sum(extra + 1 for _, extra in path)
        lengths[label] = len(path)
        sources.extend(
            (
                f"\nnamespace {label}\n",
                stages_source(
                    fn, path, endpoint, reply_id, index_id, steps, stride, limit
                ),
                f"\nend {label}\n",
            )
        )

    taken = physical_paths["taken"]["pcs"]
    resume_pc = taken[0]
    if resume_pc != first_iteration["call"] + 1:
        raise Unsupported(
            "the first static call does not resume at the repeated loop cut"
        )
    fields = {
        "FUNCTION": fn["id"],
        "BLOCK": entry.cursor.block,
        "POSITION": position,
        "RESULT": reply_id,
        "INDEX": index_id,
        "STRIDE": stride,
        "LIMIT": limit,
        "CONDITION": condition,
        "RESUME_PC": resume_pc,
        "AGAIN_WORK": work["Again"],
        "EXIT_WORK": work["Exit"],
        "BINDERS": BINDERS,
        "ARGS": ARGS,
        "GAS_RESULT": block["instructions"][position - 1]["result"],
        "PHYSICAL_LAST": f"repeatCallTaken.stage{len(taken) - 1}",
        "MIR_LAST": f"Again.stage{lengths['Again']}",
        "FIRST_FUEL": first_iteration["mir"]["fuel"],
        "SAMPLE_PC": first_iteration["pcs"][-1],
        "EXIT_LAST": f"Exit.stage{lengths['Exit']}",
        "FIRST": first_id,
        "STORE_OPERANDS": store_operands,
    }
    tail = SETTLEMENT
    for name, value in fields.items():
        tail = tail.replace(f"@{name}@", str(value))
    sources.extend((tail, "\nend LoopReply\n"))
    return "".join(sources), {
        "resume_pc": resume_pc,
        "mir_work": work,
        "stride": stride,
    }


SETTLEMENT = """
open MIR.TransferFromEntry (instAt)
open MIR.AmsterdamCaller (resumeMessage)

def atCall (frame : MIR.State.Frame) (predecessor owner : Option Nat) : Machine :=
  ⟨⟨@FUNCTION@,@BLOCK@,@POSITION@,true,predecessor,owner⟩,[],frame⟩

def callInst : MIR.State.Instruction :=
  ⟨some @RESULT@,.word 1,some 250,.external (.raw 250),FirstLoopMIR.callOperands⟩

def callFrame (env : World.Environment) (mem returndata : List Byte)
    (request index previous created first selector : Word) (gas : Nat) : Frame :=
  let initial := firstStaticCall env mem returndata request created first selector
  {initial with stack := initial.stack.take 6 ++ [index,previous,created,first,selector], gas}

private theorem sameGuard (index : Word) :
    @CONDITION@ ≠ 0#256 ↔
      (if (MIR.compare .lt (index + @STRIDE@#256) @LIMIT@#256).setWidth 256 = 0#256 then 0#1 else 1#1) = 1#1 := by
  cases test : (index + @STRIDE@#256).ult @LIMIT@#256 <;>
    simp [Evm.add, BitVec.add_comm (@STRIDE@#256) index, Evm.lt, MIR.compare, test]

def afterReply (base : MIR.State.Frame) (world : Journal) (frame : Frame) (meter : Meter) : MIR.State.Frame :=
  {base with
    world := world
    memory := frame.memory
    returnData := frame.returnData
    messageGas := base.messageGas ++ [meter.execution]}

def Continues (env : World.Environment) (base : MIR.State.Frame) (predecessor owner : Option Nat)
    (index previous created first selector : Word) (world : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) : Prop :=
  let retained := afterReply base world frame meter
  let reply := (frame.stack.headD 0).setWidth 1
  let physical := {frame with gas := 0}
  instAt functions (atCall base predecessor owner).cursor = some callInst ∧
  resumeMessage (atCall base predecessor owner) callInst 250 work (world,frame,meter) =
    .ok (.next work (Again.start retained predecessor owner reply index)) ∧
  frame.memory.length = max base.memory.length 160 ∧
  frame.memory.length ≤ 65536 ∧ frame.memory.length % 32 = 0 ∧
  if @CONDITION@ = 0#256 then
    MIR.State.Prefix (CallerRootMIR.config env) functions (Again.start retained predecessor owner reply index)
      (Exit.endpoint retained predecessor owner reply index) @EXIT_WORK@ ∧
    ExecutionPrefix cfg world physical world
      (repeatCallFallthrough.endpoint env frame.memory frame.returnData
        (reply.setWidth 256) index previous created first selector) repeatCallFallthrough.steps repeatCallFallthrough.cost
  else
    MIR.State.Prefix (CallerRootMIR.config env) functions (Again.start retained predecessor owner reply index)
      (Again.endpoint retained predecessor owner reply index) @AGAIN_WORK@ ∧
    ExecutionPrefix cfg world physical world
      (repeatCallTaken.endpoint env frame.memory frame.returnData
        (reply.setWidth 256) index previous created first selector) repeatCallTaken.steps repeatCallTaken.cost

private theorem fromResume (env : World.Environment) (base : MIR.State.Frame)
    (predecessor owner : Option Nat) (index previous created first selector : Word)
    (world : Journal) (frame : Frame) (meter : Meter) (work : Nat)
    (live : base.locals.find? (fun x => x.1 == @INDEX@) = some (@INDEX@,.scalar ⟨256,index⟩))
    (location : frame.environment = env ∧ frame.code = image ∧ frame.pc = @RESUME_PC@ ∧
      frame.stack = frame.stack.headD 0 :: [index,previous,created,first,selector])
    (bit : frame.stack.headD 0 = 0 ∨ frame.stack.headD 0 = 1)
    (extent : frame.memory.length = max base.memory.length 160)
    (bounded : frame.memory.length ≤ 65536) (aligned : frame.memory.length % 32 = 0) :
    Continues env base predecessor owner index previous created first selector world frame meter work := by
  unfold Continues
  dsimp only
  let retained := afterReply base world frame meter
  let reply := (frame.stack.headD 0).setWidth 1
  have head : frame.stack.head? = some (frame.stack.headD 0) := by
    rw [location.2.2.2]
    rfl
  have extended : reply.setWidth 256 = frame.stack.headD 0 := by
    change ((frame.stack.headD 0).setWidth 1).setWidth 256 = frame.stack.headD 0
    rcases bit with zero | one
    · rw [zero]
      rfl
    · rw [one]
      rfl
  have physical : {frame with gas := 0} = repeatCallTaken.stage0 env frame.memory frame.returnData
      (reply.setWidth 256) index previous created first selector := by
    unfold repeatCallTaken.stage0
    rw [extended, ← location.2.2.2, ← location.1, ← location.2.1, ← location.2.2.1]
  refine ⟨rfl,?_,extent,bounded,aligned,?_⟩
  · unfold resumeMessage
    dsimp only
    rw [head]
    rfl
  · split
    · rename_i edge
      exact ⟨Exit.walked env retained predecessor owner reply index live
          (fun guard => (sameGuard index).mpr guard edge),
        physical ▸ repeatCallFallthrough.checked world env frame.memory frame.returnData
          (reply.setWidth 256) index previous created first selector edge⟩
    · rename_i edge
      exact ⟨Again.walked env retained predecessor owner reply index live ((sameGuard index).mp edge),
        physical ▸ repeatCallTaken.checked world env frame.memory frame.returnData
          (reply.setWidth 256) index previous created first selector edge⟩

theorem staticCallSettles (env : World.Environment) (base : MIR.State.Frame)
    (predecessor owner : Option Nat) (request index previous created first selector : Word)
    (gas : Nat) (meter : Meter) (step : Amsterdam.Step)
    (accesses : List EVM.Transaction.BlockAccess.Access)
    (live : base.locals.find? (fun x => x.1 == @INDEX@) = some (@INDEX@,.scalar ⟨256,index⟩))
    (bounded : base.memory.length ≤ 65536) (aligned : base.memory.length % 32 = 0)
    (action : Amsterdam.instruction cfg base.world
      (callFrame env base.memory base.returnData request index previous created first selector gas) meter =
        .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame meter =>
      Continues env base predecessor owner index previous created first selector world frame meter 0
    | .child entry => ∀ outcome,
      let (world,frame,meter) := entry.finish outcome
      Continues env base predecessor owner index previous created first selector world frame meter outcome.result.work := by
  let physical := callFrame env base.memory base.returnData request index previous created first selector gas
  have call : (250 : Byte) = 0xf1 ∨ (250 : Byte) = 0xf2 ∨ (250 : Byte) = 0xf4 ∨ (250 : Byte) = 0xfa :=
    Or.inr (Or.inr (Or.inr rfl))
  have layout := Amsterdam.call_resume_layout cfg base.world physical meter 250 step accesses call rfl action
  obtain ⟨active, expanded⟩ := MIR.Universal.expand_defined base.memory 128 32 bounded (by decide)
  have flags := Amsterdam.call_resume_memory cfg base.world physical meter 250 step accesses call rfl
    0 0 128 32 base.memory active rfl (SolarTV.Memory.Projection.expand_zero _ _ aligned bounded) expanded action
  have activeSize := SolarTV.Memory.Projection.expanded_length _ _ _ _ aligned expanded
  have activeBound : active.length ≤ 65536 := by
    rw [activeSize]
    simp only [requiredWords, memoryWords, show (32 : Nat) ≠ 0 by decide, ite_false,
      show (128+32+31 : Nat)/32 = 5 by decide, Nat.max_def]
    split <;> omega
  have activeAligned : active.length % 32 = 0 :=
    SolarTV.Memory.Projection.expanded_aligned _ _ _ _ aligned expanded
  have activeExtent : active.length = max base.memory.length 160 := by
    rw [activeSize]
    simp only [requiredWords, memoryWords, show (32 : Nat) ≠ 0 by decide, ite_false,
      show (128+32+31 : Nat)/32 = 5 by decide, Nat.max_def]
    split <;> split <;> omega
  cases step with
  | done => trivial
  | next world frame meter =>
    exact fromResume env base predecessor owner index previous created first selector world frame meter 0 live
      layout flags.2 (flags.1 ▸ activeExtent) (flags.1 ▸ activeBound) (flags.1 ▸ activeAligned)
  | child entry =>
    intro outcome
    exact fromResume env base predecessor owner index previous created first selector
      (entry.finish outcome).1 (entry.finish outcome).2.1 (entry.finish outcome).2.2 outcome.result.work live
      (layout outcome) (flags outcome).2 ((flags outcome).1 ▸ activeExtent) ((flags outcome).1 ▸ activeBound)
      ((flags outcome).1 ▸ activeAligned)

#print axioms staticCallSettles

def nextRequest @BINDERS@ (available : Nat) : Machine :=
  let sampled := Again.endpoint @ARGS@
  let stored := MIR.State.put sampled.frame.locals @GAS_RESULT@
    (.scalar (MIR.State.Scalar.ofWord 256 (BitVec.ofNat 256 (available-2))))
  {sampled with
    cursor := MIR.State.advance sampled.cursor
    frame := {sampled.frame with locals := stored}}

def nextWrites : List Nat := @GAS_RESULT@ :: Again.writes

theorem keepsNext @BINDERS@ (available slot : Nat) (fresh : slot ∉ nextWrites) :
    (nextRequest @ARGS@ available).frame.locals.find? (fun x => x.1 == slot) =
      frame.locals.find? (fun x => x.1 == slot) := by
  have other : @GAS_RESULT@ ≠ slot := by
    intro same
    exact fresh (same ▸ List.mem_cons_self)
  have earlier : slot ∉ Again.writes := fun present => fresh (List.mem_cons_of_mem _ present)
  simpa only [nextRequest, MIR.State.find_put, other, ite_false] using Again.keeps @ARGS@ slot earlier

theorem nextCall (env : World.Environment) @BINDERS@ (previous created first selector : Word)
    (meter : Meter) (enough : 2 ≤ meter.execution) (zero : env.value = 0#256) :
    let physical := repeatCallTaken.endpoint env frame.memory frame.returnData
      (reply.setWidth 256) index previous created first selector
    let charged := {meter with execution := meter.execution-2}
    let request := BitVec.ofNat 256 charged.execution
    let ready := nextRequest @ARGS@ meter.execution
    let nextIndex := index + @STRIDE@#256
    let call := callFrame env frame.memory frame.returnData request nextIndex (reply.setWidth 256)
      created first selector charged.execution
    Amsterdam.instruction cfg frame.world physical meter = .ok (.next frame.world call charged,[]) ∧
    MIR.State.transition 0 (CallerRootMIR.priced env meter.execution) functions (Again.endpoint @ARGS@) =
      .ok (.next 0 ready) ∧
    ready = atCall ready.frame ready.cursor.predecessor ready.cursor.returnOwner ∧
    ready.frame.locals.find? (fun x => x.1 == @INDEX@) = some (@INDEX@,.scalar ⟨256,nextIndex⟩) ∧
    Amsterdam.MessageAgreement cfg (Amsterdam.instruction cfg frame.world call charged)
      (FirstLoopMIR.logicalCall env ⟨ready,0,[]⟩ charged) := by
  dsimp only
  let physical := repeatCallTaken.endpoint env frame.memory frame.returnData
    (reply.setWidth 256) index previous created first selector
  let charged := {meter with execution := meter.execution-2}
  let request := BitVec.ofNat 256 charged.execution
  let ready := nextRequest @ARGS@ meter.execution
  let nextIndex := index + @STRIDE@#256
  let call := callFrame env frame.memory frame.returnData request nextIndex (reply.setWidth 256)
    created first selector charged.execution
  have gas := Amsterdam.CallerTrace.gas_sample cfg frame.world physical meter rfl rfl (of_decide_eq_true rfl)
  have frameEq : EVM.MessageBoundary.afterGas {physical with gas := meter.execution} = call := by
    have nextWord : Evm.add @STRIDE@#256 index = nextIndex := BitVec.add_comm _ _
    simp only [physical, repeatCallTaken.endpoint, @PHYSICAL_LAST@, EVM.MessageBoundary.afterGas,
      call, callFrame, firstStaticCall, charged, request, nextWord]
    rfl
  rw [frameEq, ite_eq_right (Nat.not_lt.mpr enough)] at gas
  refine ⟨gas,?_,rfl,?_,?_⟩
  · have listed : 90 ∈ (CallerRootMIR.config env).available := RepeatedMIR.inCatalog 90 (by decide) rfl
    simp (config := {maxSteps := 20000}) [nextRequest, Again.endpoint, @MIR_LAST@, CallerRootMIR.priced,
      functions, MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.instruction,
      MIR.State.operation, MIR.State.layoutOperation, MIR.State.assign, MIR.State.assignValue,
      MIR.State.effect, MIR.State.Value.fits, MIR.State.ValueType.width, MIR.State.next, MIR.State.advance,
      listed, Nat.not_lt.mpr enough, List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl
  · unfold nextRequest Again.endpoint @MIR_LAST@
    simp only [MIR.State.find_put]
    rfl
  · have sameEnv : (CallerRootMIR.config env).environment = env := by cases env; simp_all [CallerRootMIR.config]
    unfold FirstLoopMIR.logicalCall
    apply Amsterdam.MessageAgreement.of_boundary
    exact MIR.AmsterdamCaller.call_boundary (CallerRootMIR.config env) cfg ready.frame ready.frame
      (.raw 250) FirstLoopMIR.callOperands ((call.stack.take 6).drop 1) 250 ⟨frame.world,call,charged⟩ request
      (Or.inr (Or.inr (Or.inr rfl))) rfl rfl rfl rfl
      (of_decide_eq_true rfl) (of_decide_eq_true rfl) rfl sameEnv rfl rfl rfl

#print axioms nextCall


theorem repeatFromReply (env : World.Environment) (base : MIR.State.Frame)
    (predecessor owner : Option Nat) (index previous created first selector : Word)
    (world : Journal) (frame : Frame) (meter : Meter) (work fuel : Nat)
    (continued : Continues env base predecessor owner index previous created first selector world frame meter work)
    (branch : @CONDITION@ ≠ 0#256)
    (budget : repeatCallTaken.cost + 2 ≤ meter.execution) (zero : env.value = 0#256) :
    let retained := afterReply base world frame meter
    let reply := (frame.stack.headD 0).setWidth 1
    let nextIndex := index + @STRIDE@#256
    let available := {meter with execution := meter.execution-repeatCallTaken.cost}
    let charged := {available with execution := available.execution-2}
    let request := BitVec.ofNat 256 charged.execution
    let ready := nextRequest retained predecessor owner reply index available.execution
    let call := callFrame env frame.memory frame.returnData request nextIndex (reply.setWidth 256)
      created first selector charged.execution
    Amsterdam.run cfg (fuel+1+repeatCallTaken.steps) world {frame with gas := 0} meter =
      (Amsterdam.run cfg fuel world call charged).map
        (fun r => {r with result := {r.result with work := r.result.work+1+repeatCallTaken.steps}}) ∧
    MIR.State.Prefix (CallerRootMIR.config env) functions (Again.start retained predecessor owner reply index)
      (Again.endpoint retained predecessor owner reply index) @AGAIN_WORK@ ∧
    MIR.State.transition 0 (CallerRootMIR.priced env available.execution) functions
      (Again.endpoint retained predecessor owner reply index) = .ok (.next 0 ready) ∧
    Amsterdam.MessageAgreement cfg (Amsterdam.instruction cfg world call charged)
      (FirstLoopMIR.logicalCall env ⟨ready,0,[]⟩ charged) ∧
    ∀ (step : Amsterdam.Step) (accesses : List EVM.Transaction.BlockAccess.Access),
      Amsterdam.instruction cfg world call charged = .ok (step,accesses) →
      match step with
      | .done .. => True
      | .next world frame meter =>
        Continues env ready.frame ready.cursor.predecessor ready.cursor.returnOwner nextIndex
          (reply.setWidth 256) created first selector world frame meter 0
      | .child entry => ∀ outcome,
        let (world,frame,meter) := entry.finish outcome
        Continues env ready.frame ready.cursor.predecessor ready.cursor.returnOwner nextIndex
          (reply.setWidth 256) created first selector world frame meter outcome.result.work := by
  dsimp only
  unfold Continues at continued
  simp only [ite_eq_right branch] at continued
  obtain ⟨_,_,_,bounded,aligned,mirPrefix,path⟩ := continued
  let retained := afterReply base world frame meter
  let reply := (frame.stack.headD 0).setWidth 1
  let available := {meter with execution := meter.execution-repeatCallTaken.cost}
  let charged := {available with execution := available.execution-2}
  let request := BitVec.ofNat 256 charged.execution
  let ready := nextRequest retained predecessor owner reply index available.execution
  let nextIndex := index + @STRIDE@#256
  let call := callFrame env frame.memory frame.returnData request nextIndex (reply.setWidth 256)
    created first selector charged.execution
  have enough : 2 ≤ available.execution := by dsimp [available]; omega
  have paid : repeatCallTaken.cost ≤ meter.execution := by omega
  obtain ⟨sample,mirStep,_,live,agreement⟩ :=
    nextCall env retained predecessor owner reply index previous created first selector available enough zero
  refine ⟨?_,mirPrefix,mirStep,agreement,?_⟩
  · let boundary := repeatCallTaken.endpoint env frame.memory frame.returnData
      (reply.setWidth 256) index previous created first selector
    have step : Amsterdam.instruction cfg world boundary available =
        .ok (.next world call charged,[]) := sample
    rw [path.paid (fuel+1) meter paid]
    change (Amsterdam.run cfg (fuel+1) world boundary available).map _ = _
    rw [Amsterdam.run.eq_def]
    dsimp only
    rw [step]
    simp only [Bind.bind, Except.bind]
    cases Amsterdam.run cfg fuel world call charged <;> rfl
  · intro step accesses action
    have retainedBound : ready.frame.memory.length ≤ 65536 := bounded
    have retainedAligned : ready.frame.memory.length % 32 = 0 := aligned
    have resumes := staticCallSettles env ready.frame ready.cursor.predecessor ready.cursor.returnOwner
      request nextIndex (reply.setWidth 256) created first selector charged.execution charged step accesses
      live retainedBound retainedAligned action
    cases step <;> exact resumes

#print axioms repeatFromReply


theorem firstReply (env : World.Environment) (base : MIR.State.Frame)
    (predecessor owner : Option Nat) (remaining : Nat) (meter : Meter) (created first selector : Word)
    (cut : MIR.PricedEntry.MessageCut) (step : Amsterdam.Step)
    (accesses : List EVM.Transaction.BlockAccess.Access)
    (reached : MIR.PricedEntry.toMessage (CallerRootMIR.config env) functions (remaining+@FIRST_FUEL@)
      (FirstLoopMIR.stage0 base predecessor owner meter.execution) [(@SAMPLE_PC@,meter.execution+2)] = .ok cut)
    (bounded : base.memory.length ≤ 65536) (aligned : base.memory.length % 32 = 0)
    (action : Amsterdam.instruction cfg base.world
      (firstStaticCall env base.memory base.returnData (BitVec.ofNat 256 meter.execution) created first selector) meter =
      .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame meter =>
      Continues env cut.machine.frame cut.machine.cursor.predecessor cut.machine.cursor.returnOwner
        0 0 created first selector world frame meter 0
    | .child entry => ∀ outcome,
      let (world,frame,meter) := entry.finish outcome
      Continues env cut.machine.frame cut.machine.cursor.predecessor cut.machine.cursor.returnOwner
        0 0 created first selector world frame meter outcome.result.work := by
  obtain ⟨found, traced, machine, _⟩ :=
    FirstLoopMIR.reached env base predecessor owner remaining meter.execution created first selector
  have exactMachine : cut.machine = FirstLoopMIR.firstMachine base predecessor owner meter.execution := by
    rw [reached] at traced
    rw [Except.ok.inj traced, machine]
  rw [exactMachine]
  have index : (FirstLoopMIR.firstMachine base predecessor owner meter.execution).frame.locals.find?
      (fun x => x.1 == @INDEX@) = some (@INDEX@,.scalar ⟨256,0#256⟩) := by rfl
  have resumes := staticCallSettles env (FirstLoopMIR.firstMachine base predecessor owner meter.execution).frame
    (FirstLoopMIR.firstMachine base predecessor owner meter.execution).cursor.predecessor
    (FirstLoopMIR.firstMachine base predecessor owner meter.execution).cursor.returnOwner
    (BitVec.ofNat 256 meter.execution) 0 0 created first selector 0 meter step accesses index bounded aligned action
  cases step <;> exact resumes

#print axioms firstReply


theorem exitStore (env : World.Environment) @BINDERS@ (previous created first selector : Word)
    (live : frame.locals.find? (fun x => x.1 == @FIRST@) = some (@FIRST@,.scalar ⟨256,first⟩)) :
    MIR.CallerCut.observe (CallerRootMIR.config env) functions [82] 1 (Exit.endpoint @ARGS@) =
      .ok (CreationMIR.physical frame.world
        (repeatCallFallthrough.endpoint env frame.memory frame.returnData
          (reply.setWidth 256) index previous created first selector) 2) := by
  rw [MIR.CallerCut.observe.eq_def]
  change (do
    let words ← List.mapM (MIR.State.read (Exit.endpoint @ARGS@).frame) @STORE_OPERANDS@
    pure (82,words,frame.world,frame.memory,frame.returnData)) = _
  simp (config := {maxSteps := 20000}) [Exit.endpoint, @EXIT_LAST@,
    MIR.State.read, MIR.State.readValue, MIR.State.Value.fits, MIR.State.Value.word,
    MIR.State.Scalar.word, MIR.State.required, MIR.State.find_put, live, List.mapM, List.mapM.loop,
    Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl

#print axioms exitStore
"""
