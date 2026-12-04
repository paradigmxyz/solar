import SolarTV.EVMIR.State.MeteredPrefix
import SolarTV.EVMIR.State.Transactions.Storage

/-! Compose exact execution-gas debits through Amsterdam caller cuts.
Each checked segment preserves the reservoir and the signed state ledger.
The suffix may execute ordinary Amsterdam messages and state effects. -/

namespace SolarTV.EVM.State.Amsterdam
open EvmRules SolarTV.Execution
open EVM.Transaction.Reservoir (Meter)

def executionOnly (opcode : Nat) : Bool :=
  !([0x54,0x55,0x31,0x3b,0x3c,0x3f,0xf1,0xf2,0xf4,0xfa,0xf0,0xf5,0xff,
    0x47,0x5c,0x5d,0xa0,0xa1,0xa2,0xa3,0xa4].contains opcode) && !isExtendedStack opcode

/-- A regular Amsterdam instruction uses the same checked bytecode step
and can debit only the execution pool. -/
theorem executionStep (cfg : Config) (world nextWorld : Journal) (before after : Frame)
    (opcode : Byte) (price : Nat) (fetched : before.code[before.pc]? = some opcode)
    (regular : executionOnly opcode.toNat = true)
    (step : ∀ balance, EVM.State.instruction cfg world {before with gas := balance} =
      if balance < price then stepExhausted world
      else .ok (.next nextWorld {after with gas := balance-price})) (meter : Meter) :
    instruction cfg world before meter =
      if meter.execution < price then
        .ok (.done ⟨.outOfGas,[],world,0,0⟩ {meter with execution := 0},[])
      else
        .ok (.next nextWorld {after with gas := meter.execution-price}
          {meter with execution := meter.execution-price},[]) := by
  simp only [executionOnly, Bool.and_eq_true, Bool.not_eq_true', List.contains_cons,
    List.contains_nil, Bool.or_eq_false_iff, beq_eq_false_iff_ne] at regular
  rcases regular with ⟨⟨hsload,hsstore,hbalance,hcodesize,hcopy,hhash,hcall,hcallcode,hdelegate,hstatic,
    hcreate,hcreate2,hdestroy,hselfbalance,htload,htstore,hlog0,hlog1,hlog2,hlog3,hlog4,_⟩,hstack⟩
  by_cases short : meter.execution < price <;> simp [instruction, fetched,
    hsload, hsstore, hbalance, hcodesize, hcopy, hhash, hcall, hcallcode, hdelegate,
    hstatic, hcreate, hcreate2, hdestroy, hselfbalance, htload, htstore, hlog0, hlog1, hlog2,
    hlog3, hlog4, hstack, step meter.execution, short, stepExhausted, Bind.bind, Except.bind,
    Pure.pure, Except.pure]

inductive ExecutionPrefix (cfg : Config) : Journal → Frame → Journal → Frame → Nat → Nat → Prop where
  | done (world : Journal) (frame : Frame) : ExecutionPrefix cfg world frame world frame 0 0
  | step {world nextWorld lastWorld before after last count rest price} :
      (∀ meter, instruction cfg world before meter =
        if meter.execution < price then
          .ok (.done ⟨.outOfGas,[],world,0,0⟩ {meter with execution := 0},[])
        else
          .ok (.next nextWorld {after with gas := meter.execution-price}
            {meter with execution := meter.execution-price},[])) →
      ExecutionPrefix cfg nextWorld after lastWorld last count rest →
      ExecutionPrefix cfg world before lastWorld last (count+1) (price+rest)

theorem ExecutionPrefix.append {cfg : Config} {first middle last : Frame}
    {startWorld middleWorld lastWorld : Journal} {left right price fee : Nat}
    (head : ExecutionPrefix cfg startWorld first middleWorld middle left price)
    (tail : ExecutionPrefix cfg middleWorld middle lastWorld last right fee) :
    ExecutionPrefix cfg startWorld first lastWorld last (left+right) (price+fee) := by
  induction head with
  | done => simpa using tail
  | step debit _ ih =>
    simpa only [Nat.succ_add, Nat.add_succ, Nat.add_zero, Nat.add_assoc] using
      ExecutionPrefix.step debit (ih tail)

/-- The Amsterdam execution pool is taken from the meter at each step. -/
theorem run_gas_eq (cfg : Config) (fuel : Nat) (world : Journal) (frame : Frame) (meter : Meter)
    (gas : Nat) : run cfg fuel world {frame with gas} meter = run cfg fuel world frame meter := by
  rw [run.eq_def, run.eq_def]
  cases fuel <;> rfl

theorem ExecutionPrefix.paid {cfg : Config} {before after : Frame} {world nextWorld : Journal}
    {count price : Nat} (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (fuel : Nat) (meter : Meter) (enough : price ≤ meter.execution) :
    run cfg (fuel+count) world before meter =
      (run cfg fuel nextWorld after {meter with execution := meter.execution-price}).map
        (fun outcome => {outcome with result := {outcome.result with work := outcome.result.work+count}}) := by
  induction trace generalizing meter with
  | done world frame =>
    simp only [Nat.add_zero, Nat.sub_zero]
    cases meter with
    | mk execution reservoir spent spilled =>
      cases run cfg fuel world frame ⟨execution,reservoir,spent,spilled⟩ <;> rfl
  | @step world nextWorld lastWorld before after last count rest price first _ ih =>
    have ready : ¬ meter.execution < price := by omega
    have still : rest ≤ meter.execution-price := by omega
    have balance : meter.execution-price-rest = meter.execution-(price+rest) := by omega
    rw [Nat.add_succ, run.eq_def]
    simp only [first meter, ready, ite_false, Bind.bind, Except.bind]
    rw [run_gas_eq, ih _ still, balance]
    cases run cfg fuel lastWorld last {meter with execution := meter.execution-(price+rest)} <;>
      simp [Except.map, Pure.pure, Except.pure, Nat.add_assoc]

/-- If the meter pays for a prefix, a completed run must have enough work
left to execute an instruction after it. -/
theorem ExecutionPrefix.work_lt {cfg : Config} {before after : Frame} {world nextWorld : Journal}
    {count price : Nat} (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (fuel : Nat) (meter : Meter) (enough : price ≤ meter.execution) (outcome : Outcome)
    (ran : run cfg fuel world before meter = .ok outcome) : count < fuel := by
  induction trace generalizing fuel meter outcome with
  | done =>
    cases fuel with
    | zero => rw [run.eq_def] at ran; contradiction
    | succ remaining => omega
  | @step world nextWorld lastWorld before after last count rest price debit _ ih =>
    cases fuel with
    | zero => rw [run.eq_def] at ran; contradiction
    | succ remaining =>
      rw [run.eq_def] at ran
      have ready : ¬ meter.execution < price := by omega
      simp only [debit meter, ready, ite_false, Bind.bind, Except.bind] at ran
      rw [run_gas_eq] at ran
      cases suffix : run cfg remaining nextWorld after {meter with execution := meter.execution-price} with
      | error reason => simp [suffix] at ran
      | ok result =>
        have funded : rest ≤ ({meter with execution := meter.execution-price} : Meter).execution := by
          dsimp only
          omega
        have left := ih remaining _ funded result suffix
        omega

/-- A shortage stops before the first unpaid instruction. Execution gas
is zero and the raw reservoir and state ledger equal those at entry. -/
theorem ExecutionPrefix.unpaid {cfg : Config} {before after : Frame} {world nextWorld : Journal}
    {count price : Nat} (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (fuel : Nat) (meter : Meter) (short : meter.execution < price) :
    ∃ outcome, run cfg (fuel+count) world before meter = .ok outcome ∧
      outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
      outcome.meter = {meter with execution := 0} ∧ outcome.result.work ≤ count := by
  induction trace generalizing meter with
  | done => omega
  | @step world nextWorld lastWorld before after last count rest price first _ ih =>
    rw [Nat.add_succ, run.eq_def]
    by_cases exhausted : meter.execution < price
    · simp only [first meter, exhausted, ite_true, Bind.bind, Except.bind]
      exact ⟨_,rfl,rfl,rfl,rfl,by change 1 ≤ count+1; omega⟩
    · simp only [first meter, exhausted, ite_false, Bind.bind, Except.bind]
      rw [run_gas_eq]
      obtain ⟨outcome,ran,stop,data,meterEq,spent⟩ :=
        ih {meter with execution := meter.execution-price} (by dsimp; omega)
      rw [ran]
      exact ⟨_,rfl,stop,data,meterEq,by dsimp; omega⟩

theorem ExecutionPrefix.rollbackOutOfGas {cfg : Config} {before after : Frame}
    {world nextWorld : Journal} {count price : Nat}
    (trace : ExecutionPrefix cfg world before nextWorld after count price)
    (fork : cfg.fork = .amsterdam) (fuel : Nat) (meter : Meter) (short : meter.execution < price) :
    ∃ outcome, execute cfg (fuel+count) world before meter = .ok outcome ∧
      outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
      outcome.result.world = world ∧ outcome.result.work ≤ count ∧
      outcome.meter = {meter.rollback with execution := 0} := by
  obtain ⟨outcome,ran,stop,data,settled,steps⟩ := trace.unpaid fuel meter short
  have executed : execute cfg (fuel+count) world before meter = .ok (settleRoot world outcome) := by
    simp [execute, fork, ran, Bind.bind, Except.bind, Pure.pure, Except.pure]
  refine ⟨_,executed,stop,data,?_,steps,?_⟩
  · simp [settleRoot, stop, exitKind]
  · simp [settleRoot, stop, exitKind, EVM.Transaction.Reservoir.FrameMeter.settle,
      settled, Meter.rollback]

end SolarTV.EVM.State.Amsterdam
