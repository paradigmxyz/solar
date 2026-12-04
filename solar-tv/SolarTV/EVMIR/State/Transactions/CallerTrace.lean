import SolarTV.EVMIR.State.Transactions.Storage
import SolarTV.EVMIR.Transforms.MessageBoundary

/-! Observe a caller's metered boundaries without changing its execution.
A frame event records the state on both sides of settlement, including unused
child gas and the reservoir. Optional child traces preserve the entered frame
and its raw exit before the parent's settlement. -/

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

structure FrameReport where
  outcome : Outcome
  events : List Event
  last : Event

structure ChildTrace where
  entry : Child
  fuel : Nat
  report : FrameReport

structure Report extends FrameReport where
  children : List ChildTrace := []

private def record (before : Point) (effect : Effect) (events : List Event) : List Event :=
  if tracked before.opcode then ⟨before,effect⟩ :: events else events

private def traceChild (entry : Child) (cfg : Config) (fuel : Nat) (nested : Bool)
    (trace : Unit → Except String Report) : Except String (Outcome × List ChildTrace) := do
  if nested then
    match entry.precompileOutcome with
    | some outcome => return (← outcome,[])
    | none =>
      let child ← trace ()
      return (child.outcome,⟨entry,fuel,child.toFrameReport⟩ :: child.children)
  else
    return (← entry.run cfg fuel,[])

private theorem traceChild_outcome (entry : Child) (cfg : Config) (fuel : Nat) (nested : Bool)
    (trace : Unit → Except String Report)
    (agrees : (trace ()).map (·.outcome) = run cfg fuel entry.world entry.frame entry.gas.child) :
    (traceChild entry cfg fuel nested trace).map Prod.fst = entry.run cfg fuel := by
  cases nested <;> cases precompile : entry.precompileOutcome
  all_goals
    simp only [traceChild, Child.run, precompile, Bool.false_eq_true, ↓reduceIte]
  · cases run cfg fuel entry.world entry.frame entry.gas.child <;> rfl
  · rename_i outcome
    cases outcome <;> rfl
  · rw [← agrees]
    cases trace () <;> rfl
  · rename_i outcome
    cases outcome <;> rfl

def scan (cfg : Config) (fuel : Nat) (before : Point)
    (addresses : CreationAddresses := .standard) (nested : Bool := false) : Except String Report := do
  match fuel with
  | 0 => throw "Amsterdam world instruction evaluation limit"
  | fuel+1 =>
    let (step,accesses) ← instruction cfg before.world before.frame before.meter addresses
    match step with
    | .done result meter =>
      let effect := Effect.halted result.stop meter
      return ⟨⟨⟨{result with work := result.work+1},meter,accesses⟩,
        record before effect [],⟨before,effect⟩⟩,[]⟩
    | .next world frame meter =>
      let point : Point := ⟨world,frame,meter⟩
      let rest ← scan cfg fuel point addresses nested
      return {rest with
        outcome := {rest.outcome with
          result := {rest.outcome.result with work := rest.outcome.result.work+1}
          accesses := accesses ++ rest.outcome.accesses}
        events := record before (.resumed point none) rest.events}
    | .child entry =>
      let (child,children) ← traceChild entry cfg fuel nested
        (fun () => scan cfg fuel ⟨entry.world,entry.frame,entry.gas.child⟩ addresses nested)
      let (world,frame,meter) := entry.finish child
      let point : Point := ⟨world,frame,meter⟩
      let rest ← scan cfg (fuel-child.result.work) point addresses nested
      return {rest with
        outcome := {rest.outcome with
          result := {rest.outcome.result with work := rest.outcome.result.work+child.result.work+1}
          accesses := accesses ++ child.accesses ++ rest.outcome.accesses}
        events := record before (.resumed point (some (entry,child))) rest.events
        children := children ++ rest.children}
termination_by fuel
decreasing_by all_goals omega

/-- Erasing observations gives the ordinary execution for every initial
meter and caller path, including nested reverts and code-deposit halts. -/
theorem scan_run (cfg : Config) (fuel : Nat) (before : Point) (addresses : CreationAddresses)
    (nested : Bool := false) :
    (scan cfg fuel before addresses nested).map (·.outcome) =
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
          cases traced : scan cfg fuel ⟨world,frame,meter⟩ addresses nested with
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
          let trace := fun (_ : Unit) => scan cfg fuel
            ⟨entry.world,entry.frame,entry.gas.child⟩ addresses nested
          have matched := traceChild_outcome entry cfg fuel nested trace
            (ih fuel (by omega) ⟨entry.world,entry.frame,entry.gas.child⟩)
          change ((do
            let (child,children) ← traceChild entry cfg fuel nested trace
            let (world,frame,meter) := entry.finish child
            let point : Point := ⟨world,frame,meter⟩
            let rest ← scan cfg (fuel-child.result.work) point addresses nested
            return {rest with
              outcome := {rest.outcome with
                result := {rest.outcome.result with work := rest.outcome.result.work+child.result.work+1}
                accesses := accesses ++ child.accesses ++ rest.outcome.accesses}
              events := record before (.resumed point (some (entry,child))) rest.events
              children := children ++ rest.children}) : Except String Report).map (·.outcome) = _
          cases child : traceChild entry cfg fuel nested trace with
          | error reason =>
            have failed : entry.run cfg fuel = .error reason := by
              simpa [child, Except.map] using matched.symm
            simp [failed, Bind.bind, Except.bind, Except.map]
          | ok pair =>
            obtain ⟨result,children⟩ := pair
            have executed : entry.run cfg fuel = .ok result := by
              simpa [child, Except.map] using matched.symm
            generalize finished : entry.finish result = point
            obtain ⟨world,frame,meter⟩ := point
            have rest := ih (fuel-result.result.work) (by omega) ⟨world,frame,meter⟩
            cases traced : scan cfg (fuel-result.result.work) ⟨world,frame,meter⟩ addresses nested with
            | error reason =>
              have failed : run cfg (fuel-result.result.work) world frame meter = .error reason := by
                simpa [traced, Except.map] using rest.symm
              simp [executed, finished, traced, failed, Bind.bind, Except.bind, Except.map]
            | ok report =>
              have resumed : run cfg (fuel-result.result.work) world frame meter = .ok report.outcome := by
                simpa [traced, Except.map] using rest.symm
              simp [executed, finished, traced, resumed, Bind.bind, Except.bind, Except.map,
                Pure.pure, Except.pure]

private def ChildTrace.Agrees (cfg : Config) (child : ChildTrace) : Prop :=
  child.entry.run cfg child.fuel = .ok child.report.outcome

private theorem traceChild_agrees (entry : Child) (cfg : Config) (fuel : Nat) (nested : Bool)
    (trace : Unit → Except String Report) (result : Outcome) (children : List ChildTrace)
    (ran : traceChild entry cfg fuel nested trace = .ok (result,children))
    (erases : (trace ()).map (·.outcome) = run cfg fuel entry.world entry.frame entry.gas.child)
    (descendants : ∀ childReport, trace () = .ok childReport →
      ∀ child ∈ childReport.children, child.Agrees cfg) :
    ∀ child ∈ children, child.Agrees cfg := by
  cases nested
  · cases executed : entry.run cfg fuel with
    | error reason => simp [traceChild, executed, Bind.bind, Except.bind] at ran
    | ok outcome =>
      simp [traceChild, executed, Bind.bind, Except.bind, Pure.pure, Except.pure] at ran
      obtain ⟨_,rfl⟩ := ran
      simp
  · cases precompile : entry.precompileOutcome with
    | some outcome =>
      cases executed : outcome with
      | error reason => simp [traceChild, precompile, executed, Bind.bind, Except.bind] at ran
      | ok result =>
        simp [traceChild, precompile, executed, Bind.bind, Except.bind, Pure.pure, Except.pure] at ran
        obtain ⟨_,rfl⟩ := ran
        simp
    | none =>
      cases executed : trace () with
      | error reason => simp [traceChild, precompile, executed, Bind.bind, Except.bind] at ran
      | ok report =>
        simp [traceChild, precompile, executed, Bind.bind, Except.bind, Pure.pure, Except.pure] at ran
        intro child member
        rw [← ran.2] at member
        rcases List.mem_cons.mp member with equal | below
        · subst child
          simpa [ChildTrace.Agrees, Child.run, precompile, executed, Except.map] using erases.symm
        · exact descendants report executed child below

/-- Each retained child record is the ordinary raw reply at its actual
entered frame and work budget, before the parent applies settlement. -/
theorem scan_children_sound (cfg : Config) (fuel : Nat) (before : Point)
    (addresses : CreationAddresses) (nested : Bool) (report : Report)
    (scanned : scan cfg fuel before addresses nested = .ok report) :
    ∀ child ∈ report.children, child.entry.run cfg child.fuel = .ok child.report.outcome := by
  induction fuel using Nat.strongRecOn generalizing before report with
  | ind fuel ih =>
    rw [scan.eq_def] at scanned
    cases fuel with
    | zero => contradiction
    | succ fuel =>
      cases action : instruction cfg before.world before.frame before.meter addresses with
      | error reason => simp [action, Bind.bind, Except.bind] at scanned
      | ok actionResult =>
        obtain ⟨step,accesses⟩ := actionResult
        cases step with
        | done result meter =>
          simp [action, Bind.bind, Except.bind, Pure.pure, Except.pure] at scanned
          subst report
          simp
        | next world frame meter =>
          cases continued : scan cfg fuel ⟨world,frame,meter⟩ addresses nested with
          | error reason => simp [action, continued, Bind.bind, Except.bind] at scanned
          | ok tail =>
            simp only [action, Bind.bind, Except.bind, continued,
              Pure.pure, Except.pure, Except.ok.injEq] at scanned
            subst report
            exact ih fuel (by omega) ⟨world,frame,meter⟩ tail continued
        | child entry =>
          let start : Point := ⟨entry.world,entry.frame,entry.gas.child⟩
          let trace := fun (_ : Unit) => scan cfg fuel start addresses nested
          simp only [action, Bind.bind, Except.bind,
            show (fun (_ : Unit) => scan cfg fuel ⟨entry.world,entry.frame,entry.gas.child⟩ addresses nested) =
              trace from rfl] at scanned
          cases traced : traceChild entry cfg fuel nested trace with
          | error reason => simp [traced] at scanned
          | ok pair =>
            obtain ⟨result,children⟩ := pair
            have admitted := traceChild_agrees entry cfg fuel nested trace result children traced
              (scan_run cfg fuel start addresses nested) (ih fuel (by omega) start)
            generalize finished : entry.finish result = resume
            obtain ⟨world,frame,meter⟩ := resume
            let point : Point := ⟨world,frame,meter⟩
            have pointEq : (⟨world,frame,meter⟩ : Point) = point := rfl
            cases continued : scan cfg (fuel-result.result.work) point addresses nested with
            | error reason => simp [traced, finished, pointEq, continued] at scanned
            | ok tail =>
              simp only [traced, finished, pointEq, continued,
                Pure.pure, Except.pure, Except.ok.injEq] at scanned
              subst report
              intro child member
              rcases List.mem_append.mp member with present | later
              · exact admitted child present
              · exact ih (fuel-result.result.work) (by omega) point tail continued child later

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
def FrameReport.backendOutOfGas (report : FrameReport) : Bool :=
  report.outcome.result.stop == .outOfGas && !tracked report.last.before.opcode

theorem scan_execute (cfg : Config) (fuel : Nat) (before : Point)
    (addresses : CreationAddresses) (fork : cfg.fork = .amsterdam) (nested : Bool := false) :
    (scan cfg fuel before addresses nested).map (fun report => settleRoot before.world report.outcome) =
      execute cfg fuel before.world before.frame before.meter := by
  have same := scan_run cfg fuel before addresses nested
  unfold execute
  simp only [fork, ne_eq, not_true_eq_false, ite_false]
  cases traced : scan cfg fuel before addresses nested with
  | error reason =>
    have failed : run cfg fuel before.world before.frame before.meter = .error reason := by
      simpa [traced, Except.map] using same.symm
    simp [failed, Except.map, Bind.bind, Except.bind]
  | ok report =>
    have ran : run cfg fuel before.world before.frame before.meter = .ok report.outcome := by
      simpa [traced, Except.map] using same.symm
    simp [ran, Except.map, Bind.bind, Except.bind, Pure.pure, Except.pure]

end SolarTV.EVM.State.Amsterdam.CallerTrace
