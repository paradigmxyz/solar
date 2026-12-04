"""Check the emitted continuation from either creation site to the loop call."""

from itertools import pairwise

from check_caller_paths import Word, path_source
from check_caller_root import Frame, as_path, propose
from validator.common import Unsupported


def segment(image, decoded, opcodes, pc, stack, stop):
    routes = propose(image, decoded, opcodes, Frame(pc, stack, "mem"), {stop})
    if len(routes) != 1 or routes[0].guard is not None:
        raise Unsupported("creation continuation does not reach one metered boundary")
    route = routes[0]
    if any(frame.memory != "mem" for frame in route.frames):
        raise Unsupported("creation continuation changes active memory before the loop")
    return route


def describe(route):
    return {
        "pcs": [frame.pc for frame in route.frames],
        "execution_charge": route.amount,
    }


def creation_resume_source(image, decoded, opcodes, paths):
    following = dict(pairwise(decoded))
    stack = tuple(map(Word, ("created", "first", "selector")))
    creation = paths["chooseCreation"]
    arms = [
        (name, creation[edge]["pcs"][-1], arm)
        for name, edge, arm in (
            ("AfterCreate", "fallthrough", "chooseCreationFallthrough"),
            ("AfterCreate2", "taken", "chooseCreationTaken"),
        )
    ]
    sources = [
        """import CallerResumeMIR
import SolarTV.EVMIR.State.Transactions.TerminalPrefix
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix executionStep)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedVariables false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
"""
    ]
    pcs = {}
    endpoints = []
    for name, site, arm in arms:
        trace = segment(image, decoded, opcodes, following[site], stack, 0x5A)
        endpoints.append(trace.frames[-1])
        pcs[name] = describe(trace)
        sources.append(
            path_source(
                name,
                as_path(trace, "returndata"),
                image,
                opcodes,
                ("created", "first", "selector"),
            )
        )
        sources.append(
            creation_transition(name, arm, site, following[site], image[site])
        )
    mark, salted = endpoints
    if mark != salted or mark.stack != stack:
        raise Unsupported("both creation continuations must meet at a shared GAS site")
    write = segment(
        image, decoded, opcodes, following[mark.pc], (Word("mark"), *stack), 0x55
    )
    if write.frames[-1].stack[1:] != (Word("mark"), *stack):
        raise Unsupported(
            "the first GAS result does not feed the creation caller's storage write"
        )
    slot = write.frames[-1].stack[0].literal
    if slot is None:
        raise Unsupported("creation caller uses a symbolic storage key")
    loop = segment(image, decoded, opcodes, following[write.frames[-1].pc], stack, 0x5A)
    request = loop.frames[-1]
    call = following[request.pc]
    if image[call] != 0xFA:
        raise Unsupported("the loop GAS is not immediately followed by STATICCALL")
    sources.extend(
        [
            path_source(
                "BeforeStore",
                as_path(write, "returndata"),
                image,
                opcodes,
                ("mark", "created", "first", "selector"),
            ),
            path_source(
                "AfterStore",
                as_path(loop, "returndata"),
                image,
                opcodes,
                ("created", "first", "selector"),
            ),
            from_mark(),
            through_store(slot),
            from_request(call, request.stack),
            short_after_store(),
        ]
    )
    return "".join(sources), {
        "create": pcs["AfterCreate"],
        "create2": pcs["AfterCreate2"],
        "store": {**describe(write), "slot": slot},
        "first_iteration": {**describe(loop), "call": call},
    }


def creation_transition(name, branch, opcode_pc, resume_pc, opcode):
    membership = "Or.inl rfl" if opcode == 0xF0 else "Or.inr rfl"
    if resume_pc != opcode_pc + 1:
        raise Unsupported("unexpected creation instruction width")
    return f"""
namespace {name}

def continuation (world : Journal) (env : World.Environment) (frame : Frame) (first selector : Word) : Prop :=
  ExecutionPrefix cfg world {{frame with gas := 0}} world
    ({name}.endpoint env frame.memory frame.returnData (frame.stack.headD 0) first selector)
    {name}.steps {name}.cost

private theorem fromLayout (world : Journal) (env : World.Environment) (frame : Frame)
    (first selector : Word)
    (layout : frame.environment = env ∧ frame.code = image ∧ frame.pc = {resume_pc} ∧
      frame.stack = [frame.stack.headD 0,first,selector]) :
    continuation world env frame first selector := by
  have start : {{frame with gas := 0}} =
      {name}.stage0 env frame.memory frame.returnData (frame.stack.headD 0) first selector := by
    obtain ⟨environment,code,pc,stack⟩ := layout
    unfold {name}.stage0
    rw [← stack,← environment,← code,← pc]
  rw [continuation, start]
  exact {name}.checked world env frame.memory frame.returnData _ first selector

theorem fromCreation (world : Journal) (env : World.Environment) (mem returndata : List Byte)
    (first selector : Word) (meter : Meter) (step : Amsterdam.Step)
    (accesses : List EVM.Transaction.BlockAccess.Access)
    (action : Amsterdam.instruction cfg world
      ({branch}.endpoint env mem returndata first selector) meter = .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame _ => continuation world env frame first selector
    | .child child => ∀ result,
      continuation (child.finish result).1 env (child.finish result).2.1 first selector := by
  have layout := Amsterdam.creation_resume_layout cfg world
    ({branch}.endpoint env mem returndata first selector) meter {opcode} step accesses
    ({membership}) rfl action
  cases step with
  | done => trivial
  | next world frame _ =>
    exact fromLayout world env frame first selector ⟨layout.1,layout.2.1,layout.2.2.1,layout.2.2.2.1⟩
  | child child =>
    intro result
    obtain ⟨environment,code,pc,stack,_⟩ := layout result
    exact fromLayout _ _ _ first selector ⟨environment,code,pc,stack⟩

#print axioms fromCreation
end {name}
"""


def from_mark():
    return """
theorem markToStore (world : Journal) (env : World.Environment)
    (mem returndata : List Byte) (created first selector : Word) (meter : Meter) :
    let mark := AfterCreate.endpoint env mem returndata created first selector
    let sampled := BitVec.ofNat 256 (meter.execution-2)
    let charged := {meter with execution := meter.execution-2}
    let next := BeforeStore.stage0 env mem returndata sampled created first selector
    let store := BeforeStore.endpoint env mem returndata sampled created first selector
    if meter.execution < 2 then
      Amsterdam.instruction cfg world mark meter =
        .ok (.done ⟨.outOfGas,[],world,0,0⟩ {meter with execution := 0},[])
    else
      Amsterdam.instruction cfg world mark meter =
        .ok (.next world {next with gas := charged.execution} charged,[]) ∧
      ExecutionPrefix cfg world next world store BeforeStore.steps BeforeStore.cost := by
  dsimp only
  let before := AfterCreate.endpoint env mem returndata created first selector
  have charged := Amsterdam.CallerTrace.gas_sample cfg world before meter rfl rfl (of_decide_eq_true rfl)
  have afterGas : EVM.MessageBoundary.afterGas {before with gas := meter.execution} =
      {BeforeStore.stage0 env mem returndata (BitVec.ofNat 256 (meter.execution-2)) created first selector
        with gas := meter.execution-2} := rfl
  rw [afterGas] at charged
  split
  · rename_i short
    simp only [short, ↓reduceIte] at charged
    exact charged
  · rename_i enough
    simp only [enough, ↓reduceIte] at charged
    exact ⟨charged,BeforeStore.checked world env mem returndata _ created first selector⟩

#print axioms markToStore
"""


def through_store(slot):
    return f"""
theorem storeToRequest (world : Journal) (env : World.Environment) (mem returndata : List Byte)
    (mark created first selector : Word) (meter : Meter) (step : Amsterdam.Step)
    (accesses : List EVM.Transaction.BlockAccess.Access)
    (action : Amsterdam.instruction cfg world
      (BeforeStore.endpoint env mem returndata mark created first selector) meter = .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .child _ => False
    | .next updated frame _ =>
      ExecutionPrefix cfg updated {{frame with gas := 0}} updated
        (AfterStore.endpoint env mem returndata created first selector) AfterStore.steps AfterStore.cost := by
  let store := BeforeStore.endpoint env mem returndata mark created first selector
  have writes := Amsterdam.sstore_instruction cfg world store meter {slot} mark [created,first,selector]
    rfl rfl rfl rfl rfl (by change 3 ≤ 1024; decide)
  change Amsterdam.instruction cfg world store meter = .ok (step,accesses) at action
  rw [writes] at action
  dsimp only at action
  repeat' first
    | contradiction
    | solve
      | simp only [Amsterdam.fail, Except.ok.injEq, Prod.mk.injEq] at action
        obtain ⟨rfl,-⟩ := action
        first
        | trivial
        | exact AfterStore.checked _ env mem returndata created first selector
    | split at action

#print axioms storeToRequest
"""


def from_request(call, words):
    stack = ", ".join(word.expression for word in words)
    return f"""
def firstStaticCall (env : World.Environment) (mem returndata : List Byte)
    (requested created first selector : Word) : Frame :=
  ⟨env,image,{call},requested :: [{stack}],mem,returndata,0⟩

theorem requestToFirstCall (world : Journal) (env : World.Environment)
    (mem returndata : List Byte) (created first selector : Word) (meter : Meter) :
    let before := AfterStore.endpoint env mem returndata created first selector
    let charged := {{meter with execution := meter.execution-2}}
    let requested := BitVec.ofNat 256 charged.execution
    let call := firstStaticCall env mem returndata requested created first selector
    Amsterdam.instruction cfg world before meter =
      if meter.execution < 2 then .ok (.done ⟨.outOfGas,[],world,0,0⟩ {{meter with execution := 0}},[])
      else .ok (.next world {{call with gas := charged.execution}} charged,[]) := by
  dsimp only
  let before := AfterStore.endpoint env mem returndata created first selector
  have sampled := Amsterdam.CallerTrace.gas_sample cfg world before meter rfl rfl (of_decide_eq_true rfl)
  have afterGas : EVM.MessageBoundary.afterGas {{before with gas := meter.execution}} =
      {{firstStaticCall env mem returndata (BitVec.ofNat 256 (meter.execution-2)) created first selector
        with gas := meter.execution-2}} := rfl
  rw [afterGas] at sampled
  exact sampled

#print axioms requestToFirstCall
"""


def short_after_store():
    return """
/-- Exhausting the post-store prefix or the sample itself restores the caller checkpoint. -/
theorem shortAfterStore (checkpoint world : Journal) (env : World.Environment)
    (before : Frame) (mem returndata : List Byte) (created first selector : Word) (meter : Meter)
    (path : Amsterdam.ExecutionPrefix cfg world before world
      (AfterStore.endpoint env mem returndata created first selector) AfterStore.steps AfterStore.cost)
    (short : meter.execution < AfterStore.cost + 2) :
    ∃ outcome, (Amsterdam.run cfg (1+AfterStore.steps) world before meter).map
      (Amsterdam.settleRoot checkpoint) = .ok outcome ∧
      outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
      outcome.result.world = checkpoint ∧
      outcome.meter = {meter.rollback with execution := 0} := by
  by_cases prefixShort : meter.execution < AfterStore.cost
  · obtain ⟨outcome,ran,stop,data,restored,_,settled⟩ := path.settledShort checkpoint meter prefixShort
    exact ⟨outcome,ran,stop,data,restored,settled⟩
  · have enough := Nat.le_of_not_gt prefixShort
    let available : Meter := {meter with execution := meter.execution-AfterStore.cost}
    have sampleShort : available.execution < 2 := by dsimp [available]; omega
    have sample := requestToFirstCall world env mem returndata created first selector available
    simp only [sampleShort, ite_true] at sample
    have halted : Amsterdam.run cfg 1 world
        (AfterStore.endpoint env mem returndata created first selector) available =
        .ok ⟨⟨.outOfGas,[],world,0,1⟩,{available with execution := 0},[]⟩ := by
      rw [Amsterdam.run.eq_def]
      simp only [sample, Bind.bind, Except.bind, Pure.pure, Except.pure]
    rw [path.paid 1 meter enough, halted]
    simp only [Except.map]
    refine ⟨_,rfl,rfl,rfl,?_,?_⟩
    · simp [Amsterdam.settleRoot, Amsterdam.exitKind]
    · simp [Amsterdam.settleRoot, Amsterdam.exitKind, EVM.Transaction.Reservoir.FrameMeter.settle,
        available, Meter.rollback]

#print axioms shortAfterStore
"""
