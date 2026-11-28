import SolarTV.EVMIR.State.BudgetedPath
import SolarTV.State.MemoryLaws

/-! Extract exact metered paths from the actual interpreter for instructions
whose funded action is independent of the incoming execution balance. -/

namespace SolarTV.EVM.State.ExactPath
open EvmRules SolarTV.Execution BudgetedPath

private def normalStop (stop : Stop) : Bool := stop == .success || stop == .reverted

private def refuel (gas : Nat) : Step → Step
  | .next world frame => .next world {frame with gas}
  | .done result => if normalStop result.stop then .done {result with gas} else .done result
  | other => other

private def priced (world : Journal) (cost : Nat) (action : Action) (gas : Nat) : Action :=
  if gas < cost then stepExhausted world else action.map (refuel (gas-cost))

private def Stable (world : Journal) (exec : Nat → Action) : Prop :=
  ∃ cost action, ∀ gas, exec gas = priced world cost action gas

private theorem constant_failed (world : Journal) : Stable world (fun _ => stepFailed world) :=
  ⟨0, stepFailed world, by simp [priced, stepFailed, Except.map, refuel, normalStop]⟩

private theorem metered_affine (world : Journal) (price : Nat) (action : Action) :
    Stable world (fun gas => if gas < price then stepExhausted world else action.map (refuel (gas-price))) :=
  ⟨price,action,fun _ => rfl⟩

private theorem metered_next (world : Journal) (frame : Frame) (price : Nat) (stack : EVM.Stack) :
    Stable world (fun gas => if gas < price then stepExhausted world
      else next world {frame with gas := gas-price} stack) :=
  metered_affine world price (next world frame stack)

private theorem metered_jump (world : Journal) (frame : Frame) (price : Nat)
    (target : Word) (rest : EVM.Stack) (fallthrough valid : Bool) :
    Stable world (fun gas => if gas < price then stepExhausted world else
      if fallthrough then next world {frame with gas := gas-price} rest
      else if !valid then stepFailed world else
        .ok (.next world {frame with gas := gas-price,stack := rest,pc := target.toNat})) := by
  cases fallthrough <;> cases valid
  all_goals
    first
    | exact metered_next world frame price rest
    | exact metered_affine world price (stepFailed world)
    | exact metered_affine world price (.ok (.next world {frame with stack := rest,pc := target.toNat}))

private theorem metered_memory (world : Journal) (frame : Frame) (base address size : Nat)
    (action : Frame → Action)
    (independent : ∀ memory gas, action {frame with memory, gas} =
      (action {frame with memory, gas := 0}).map (refuel gas)) :
    Stable world (fun gas => withMemory world {frame with gas} base address size action) := by
  refine ⟨base + memoryCharge frame.memory address size,
    (expand frame.memory address size).bind (fun memory => action {frame with memory, gas := 0}), ?_⟩
  intro gas
  by_cases short : gas < base + memoryCharge frame.memory address size
  · simp [withMemory, priced, short]
  · cases h : expand frame.memory address size <;>
      simp only [withMemory, priced, short, ite_false, h, Bind.bind, Except.bind]
    · rfl
    · apply independent

/-- Only opcodes with gas-independent funded behavior are admitted. The
checker declines unsupported instructions at every point on the path. -/
def supported (opcode : Nat) : Bool :=
  (pureOp opcode).isSome || (0x60 ≤ opcode && opcode ≤ 0x9f) ||
    [0x00,0x30,0x32,0x33,0x34,0x35,0x36,0x37,0x38,0x39,0x3a,0x3d,
      0x50,0x51,0x52,0x53,0x56,0x57,0x58,0x59,0x5b,0x5e,0x5f,0xf3,0xfd].contains opcode

set_option linter.unusedSimpArgs false in
set_option maxRecDepth 4096 in
set_option maxHeartbeats 5000000 in
private theorem stable_image (cfg : Config) (world : Journal) (frame : Frame) (size : Nat)
    (byte : Byte) (immediate : Nat → Word) (jump : Word → Bool)
    (fork : cfg.fork.atLeast .amsterdam = false) (known : supported byte.toNat = true) :
    Stable world (fun gas => instructionWithImage cfg world {frame with gas} size byte immediate jump) := by
  by_cases outside : size ≤ frame.pc
  · refine ⟨0,.ok (.done ⟨.success,[],world,0,0⟩),?_⟩
    intro gas
    simp [instructionWithImage, outside, priced, Except.map, refuel, normalStop]
  by_cases unavailable : (available cfg byte.toNat).available = false
  · simpa [instructionWithImage,outside,unavailable] using constant_failed world
  have enabled : (available cfg byte.toNat).available = true := by
    cases h : (available cfg byte.toNat).available <;> simp_all
  let info := available cfg byte.toNat
  by_cases height : (decide (frame.stack.length < info.inputs) ||
      decide (frame.stack.length - info.inputs + info.outputs > 1024)) = true
  · simp only [info] at height
    simpa only [instructionWithImage, outside, ite_true, ite_false, enabled, Bool.not_true,
      Bool.false_eq_true, fork, Bool.false_and, height] using constant_failed world
  simp only [info] at height
  simp only [instructionWithImage, outside, ite_false, enabled, Bool.not_true, Bool.false_eq_true,
    fork, Bool.false_and, height]
  cases pure : pureOp byte.toNat with
  | some op =>
    simp only [pure]
    let fee := if byte.toNat = 0x0a then
      info.dynamic * ((256 - (frame.stack[1]?.getD 0).clz.toNat + 7) / 8) else 0
    refine ⟨info.base+fee,(match EVM.step (.ofEnvironment frame.environment frame.returnData) op frame.stack with
      | none => stepFailed world
      | some stack => next world frame stack),?_⟩
    intro gas
    by_cases short : gas < info.base+fee
    · simp only [info, fee] at short
      simp only [priced, info, fee, short, ite_true]
    · simp only [info, fee] at short
      simp only [priced, info, fee, short, ite_false, Nat.sub_sub]
      cases EVM.step (.ofEnvironment frame.environment frame.returnData) op frame.stack <;> rfl
  | none =>
    simp only [pure, Option.isSome_none, supported, Bool.false_or] at known
    simp only [pure]
    by_cases push : 0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x7f
    · simp only [push, ite_true]
      exact metered_affine world _ (.ok (.next world {frame with
        pc := frame.pc + 1 + (byte.toNat-0x5f)
        stack := immediate (byte.toNat-0x5f) :: frame.stack}))
    simp only [push, ite_false]
    by_cases shuffle : 0x80 ≤ byte.toNat ∧ byte.toNat ≤ 0x9f
    · simp only [shuffle, ite_true]
      let op := if byte.toNat < 0x90 then EVM.Op.dup ⟨byte.toNat-0x80,by omega⟩
        else EVM.Op.swap ⟨byte.toNat-0x90,by omega⟩
      refine ⟨info.base,(match EVM.step ⟨0,0,0,[],0⟩ op frame.stack with
        | none => stepFailed world
        | some stack => next world frame stack),?_⟩
      intro gas
      simp only [priced]
      change (if gas < info.base then _ else match EVM.step _ op frame.stack with
        | none => stepFailed world | some stack => next world {frame with gas := gas - info.base} stack) = _
      split
      · rfl
      · split <;> rfl
    simp only [shuffle, ite_false]
    have noRanges : ¬(0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x9f) := by omega
    simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, noRanges, false_or] at known
    simp only [List.contains_cons, List.contains_nil, Bool.or_false, beq_iff_eq, Bool.or_eq_true] at known
    rcases known with h | h | h | h | h | h | h | h | h | h | h |
      h | h | h | h | h | h | h | h | h | h | h | h | h | h
    all_goals rw [h]
    all_goals try (exact ⟨0,.ok (.done ⟨.success,[],world,0,0⟩),fun _ => rfl⟩)
    all_goals try
      first
      | exact metered_next world frame (available cfg 0x30).base
          (frame.environment.address.setWidth 256 :: frame.stack.drop (available cfg 0x30).inputs)
      | exact metered_next world frame (available cfg 0x32).base
          (frame.environment.origin.setWidth 256 :: frame.stack.drop (available cfg 0x32).inputs)
      | exact metered_next world frame (available cfg 0x33).base
          (frame.environment.caller.setWidth 256 :: frame.stack.drop (available cfg 0x33).inputs)
      | exact metered_next world frame (available cfg 0x34).base
          (frame.environment.value :: frame.stack.drop (available cfg 0x34).inputs)
      | exact metered_next world frame (available cfg 0x36).base
          (BitVec.ofNat 256 frame.environment.input.length :: frame.stack.drop (available cfg 0x36).inputs)
      | exact metered_next world frame (available cfg 0x38).base
          (BitVec.ofNat 256 size :: frame.stack.drop (available cfg 0x38).inputs)
      | exact metered_next world frame (available cfg 0x3a).base
          (frame.environment.gasPrice :: frame.stack.drop (available cfg 0x3a).inputs)
      | exact metered_next world frame (available cfg 0x3d).base
          (BitVec.ofNat 256 frame.returnData.length :: frame.stack.drop (available cfg 0x3d).inputs)
      | exact metered_next world frame (available cfg 0x58).base
          (BitVec.ofNat 256 frame.pc :: frame.stack.drop (available cfg 0x58).inputs)
      | exact metered_next world frame (available cfg 0x59).base
          (BitVec.ofNat 256 frame.memory.length :: frame.stack.drop (available cfg 0x59).inputs)
      | exact metered_next world frame (available cfg 0x5f).base
          (0 :: frame.stack.drop (available cfg 0x5f).inputs)
      | exact metered_next world frame _ _
    all_goals try
      let row (opcode : Nat) := available cfg opcode
      let address (opcode : Nat) := ((frame.stack.take (row opcode).inputs)[0]?.getD 0).toNat
      let offset (opcode : Nat) := ((frame.stack.take (row opcode).inputs)[1]?.getD 0).toNat
      let count (opcode : Nat) := ((frame.stack.take (row opcode).inputs)[2]?.getD 0).toNat
      have copy (opcode : Nat) :=
        metered_memory world frame ((row opcode).base + (row opcode).dynamic * ((count opcode + 31) / 32))
          (address opcode) (count opcode) (fun f =>
            let source := if opcode = 0x37 then frame.environment.input else frame.code
            let memory := writeBytes f.memory (address opcode) (readBytes source (offset opcode) (count opcode))
            next world {f with memory} (frame.stack.drop (row opcode).inputs)) (by intros; rfl)
      first | exact copy 0x37 | exact copy 0x39
    all_goals try simp only [Nat.reduceEq, Bool.false_and, Bool.false_eq_true, ite_false]
    all_goals try exact metered_jump world frame _ _ _ _ _
    all_goals try apply metered_memory world frame
    all_goals try (intro memory gas; rfl)
    all_goals try
      intro memory gas
      dsimp only [Bind.bind, Except.bind]
      split <;> simp_all [Except.map, refuel, next]

private def remaining : Step → Option Nat
  | .next _ frame => some frame.gas
  | .done result => if normalStop result.stop then some result.gas else none
  | _ => none

private theorem repriced_remaining (signal : Step) (balance : Nat) :
    remaining (refuel balance signal) = (remaining signal).map (fun _ => balance) := by
  cases signal <;> try rfl
  case done result =>
    cases h : normalStop result.stop <;> simp [remaining, refuel, h]

private theorem refuel_twice (signal : Step) (old new : Nat) :
    refuel new (refuel old signal) = refuel new signal := by
  cases signal <;> try rfl
  case done result =>
    cases h : normalStop result.stop <;> simp [refuel, h]

private theorem quote {world : Journal} {execute : Nat → Action} (stable : Stable world execute)
    (probe left : Nat) (signal : Step) (found : execute probe = .ok signal)
    (live : remaining signal = some left) (gas : Nat) :
    execute gas = priced world (probe-left) (.ok signal) gas := by
  obtain ⟨minimum, body, metered⟩ := stable
  rw [metered probe] at found
  by_cases short : probe < minimum
  · simp only [priced, short, ite_true, stepExhausted, Except.ok.injEq] at found
    subst signal
    simp [remaining, normalStop] at live
  simp only [priced, short, ite_false] at found
  cases body with
  | error reason => contradiction
  | ok reply =>
    simp only [Except.map, Except.ok.injEq] at found
    subst signal
    rw [repriced_remaining] at live
    cases h : remaining reply with
    | none => simp [h] at live
    | some earlier =>
      simp only [h, Option.map_some, Option.some.injEq] at live
      have cost : probe-left = minimum := by omega
      rw [metered gas, cost]
      simp [priced, Except.map, refuel_twice]

structure Cut where
  pc : Nat
  opcode : Nat
  next : Nat
  beforeStack : EVM.Stack
  afterStack : EVM.Stack
  beforeExtent : Nat
  extent : Nat
  memoryWord : Option Word
  deriving DecidableEq

inductive Endpoint where
  | resume (world : Journal) (frame : Frame)
  | halt (exit : Exit)
  deriving DecidableEq

structure Segment where
  debits : List Debit
  endpoint : Endpoint
  cuts : List Cut := []
  initialHeap : Option (List Byte) := none
  deriving DecidableEq

def probe : Nat := 30000000

def opcodeAt (frame : Frame) : Nat := (frame.code[frame.pc]?.getD 0).toNat

private def saveCut (before after : Frame) (plan : Segment) : Segment :=
  let opcode := opcodeAt before
  let memoryWord := if opcode == 0x51 || opcode == 0x52 then
    some (readWord after.memory (before.stack.headD 0).toNat) else none
  let cut := ⟨before.pc, opcode, after.pc, before.stack, after.stack,
    before.memory.length, after.memory.length, memoryWord⟩
  let cuts := if [0x51,0x52,0x56,0x57].contains opcode then cut :: plan.cuts else plan.cuts
  let initialHeap := if opcode = 0x52 && before.memory.isEmpty && before.stack.headD 0 == 64
    then some after.memory else plan.initialHeap
  {plan with cuts,initialHeap}

/-- Follow the actual decoded instructions up to a work boundary or halt.
A boundary preserves the complete frame so separately checked segments can
be joined without trusting the proposed intermediate stack or memory. -/
def walk (cfg : Config) : Nat → Journal → Frame → Option Segment
  | 0, world, frame => some ⟨[], .resume world frame, [], none⟩
  | fuel+1, world, frame => do
    if !supported (opcodeAt frame) then none else
    let signal ← (instruction cfg world {frame with gas := probe}).toOption
    let left ← remaining signal
    let debit := ⟨probe-left,probe-left⟩
    match signal with
    | .next nextWorld after =>
      let tail ← walk cfg fuel nextWorld after
      let marked := saveCut frame after tail
      return {marked with debits := debit :: tail.debits}
    | .done result =>
      if result.work = 0 then some ⟨[debit],.halt ⟨result.stop,result.data,result.world⟩,[],none⟩ else none
    | _ => none

def Segment.Checked (cfg : Config) (world : Journal) (frame : Frame) (segment : Segment) : Prop :=
  match segment.endpoint with
  | .halt exit => BudgetedPath.Checked cfg world frame segment.debits exit
  | .resume nextWorld after =>
    ∀ {debits exit}, BudgetedPath.Checked cfg nextWorld after debits exit →
      BudgetedPath.Checked cfg world frame (segment.debits ++ debits) exit

theorem checked (cfg : Config) (fork : cfg.fork.atLeast .amsterdam = false)
    (fuel : Nat) (world : Journal) (frame : Frame) (trace : Segment)
    (proposed : walk cfg fuel world frame = some trace) : trace.Checked cfg world frame := by
  induction fuel generalizing world frame trace with
  | zero =>
    simp only [walk, Option.some.injEq] at proposed
    subst trace
    exact fun tail => tail
  | succ fuel ih =>
    by_cases allowed : supported (opcodeAt frame) = true
    · have scheme : Stable world (fun gas => instruction cfg world {frame with gas}) :=
        stable_image cfg world frame frame.code.length (frame.code[frame.pc]?.getD 0)
          (pushValue frame.code frame.pc) (validJump frame.code) fork allowed
      cases issued : instruction cfg world {frame with gas := probe} with
      | error reason => simp [walk, Except.toOption, allowed, issued] at proposed
      | ok signal =>
        cases found : remaining signal with
        | none => simp [walk, Except.toOption, allowed, issued, found] at proposed
        | some left =>
          have law := quote scheme probe left signal issued found
          cases signal with
          | call | create => simp [remaining] at found
          | done result =>
            by_cases work : result.work = 0
            all_goals simp [walk, Except.toOption, allowed, issued, found, work] at proposed
            subst trace
            have successful : normalStop result.stop = true := by
              cases h : normalStop result.stop <;> simp [remaining,h] at found ⊢
            have stop : ∀ gas, refuel gas (.done result) =
                .done (Exit.result ⟨result.stop,result.data,result.world⟩ gas) := by
              intro gas
              cases result
              simp_all [refuel, Exit.result]
            apply Checked.halt (Nat.le_refl _)
            intro balance
            simpa only [priced, Except.map, stop] using law balance
          | next nextWorld after =>
            cases joined : walk cfg fuel nextWorld after with
            | none => simp [walk, Except.toOption, allowed, issued, found, joined] at proposed
            | some tail =>
              simp [walk, Except.toOption, allowed, issued, found, joined] at proposed
              subst trace
              have suffix := ih nextWorld after tail joined
              cases h : tail.endpoint with
              | halt exit =>
                simp only [Segment.Checked, saveCut, h] at suffix ⊢
                exact .next (Nat.le_refl _) (by
                  intro balance
                  simpa only [priced, Except.map, refuel] using law balance) suffix
              | resume laterWorld laterFrame =>
                simp only [Segment.Checked, saveCut, h, List.cons_append] at suffix ⊢
                intro debits exit rest
                exact .next (Nat.le_refl _) (by
                  intro balance
                  simpa only [priced, Except.map, refuel] using law balance) (suffix rest)
    · simp [walk, allowed] at proposed

end SolarTV.EVM.State.ExactPath
