"""Check one symbolic Amsterdam replay from ABI entry to root settlement."""


def whole_run_source(entry, condition):
    mir = entry["mir"]
    samples = mir["mir_samples"]
    trace = ",".join(
        f"⟨{site['function']},{site['block']},{site['instruction']},{site['pc']},{word}+2⟩"
        for site, word in zip(samples, ("first", "second"), strict=True)
    )
    return (
        SOURCE.replace("@GUARD@", condition)
        .replace("@ENTRY_FUEL@", str(mir["mir_steps"] + 1))
        .replace("@FIRST_PC@", str(samples[0]["pc"]))
        .replace("@SECOND_PC@", str(samples[1]["pc"]))
        .replace("@TRACE@", trace)
        .replace("@CALL_CHARGE@", str(entry["call"]["debit_so_far"]))
    )


SOURCE = """import CallerCreationRun
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (Outcome ExecutionPrefix)
open EVM.Transaction.Reservoir (Meter)
open CallerCreationRun (Reply)
set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace CallerWholeRun

private def plainCreation (env : World.Environment) : Bool :=
  let selector := readWord env.input 0
  decide (@GUARD@ = 0#256)

private def creationCost (plain : Bool) : Nat :=
  AfterCall.cost + if plain then chooseCreationFallthrough.cost else chooseCreationTaken.cost

private def creationSteps (plain : Bool) : Nat :=
  AfterCall.steps + if plain then chooseCreationFallthrough.steps else chooseCreationTaken.steps

def CallSettled (journal : Journal) (env : World.Environment) (first second : Nat) (called : Reply)
    (work : Nat) (observed : CallerLoopRun.Observation) : Prop :=
  let plain := plainCreation env
  let charged := {called.2.2 with execution := called.2.2.execution-creationCost plain}
  AfterCallMIR.Joined journal env first second work called ∧
    (if creationCost plain ≤ called.2.2.execution then
      ∃ remaining, CallerCreationRun.Checked journal journal env first second called plain charged remaining observed
    else observed = OutputTail.exhausted journal called.2.2)

private theorem afterCall (journal : Journal) (env : World.Environment) (first second : Nat)
    (called : Reply) (work fuel : Nat) (outcome : Outcome)
    (joined : AfterCallMIR.Joined journal env first second work called)
    (extent : called.2.1.memory.length = 128)
    (firstBit : called.2.1.stack.headD 0 = 0 ∨ called.2.1.stack.headD 0 = 1)
    (zero : env.value = 0#256)
    (ran : Amsterdam.run cfg fuel called.1 {called.2.1 with gas := 0} called.2.2 = .ok outcome) :
    CallSettled journal env first second called work (OutputTail.observation journal outcome) := by
  have reached := joined.2.2.1
  let plain := plainCreation env
  have path : ExecutionPrefix cfg called.1 {called.2.1 with gas := 0} called.1
      (CallerCreationRun.creationFrame env called plain) (creationSteps plain) (creationCost plain) := by
    unfold AfterCall.reachesCreation at reached
    by_cases key : (let selector := readWord env.input 0; @GUARD@) = 0#256
    · have branch : plain = true := decide_eq_true key
      rw [branch]
      simpa only [CallerCreationRun.creationFrame, creationSteps, creationCost, Bool.true_eq_false,
        key, ite_true, ite_false] using reached
    · have branch : plain = false := decide_eq_false key
      rw [branch]
      simpa only [CallerCreationRun.creationFrame, creationSteps, creationCost, Bool.false_eq_true,
        key, ite_true, ite_false] using reached
  unfold CallSettled
  dsimp only
  refine ⟨joined,?_⟩
  by_cases short : called.2.2.execution < creationCost plain
  · rw [ite_eq_right (Nat.not_le_of_lt short)]
    exact CallerCreationRun.unpaidRun path fuel called.2.2 short outcome ran
  rw [ite_eq_left (Nat.le_of_not_gt short)]
  obtain ⟨rest,restRun,outcomeEq⟩ := CallerCreationRun.paidRun path fuel called.2.2 (Nat.le_of_not_gt short) outcome ran
  cases remaining : fuel-creationSteps plain with
  | zero => rw [remaining, Amsterdam.run.eq_def] at restRun; contradiction
  | succ residual =>
    rw [outcomeEq]
    exact ⟨residual,CallerCreationRun.throughCreation journal journal env first second called plain _
      residual rest extent firstBit zero (remaining ▸ restRun)⟩

def CallChecked (journal : Journal) (env : World.Environment) (first second : Nat)
    (meter : Meter) (fuel : Nat) (observed : CallerLoopRun.Observation) : Prop :=
  let frame := callFrame env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second)
  ∃ step accesses, Amsterdam.instruction cfg journal frame meter = .ok (step,accesses) ∧
    match step with
    | .done result finalMeter => observed = OutputTail.observation journal ⟨result,finalMeter,accesses⟩
    | .next world frame meter => CallSettled journal env first second (world,frame,meter) 0 observed
    | .child entry => ∃ child, entry.run cfg fuel = .ok child ∧
        CallSettled journal env first second (entry.finish child) child.result.work observed

private theorem throughCall (journal : Journal) (env : World.Environment) (first second : Nat)
    (meter : Meter) (fuel : Nat) (outcome : Outcome) (zero : env.value = 0#256)
    (ran : Amsterdam.run cfg (fuel+1) journal (callFrame env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second)) meter =
      .ok outcome) :
    CallChecked journal env first second meter fuel (OutputTail.observation journal outcome) := by
  obtain ⟨step,accesses,action,steps⟩ := CallerCreationRun.splitRun _ _ _ fuel outcome ran
  refine ⟨step,accesses,action,?_⟩
  have joined := AfterCallMIR.fromCall journal env first second meter step accesses action
  have layout := callMemory journal env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second) meter step accesses action
  cases step with
  | done result finalMeter => rw [show outcome = _ from steps]; rfl
  | next world frame meter =>
    obtain ⟨rest,restRun,outcomeEq⟩ := steps
    rw [outcomeEq]
    exact afterCall journal env first second (world,frame,meter) 0 fuel rest joined layout.1 layout.2 zero
      ((Amsterdam.run_gas_eq cfg fuel world frame meter 0).trans restRun)
  | child entry =>
    obtain ⟨child,rest,childRun,restRun,outcomeEq⟩ := steps
    rw [outcomeEq]
    let called := entry.finish child
    let left := fuel-child.result.work
    exact ⟨child,childRun,afterCall journal env first second called child.result.work left rest
      (joined child) (layout child).1 (layout child).2 zero
      ((Amsterdam.run_gas_eq cfg left called.1 called.2.1 called.2.2 0).trans restRun)⟩

def Entered (journal : Journal) (env : World.Environment) (meter : Meter)
    (observed : CallerLoopRun.Observation) : Prop :=
  let first := meter.execution-Entry.cost-2
  let second := first-BeforeRequest.cost-2
  let charged := {meter with execution := second}
  let initial : MIR.State.Machine := ⟨{function := entry},[],{world := journal,memory := [],arguments := []}⟩
  first+2 = meter.execution-Entry.cost ∧ second+2 = first-BeforeRequest.cost ∧
  MIR.PricedEntry.toMessage (CallerRootMIR.config env) functions @ENTRY_FUEL@ initial
    [(@FIRST_PC@,first+2),(@SECOND_PC@,second+2)] =
      .ok ⟨AfterCallMIR.entryMachine journal env first second,0,[@TRACE@]⟩ ∧
  CallerRootMIR.agreement journal env first second charged ∧
  ∃ remaining, CallChecked journal env first second charged remaining observed

def Checked (journal : Journal) (env : World.Environment) (meter : Meter)
    (observed : CallerLoopRun.Observation) : Prop :=
  if env.value = 0#256 then
    if Entry.cost+2+BeforeRequest.cost+2 ≤ meter.execution then Entered journal env meter observed
    else observed = OutputTail.exhausted journal meter
  else if Rejected.cost ≤ meter.execution then
    observed = (.reverted,[],journal,({meter with execution := meter.execution-Rejected.cost} : Meter).rollback)
  else observed = OutputTail.exhausted journal meter

/-- Discover the two entry GAS samples, prepare the reached CALL from MIR,
and follow its checked CREATE or CREATE2 branch to the settled root.
The execution budget and calldata are symbolic. Work fuel only bounds
the interpreter and can be extended without changing a completed run. -/
theorem fromABI (journal : Journal) (env : World.Environment) (meter : Meter) (fuel : Nat)
    (outcome : Outcome)
    (ran : Amsterdam.run cfg fuel journal (Entry.stage0 env 0) meter = .ok outcome) :
    Checked journal env meter (OutputTail.observation journal outcome) := by
  unfold Checked
  by_cases zero : env.value = 0#256
  · rw [ite_eq_left zero]
    by_cases funded : Entry.cost+2+BeforeRequest.cost+2 ≤ meter.execution
    · rw [ite_eq_left funded]
      have enough : @CALL_CHARGE@ ≤ meter.execution := by
        simpa [Entry.cost, BeforeRequest.cost] using funded
      have cert := CallerRootMIR.fromEntry journal env meter 0 fuel zero enough
      obtain ⟨gas1,gas2,mir,run,agreement⟩ := cert
      let first := meter.execution-Entry.cost-2
      let second := first-BeforeRequest.cost-2
      let charged := {meter with execution := second}
      let frame := callFrame env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second)
      have padding := Amsterdam.run_more_fuel cfg fuel (1+BeforeRequest.steps+1+Entry.steps) journal
        (Entry.stage0 env 0) meter outcome ran
      rw [show fuel+(1+BeforeRequest.steps+1+Entry.steps) = fuel+1+BeforeRequest.steps+1+Entry.steps by omega, run] at padding
      change (Amsterdam.run cfg fuel journal frame charged).map _ = .ok outcome at padding
      cases callRun : Amsterdam.run cfg fuel journal frame charged with
      | error reason => simp [callRun, Except.map] at padding
      | ok result =>
        cases fuel with
        | zero => rw [Amsterdam.run.eq_def] at callRun; contradiction
        | succ left =>
          simp only [callRun, Except.map, Except.ok.injEq] at padding
          refine ⟨gas1,gas2,mir,agreement,left,?_⟩
          rw [← padding]
          exact throughCall journal env first second charged left result zero callRun
    · rw [ite_eq_right funded]
      obtain ⟨short,executed,stop,data,gas⟩ := rootShort 0 journal env meter zero (Nat.lt_of_not_ge funded)
      have equal := Amsterdam.run_agrees cfg journal (Entry.stage0 env 0) meter _ _ outcome short ran executed
      simp [equal, OutputTail.observation, OutputTail.exhausted, Amsterdam.settleRoot, Amsterdam.exitKind,
        EVM.Transaction.Reservoir.FrameMeter.settle, Meter.rollback, stop, data, gas]
  · rw [ite_eq_right zero]
    have rejected := rootRejected journal env meter zero
    have rejectedRun : Amsterdam.run cfg fuel journal (Rejected.stage0 env 0) meter = .ok outcome := ran
    cases retried : Amsterdam.run cfg (1+Rejected.steps) journal (Rejected.stage0 env 0) meter with
    | error reason =>
      dsimp only at rejected
      rw [retried] at rejected
      split at rejected
      · contradiction
      · obtain ⟨_,error,_⟩ := rejected
        contradiction
    | ok raw =>
      dsimp only at rejected
      rw [retried] at rejected
      have equal := Amsterdam.run_agrees cfg journal (Rejected.stage0 env 0) meter _ _ outcome raw rejectedRun retried
      rw [equal]
      by_cases paid : Rejected.cost ≤ meter.execution
      · rw [ite_eq_left paid] at rejected ⊢
        simp only [Except.map, Except.ok.injEq] at rejected
        simp [OutputTail.observation, rejected]
      · rw [ite_eq_right paid] at rejected ⊢
        obtain ⟨settled,exactResult,stop,data,world,gas⟩ := rejected
        simp only [Except.map, Except.ok.injEq] at exactResult
        simp [OutputTail.observation, OutputTail.exhausted, exactResult, stop, data, world, gas]

#print axioms fromABI

/-- Independently checked nested MIR receipts compose with the symbolic
caller proof at the same captured entry and settlement. -/
theorem fromMIRReceipt (journal : Journal) (env : World.Environment) (meter : Meter)
    (mirFuel fuel : Nat) (addresses : Amsterdam.CreationAddresses)
    (children : List MIR.AmsterdamCaller.ChildMIR) (receipt : MIR.AmsterdamCaller.Receipt)
    (checked : MIR.AmsterdamCaller.checkRoot {mirCfg with environment := env} functions entry mirFuel
      {world := journal,memory := [],arguments := []} cfg image fuel meter addresses children = .ok receipt) :
    Checked journal env meter
      (receipt.outcome.result.stop,receipt.outcome.result.data,receipt.outcome.result.world,receipt.outcome.meter) := by
  have executed := MIR.AmsterdamCaller.root_with_children_sound {mirCfg with environment := env}
    functions entry mirFuel {world := journal,memory := [],arguments := []} cfg image fuel meter receipt
    addresses children checked
  change Amsterdam.execute cfg fuel journal {Entry.stage0 env 0 with gas := meter.execution} meter =
    .ok receipt.outcome at executed
  unfold Amsterdam.execute at executed
  rw [Amsterdam.run_gas_eq] at executed
  cases ran : Amsterdam.run cfg fuel journal (Entry.stage0 env 0) meter with
  | error reason =>
    rw [ran] at executed
    simp [cfgFork, Bind.bind, Except.bind] at executed
  | ok raw =>
    rw [ran] at executed
    have eq : Amsterdam.settleRoot journal raw = receipt.outcome := by
      simpa [cfgFork, Bind.bind, Except.bind, Pure.pure, Except.pure] using executed
    simpa only [OutputTail.observation, eq] using fromABI journal env meter fuel raw ran

#print axioms fromMIRReceipt

end CallerWholeRun
"""
