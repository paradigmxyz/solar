import SolarTV.EVMIR.State.Transactions.Storage
import SolarTV.EVMIR.Transforms.MessageBoundary

/-! Observe a caller's metered boundaries without changing its execution.
Each child uses the ordinary recursive interpreter. A root event records
the state on both sides of settlement, including unused child gas and the
reservoir. Work accounting and the original root checkpoint are preserved. -/

namespace SolarTV.EVM.State.Amsterdam.CallerTrace
open EvmRules SolarTV.Execution
open EVM.Transaction.Reservoir (Meter)

structure Point where
  world : Journal
  frame : Frame
  meter : Meter

def Point.opcode (point : Point) : Nat := (point.frame.code[point.frame.pc]?.getD 0).toNat

def messageOpcode (opcode : Nat) : Bool :=
  [0xf0,0xf1,0xf2,0xf4,0xf5,0xfa].contains opcode

def tracked (opcode : Nat) : Bool :=
  messageOpcode opcode ||
    [0x31,0x3b,0x3c,0x3f,0x47,0x54,0x55,0x5a,0x5c,0x5d].contains opcode ||
    (0xa0 ≤ opcode && opcode ≤ 0xa4)

inductive Effect where
  | resumed (point : Point) (child : Option (Child × Outcome))
  | halted (stop : Stop) (meter : Meter)

structure Event where
  before : Point
  effect : Effect

structure Charge where
  pc : Nat
  opcode : Nat
  before : Meter
  after : Meter
  child : Option Meter
  sample : Option Word
  deriving DecidableEq

def Event.charge (event : Event) : Charge :=
  let before := event.before
  match event.effect with
  | .halted _ meter => ⟨before.frame.pc,before.opcode,before.meter,meter,none,none⟩
  | .resumed point child =>
    ⟨before.frame.pc,before.opcode,before.meter,point.meter,child.map (·.1.gas.child),
      if before.opcode == 0x5a then point.frame.stack.head? else none⟩

structure Report where
  outcome : Outcome
  events : List Event
  last : Event

private def record (before : Point) (effect : Effect) (events : List Event) : List Event :=
  if tracked before.opcode then ⟨before,effect⟩ :: events else events

def scan (cfg : Config) (fuel : Nat) (before : Point)
    (addresses : CreationAddresses := .standard) : Except String Report := do
  match fuel with
  | 0 => throw "Amsterdam world instruction evaluation limit"
  | fuel+1 =>
    let (step,accesses) ← instruction cfg before.world before.frame before.meter addresses
    match step with
    | .done result meter =>
      let effect := Effect.halted result.stop meter
      return ⟨⟨{result with work := result.work+1},meter,accesses⟩,
        record before effect [],⟨before,effect⟩⟩
    | .next world frame meter =>
      let point : Point := ⟨world,frame,meter⟩
      let rest ← scan cfg fuel point addresses
      return {rest with
        outcome := {rest.outcome with
          result := {rest.outcome.result with work := rest.outcome.result.work+1}
          accesses := accesses ++ rest.outcome.accesses}
        events := record before (.resumed point none) rest.events}
    | .child entry =>
      let child ← entry.run cfg fuel
      let (world,frame,meter) := entry.finish child
      let point : Point := ⟨world,frame,meter⟩
      let rest ← scan cfg (fuel-child.result.work) point addresses
      return {rest with
        outcome := {rest.outcome with
          result := {rest.outcome.result with work := rest.outcome.result.work+child.result.work+1}
          accesses := accesses ++ child.accesses ++ rest.outcome.accesses}
        events := record before (.resumed point (some (entry,child))) rest.events}
termination_by fuel
decreasing_by all_goals omega

/-- Erasing observations gives the ordinary execution for every initial
meter and caller path, including nested reverts and code-deposit halts. -/
theorem scan_run (cfg : Config) (fuel : Nat) (before : Point) (addresses : CreationAddresses) :
    (scan cfg fuel before addresses).map Report.outcome =
      run cfg fuel before.world before.frame before.meter := by
  induction fuel using Nat.strongRecOn generalizing before with
  | ind fuel ih =>
    rw [scan.eq_def]
    simp only [instruction_addressing]
    cases fuel with
    | zero => rw [run.eq_def]; rfl
    | succ fuel =>
      cases ran : instruction cfg before.world before.frame before.meter with
      | error reason => rw [run.eq_def]; simp [ran, Bind.bind, Except.bind, Except.map]
      | ok action =>
        obtain ⟨step,accesses⟩ := action
        simp only [Bind.bind, Except.bind]
        cases step with
        | done result meter => rw [run.eq_def]; simp only [ran, Bind.bind, Except.bind]; rfl
        | next world frame meter =>
          rw [run.eq_def]
          simp only [ran, Bind.bind, Except.bind]
          have rest := ih fuel (by omega) ⟨world,frame,meter⟩
          cases traced : scan cfg fuel ⟨world,frame,meter⟩ addresses with
          | error reason =>
            have failed : run cfg fuel world frame meter = .error reason := by
              simpa [traced, Except.map] using rest.symm
            simp [failed, Except.map]
          | ok report =>
            have executed : run cfg fuel world frame meter = .ok report.outcome := by
              simpa [traced, Except.map] using rest.symm
            simp [executed, Except.map, Pure.pure, Except.pure]
        | child entry =>
          rw [run_child _ _ _ _ _ _ _ ran]
          cases child : entry.run cfg fuel with
          | error reason => simp [child, Bind.bind, Except.bind, Except.map]
          | ok result =>
            generalize finished : entry.finish result = point
            obtain ⟨world,frame,meter⟩ := point
            have rest := ih (fuel-result.result.work) (by omega) ⟨world,frame,meter⟩
            cases traced : scan cfg (fuel-result.result.work) ⟨world,frame,meter⟩ addresses with
            | error reason =>
              have failed : run cfg (fuel-result.result.work) world frame meter = .error reason := by
                simpa [traced, Except.map] using rest.symm
              simp [child, finished, traced, failed, Bind.bind, Except.bind, Except.map]
            | ok report =>
              have executed : run cfg (fuel-result.result.work) world frame meter = .ok report.outcome := by
                simpa [traced, Except.map] using rest.symm
              simp [child, finished, traced, executed, Bind.bind, Except.bind, Except.map,
                Pure.pure, Except.pure]

/-- GAS samples just the execution pool, with either a two-gas debit or
a halt. The statement is independent of the reservoir and signed ledger. -/
theorem gas_sample (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (opcode : frame.code[frame.pc]? = some 0x5a)
    (schema : available cfg 0x5a = ⟨true,2,0,0,1⟩)
    (space : frame.stack.length < 1024) :
    instruction cfg world frame meter =
      if meter.execution < 2 then
        .ok (.done ⟨.outOfGas,[],world,0,0⟩ {meter with execution := 0},[])
      else
        .ok (.next world (EVM.MessageBoundary.afterGas {frame with gas := meter.execution})
          {meter with execution := meter.execution-2},[]) := by
  have charged := EVM.MessageBoundary.sample cfg world {frame with gas := meter.execution}
    opcode schema space
  unfold instruction
  simp only [opcode, Option.getD_some]
  have regular :
      SolarTV.EVM.State.instruction cfg world {frame with gas := meter.execution} =
        if meter.execution < 2 then stepExhausted world else
          .ok (.next world (EVM.MessageBoundary.afterGas {frame with gas := meter.execution})) := charged
  simp [isExtendedStack, regular]
  split <;> rfl

/-- A terminal physical instruction without a MIR event can exhaust the
budget. This is the measured backend cut, before an unpriced MIR suffix. -/
def Report.backendOutOfGas (report : Report) : Bool :=
  report.outcome.result.stop == .outOfGas && !tracked report.last.before.opcode

theorem scan_execute (cfg : Config) (fuel : Nat) (before : Point)
    (addresses : CreationAddresses) (fork : cfg.fork = .amsterdam) :
    (scan cfg fuel before addresses).map (fun report => settleRoot before.world report.outcome) =
      execute cfg fuel before.world before.frame before.meter := by
  have same := scan_run cfg fuel before addresses
  unfold execute
  simp only [fork, ne_eq, not_true_eq_false, ite_false]
  cases traced : scan cfg fuel before addresses with
  | error reason =>
    have failed : run cfg fuel before.world before.frame before.meter = .error reason := by
      simpa [traced, Except.map] using same.symm
    simp [failed, Except.map, Bind.bind, Except.bind]
  | ok report =>
    have ran : run cfg fuel before.world before.frame before.meter = .ok report.outcome := by
      simpa [traced, Except.map] using same.symm
    simp [ran, Except.map, Bind.bind, Except.bind, Pure.pure, Except.pure]

end SolarTV.EVM.State.Amsterdam.CallerTrace
