"""Compose reached loop replies to a symbolic MIR outcome certificate."""


def loop_run_source(reply, output, guard, first_iteration):
    first, created, _, selector, _, _ = output["mir_live"]
    return (
        SOURCE.replace("@GUARD@", guard)
        .replace("@STRIDE@", str(reply["stride"]))
        .replace("@AGAIN_WORK@", str(reply["mir_work"]["Again"]))
        .replace("@EXTENT@", str(output["entry_memory"]))
        .replace("@FIRST@", str(first))
        .replace("@CREATED@", str(created))
        .replace("@SELECTOR@", str(selector))
        .replace("@FIRST_STAGE@", str(first_iteration["mir"]["last_stage"]))
        .replace("@FIRST_FUEL@", str(first_iteration["mir"]["fuel"]))
        .replace("@FIRST_PC@", str(first_iteration["pcs"][-1]))
    )


SOURCE = """import CallerOutputTail
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (Outcome)
open EVM.Transaction.BlockAccess (Access)
open EVM.Transaction.Reservoir (Meter)
open MIR.State (Machine)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace CallerLoopRun

abbrev Observation := Stop × List Byte × Journal × Meter

structure Context where
  env : World.Environment
  checkpoint : Journal
  created : Word
  first : Word
  selector : Word

structure Reply where
  base : MIR.State.Frame
  predecessor : Option Nat
  owner : Option Nat
  index : Word
  previous : Word
  world : Journal
  frame : Frame
  meter : Meter
  work : Nat

private def Reply.running (reply : Reply) : Prop :=
  let index := reply.index
  @GUARD@ ≠ 0#256

private def Reply.funded (reply : Reply) : Prop :=
  repeatCallTaken.cost+2 ≤ reply.meter.execution

private def Reply.retained (reply : Reply) : MIR.State.Frame :=
  LoopReply.afterReply reply.base reply.world reply.frame reply.meter

private def Reply.flag (reply : Reply) : BitVec 1 := (reply.frame.stack.headD 0).setWidth 1

private def Reply.available (reply : Reply) : Meter :=
  {reply.meter with execution := reply.meter.execution-repeatCallTaken.cost}

private def Reply.charged (reply : Reply) : Meter :=
  {reply.available with execution := reply.available.execution-2}

private def Reply.ready (reply : Reply) : Machine :=
  LoopReply.nextRequest reply.retained reply.predecessor reply.owner reply.flag reply.index
    reply.available.execution

private def Reply.nextIndex (reply : Reply) : Word := reply.index + @STRIDE@#256

private def Reply.call (reply : Reply) (context : Context) : Frame :=
  LoopReply.callFrame context.env reply.frame.memory reply.frame.returnData
    (BitVec.ofNat 256 reply.charged.execution) reply.nextIndex (reply.flag.setWidth 256)
    context.created context.first context.selector reply.charged.execution

private def Reply.action (reply : Reply) (context : Context) : Amsterdam.Action :=
  Amsterdam.instruction cfg reply.world (reply.call context) reply.charged

private def Reply.logical (reply : Reply) (context : Context) : Amsterdam.Action :=
  FirstLoopMIR.logicalCall context.env ⟨reply.ready,0,[]⟩ reply.charged

private def Reply.resumed (reply : Reply) (world : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) : Reply :=
  ⟨reply.ready.frame,reply.ready.cursor.predecessor,reply.ready.cursor.returnOwner,
    reply.nextIndex,reply.flag.setWidth 256,world,frame,meter,work⟩

private def Reply.result (reply : Reply) (context : Context) : Except String Observation :=
  OutputTail.exitResult context.env reply.base reply.predecessor reply.owner reply.index context.selector
    reply.world context.checkpoint reply.frame reply.meter

private def Reply.matches (reply : Reply) (context : Context) : Prop :=
  LoopReply.Continues context.env reply.base reply.predecessor reply.owner reply.index reply.previous
    context.created context.first context.selector reply.world reply.frame reply.meter reply.work

structure Admitted (context : Context) (reply : Reply) : Prop where
  continued : reply.matches context
  bounded : reply.base.memory.length ≤ @EXTENT@
  firstLive : reply.base.locals.find? (fun x => x.1 == @FIRST@) = some (@FIRST@,.scalar ⟨256,context.first⟩)
  createdLive : reply.base.locals.find? (fun x => x.1 == @CREATED@) = some (@CREATED@,.scalar ⟨256,context.created⟩)
  selectorLive : reply.base.locals.find? (fun x => x.1 == @SELECTOR@) = some (@SELECTOR@,.scalar ⟨256,context.selector⟩)

/-- A funded backedge carries the reached MIR frame through the loop phis
and the sampled GAS, then prepares the same message as the emitted call. -/
structure Backedge (context : Context) (reply : Reply) : Prop where
  branch : reply.running
  budget : reply.funded
  mirPrefix : MIR.State.Prefix (CallerRootMIR.config context.env) functions
    (LoopReply.Again.start reply.retained reply.predecessor reply.owner reply.flag reply.index)
    (LoopReply.Again.endpoint reply.retained reply.predecessor reply.owner reply.flag reply.index) @AGAIN_WORK@
  sample : MIR.State.transition 0 (CallerRootMIR.priced context.env reply.available.execution) functions
    (LoopReply.Again.endpoint reply.retained reply.predecessor reply.owner reply.flag reply.index) =
    .ok (.next 0 reply.ready)
  message : Amsterdam.MessageAgreement cfg (reply.action context) (reply.logical context)

/-- A logical replay starts at the actual resumed MIR frame. Every backedge
checks the next MIR request. Rejected calls and settled bytecode children
supply the next reply, and a funded exit runs the remaining captured MIR. -/
inductive Replay (context : Context) : Reply → Observation → Prop where
  | exit {reply result} : ¬ reply.running → reply.result context = .ok result → Replay context reply result
  | short {reply} : reply.running → ¬ reply.funded →
    Replay context reply (OutputTail.exhausted context.checkpoint reply.meter)
  | halted {reply result meter accesses} : Backedge context reply →
    reply.action context = .ok (.done result meter,accesses) →
    Replay context reply (OutputTail.observation context.checkpoint ⟨result,meter,accesses⟩)
  | rejected {reply world frame meter accesses result} : Backedge context reply →
    reply.action context = .ok (.next world frame meter,accesses) →
    Replay context (reply.resumed world frame meter 0) result → Replay context reply result
  | child {reply} {entry : Amsterdam.Child} {child : Outcome} {fuel accesses result} : Backedge context reply →
    reply.action context = .ok (.child entry,accesses) → entry.run cfg fuel = .ok child →
    Replay context (reply.resumed (entry.finish child).1 (entry.finish child).2.1
      (entry.finish child).2.2 child.result.work) result → Replay context reply result

private theorem keep (context : Context) (reply : Reply) (admitted : Admitted context reply)
    (world : Journal) (frame : Frame) (meter : Meter) (work : Nat)
    (continued : (reply.resumed world frame meter work).matches context) :
    Admitted context (reply.resumed world frame meter work) := by
  obtain ⟨source,bounded,first,created,selector⟩ := admitted
  have extent : reply.frame.memory.length = @EXTENT@ := by
    have length := source.2.2.1
    rwa [Nat.max_eq_right bounded] at length
  refine ⟨continued,?_,?_,?_,?_⟩
  · change reply.frame.memory.length ≤ @EXTENT@
    omega
  · simpa only [Reply.resumed, Reply.ready, LoopReply.keepsNext _ _ _ _ _ _ @FIRST@ (by decide),
      Reply.retained, LoopReply.afterReply] using first
  · simpa only [Reply.resumed, Reply.ready, LoopReply.keepsNext _ _ _ _ _ _ @CREATED@ (by decide),
      Reply.retained, LoopReply.afterReply] using created
  · simpa only [Reply.resumed, Reply.ready, LoopReply.keepsNext _ _ _ _ _ _ @SELECTOR@ (by decide),
      Reply.retained, LoopReply.afterReply] using selector

private theorem sameObservation {world checkpoint : Journal} {frame : Frame} {meter : Meter}
    {fuel witness : Nat} {outcome : Outcome} {observed : Observation}
    (ran : Amsterdam.run cfg fuel world frame meter = .ok outcome)
    (checked : (Amsterdam.run cfg witness world frame meter).map (OutputTail.observation checkpoint) =
      .ok observed) : OutputTail.observation checkpoint outcome = observed := by
  cases other : Amsterdam.run cfg witness world frame meter with
  | error reason => simp [other, Except.map] at checked
  | ok result =>
    have same := Amsterdam.run_agrees cfg world frame meter fuel witness outcome result ran other
    simpa [other, Except.map, same] using checked

/-- Every completed Amsterdam run from a reached loop reply has a matching
captured MIR replay, for all execution meters and interpreter work limits. -/
theorem proves (context : Context) (nonpayable : context.env.value = 0#256)
    (fuel : Nat) (reply : Reply) (admitted : Admitted context reply) (outcome : Outcome)
    (ran : Amsterdam.run cfg fuel reply.world {reply.frame with gas := 0} reply.meter = .ok outcome) :
    Replay context reply (OutputTail.observation context.checkpoint outcome) := by
  induction fuel using Nat.strongRecOn generalizing reply outcome with
  | ind fuel ih =>
    by_cases back : reply.running
    · have edge : let index := reply.index; @GUARD@ ≠ 0#256 := back
      by_cases funded : reply.funded
      · have path := admitted.continued.2.2.2.2.2
        change (if (let index := reply.index; @GUARD@) = 0#256 then _ else _) at path
        have paid : repeatCallTaken.cost ≤ reply.meter.execution := Nat.le_trans (by omega) funded
        rw [ite_eq_right edge] at path
        have enough := path.2.work_lt fuel reply.meter paid outcome ran
        let remaining := fuel-1-repeatCallTaken.steps
        have limit : fuel = remaining+1+repeatCallTaken.steps := by dsimp [remaining]; omega
        obtain ⟨runCall,mirPrefix,sample,message,resumes⟩ := LoopReply.repeatFromReply context.env reply.base
          reply.predecessor reply.owner reply.index reply.previous context.created context.first context.selector
          reply.world reply.frame reply.meter reply.work remaining admitted.continued edge funded nonpayable
        have checked : Backedge context reply := ⟨back,funded,mirPrefix,sample,message⟩
        have ranCall : (Amsterdam.run cfg remaining reply.world (reply.call context) reply.charged).map
            (fun r => {r with result := {r.result with work := r.result.work+1+repeatCallTaken.steps}}) =
              .ok outcome := by
          rw [limit] at ran
          exact runCall.symm.trans ran
        cases remainingEq : remaining with
        | zero => rw [remainingEq, Amsterdam.run.eq_def] at ranCall; contradiction
        | succ tail =>
          have small (spent : Nat) : tail-spent < fuel := by omega
          rw [remainingEq] at ranCall
          cases action : reply.action context with
          | error reason =>
            rw [Amsterdam.run.eq_def] at ranCall
            simp [Reply.action] at action
            simp [action, Bind.bind, Except.bind, Except.map] at ranCall
          | ok result =>
            obtain ⟨step,accesses⟩ := result
            have next := resumes step accesses action
            cases step with
            | done result meter =>
              rw [Amsterdam.run.eq_def] at ranCall
              change Amsterdam.instruction cfg reply.world (reply.call context) reply.charged =
                .ok (.done result meter,accesses) at action
              simp only [action, Bind.bind, Except.bind, Pure.pure, Except.pure,
                Except.map, Except.ok.injEq] at ranCall
              rw [← ranCall]
              change Replay context reply (OutputTail.observation context.checkpoint ⟨result,meter,accesses⟩)
              exact .halted checked action
            | next world frame meter =>
              rw [Amsterdam.run.eq_def] at ranCall
              change Amsterdam.instruction cfg reply.world (reply.call context) reply.charged =
                .ok (.next world frame meter,accesses) at action
              simp only [action, Bind.bind, Except.bind] at ranCall
              cases rest : Amsterdam.run cfg tail world frame meter with
              | error reason => simp [rest, Except.map] at ranCall
              | ok result =>
                simp only [rest, Pure.pure, Except.pure, Except.ok.injEq, Except.map] at ranCall
                have normalized := (Amsterdam.run_gas_eq cfg tail world frame meter 0).trans rest
                have followed := ih tail (by omega) _ (keep context reply admitted _ _ _ _ next)
                  result normalized
                rw [← ranCall]
                exact .rejected checked action followed
            | child entry =>
              have entered : Amsterdam.instruction cfg reply.world (reply.call context) reply.charged =
                .ok (.child entry,accesses) := action
              rw [Amsterdam.run_child cfg tail _ _ _ entry accesses entered] at ranCall
              cases didChild : entry.run cfg tail with
              | error reason => simp [didChild, Bind.bind, Except.bind, Except.map] at ranCall
              | ok child =>
                simp only [didChild, Bind.bind, Except.bind] at ranCall
                let settled := entry.finish child
                change ((do
                  let rest ← Amsterdam.run cfg (tail-child.result.work) settled.1 settled.2.1 settled.2.2
                  pure {rest with
                    result := {rest.result with work := rest.result.work+child.result.work+1}
                    accesses := accesses ++ child.accesses ++ rest.accesses}) : Except String Outcome).map _ =
                      .ok outcome at ranCall
                cases ranRest : Amsterdam.run cfg (tail-child.result.work) settled.1 settled.2.1 settled.2.2 with
                | error reason => simp [ranRest, Bind.bind, Except.bind, Except.map] at ranCall
                | ok result =>
                  simp only [ranRest, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.ok.injEq,
                    Except.map] at ranCall
                  have normalized := (Amsterdam.run_gas_eq cfg (tail-child.result.work) settled.1
                    settled.2.1 settled.2.2 0).trans ranRest
                  have followed := ih (tail-child.result.work) (small _) _
                    (keep context reply admitted _ _ _ _ (next child)) result normalized
                  rw [← ranCall]
                  exact .child checked action didChild followed
      · have short : reply.meter.execution < repeatCallTaken.cost+2 := Nat.lt_of_not_ge funded
        have checked := OutputTail.shortRepeat context.env reply.base reply.predecessor reply.owner reply.index
          reply.previous context.created context.first context.selector reply.world context.checkpoint reply.frame
          reply.meter reply.work admitted.continued edge short
        rw [sameObservation ran checked]
        exact .short back funded
    · have edge : (let index := reply.index; @GUARD@) = 0#256 := Decidable.not_not.mp back
      obtain ⟨terminal,finished⟩ := OutputTail.exitRun context.env reply.base reply.predecessor reply.owner reply.index
        reply.previous context.created context.first context.selector reply.world context.checkpoint reply.frame
        reply.meter reply.work admitted.continued edge admitted.bounded
      have checked := OutputTail.exitFromReply context.env reply.base reply.predecessor reply.owner reply.index
        reply.previous context.created context.first context.selector reply.world context.checkpoint reply.frame
        reply.meter reply.work admitted.continued edge admitted.bounded admitted.firstLive admitted.createdLive
        admitted.selectorLive
      have same := Amsterdam.run_agrees cfg reply.world {reply.frame with gas := 0} reply.meter _ _ _ _ ran finished
      rw [finished, ← same] at checked
      exact .exit back checked.symm

#print axioms proves

structure FirstCall where
  base : MIR.State.Frame
  predecessor : Option Nat
  owner : Option Nat
  meter : Meter

def FirstCall.physical (call : FirstCall) (context : Context) : Frame :=
  firstStaticCall context.env call.base.memory call.base.returnData (BitVec.ofNat 256 call.meter.execution)
    context.created context.first context.selector

private def FirstCall.machine (call : FirstCall) : Machine :=
  FirstLoopMIR.firstMachine call.base call.predecessor call.owner call.meter.execution

private def FirstCall.reply (call : FirstCall) (world : Journal) (frame : Frame) (meter : Meter)
    (work : Nat) : Reply :=
  ⟨call.machine.frame,call.machine.cursor.predecessor,call.machine.cursor.returnOwner,
    0,0,world,frame,meter,work⟩

private def FirstCall.action (call : FirstCall) (context : Context) : Amsterdam.Action :=
  Amsterdam.instruction cfg call.base.world (call.physical context) call.meter

def FirstCall.replays (call : FirstCall) (context : Context) (fuel : Nat) (outcome : Observation) : Prop :=
  ∃ step accesses, call.action context = .ok (step,accesses) ∧
    match step with
    | .done result meter => OutputTail.observation context.checkpoint ⟨result,meter,accesses⟩ = outcome
    | .next world frame meter => Replay context (call.reply world frame meter 0) outcome
    | .child entry => ∃ child, entry.run cfg fuel = .ok child ∧
      let (world,frame,meter) := entry.finish child
      Replay context (call.reply world frame meter child.result.work) outcome

/-- Start the recursive replay at the first call. Its request and loop phis
come from the actual MIR continuation after the store. -/
theorem fromFirstCall (context : Context) (call : FirstCall) (zero : context.env.value = 0#256)
    (bounded : call.base.memory.length ≤ @EXTENT@) (aligned : call.base.memory.length % 32 = 0)
    (firstLive : call.base.locals.find? (fun x => x.1 == @FIRST@) = some (@FIRST@,.scalar ⟨256,context.first⟩))
    (createdLive : call.base.locals.find? (fun x => x.1 == @CREATED@) = some (@CREATED@,.scalar ⟨256,context.created⟩))
    (selectorLive : call.base.locals.find? (fun x => x.1 == @SELECTOR@) = some (@SELECTOR@,.scalar ⟨256,context.selector⟩))
    (fuel : Nat) (outcome : Outcome)
    (ran : Amsterdam.run cfg (fuel+1) call.base.world (call.physical context) call.meter = .ok outcome) :
    ∃ cut, MIR.PricedEntry.toMessage (CallerRootMIR.config context.env) functions (fuel+@FIRST_FUEL@)
      (FirstLoopMIR.stage0 call.base call.predecessor call.owner call.meter.execution)
        [(@FIRST_PC@,call.meter.execution+2)] = .ok cut ∧
      Amsterdam.MessageAgreement cfg (call.action context) (FirstLoopMIR.logicalCall context.env cut call.meter) ∧
      call.replays context fuel (OutputTail.observation context.checkpoint outcome) := by
  obtain ⟨cut,reached,agreement⟩ := FirstLoopMIR.prepared context.env call.base call.predecessor call.owner
    fuel call.meter context.created context.first context.selector zero
  obtain ⟨found,traced,entry,_⟩ := FirstLoopMIR.reached context.env call.base call.predecessor call.owner
    fuel call.meter.execution context.created context.first context.selector
  have same : cut.machine = call.machine := by
    rw [reached] at traced
    exact congrArg MIR.PricedEntry.MessageCut.machine (Except.ok.inj traced) |>.trans entry
  have admit (world : Journal) (frame : Frame) (meter : Meter) (work : Nat)
      (continued : (call.reply world frame meter work).matches context) :
      Admitted context (call.reply world frame meter work) := by
    refine ⟨continued,bounded,?_,?_,?_⟩
    · simpa [FirstCall.reply, FirstCall.machine, FirstLoopMIR.firstMachine,
        FirstLoopMIR.stage@FIRST_STAGE@, MIR.State.find_put] using firstLive
    · simpa [FirstCall.reply, FirstCall.machine, FirstLoopMIR.firstMachine,
        FirstLoopMIR.stage@FIRST_STAGE@, MIR.State.find_put] using createdLive
    · simpa [FirstCall.reply, FirstCall.machine, FirstLoopMIR.firstMachine,
        FirstLoopMIR.stage@FIRST_STAGE@, MIR.State.find_put] using selectorLive
  refine ⟨cut,reached,agreement,?_⟩
  cases action : call.action context with
  | error reason =>
    rw [Amsterdam.run.eq_def] at ran
    change Amsterdam.instruction cfg call.base.world (call.physical context) call.meter = .error reason at action
    simp [action, Bind.bind, Except.bind] at ran
  | ok pair =>
    obtain ⟨step,accesses⟩ := pair
    refine ⟨step,accesses,action,?_⟩
    have next := LoopReply.firstReply context.env call.base call.predecessor call.owner fuel call.meter
      context.created context.first context.selector cut step accesses reached (by omega) aligned action
    change Amsterdam.instruction cfg call.base.world (call.physical context) call.meter = .ok (step,accesses) at action
    cases step with
    | done result meter =>
      rw [Amsterdam.run.eq_def] at ran
      simp only [action, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.ok.injEq] at ran
      rw [← ran]
      rfl
    | next world frame meter =>
      rw [same] at next
      rw [Amsterdam.run.eq_def] at ran
      simp only [action, Bind.bind, Except.bind] at ran
      cases rest : Amsterdam.run cfg fuel world frame meter with
      | error reason => simp [rest] at ran
      | ok result =>
        simp only [rest, Pure.pure, Except.pure, Except.ok.injEq] at ran
        rw [← ran]
        exact proves context zero fuel _ (admit _ _ _ _ next) result
          ((Amsterdam.run_gas_eq cfg fuel world frame meter 0).trans rest)
    | child child =>
      rw [same] at next
      rw [Amsterdam.run_child cfg fuel _ _ _ child accesses action] at ran
      cases executed : child.run cfg fuel with
      | error reason => simp [executed, Bind.bind, Except.bind] at ran
      | ok outcome =>
        simp only [executed, Bind.bind, Except.bind] at ran
        refine ⟨outcome,executed,?_⟩
        let settled := child.finish outcome
        change (do
          let rest ← Amsterdam.run cfg (fuel-outcome.result.work) settled.1 settled.2.1 settled.2.2
          pure {rest with
            result := {rest.result with work := rest.result.work+outcome.result.work+1}
            accesses := accesses ++ outcome.accesses ++ rest.accesses}) = _ at ran
        cases rest : Amsterdam.run cfg (fuel-outcome.result.work) settled.1 settled.2.1 settled.2.2 with
        | error reason => simp [rest, Bind.bind, Except.bind] at ran
        | ok result =>
          simp only [rest, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.ok.injEq] at ran
          rw [← ran]
          exact proves context zero (fuel-outcome.result.work) _ (admit _ _ _ _ (next outcome)) result
            ((Amsterdam.run_gas_eq cfg _ settled.1 settled.2.1 settled.2.2 0).trans rest)

#print axioms fromFirstCall

end CallerLoopRun
"""
