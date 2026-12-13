"""Prove the emitted dispatcher and gas intervals before the first value call."""

from dataclasses import dataclass
from itertools import pairwise

from check_caller_paths import Path, Stage, Word, path_source
from validator.common import Unsupported


@dataclass(frozen=True)
class Frame:
    pc: int
    stack: tuple
    memory: str = "[]"
    extent: int = 0

    def with_pc(self, pc, stack):
        return Frame(pc, tuple(stack), self.memory, self.extent)


@dataclass(frozen=True)
class Segment:
    frames: tuple
    prices: tuple
    guard: tuple | None = None

    @property
    def amount(self):
        return sum(self.prices)


def propose(image, decoded, opcodes, frame, stops, *, stop_pc=None):
    following = dict(pairwise(decoded))
    schema = {
        opcode: row["forks"]["amsterdam"]["base_gas"] for opcode, row in opcodes.items()
    }

    def walk(current, frames, prices, guard):
        if (
            current.pc not in decoded
            or len(frames) == 64
            or any(f.pc == current.pc for f in frames)
        ):
            raise Unsupported("caller entry did not reach a supported boundary")
        frames = (*frames, current)
        op = image[current.pc]
        if op in stops or current.pc == stop_pc:
            return [Segment(frames, prices, guard)]
        cost = schema[op]
        stack = list(current.stack)
        pc = following[current.pc]
        if op == 0x34:
            stack.insert(0, Word("env.value"))
        elif op == 0x35 and stack[0].literal is not None:
            stack[0] = Word(f"(readWord env.input {stack[0].literal})")
        elif op == 0x5F or 0x60 <= op <= 0x7F:
            stack.insert(0, Word.constant(decoded[current.pc][1]))
        elif 0x80 <= op <= 0x8F:
            stack.insert(0, stack[op - 0x80])
        elif (
            op == 0x1B
            and len(stack) >= 2
            and all(word.literal is not None for word in stack[:2])
        ):
            shift, word, *stack = stack
            stack.insert(
                0, Word.constant((word.literal << min(shift.literal, 256)) % (2**256))
            )
        elif op == 0x5B:
            pass
        elif (
            op == 0x10
            and len(stack) >= 2
            and all(word.literal is not None for word in stack[:2])
        ):
            left, right, *stack = stack
            stack.insert(0, Word.constant(int(left.literal < right.literal)))
        elif op == 0x56 or op == 0x57 and guard is None:
            target = stack.pop(0).literal
            if target not in decoded or image[target] != 0x5B:
                raise Unsupported("caller jump has no checked destination")
            if op == 0x56:
                pc = target
            else:
                condition = stack.pop(0)
                if condition.literal is None:
                    prices = (*prices, cost)
                    return walk(
                        current.with_pc(pc, stack),
                        frames,
                        prices,
                        (condition.expression, False),
                    ) + walk(
                        current.with_pc(target, stack),
                        frames,
                        prices,
                        (condition.expression, True),
                    )
                if condition.literal:
                    pc = target
        elif op == 0x52:
            offset = stack.pop(0).literal
            value = stack.pop(0)
            if offset is None:
                raise Unsupported("caller entry store uses a symbolic address")
            extent = max(current.extent, ((offset + 63) // 32) * 32)
            new_words = extent // 32
            old_words = current.extent // 32
            cost += (
                3 * (new_words - old_words) + new_words**2 // 512 - old_words**2 // 512
            )
            mem = f"(EVM.SpillLayout.put {current.memory} {extent} {offset} {value.expression})"
            return walk(
                Frame(pc, tuple(stack), mem, extent), frames, (*prices, cost), guard
            )
        else:
            raise Unsupported(f"unsupported caller entry opcode {op:#x}")
        return walk(current.with_pc(pc, stack), frames, (*prices, cost), guard)

    return walk(frame, (), (), None)


def first_call(image, decoded, opcodes):
    entry = propose(image, decoded, opcodes, Frame(0, ()), {0x5A, 0xFD})
    accepted = [route for route in entry if image[route.frames[-1].pc] == 0x5A]
    rejected = [route for route in entry if image[route.frames[-1].pc] == 0xFD]
    if len(accepted) != 1 or len(rejected) != 1:
        raise Unsupported("expected an admitted dispatcher and a rejected dispatcher")
    first = accepted[0]
    if first.guard != ("env.value", False) or rejected[0].guard != ("env.value", True):
        raise Unsupported("expected a call-value guard at the caller entry")
    frame = first.frames[-1]
    successors = dict(pairwise(decoded))
    intervals = propose(
        image,
        decoded,
        opcodes,
        frame.with_pc(successors[frame.pc], (Word("sample"), *frame.stack)),
        {0x5A},
    )
    if len(intervals) != 1 or intervals[0].guard is not None:
        raise Unsupported(
            "expected a straight-line interval between the first two GAS instructions"
        )
    second = intervals[0]
    end = second.frames[-1]
    call = end.with_pc(successors[end.pc], (Word("request"), *end.stack))
    if image[call.pc] != 0xF1:
        raise Unsupported("expected value CALL immediately after the second GAS")
    return first, rejected[0], second, call


def render_funded(first, middle, call):
    stack = ", ".join(word.expression for word in call.stack)
    caller_stack = ", ".join(word.expression for word in call.stack[7:])
    return f"""
open EVM.Transaction.Reservoir (Meter)

def callFrame (env : World.Environment) (sample request : Word) : Frame :=
  ⟨env,image,{call.pc},[{stack}],{call.memory},[],0⟩

theorem callContinuation (journal : Journal) (env : World.Environment) (sample request : Word)
    (meter : Meter) (step : EVM.State.Amsterdam.Step) (accesses : List EVM.Transaction.BlockAccess.Access)
    (reached : EVM.State.Amsterdam.instruction cfg journal (callFrame env sample request) meter =
      .ok (step,accesses)) :
    let preserves := fun (after : Frame) =>
      after.environment = env ∧ after.code = image ∧ after.pc = {call.pc + 1} ∧
        after.stack = after.stack.headD 0 :: [{caller_stack}]
    match step with
    | .done .. => True
    | .next _ after _ => preserves after
    | .child child => ∀ outcome, preserves (child.finish outcome).2.1 := by
  have layout := EVM.State.Amsterdam.call_resume_layout cfg journal
    (callFrame env sample request) meter 241 step accesses (Or.inl rfl) rfl reached
  cases step <;> simp [callFrame] at layout ⊢ <;> exact layout

#print axioms callContinuation

private theorem runNext (fuel : Nat) (journal nextWorld : Journal) (frame next : Frame)
    (meter nextMeter : Meter)
    (step : EVM.State.Amsterdam.instruction cfg journal frame meter =
      .ok (.next nextWorld next nextMeter,[])) :
    EVM.State.Amsterdam.run cfg (fuel+1) journal frame meter =
      (EVM.State.Amsterdam.run cfg fuel nextWorld next nextMeter).map
        (fun outcome => {{outcome with result := {{outcome.result with work := outcome.result.work+1}}}}) := by
  rw [EVM.State.Amsterdam.run.eq_def]
  simp only [step, Bind.bind, Except.bind]
  cases EVM.State.Amsterdam.run cfg fuel nextWorld next nextMeter <;> rfl

private theorem setGas (fuel : Nat) (journal : Journal) (frame : Frame) (meter : Meter) (gas : Nat) :
    EVM.State.Amsterdam.run cfg fuel journal {{frame with gas}} meter =
    EVM.State.Amsterdam.run cfg fuel journal frame meter := by
  rw [EVM.State.Amsterdam.run.eq_def, EVM.State.Amsterdam.run.eq_def]
  cases fuel <;> rfl

theorem rootFunded (fuel : Nat) (journal : Journal) (env : World.Environment) (meter : Meter)
    (nonpayable : env.value = 0#256) (enough : {first.amount + 2 + middle.amount + 2} ≤ meter.execution) :
    let first := {{meter with execution := meter.execution-Entry.cost}}
    let firstDebit := {{first with execution := first.execution-2}}
    let second := {{firstDebit with execution := firstDebit.execution-BeforeRequest.cost}}
    let secondDebit := {{second with execution := second.execution-2}}
    let sample := BitVec.ofNat 256 firstDebit.execution
    let request := BitVec.ofNat 256 secondDebit.execution
    EVM.State.Amsterdam.run cfg (fuel+1+BeforeRequest.steps+1+Entry.steps) journal (Entry.stage0 env 0) meter =
      (EVM.State.Amsterdam.run cfg fuel journal (callFrame env sample request) secondDebit).map
        (fun outcome => {{outcome with result :=
          {{outcome.result with work := outcome.result.work+1+BeforeRequest.steps+1+Entry.steps}}}}) := by
  intro first firstDebit second secondDebit sample request
  have firstFit : Entry.cost ≤ meter.execution := by unfold Entry.cost; omega
  have beforeSample : ¬ first.execution < 2 := by dsimp [first, Entry.cost]; omega
  have middleFit : BeforeRequest.cost ≤ firstDebit.execution := by
    dsimp [firstDebit, first, Entry.cost, BeforeRequest.cost]; omega
  have beforeRequest : ¬ second.execution < 2 := by
    dsimp [second, firstDebit, first, Entry.cost, BeforeRequest.cost]; omega
  have p := (Entry.checked journal env 0 nonpayable).paid (fuel+1+BeforeRequest.steps+1) meter firstFit
  rw [p]
  have debitFirst := EVM.State.Amsterdam.CallerTrace.gas_sample cfg journal
    (Entry.endpoint env 0) first rfl rfl (of_decide_eq_true rfl)
  simp only [beforeSample, ite_false] at debitFirst
  have firstNext : EVM.MessageBoundary.afterGas {{Entry.endpoint env 0 with gas := first.execution}} =
      {{BeforeRequest.stage0 env sample with gas := firstDebit.execution}} := rfl
  rw [firstNext] at debitFirst
  rw [runNext (fuel+1+BeforeRequest.steps) journal journal _ _ first firstDebit debitFirst]
  rw [setGas]
  rw [(BeforeRequest.checked journal env sample).paid (fuel+1) firstDebit middleFit]
  have debitSecond := EVM.State.Amsterdam.CallerTrace.gas_sample cfg journal
    (BeforeRequest.endpoint env sample) second rfl rfl (of_decide_eq_true rfl)
  simp only [beforeRequest, ite_false] at debitSecond
  have secondNext : EVM.MessageBoundary.afterGas {{BeforeRequest.endpoint env sample with gas := second.execution}} =
      {{callFrame env sample request with gas := secondDebit.execution}} := rfl
  rw [secondNext] at debitSecond
  rw [runNext fuel journal journal _ _ second secondDebit debitSecond, setGas]
  cases EVM.State.Amsterdam.run cfg fuel journal (callFrame env sample request) secondDebit <;> rfl

#print axioms rootFunded
"""


def call_memory(call):
    windows = tuple(word.literal for word in call.stack[3:7])
    if len(windows) != 4 or None in windows:
        raise Unsupported("symbolic windows in the Amsterdam call continuation")
    start, size, output, count = windows
    input_extent = (
        max(call.extent, 32 * ((start + size + 31) // 32)) if size else call.extent
    )
    extent = (
        max(input_extent, 32 * ((output + count + 31) // 32)) if count else input_extent
    )
    if extent > 65536:
        raise Unsupported("Amsterdam call output exceeds the proved memory range")
    return windows, input_extent, extent


def render_call_memory(call):
    (start, size, output, count), input_extent, extent = call_memory(call)
    return f"""
theorem callMemory (journal : Journal) (env : World.Environment) (sample request : Word)
    (meter : Meter) (step : Amsterdam.Step) (accesses : List EVM.Transaction.BlockAccess.Access)
    (reached : Amsterdam.instruction cfg journal (callFrame env sample request) meter =
      .ok (step,accesses)) :
    let resumes := fun (after : Frame) =>
      after.memory.length = {extent} ∧ (after.stack.headD 0 = 0 ∨ after.stack.headD 0 = 1)
    match step with
    | .done .. => True
    | .next _ after _ => resumes after
    | .child child => ∀ outcome, resumes (child.finish outcome).2.1 := by
  let physical := callFrame env sample request
  let input := EVM.SpillLayout.pad physical.memory {input_extent}
  let active := EVM.SpillLayout.pad input {extent}
  have initialLength : physical.memory.length = {call.extent} := by
    simp [physical, callFrame, EVM.SpillLayout.put, EVM.SpillLayout.pad]
  have inputLength : input.length = {input_extent} := by
    simp [input, EVM.SpillLayout.pad, initialLength]
  have activeLength : active.length = {extent} := by
    simp [active, EVM.SpillLayout.pad, inputLength]
  have inputExpanded : expand physical.memory {start} {size} = .ok input :=
    EVM.SpillLayout.expand_at _ _ _ _ (by simp [requiredWords, memoryWords, initialLength]) (by decide)
  have outputExpanded : expand input {output} {count} = .ok active :=
    EVM.SpillLayout.expand_at _ _ _ _ (by simp [requiredWords, memoryWords, inputLength]) (by decide)
  have memory := Amsterdam.call_resume_memory cfg journal physical meter 241 step accesses
    (Or.inl rfl) rfl {start} {size} {output} {count} input active rfl inputExpanded outputExpanded reached
  cases step <;> simp [activeLength] at memory ⊢ <;> exact memory

#print axioms callMemory
"""


ROOT_SHORT = """
open EVM.Transaction.Reservoir (Meter)

private theorem runDone (fuel : Nat) (journal : Journal) (frame : Frame)
    (meter finishedMeter : Meter) (result : Result)
    (action : EVM.State.Amsterdam.instruction cfg journal frame meter =
      .ok (.done result finishedMeter,[])) :
    EVM.State.Amsterdam.run cfg (fuel+1) journal frame meter =
      .ok ⟨{result with work := result.work+1},finishedMeter,[]⟩ := by
  rw [EVM.State.Amsterdam.run.eq_def]
  simp only [action, Bind.bind, Except.bind]
  rfl

theorem rootShort (fuel : Nat) (journal : Journal) (env : World.Environment) (meter : Meter)
    (nonpayable : env.value = 0#256)
    (short : meter.execution < Entry.cost+2+BeforeRequest.cost+2) :
    ∃ outcome,
      EVM.State.Amsterdam.run cfg (fuel+1+BeforeRequest.steps+1+Entry.steps) journal
        (Entry.stage0 env 0) meter = .ok outcome ∧
      outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
      outcome.meter = {meter with execution := 0} := by
  let first := {meter with execution := meter.execution-Entry.cost}
  let firstDebit := {first with execution := first.execution-2}
  let second := {firstDebit with execution := firstDebit.execution-BeforeRequest.cost}
  let sample := BitVec.ofNat 256 firstDebit.execution
  let entryTrace := Entry.checked journal env 0 nonpayable
  by_cases prefixShort : meter.execution < Entry.cost
  · obtain ⟨outcome, ran, stop, data, gas, _⟩ :=
      entryTrace.unpaid (fuel+1+BeforeRequest.steps+1) meter prefixShort
    exact ⟨outcome,ran,stop,data,gas⟩
  · rw [entryTrace.paid (fuel+1+BeforeRequest.steps+1) meter (Nat.le_of_not_gt prefixShort)]
    have firstSample := EVM.State.Amsterdam.CallerTrace.gas_sample cfg journal
      (Entry.endpoint env 0) first rfl rfl (of_decide_eq_true rfl)
    by_cases firstShort : first.execution < 2
    · simp only [firstShort, ite_true] at firstSample
      rw [runDone (fuel+1+BeforeRequest.steps) journal _ first _ _ firstSample]
      exact ⟨_,rfl,rfl,rfl,rfl⟩
    · simp only [firstShort, ite_false] at firstSample
      have firstNext : EVM.MessageBoundary.afterGas {Entry.endpoint env 0 with gas := first.execution} =
          {BeforeRequest.stage0 env sample with gas := firstDebit.execution} := rfl
      rw [firstNext] at firstSample
      rw [runNext (fuel+1+BeforeRequest.steps) journal journal _ _ first firstDebit firstSample, setGas]
      let middle := BeforeRequest.checked journal env sample
      by_cases middleShort : firstDebit.execution < BeforeRequest.cost
      · obtain ⟨outcome, ran, stop, data, gas, _⟩ := middle.unpaid (fuel+1) firstDebit middleShort
        rw [ran]
        exact ⟨_,rfl,stop,data,gas⟩
      · have secondShort : second.execution < 2 := by dsimp [second,firstDebit,first] at *; omega
        rw [middle.paid (fuel+1) firstDebit (Nat.le_of_not_gt middleShort)]
        have secondSample := EVM.State.Amsterdam.CallerTrace.gas_sample cfg journal
          (BeforeRequest.endpoint env sample) second rfl rfl (of_decide_eq_true rfl)
        simp only [secondShort, ite_true] at secondSample
        rw [runDone fuel journal _ second _ _ secondSample]
        exact ⟨_,rfl,rfl,rfl,rfl⟩

#print axioms rootShort
"""


def render_rejected(pc, steps):
    return f"""
theorem rootRejected (journal : Journal) (env : World.Environment) (meter : Meter)
    (nonzero : env.value ≠ 0#256) :
    let start := Rejected.stage0 env 0
    let settled := (EVM.State.Amsterdam.run cfg (1+Rejected.steps) journal start meter).map
      (EVM.State.Amsterdam.settleRoot journal)
    if Rejected.cost ≤ meter.execution then
      let remaining := ({{meter with execution := meter.execution-Rejected.cost}} : Meter).rollback
      settled = .ok ⟨⟨.reverted,[],journal,remaining.execution,1+Rejected.steps⟩,remaining,[]⟩
    else
      ∃ outcome, settled = .ok outcome ∧ outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
        outcome.result.world = journal ∧ outcome.meter = {{meter.rollback with execution := 0}} := by
  dsimp only
  have trace := Rejected.checked journal env 0 nonzero
  split
  · rename_i paid
    let terminal (balance : Nat) : Result := ⟨.reverted,[],journal,balance,0⟩
    have halted (later : Meter) :
        EVM.State.Amsterdam.instruction cfg journal (Rejected.endpoint env 0) later =
          .ok (.done (terminal later.execution) {{later with execution := (terminal later.execution).gas}},[]) := by
      apply EVM.State.Amsterdam.executionReturn cfg journal _ 0xfd rfl (Or.inr rfl)
      intro balance
      have input := code.instruction_eq cfg journal {{Rejected.endpoint env 0 with gas := balance}}
      have same : ({{Rejected.endpoint env 0 with gas := balance,code := code.bytes}} : Frame) =
          {{Rejected.endpoint env 0 with gas := balance}} := rfl
      rw [same] at input
      rw [input]
      have fetched : code.get? {pc} = some 0xfd := rfl
      have schema : available cfg 0xfd = ⟨true,0,0,2,0⟩ := rfl
      simp [Rejected.endpoint, Rejected.stage{steps}, instructionWithImage, imageSize, cfgFork, fetched,
        schema, pureOp, withMemory, memoryCharge, memoryCost, requiredWords, memoryWords, expand,
        Bind.bind, Except.bind, Pure.pure, Except.pure, readBytes, terminal]
    rw [trace.settledHalt journal meter terminal halted paid]
    simp [EVM.State.Amsterdam.settleRoot, EVM.State.Amsterdam.exitKind,
      EVM.Transaction.Reservoir.FrameMeter.settle, Meter.rollback, terminal]
  · rename_i unpaid
    obtain ⟨outcome,exhausted,stop,data,world,_,remaining⟩ :=
      trace.settledShort journal meter (Nat.lt_of_not_ge unpaid)
    exact ⟨outcome,exhausted,stop,data,world,remaining⟩

#print axioms rootRejected
"""


def as_path(segment, return_data="[]"):
    return Path(
        tuple(
            Stage(frame.pc, frame.stack, frame.memory, return_data)
            for frame in segment.frames
        ),
        Word(segment.guard[0]) if segment.guard else None,
        segment.guard[1] if segment.guard else False,
        segment.prices,
    )


def root_source(image, decoded, opcodes):
    first, rejected, second, call = first_call(image, decoded, opcodes)
    terminal = rejected.frames[-1]
    if tuple(word.literal for word in terminal.stack[:2]) != (0, 0):
        raise Unsupported("expected an empty revert on the nonpayable entry edge")
    header = """import CallerCuts
import SolarTV.EVMIR.Transforms.SpillLayout
import SolarTV.EVMIR.State.Transactions.TerminalPrefix
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix executionStep)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

private theorem length_word (value : Word) : (wordBytes value).length = 32 := by simp [wordBytes]
attribute [local irreducible] wordBytes readWord
"""
    sources = [header]
    for name, segment in (
        ("Entry", first),
        ("Rejected", rejected),
        ("BeforeRequest", second),
    ):
        sources.append(
            path_source(
                name, as_path(segment), image, opcodes, ("sample",), memory_input=False
            )
        )
    sources.extend(
        [
            render_funded(first, second, call),
            render_call_memory(call),
            ROOT_SHORT,
            render_rejected(terminal.pc, len(rejected.prices)),
        ]
    )
    summary = {
        "first_gas": {"pc": first.frames[-1].pc, "debit_so_far": first.amount},
        "second_gas": {
            "pc": second.frames[-1].pc,
            "debit_so_far": first.amount + 2 + second.amount,
        },
        "call": {
            "pc": call.pc,
            "debit_so_far": first.amount + 2 + second.amount + 2,
            "resumed_memory": call_memory(call)[2],
        },
        "nonpayable_revert": {"pc": terminal.pc, "debit_so_far": rejected.amount},
    }
    return "".join(sources), summary
