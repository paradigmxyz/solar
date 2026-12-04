import SolarTV.EVMIR.State.Transactions.MeteredPrefix

/-! Settle a checked caller suffix once its execution reaches RETURN or REVERT. -/

namespace SolarTV.EVM.State.Amsterdam
open EvmRules SolarTV.Execution
open EVM.Transaction.Reservoir (Meter)

theorem returnMemory (memory : List Byte) (count : Nat)
    (aligned : 32 * (memory.length / 32) = memory.length)
    (resident : count ≤ memory.length) (modeled : memory.length ≤ memoryLimit) :
    memoryCharge memory 0 count = 0 ∧ expand memory 0 count = .ok memory := by
  have words : requiredWords memory 0 count = memoryWords memory := by
    by_cases empty : count = 0
    · simp [requiredWords, empty]
    · have fits : (count + 31) / 32 ≤ memory.length / 32 := by omega
      simp [requiredWords, empty, memoryWords, Nat.max_eq_left fits]
  have size : 32 * memoryWords memory = memory.length := aligned
  simp [memoryCharge, expand, words, size, Nat.not_lt.mpr modeled]

theorem executionReturn (cfg : Config) (world : Journal) (frame : Frame) (opcode : Byte)
    (fetched : frame.code[frame.pc]? = some opcode)
    (terminal : opcode = 0xf3 ∨ opcode = 0xfd) (result : Nat → Result)
    (step : ∀ balance, EVM.State.instruction cfg world {frame with gas := balance} =
      .ok (.done (result balance))) (meter : Meter) :
    instruction cfg world frame meter =
      .ok (.done (result meter.execution) {meter with execution := (result meter.execution).gas},[]) := by
  rcases terminal with h | h <;> subst opcode <;>
    simp [instruction, fetched, isExtendedStack, step meter.execution,
      Bind.bind, Except.bind, Pure.pure, Except.pure]

/-- The supplied checkpoint is the caller's original journal. It can
precede the already executed prefix of the caller. -/
theorem ExecutionPrefix.settledHalt {cfg : Config} {before after : Frame} {world nextWorld : Journal}
    {count price : Nat} (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (checkpoint : Journal) (meter : Meter) (result : Nat → Result)
    (halt : ∀ available, instruction cfg nextWorld after available =
      .ok (.done (result available.execution)
        {available with execution := (result available.execution).gas},[]))
    (enough : price ≤ meter.execution) :
    let remaining := result (meter.execution-price)
    (run cfg (1+count) world before meter).map (settleRoot checkpoint) =
      .ok (settleRoot checkpoint
        ⟨{remaining with work := remaining.work+1+count},
          {meter with execution := remaining.gas},[]⟩) := by
  dsimp only
  rw [trace.paid 1 meter enough, run.eq_def]
  simp [halt, Bind.bind, Except.bind, Except.map, Pure.pure, Except.pure]

theorem ExecutionPrefix.settledShort {cfg : Config} {before after : Frame} {world nextWorld : Journal}
    {count price : Nat} (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (checkpoint : Journal) (meter : Meter) (short : meter.execution < price) :
    ∃ outcome, (run cfg (1+count) world before meter).map (settleRoot checkpoint) = .ok outcome ∧
      outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
      outcome.result.world = checkpoint ∧ outcome.result.work ≤ count ∧
      outcome.meter = {meter.rollback with execution := 0} := by
  obtain ⟨outcome,ran,stop,data,ledger,steps⟩ := trace.unpaid 1 meter short
  refine ⟨settleRoot checkpoint outcome,?_,stop,data,?_,steps,?_⟩
  · rw [ran]; rfl
  · simp [settleRoot, stop, exitKind]
  · simp [settleRoot, stop, exitKind, EVM.Transaction.Reservoir.FrameMeter.settle, ledger, Meter.rollback]

end SolarTV.EVM.State.Amsterdam
