import SolarTV.EVMIR.State.PrefixPricing
import SolarTV.EVMIR.State.ControlFlow
import SolarTV.EVMIR.Transforms.MessageBoundary

/-! Price the physical route following GAS. A reference execution finds the
debits with the actual sampled word held fixed. The checked route then
determines the same continuation or the first unpaid instruction at the
real balance. -/

namespace SolarTV.EVM.MeteredSample
open EvmRules SolarTV.Execution State

structure Plan where
  journal : Journal
  frame : Frame
  debit : Nat

/-- An ordinary prefix discovered by running the emitted instructions.
The terminal opcode is left for its own gas or call proof. -/
structure Prefix (cfg : Config) (world : Journal) (frame : Frame) where
  journal : Journal
  last : Frame
  work : Nat
  debit : Nat
  image : last.code = frame.code
  checked : MeteredPrefix cfg world frame journal last work debit

/-- Follow the physical successor of each admitted opcode. This requires
no proposed PC list or live frame after the entry. Fuel bounds the search. -/
def scan (cfg : Config) (code : CodeChunks) (fork : cfg.fork = .cancun)
    (boundary : Byte → Bool) (fuel : Nat) (world : Journal) (frame : Frame)
    (image : frame.code = code.bytes) : Option (Prefix cfg world frame) :=
  match found : code.get? frame.pc with
  | none => none
  | some byte => do
    if boundary byte then
      return ⟨world,frame,0,0,rfl,.done _ _⟩
    else
      match fuel with
      | 0 => none
      | fuel+1 =>
        if allowed : PrefixPricing.admitted byte.toNat = true then
          let action := instructionWithImage cfg world frame code.size byte
            (code.immediate frame.pc) (fun target => (code.jumps 0).contains target.toNat)
          match ran : action with
          | .ok (.next updated nextFrame) =>
            have fetched : frame.code[frame.pc]? = some byte := by
              rw [image, ← CodeChunks.get_eq]
              exact found
            have step : instruction cfg world frame = .ok (.next updated nextFrame) := by
              have decode := code.instruction_eq cfg world frame
              have withCode : ({frame with code := code.bytes} : Frame) = frame := by
                cases frame
                simp_all
              rw [withCode, found, Option.getD_some] at decode
              exact decode.trans ran
            have nextImage := (instruction_control cfg world frame frame.code.length byte
              (pushValue frame.code frame.pc) (validJump frame.code) (.next updated nextFrame)
              nextFrame (by simpa only [instruction, fetched, Option.getD_some] using step)
              rfl).2.2.1
            let rest ← scan cfg code fork boundary fuel updated nextFrame (nextImage.trans image)
            return ⟨rest.journal,rest.last,rest.work+1,(frame.gas-nextFrame.gas)+rest.debit,
              rest.image.trans nextImage,.step (PrefixPricing.metered_step cfg world updated
                frame nextFrame fork (by simpa [fetched] using allowed) step) rest.checked⟩
          | _ => none
        else none

/-- Follow the checked parent PCs without executing the destination. All
steps run the actual interpreter at the supplied reference balance. -/
def plan (cfg : Config) (code : CodeChunks) (target : Nat) :
    List Nat → Journal → Frame → Option Plan
  | [], world, frame =>
    if frame.pc = target then some ⟨world,frame,0⟩ else none
  | pc :: rest, world, frame => do
    let byte := (code.get? pc).getD 0
    if frame.pc ≠ pc || !PrefixPricing.admitted byte.toNat then none
    else
      let .ok (.next nextWorld after) := instructionWithImage cfg world frame code.size byte
        (code.immediate pc) (fun target => (code.jumps 0).contains target.toNat) | none
      let tail ← plan cfg code target rest nextWorld after
      return {tail with debit := (frame.gas-after.gas)+tail.debit}

theorem plan_sound (cfg : Config) (code : CodeChunks) (route : List Nat) (target : Nat)
    (world : Journal) (frame : Frame) (schedule : Plan)
    (fork : cfg.fork = .cancun)
    (image : frame.code = code.bytes)
    (checked : plan cfg code target route world frame = some schedule) :
    schedule.frame.pc = target ∧ schedule.frame.code = frame.code ∧
      MeteredPrefix cfg world frame schedule.journal schedule.frame route.length schedule.debit := by
  induction route generalizing world frame schedule with
  | nil =>
    by_cases atTarget : frame.pc = target
    · simp only [plan, atTarget, ite_true, Option.some.injEq] at checked
      subst schedule
      exact ⟨atTarget,rfl,.done _ _⟩
    · simp [plan, atTarget] at checked
  | cons pc rest ih =>
    by_cases atInstruction : frame.pc = pc
    · by_cases allowed : PrefixPricing.admitted ((code.get? pc).getD 0).toNat = true
      · simp only [plan, atInstruction, allowed, ne_eq, not_true_eq_false, decide_false,
          Bool.not_true, Bool.or_self, Bool.false_eq_true, ite_false] at checked
        have withCode : ({frame with code := code.bytes} : Frame) = frame := by
          cases frame
          simp_all
        have decode := code.instruction_eq cfg world frame
        rw [withCode, atInstruction] at decode
        rw [← decode] at checked
        cases step : instruction cfg world frame with
        | error => simp [step] at checked
        | ok signal =>
          cases signal with
          | next nextWorld after =>
            cases planned : plan cfg code target rest nextWorld after with
            | none => simp [step, planned, Bind.bind, Option.bind] at checked
            | some tail =>
              simp only [step, planned, Bind.bind, Option.bind, Pure.pure,
                Option.some.injEq] at checked
              subst schedule
              have changed := instruction_control cfg world frame frame.code.length
                (frame.code[frame.pc]?.getD 0) (pushValue frame.code frame.pc) (validJump frame.code)
                (.next nextWorld after) after step rfl
              obtain ⟨targetPc, codeEq, continuing⟩ :=
                ih nextWorld after tail (changed.2.2.1.trans image) planned
              have admitted : PrefixPricing.admitted (frame.code[frame.pc]?.getD 0).toNat =
                  true := by simpa [atInstruction, image, CodeChunks.get_eq] using allowed
              exact ⟨targetPc,codeEq.trans changed.2.2.1,.step
                (PrefixPricing.metered_step cfg world nextWorld frame after fork admitted step)
                continuing⟩
          | done | call | create => simp [step] at checked
      · simp [plan, atInstruction] at checked
        exact False.elim (allowed checked.1)
    · simp [plan, atInstruction] at checked

/-- Run from the physical GAS instruction at any balance. Changing the pricing
probe leaves the real GAS word unchanged, including in the final stack. -/
theorem run_exact (cfg : Config) (code : CodeChunks) (route : List Nat) (target : Nat)
    (world : Journal) (before : Frame) (schedule : Plan) (probe work : Nat)
    (fork : cfg.fork = .cancun)
    (image : before.code = code.bytes)
    (opcode : before.code[before.pc]? = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (space : before.stack.length < 1024)
    (checked : plan cfg code target route world {(MessageBoundary.afterGas before) with gas := probe} =
      some schedule) :
    schedule.frame.pc = target ∧
      if before.gas < 2+schedule.debit then
        ∃ result, run (work+route.length+1) cfg world before = .ok result ∧
          result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
      else
        run (work+route.length+1) cfg world before = (do
          let result ← run work cfg schedule.journal
            {schedule.frame with gas := before.gas-2-schedule.debit}
          return {result with work := result.work+route.length+1}) := by
  obtain ⟨atTarget,_,trace⟩ := plan_sound cfg code route target world
    {(MessageBoundary.afterGas before) with gas := probe} schedule fork image checked
  refine ⟨atTarget,?_⟩
  have sampled := MessageBoundary.sample cfg world before opcode schema space
  by_cases short : before.gas < 2
  · have total : before.gas < 2+schedule.debit := by omega
    simp only [total, ite_true]
    rw [run_done (work+route.length) (by simpa only [short, ite_true, stepExhausted] using sampled)]
    exact ⟨_,rfl,rfl,rfl,rfl⟩
  rw [run_next (work+route.length) (by simpa only [short, ite_false] using sampled)]
  by_cases insufficient : before.gas < 2+schedule.debit
  · have prefixShort : before.gas-2 < schedule.debit := by omega
    obtain ⟨result, execution, stopped, data, gas, _⟩ :=
      trace.unpaid work (before.gas-2) prefixShort
    simp only [insufficient, ite_true]
    rw [show ({(MessageBoundary.afterGas before) with gas := before.gas-2} : Frame) =
      MessageBoundary.afterGas before from rfl] at execution
    rw [execution]
    exact ⟨_,rfl,stopped,data,gas⟩
  · have prefixPaid : schedule.debit ≤ before.gas-2 := by omega
    have execution := trace.paid work (before.gas-2) prefixPaid
    change run (work+route.length) cfg world (MessageBoundary.afterGas before) = _ at execution
    simp only [insufficient, ite_false]
    rw [execution]
    cases run work cfg schedule.journal
      {schedule.frame with gas := before.gas-2-schedule.debit} <;>
      rfl

/-- The guard's terminal REVERT has zero offset, length and instruction fee. -/
theorem empty_revert (cfg : Config) (world : Journal) (frame : Frame) (tail : EVM.Stack)
    (opcode : frame.code[frame.pc]? = some 0xfd)
    (schema : available cfg 0xfd = ⟨true,0,0,2,0⟩)
    (shape : frame.stack = 0 :: 0 :: tail) (room : tail.length ≤ 1024)
    (bounded : frame.memory.length ≤ 65536) (gas : Nat) :
    instruction cfg world {frame with gas} = .ok (.done ⟨.reverted,[],world,gas,0⟩) := by
  have inside := (List.getElem?_eq_some_iff.mp opcode).1
  have words : 32 * memoryWords frame.memory ≤ frame.memory.length := by
    simpa [memoryWords, Nat.mul_comm] using Nat.div_mul_le_self frame.memory.length 32
  have expansion : expand frame.memory 0 0 = .ok frame.memory := by
    simp [expand, requiredWords, Nat.not_lt.mpr (memoryLimit_of_small (Nat.le_trans words bounded)),
      Nat.sub_eq_zero_of_le words]
  simp [instruction, instructionWithImage, opcode, Nat.not_le_of_gt inside, schema, shape,
    pureOp, withMemory, memoryCharge, requiredWords, expansion, readBytes, Bind.bind, Except.bind] <;> omega

/-- Take the emitted no-code branch through its empty REVERT. The measured
prefix is the exact threshold for the revert at the sampled frame. -/
theorem guard_exit (cfg : Config) (code : CodeChunks) (route : List Nat) (target : Nat)
    (world : Journal) (before : Frame) (schedule : Plan) (probe work : Nat)
    (fork : cfg.fork = .cancun)
    (image : before.code = code.bytes)
    (opcode : before.code[before.pc]? = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (space : before.stack.length < 1024)
    (checked : plan cfg code target route world {(MessageBoundary.afterGas before) with gas := probe} =
      some schedule)
    (halt : ∀ gas, instruction cfg schedule.journal {schedule.frame with gas} =
      .ok (.done ⟨.reverted,[],schedule.journal,gas,0⟩)) :
    if before.gas < 2+schedule.debit then
      ∃ result, run (work+1+route.length+1) cfg world before = .ok result ∧
        result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else
      run (work+1+route.length+1) cfg world before =
        .ok ⟨.reverted,[],schedule.journal,before.gas-2-schedule.debit,1+route.length+1⟩ := by
  have priced := (run_exact cfg code route target world before schedule probe (work+1)
    fork image opcode schema space checked).2
  by_cases short : before.gas < 2+schedule.debit
  · simpa only [short, ite_true] using priced
  · simp only [short, ite_false] at priced ⊢
    rw [priced, run_done work (halt _)]
    rfl

end SolarTV.EVM.MeteredSample
