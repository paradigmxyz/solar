"""Compose the reached Amsterdam storage write with the recursive loop proof."""


def after_store_source(first_iteration, output):
    first, created, _, selector, _, _ = output["mir_live"]
    return (
        SOURCE.replace("@FIRST_FUEL@", str(first_iteration["mir"]["fuel"]))
        .replace("@SAMPLE_PC@", str(first_iteration["pcs"][-1]))
        .replace("@EXTENT@", str(output["entry_memory"]))
        .replace("@FIRST@", str(first))
        .replace("@CREATED@", str(created))
        .replace("@SELECTOR@", str(selector))
    )


SOURCE = """import CallerLoopRun
open SolarTV EvmRules Execution EVM.State CallerLoopRun
open EVM.State.Amsterdam (Outcome)
open EVM.State.Amsterdam.CallerTrace (Point)
open EVM.Transaction.BlockAccess (Access)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace CallerAfterStore

private def marked (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool) (created : Journal × Frame × Meter)
    (budget : Nat) : MIR.State.Machine :=
  let site := CreationMIR.atSite journal env sample request called plain
  let resumed := CreationMIR.assigned site plain created
  let entered := CreationMIR.enterMark (CreationMIR.arriveMark resumed plain) (created.2.1.stack.headD 0)
  CreationMIR.sampledMark entered (budget-2)

private def firstCall (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool) (created : Journal × Frame × Meter)
    (budget : Nat) (after : Point) : FirstCall :=
  let prior := marked journal env sample request called plain created budget
  ⟨{prior.frame with world := after.world},prior.cursor.predecessor,prior.cursor.returnOwner,
    {after.meter with execution := after.meter.execution-AfterStore.cost-2}⟩

/-- The GAS sample preserves the next frame's observable outcome. -/
private theorem skipGas (world : Journal) (before next : Frame) (meter charged : Meter)
    (fuel : Nat) (step : Amsterdam.instruction cfg world before meter = .ok (.next world next charged,[])) :
    Amsterdam.run cfg (fuel+1) world before meter =
      (Amsterdam.run cfg fuel world next charged).map
        (fun result => {result with result := {result.result with work := result.result.work+1}}) := by
  rw [Amsterdam.run.eq_def]
  simp only [step, Bind.bind, Except.bind]
  cases Amsterdam.run cfg fuel world next charged <;> rfl

def Checked (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool) (created : Journal × Frame × Meter)
    (budget : Nat) (after : Point) (fuel : Nat) (observed : CallerLoopRun.Observation) : Prop :=
    let context : Context := ⟨env,checkpoint,created.2.1.stack.headD 0,called.2.1.stack.headD 0,readWord env.input 0⟩
    let prior := marked journal env sample request called plain created budget
    let next := {prior with
      cursor := MIR.State.advance prior.cursor
      frame := {prior.frame with world := {after.world with refund := prior.frame.world.refund}}}
    let call := firstCall journal env sample request called plain created budget after
    MIR.State.transition 0 (CallerRootMIR.config env) functions prior = .ok (.next 0 next) ∧
    (if AfterStore.cost+2 ≤ after.meter.execution then
      ∃ cut, MIR.PricedEntry.toMessage (CallerRootMIR.config env) functions
        (fuel-2-AfterStore.steps+@FIRST_FUEL@)
        (FirstLoopMIR.stage0 call.base call.predecessor call.owner call.meter.execution)
          [(@SAMPLE_PC@,call.meter.execution+2)] = .ok cut ∧
        Amsterdam.MessageAgreement cfg (Amsterdam.instruction cfg after.world (call.physical context) call.meter)
          (FirstLoopMIR.logicalCall env cut call.meter) ∧
        call.replays context (fuel-2-AfterStore.steps) observed
    else observed = OutputTail.exhausted checkpoint after.meter)

/-- A reached SSTORE either leaves too little gas for the first loop call
or supplies its live MIR frame and metered continuation. -/
theorem continuation (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Journal × Frame × Meter) (plain : Bool) (created : Journal × Frame × Meter)
    (budget : Nat) (storeMeter : Meter) (after : Point) (accesses : List Access)
    (firstBit : called.2.1.stack.headD 0 = 0 ∨ called.2.1.stack.headD 0 = 1)
    (bounded : created.2.1.memory.length ≤ @EXTENT@) (aligned : created.2.1.memory.length % 32 = 0)
    (zero : env.value = 0#256)
    (stored : Amsterdam.instruction cfg created.1
      (BeforeStore.endpoint env created.2.1.memory created.2.1.returnData (BitVec.ofNat 256 (budget-2))
        (created.2.1.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)) storeMeter =
      .ok (.next after.world after.frame after.meter,accesses))
    (fuel : Nat) (outcome : Outcome)
    (ran : Amsterdam.run cfg fuel after.world {after.frame with gas := 0} after.meter = .ok outcome) :
    Checked journal checkpoint env sample request called plain created budget after fuel
      (OutputTail.observation checkpoint outcome) := by
  unfold Checked
  dsimp only
  let context : Context := ⟨env,checkpoint,created.2.1.stack.headD 0,called.2.1.stack.headD 0,readWord env.input 0⟩
  let call := firstCall journal env sample request called plain created budget after
  let available := {after.meter with execution := after.meter.execution-AfterStore.cost}
  let sampleFrame := AfterStore.endpoint env created.2.1.memory created.2.1.returnData
    context.created context.first context.selector
  have path := storeToRequest created.1 env created.2.1.memory created.2.1.returnData (BitVec.ofNat 256 (budget-2))
    context.created context.first context.selector storeMeter (.next after.world after.frame after.meter) accesses stored
  refine ⟨(CreationMIR.throughStore journal env sample request called plain created.1 created.2.1 created.2.2
    storeMeter budget after accesses zero stored).1,?_⟩
  by_cases paid : AfterStore.cost+2 ≤ after.meter.execution
  · rw [ite_eq_left paid]
    have availableEnough : ¬ available.execution < 2 := by dsimp [available]; omega
    have gas := requestToFirstCall after.world env created.2.1.memory created.2.1.returnData
      context.created context.first context.selector available
    simp only [availableEnough, ite_false] at gas
    have afterSample : Amsterdam.instruction cfg after.world sampleFrame available =
        .ok (.next after.world {(call.physical context) with gas := call.meter.execution} call.meter,[]) := gas
    have enough := path.work_lt fuel after.meter (by omega) outcome ran
    let remaining := fuel-1-AfterStore.steps
    have limit : fuel = remaining+1+AfterStore.steps := by dsimp [remaining]; omega
    rw [limit, path.paid (remaining+1) after.meter (by omega)] at ran
    change (Amsterdam.run cfg (remaining+1) after.world sampleFrame available).map _ = .ok outcome at ran
    rw [skipGas after.world sampleFrame _ available call.meter remaining afterSample, Amsterdam.run_gas_eq] at ran
    cases rest : Amsterdam.run cfg remaining after.world (call.physical context) call.meter with
    | error reason => simp [rest, Except.map] at ran
    | ok result =>
      have enoughWork : remaining ≠ 0 := by
        intro none
        rw [none, Amsterdam.run.eq_def] at rest
        contradiction
      have actual : Amsterdam.run cfg (fuel-2-AfterStore.steps+1) call.base.world
          (call.physical context) call.meter = .ok result := by
        rwa [show fuel-2-AfterStore.steps+1 = remaining by omega]
      have liveFirst : call.base.locals.find? (fun x => x.1 == @FIRST@) = some (@FIRST@,.scalar ⟨256,context.first⟩) := by
        rcases firstBit with bit | bit
        all_goals
          cases plain <;>
            simp [call, firstCall, marked, CreationMIR.atSite, CreationMIR.assigned, CreationMIR.sampledMark,
            CreationMIR.enterMark, CreationMIR.arriveMark, AfterCallMIR.creationMachine,
            AfterCallMIR.castResult, AfterCallMIR.storeCode, AfterCallMIR.maskSelector,
            MIR.State.find_put, context, MIR.State.Scalar.ofWord, MIR.State.widenBits]
        all_goals
          have sameHead : called.2.1.stack.head?.getD 0#256 = called.2.1.stack.headD 0 := by
            cases called.2.1.stack <;> rfl
          rw [sameHead, bit]
          rfl
      have liveCreated : call.base.locals.find? (fun x => x.1 == @CREATED@) = some (@CREATED@,.scalar ⟨256,context.created⟩) := by
        simp [call, firstCall, marked, CreationMIR.sampledMark, CreationMIR.enterMark,
          MIR.State.find_put, MIR.State.Scalar.ofWord, context]
      have liveSelector : call.base.locals.find? (fun x => x.1 == @SELECTOR@) = some (@SELECTOR@,.scalar ⟨256,context.selector⟩) := by
        cases plain <;> simp [call, firstCall, marked, CreationMIR.atSite, CreationMIR.assigned,
          CreationMIR.sampledMark, CreationMIR.enterMark, CreationMIR.arriveMark,
          AfterCallMIR.creationMachine, AfterCallMIR.castResult, AfterCallMIR.storeCode, AfterCallMIR.maskSelector,
          AfterCallMIR.returned, AfterCallMIR.entryMachine, MIR.State.find_put, context] <;> rfl
      have replayed := fromFirstCall context call zero bounded aligned liveFirst liveCreated liveSelector _ result actual
      simp only [rest, Except.map, Except.ok.injEq] at ran
      rw [← ran]
      exact replayed
  · rw [ite_eq_right paid]
    obtain ⟨settled,short,stop,data,world,gas⟩ := shortAfterStore checkpoint after.world env _
      created.2.1.memory created.2.1.returnData context.created context.first context.selector after.meter path
      (Nat.lt_of_not_ge paid)
    cases witness : Amsterdam.run cfg (1+AfterStore.steps) after.world {after.frame with gas := 0} after.meter with
    | error reason => simp [witness, Except.map] at short
    | ok raw =>
      have exactOutcome := Amsterdam.run_agrees cfg after.world _ after.meter _ _ outcome raw ran witness
      simp only [witness, Except.map, Except.ok.injEq] at short
      simp [OutputTail.observation, OutputTail.exhausted, exactOutcome, short, stop, data, world, gas]

#print axioms continuation

end CallerAfterStore
"""
