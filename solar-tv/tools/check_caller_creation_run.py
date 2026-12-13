"""Compose Amsterdam creation, its resumed GAS and SSTORE, and caller replay."""


def creation_run_source(output):
    return SOURCE.replace("@EXTENT@", str(output["entry_memory"]))


SOURCE = """import CallerAfterStore

open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (Outcome ExecutionPrefix)
open EVM.State.Amsterdam.CallerTrace (Point)
open EVM.Transaction.BlockAccess (Access)
open CallerLoopRun (Observation)
open EVM.Transaction.Reservoir (Meter)

set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace CallerCreationRun

theorem paidRun {world nextWorld : Journal} {before after : Frame} {count price : Nat}
    (path : ExecutionPrefix cfg world before nextWorld after count price) (fuel : Nat) (meter : Meter)
    (enough : price ≤ meter.execution) (outcome : Outcome)
    (ran : Amsterdam.run cfg fuel world before meter = .ok outcome) :
    ∃ rest, Amsterdam.run cfg (fuel-count) nextWorld after {meter with execution := meter.execution-price} = .ok rest ∧
      outcome = {rest with result := {rest.result with work := rest.result.work+count}} := by
  have available := path.work_lt fuel meter enough outcome ran
  have cut := path.paid (fuel-count) meter enough
  rw [show fuel-count+count = fuel by omega, ran] at cut
  cases executed : Amsterdam.run cfg (fuel-count) nextWorld after {meter with execution := meter.execution-price} with
  | error reason => simp [executed, Except.map] at cut
  | ok rest => exact ⟨rest,rfl,by simpa only [executed, Except.map, Except.ok.injEq] using cut⟩

theorem unpaidRun {world nextWorld checkpoint : Journal} {before after : Frame} {count price : Nat}
    (path : ExecutionPrefix cfg world before nextWorld after count price) (fuel : Nat) (meter : Meter)
    (short : meter.execution < price) (outcome : Outcome)
    (ran : Amsterdam.run cfg fuel world before meter = .ok outcome) :
    OutputTail.observation checkpoint outcome = OutputTail.exhausted checkpoint meter := by
  obtain ⟨result,executed,stop,data,meterEq,_⟩ := path.unpaid 0 meter short
  have equal := Amsterdam.run_agrees cfg world before meter fuel _ outcome result ran executed
  simp [equal, OutputTail.observation, OutputTail.exhausted, Amsterdam.settleRoot, Amsterdam.exitKind,
    EVM.Transaction.Reservoir.FrameMeter.settle, Meter.rollback, stop, data, meterEq]

theorem beforeStore (env : World.Environment) (world checkpoint : Journal) (before : Frame)
    (mem returndata : List Byte) (created first selector : Word) (meter : Meter) (steps cost fuel : Nat)
    (path : ExecutionPrefix cfg world before world (AfterCreate.endpoint env mem returndata created first selector)
      steps cost)
    (outcome : Outcome) (ran : Amsterdam.run cfg fuel world before meter = .ok outcome) :
    (meter.execution < cost+2+BeforeStore.cost ∧
      OutputTail.observation checkpoint outcome = OutputTail.exhausted checkpoint meter) ∨
      (cost+2+BeforeStore.cost ≤ meter.execution ∧ ∃ storeFuel rest,
        Amsterdam.run cfg storeFuel world
          (BeforeStore.endpoint env mem returndata (BitVec.ofNat 256 (meter.execution-cost-2)) created first selector)
          {meter with execution := meter.execution-cost-2-BeforeStore.cost} = .ok rest ∧
        OutputTail.observation checkpoint outcome = OutputTail.observation checkpoint rest) := by
  by_cases early : meter.execution < cost
  · exact .inl ⟨by omega,unpaidRun path fuel meter early outcome ran⟩
  obtain ⟨markOutcome,markRun,atMark⟩ := paidRun path fuel meter (by omega) outcome ran
  let available := {meter with execution := meter.execution-cost}
  let mark := AfterCreate.endpoint env mem returndata created first selector
  let next := BeforeStore.stage0 env mem returndata (BitVec.ofNat 256 (available.execution-2)) created first selector
  let afterGas := {available with execution := available.execution-2}
  have marked := markToStore world env mem returndata created first selector available
  cases work : fuel-steps with
  | zero => rw [work, Amsterdam.run.eq_def] at markRun; contradiction
  | succ left =>
    rw [work] at markRun
    change Amsterdam.run cfg (left+1) world mark available = .ok markOutcome at markRun
    rw [Amsterdam.run.eq_def] at markRun
    by_cases noGas : available.execution < 2
    · simp only [noGas, ite_true] at marked
      have skipped : Amsterdam.instruction cfg world mark available =
        .ok (.done ⟨.outOfGas,[],world,0,0⟩ {available with execution := 0},[]) := marked
      simp only [skipped, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.ok.injEq] at markRun
      refine .inl ⟨by dsimp [available] at noGas; omega,?_⟩
      rw [atMark, ← markRun]
      rfl
    · simp only [noGas, ite_false] at marked
      have gasPaid : 2 ≤ meter.execution-cost := Nat.le_of_not_gt noGas
      have advanced : Amsterdam.instruction cfg world mark available =
        .ok (.next world {next with gas := afterGas.execution} afterGas,[]) := marked.1
      simp only [advanced, Bind.bind, Except.bind] at markRun
      rw [Amsterdam.run_gas_eq] at markRun
      cases nextRan : Amsterdam.run cfg left world next afterGas with
      | error reason => simp [nextRan] at markRun
      | ok nextOutcome =>
        simp only [nextRan, Pure.pure, Except.pure, Except.ok.injEq] at markRun
        by_cases storeShort : afterGas.execution < BeforeStore.cost
        · have exhausted := unpaidRun (checkpoint := checkpoint) marked.2 left afterGas storeShort nextOutcome nextRan
          refine .inl ⟨by dsimp [afterGas, available] at storeShort; omega,?_⟩
          rw [atMark, ← markRun]
          change OutputTail.observation checkpoint nextOutcome = _
          exact exhausted
        obtain ⟨rest,ran,returned⟩ := paidRun marked.2 left afterGas (by omega) nextOutcome nextRan
        refine .inr ⟨by dsimp [afterGas, available] at storeShort; omega,left-BeforeStore.steps,rest,ran,?_⟩
        rw [atMark, ← markRun, returned]
        rfl

/-- The completed physical run takes exactly one of the instruction's
terminal, immediate-resume, or child-resume paths. -/
def StepRun (step : Amsterdam.Step) (accesses : List Access)
    (fuel : Nat) (outcome : Outcome) : Prop :=
  match step with
  | .done result meter => outcome = ⟨{result with work := result.work+1},meter,accesses⟩
  | .next nextWorld frame meter =>
    ∃ rest, Amsterdam.run cfg fuel nextWorld frame meter = .ok rest ∧
      outcome = ⟨{rest.result with work := rest.result.work+1},rest.meter,accesses ++ rest.accesses⟩
  | .child entry =>
    ∃ child rest, entry.run cfg fuel = .ok child ∧
      Amsterdam.run cfg (fuel-child.result.work) (entry.finish child).1
        (entry.finish child).2.1 (entry.finish child).2.2 = .ok rest ∧
      outcome = ⟨{rest.result with work := rest.result.work+child.result.work+1},
        rest.meter,accesses ++ child.accesses ++ rest.accesses⟩

theorem splitRun (world : Journal) (frame : Frame) (meter : Meter)
    (fuel : Nat) (outcome : Outcome)
    (ran : Amsterdam.run cfg (fuel+1) world frame meter = .ok outcome) :
    ∃ step accesses, Amsterdam.instruction cfg world frame meter = .ok (step,accesses) ∧
      StepRun step accesses fuel outcome := by
  cases action : Amsterdam.instruction cfg world frame meter with
  | error reason =>
    rw [Amsterdam.run.eq_def] at ran
    simp [action, Bind.bind, Except.bind] at ran
  | ok pair =>
    obtain ⟨step,accesses⟩ := pair
    refine ⟨step,accesses,rfl,?_⟩
    cases step with
    | done result finalMeter =>
      rw [Amsterdam.run.eq_def] at ran
      simp only [action, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.ok.injEq] at ran
      exact ran.symm
    | next nextWorld nextFrame nextMeter =>
      rw [Amsterdam.run.eq_def] at ran
      simp only [action, Bind.bind, Except.bind] at ran
      cases rest : Amsterdam.run cfg fuel nextWorld nextFrame nextMeter with
      | error reason => simp [rest] at ran
      | ok value =>
        simp only [rest, Pure.pure, Except.pure, Except.ok.injEq] at ran
        exact ⟨value,rest,ran.symm⟩
    | child entry =>
      rw [Amsterdam.run_child cfg fuel world frame meter entry accesses action] at ran
      cases childRun : entry.run cfg fuel with
      | error reason => simp [Bind.bind, Except.bind, childRun] at ran
      | ok child =>
        simp only [Bind.bind, Except.bind, childRun] at ran
        cases rest : Amsterdam.run cfg (fuel-child.result.work) (entry.finish child).1
            (entry.finish child).2.1 (entry.finish child).2.2 with
        | error reason => simp [rest] at ran
        | ok value =>
          simp only [rest, Pure.pure, Except.pure, Except.ok.injEq] at ran
          exact ⟨child,value,childRun,rest,ran.symm⟩

abbrev Reply := Journal × Frame × Meter

def resumeCost (plain : Bool) : Nat := if plain then AfterCreate.cost else AfterCreate2.cost

def resumeSteps (plain : Bool) : Nat := if plain then AfterCreate.steps else AfterCreate2.steps

def Reached (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (created : Reply) (work : Nat) : Prop :=
  let site := CreationMIR.atSite journal env sample request called plain
  let resumed := CreationMIR.assigned site plain created
  let arriving := CreationMIR.arriveMark resumed plain
  let entered := CreationMIR.enterMark arriving (created.2.1.stack.headD 0)
  MIR.TransferFromEntry.instAt functions site.cursor = some (CreationMIR.creationInst plain) ∧
  MIR.AmsterdamCaller.resumeMessage site (CreationMIR.creationInst plain) (if plain then 240 else 245)
    work created = .ok (.next work resumed) ∧
  MIR.State.transition 4 (CallerRootMIR.config env) functions resumed = .ok (.next 0 arriving) ∧
  MIR.State.transition 3 (CallerRootMIR.config env) functions arriving = .ok (.next 1 entered)

def MarkChecked (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (created : Reply) : Prop :=
  let site := CreationMIR.atSite journal env sample request called plain
  let resumed := CreationMIR.assigned site plain created
  let entered := CreationMIR.enterMark (CreationMIR.arriveMark resumed plain) (created.2.1.stack.headD 0)
  let budget := created.2.2.execution-resumeCost plain
  let next := CreationMIR.sampledMark entered (budget-2)
  if budget < 2 then
    MIR.State.gasTraceStep 1 (CallerRootMIR.config env) functions entered [CreationMIR.sample budget] =
      .ok (.finished (MIR.State.finish .outOfGas entered.frame),[])
  else
    MIR.State.gasTraceStep 1 (CallerRootMIR.config env) functions entered [CreationMIR.sample budget] =
      .ok (.next 0 next,[]) ∧
    MIR.CallerCut.observe (CallerRootMIR.config env) functions [85] 1 next =
      .ok (CreationMIR.physical created.1
        (BeforeStore.endpoint env created.2.1.memory created.2.1.returnData (BitVec.ofNat 256 (budget-2))
          (created.2.1.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)) 2)

def StoreChecked (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (created : Reply) (observed : CallerLoopRun.Observation) : Prop :=
  let budget := created.2.2.execution-resumeCost plain
  let storeMeter := {created.2.2 with execution := budget-2-BeforeStore.cost}
  let store := BeforeStore.endpoint env created.2.1.memory created.2.1.returnData (BitVec.ofNat 256 (budget-2))
    (created.2.1.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)
  if resumeCost plain+2+BeforeStore.cost ≤ created.2.2.execution then
    ∃ step accesses, Amsterdam.instruction cfg created.1 store storeMeter = .ok (step,accesses) ∧
    match step with
    | .done result meter => observed = OutputTail.observation checkpoint ⟨result,meter,accesses⟩
    | .child _ => False
    | .next world frame meter =>
      ∃ fuel, CallerAfterStore.Checked journal checkpoint env sample request called plain created budget
        ⟨world,frame,meter⟩ fuel observed
  else observed = OutputTail.exhausted checkpoint created.2.2

/-- The actual creation reply determines the captured MIR phi and GAS.
Every completed run either rolls back before SSTORE, halts there, or
carries the same settled result through the checked storage and loop. -/
theorem resumed (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (created : Reply) (work fuel : Nat) (outcome : Outcome)
    (head : created.2.1.stack.head? = some (created.2.1.stack.headD 0))
    (firstBit : called.2.1.stack.headD 0 = 0 ∨ called.2.1.stack.headD 0 = 1)
    (bounded : created.2.1.memory.length ≤ @EXTENT@) (aligned : created.2.1.memory.length % 32 = 0)
    (zero : env.value = 0#256)
    (route : if plain then AfterCreate.continuation created.1 env created.2.1 (called.2.1.stack.headD 0) (readWord env.input 0)
      else AfterCreate2.continuation created.1 env created.2.1 (called.2.1.stack.headD 0) (readWord env.input 0))
    (ran : Amsterdam.run cfg fuel created.1 {created.2.1 with gas := 0} created.2.2 = .ok outcome) :
    Reached journal env sample request called plain created work ∧
    (resumeCost plain ≤ created.2.2.execution → MarkChecked journal env sample request called plain created) ∧
    StoreChecked journal checkpoint env sample request called plain created (OutputTail.observation checkpoint outcome) := by
  refine ⟨CreationMIR.atMark journal env sample request called plain created.1 created.2.1 created.2.2 work head,
    (fun _ => CreationMIR.throughMark journal env sample request called plain created.1 created.2.1 created.2.2 _),?_⟩
  have path : ExecutionPrefix cfg created.1 {created.2.1 with gas := 0} created.1
      (AfterCreate.endpoint env created.2.1.memory created.2.1.returnData
        (created.2.1.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0))
      (resumeSteps plain) (resumeCost plain) := by
    cases plain <;> exact route
  rcases beforeStore env created.1 checkpoint _ created.2.1.memory created.2.1.returnData
    (created.2.1.stack.headD 0) (called.2.1.stack.headD 0) (readWord env.input 0)
    created.2.2 _ _ fuel path outcome ran with ⟨short, exhausted⟩ | ⟨funded,storeFuel,rest,executed,observed⟩
  · simpa only [StoreChecked, ite_eq_right (Nat.not_le_of_lt short)] using exhausted
  unfold StoreChecked
  dsimp only
  rw [ite_eq_left funded, observed]
  cases storeFuel with
  | zero => rw [Amsterdam.run.eq_def] at executed; contradiction
  | succ left =>
    obtain ⟨step,accesses,action,steps⟩ := splitRun _ _ _ left rest executed
    refine ⟨step,accesses,action,?_⟩
    cases step with
    | done result meter => rw [show rest = _ from steps]; rfl
    | child child => exact storeToRequest _ _ _ _ _ _ _ _ _ (.child child) accesses action
    | next world frame meter =>
      obtain ⟨tail,tailRun,outcomeEq⟩ := steps
      rw [outcomeEq]
      refine ⟨left,?_⟩
      exact CallerAfterStore.continuation journal checkpoint env sample request called plain created
        _ _ ⟨world,frame,meter⟩ accesses firstBit bounded aligned zero action left tail
        ((Amsterdam.run_gas_eq cfg left world frame meter 0).trans tailRun)

#print axioms resumed

def creationFrame (env : World.Environment) (called : Reply) (plain : Bool) : Frame :=
  let before := called.2.1
  let first := before.stack.headD 0
  let selector := readWord env.input 0
  let mem := (AfterCall.endpoint env before.memory before.returnData first selector).memory
  if plain then chooseCreationFallthrough.endpoint env mem before.returnData first selector
  else chooseCreationTaken.endpoint env mem before.returnData first selector

def logicalCreation (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (meter : Meter) : Amsterdam.Action := do
  let site := CreationMIR.atSite journal env sample request called plain
  let opcode : Nat := if plain then 240 else 245
  let (opcode,operands,frame,_) ← MIR.State.messageArguments (CallerRootMIR.config env) site.frame
    (.raw opcode) (CreationMIR.creationInst plain).operands
  Amsterdam.instruction cfg frame.world
    {environment := (CallerRootMIR.config env).environment, code := [BitVec.ofNat 8 opcode],
      stack := operands,memory := frame.memory,returnData := frame.returnData,gas := meter.execution} meter

theorem prepared (journal : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (meter : Meter) (zero : env.value = 0#256) :
    Amsterdam.MessageAgreement cfg
      (Amsterdam.instruction cfg called.1 (creationFrame env called plain) meter)
      (logicalCreation journal env sample request called plain meter) := by
  have environment : (CallerRootMIR.config env).environment = env := by
    cases env
    simp_all [CallerRootMIR.config]
  apply Amsterdam.MessageAgreement.of_boundary
  cases plain
  · let physical := creationFrame env called false
    let site := (CreationMIR.atSite journal env sample request called false).frame
    exact MIR.AmsterdamCaller.creation_boundary (CallerRootMIR.config env) cfg site site (.raw 245)
      (CreationMIR.creationInst false).operands (physical.stack.take 4) 245 ⟨called.1,physical,meter⟩
      (Or.inr rfl) rfl rfl rfl rfl (of_decide_eq_true rfl) (of_decide_eq_true rfl) rfl environment rfl rfl rfl
  · let physical := creationFrame env called true
    let site := (CreationMIR.atSite journal env sample request called true).frame
    exact MIR.AmsterdamCaller.creation_boundary (CallerRootMIR.config env) cfg site site (.raw 240)
      (CreationMIR.creationInst true).operands (physical.stack.take 3) 240 ⟨called.1,physical,meter⟩
      (Or.inl rfl) rfl rfl rfl rfl (of_decide_eq_true rfl) (of_decide_eq_true rfl) rfl environment rfl rfl rfl

def CreationReaches (env : World.Environment) (called : Reply) (plain : Bool) (created : Reply) : Prop :=
  created.2.1.stack.head? = some (created.2.1.stack.headD 0) ∧
  created.2.1.memory.length ≤ @EXTENT@ ∧ created.2.1.memory.length % 32 = 0 ∧
  (if plain then AfterCreate.continuation created.1 env created.2.1
    (called.2.1.stack.headD 0) (readWord env.input 0)
  else AfterCreate2.continuation created.1 env created.2.1
    (called.2.1.stack.headD 0) (readWord env.input 0))

private theorem resumeFacts (env : World.Environment) (called : Reply) (plain : Bool)
    (meter : Meter) (step : Amsterdam.Step) (accesses : List Access)
    (extent : called.2.1.memory.length = 128)
    (action : Amsterdam.instruction cfg called.1 (creationFrame env called plain) meter = .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame meter => CreationReaches env called plain (world,frame,meter)
    | .child entry => ∀ child, CreationReaches env called plain (entry.finish child) := by
  let before := called.2.1
  let first := before.stack.headD 0
  let selector := readWord env.input 0
  let mem := (AfterCall.endpoint env before.memory before.returnData first selector).memory
  have memLength : mem.length = 128 := by
    change (EVM.SpillLayout.put before.memory 128 0 _).length = 128
    exact EVM.SpillLayout.length_put _ _ _ _ (Nat.le_of_eq extent)
  have extents (frame : Frame) (expanded : expand mem 0 10 = .ok frame.memory) :
      frame.memory.length ≤ @EXTENT@ ∧ frame.memory.length % 32 = 0 := by
    have memAligned : mem.length % 32 = 0 := by rw [memLength] <;> decide
    have exactLength := SolarTV.Memory.Projection.expanded_length _ _ _ _ memAligned expanded
    have needed : 32 * requiredWords mem 0 10 = 128 := by
      simp [requiredWords, memoryWords, memLength]
    rw [needed] at exactLength
    rw [exactLength] <;> decide
  cases plain
  · have layout := Amsterdam.creation_resume_layout cfg called.1 (creationFrame env called false)
      meter 245 step accesses (Or.inr rfl) rfl action
    have continuation := AfterCreate2.fromCreation called.1 env mem before.returnData first selector
      meter step accesses action
    cases step with
    | done _ _ => trivial
    | next world frame meter =>
      obtain ⟨_,_,_,stack,expanded⟩ := layout
      refine ⟨?_,(extents frame expanded).1,(extents frame expanded).2,continuation⟩
      rw [stack]; rfl
    | child entry =>
      intro child
      obtain ⟨_,_,_,stack,expanded⟩ := layout child
      refine ⟨?_,(extents (entry.finish child).2.1 expanded).1,
        (extents (entry.finish child).2.1 expanded).2,continuation child⟩
      rw [stack]; rfl
  · have layout := Amsterdam.creation_resume_layout cfg called.1 (creationFrame env called true)
      meter 240 step accesses (Or.inl rfl) rfl action
    have continuation := AfterCreate.fromCreation called.1 env mem before.returnData first selector
      meter step accesses action
    cases step with
    | done _ _ => trivial
    | next world frame meter =>
      obtain ⟨_,_,_,stack,expanded⟩ := layout
      refine ⟨?_,(extents frame expanded).1,(extents frame expanded).2,continuation⟩
      rw [stack]; rfl
    | child entry =>
      intro child
      obtain ⟨_,_,_,stack,expanded⟩ := layout child
      refine ⟨?_,(extents (entry.finish child).2.1 expanded).1,
        (extents (entry.finish child).2.1 expanded).2,continuation child⟩
      rw [stack]; rfl

def Settled (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (created : Reply) (work : Nat)
    (observed : CallerLoopRun.Observation) : Prop :=
  Reached journal env sample request called plain created work ∧
  (resumeCost plain ≤ created.2.2.execution → MarkChecked journal env sample request called plain created) ∧
  StoreChecked journal checkpoint env sample request called plain created observed

def Checked (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (meter : Meter) (fuel : Nat)
    (observed : CallerLoopRun.Observation) : Prop :=
  let action := Amsterdam.instruction cfg called.1 (creationFrame env called plain) meter
  Amsterdam.MessageAgreement cfg action (logicalCreation journal env sample request called plain meter) ∧
  ∃ step accesses, action = .ok (step,accesses) ∧
    match step with
    | .done result finalMeter => observed = OutputTail.observation checkpoint ⟨result,finalMeter,accesses⟩
    | .next world frame nextMeter =>
      Settled journal checkpoint env sample request called plain (world,frame,nextMeter) 0 observed
    | .child entry =>
      ∃ child, entry.run cfg fuel = .ok child ∧
        Settled journal checkpoint env sample request called plain (entry.finish child) child.result.work observed

/-- Both creation opcodes are checked from their reached MIR instruction.
For an entered child, the witness keeps its actual run and settled reply. -/
theorem throughCreation (journal checkpoint : Journal) (env : World.Environment) (sample request : Nat)
    (called : Reply) (plain : Bool) (meter : Meter) (fuel : Nat) (outcome : Outcome)
    (extent : called.2.1.memory.length = 128)
    (firstBit : called.2.1.stack.headD 0 = 0 ∨ called.2.1.stack.headD 0 = 1) (zero : env.value = 0#256)
    (ran : Amsterdam.run cfg (fuel+1) called.1 (creationFrame env called plain) meter = .ok outcome) :
    Checked journal checkpoint env sample request called plain meter fuel (OutputTail.observation checkpoint outcome) := by
  obtain ⟨step,accesses,action,steps⟩ := splitRun _ _ _ fuel outcome ran
  refine ⟨prepared journal env sample request called plain meter zero,step,accesses,action,?_⟩
  have facts := resumeFacts env called plain meter step accesses extent action
  cases step with
  | done result finalMeter => rw [show outcome = _ from steps]; rfl
  | next world frame nextMeter =>
    obtain ⟨tail,tailRun,outcomeEq⟩ := steps
    rw [outcomeEq]
    exact resumed journal checkpoint env sample request called plain (world,frame,nextMeter) 0 fuel tail
      facts.1 firstBit facts.2.1 facts.2.2.1 zero facts.2.2.2
      ((Amsterdam.run_gas_eq cfg fuel world frame nextMeter 0).trans tailRun)
  | child entry =>
    obtain ⟨child,tail,childRun,tailRun,outcomeEq⟩ := steps
    rw [outcomeEq]
    have layout := facts child
    let reply := entry.finish child
    let left := fuel-child.result.work
    exact ⟨child,childRun,resumed journal checkpoint env sample request called plain reply child.result.work
      left tail layout.1 firstBit layout.2.1 layout.2.2.1 zero layout.2.2.2
      ((Amsterdam.run_gas_eq cfg left reply.1 reply.2.1 reply.2.2 0).trans tailRun)⟩

#print axioms throughCreation

end CallerCreationRun
"""
