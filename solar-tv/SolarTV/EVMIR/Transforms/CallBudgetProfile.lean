import SolarTV.EVMIR.Transforms.FundedCallWindow
import SolarTV.EVMIR.State.CallPolicy

/-! Exact profiles at decoded Cancun call boundaries, including exhaustion
before or inside the child. A profile allows the parent to resume with a
failed call even when admission succeeded. -/

namespace SolarTV.EVM.CallBudgetProfile
open EvmRules SolarTV.Execution State FundedCallWindow

structure PhysicalCall (kind : Kind) where
  image : List Byte
  pc : Nat
  opcode : image[pc]? = some kind.opcode

def PhysicalCall.frame (cut : PhysicalCall kind) (live : Frame) (site : Operands)
    (requested : Word) (gas : Nat) : Frame :=
  {live with code := cut.image, pc := cut.pc, stack := requested :: site.stack kind, gas}

abbrev ChildContract {cfg : Config} {world : Journal} {live : Frame} {site : Operands} {kind : Kind}
    (place : Placement cfg world live site kind) (execute : ChildExecutor) :=
  CallPolicy.Stable execute cfg (warmAddress place.checkpoint site.destination) live.environment
    (site.message kind place.outputMemory) place.code

def call (cfg : Config) (child : ChildExecutor) (world : Journal) (frame : Frame) :
    Except String CallPolicy.Boundary :=
  ((instruction cfg world frame) >>= fun signal => advance cfg child signal).map CallPolicy.observe

def prepared (cut : PhysicalCall kind) (frame : Frame) (site : Operands)
    (memory : List Byte) (gas : Nat) : Frame :=
  {frame with code := cut.image, pc := cut.pc+1, stack := site.rest, memory, gas}

def outcome {cfg : Config} {world : Journal} {live : Frame} {site : Operands} {kind : Kind}
    (place : Placement cfg world live site kind) (cut : PhysicalCall kind)
    (requested : Word) (gas debit : Nat) (reply : MessageOutcome) : CallPolicy.Boundary :=
  if gas < place.debit then CallPolicy.exhausted world
  else CallPolicy.resume (warmAddress place.checkpoint site.destination)
    (prepared cut live site place.outputMemory (gas-place.debit)) requested.toNat
    site.outputOffset.toNat site.outputSize.toNat debit reply

private theorem memory_expanded (world : Journal) (frame : Frame)
    (charge offset count : Nat) (memory : List Byte) (next : Frame → Action)
    (expansion : expand frame.memory offset count = .ok memory) :
    withMemory world frame charge offset count next =
      let cost := charge + memoryCharge frame.memory offset count
      if frame.gas < cost then stepExhausted world
      else next {frame with memory, gas := frame.gas-cost} := by
  simp [withMemory, expansion, Bind.bind, Except.bind]

private theorem call_prepared (place : Placement cfg world live site kind)
    (child : ChildExecutor) (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :
    call cfg child world (cut.frame live site requested gas) =
      if gas < place.debit then .ok (CallPolicy.exhausted world)
      else (advance cfg child (.call (site.message kind place.outputMemory)
        site.outputOffset.toNat site.outputSize.toNat requested.toNat place.code place.checkpoint
        (prepared cut live site place.outputMemory (gas-place.debit)))).map CallPolicy.observe := by
  let frame := cut.frame live site requested gas
  let access := callBoundaryCharge cfg world ⟨kind.message,site.destination,0,[]⟩
    kind.opcode.toNat place.resolution 0 0
  let fee := site.charge cfg world kind live.memory place.resolution
  let extra := site.outputCharge place.inputMemory
  have capacity : frame.stack.length ≤ 1024 := by
    have space := place.space
    simp [frame, PhysicalCall.frame]
    omega
  have fetched := message_action cfg world frame site kind place.base requested place.fork
    cut.opcode place.messageSchema rfl capacity
  have known := place.known
  unfold call
  rw [fetched, place.resolve]
  simp only [beq_iff_eq, ite_eq_right known]
  change ((withMemory world frame access site.inputOffset.toNat site.inputSize.toNat (fun input =>
      withMemory world input 0 site.outputOffset.toNat site.outputSize.toNat (fun output =>
        .ok (.call (site.message kind output.memory) site.outputOffset.toNat site.outputSize.toNat
          requested.toNat place.code place.checkpoint
          {output with stack := site.rest, pc := output.pc+1})))) >>= fun signal =>
        advance cfg child signal).map _ = _
  rw [memory_expanded world frame _ _ _ place.inputMemory _ place.input]
  change ((if gas < fee then stepExhausted world else _) >>= fun signal =>
        advance cfg child signal).map _ = _
  have combined : place.debit = fee + extra := rfl
  by_cases unpaid : gas < fee
  · have total : gas < place.debit := by omega
    simp [unpaid, total, stepExhausted, advance, CallPolicy.observe,
      CallPolicy.exhausted, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
  · rw [ite_eq_right unpaid]
    let inputFrame := {frame with memory := place.inputMemory, gas := gas-fee}
    change ((withMemory world inputFrame 0 site.outputOffset.toNat site.outputSize.toNat
      (fun output => .ok (.call (site.message kind output.memory) site.outputOffset.toNat
        site.outputSize.toNat requested.toNat place.code place.checkpoint
        {output with stack := site.rest, pc := output.pc+1}))) >>= fun signal =>
        advance cfg child signal).map _ = _
    rw [memory_expanded world inputFrame _ _ _ place.outputMemory _ place.output]
    change ((if gas-fee < 0+extra then stepExhausted world else _) >>= fun signal =>
        advance cfg child signal).map _ = _
    by_cases short : gas-fee < extra
    · have total : gas < place.debit := by omega
      simp [short, total, stepExhausted, advance, CallPolicy.observe,
        CallPolicy.exhausted, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
    · have total : ¬ gas < place.debit := by omega
      rw [Nat.zero_add, ite_eq_right short]
      simp only [Bind.bind, Except.bind, Nat.zero_add, total, ite_false]
      have parentGas : gas-fee-extra = gas-place.debit := by omega
      change (advance cfg child (.call (site.message kind place.outputMemory)
        site.outputOffset.toNat site.outputSize.toNat requested.toNat place.code place.checkpoint
        (prepared cut live site place.outputMemory (gas-fee-extra)))).map _ = _
      rw [parentGas]

/-- Resolve the parent access and expansion charges, then apply the explicit
child policy to the actual forwarded budget. Both memory sizes can be symbolic. -/
theorem call_exact (place : Placement cfg world live site kind)
    (policy : ChildContract place child) (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :
    call cfg child world (cut.frame live site requested gas) =
      .ok (outcome place cut requested gas policy.debit policy.reply) := by
  rw [call_prepared place child cut requested gas]
  unfold outcome
  split
  · rfl
  · have depth := place.depth
    refine CallPolicy.advance_stable cfg child (site.message kind place.outputMemory)
      site.outputOffset.toNat site.outputSize.toNat requested.toNat place.code place.checkpoint
      (prepared cut live site place.outputMemory (gas-place.debit)) place.fork ?_ ?_ policy
    · cases kind <;> rfl
    · cases kind <;> simp [prepared, Operands.message, Kind.message,
        Nat.not_le_of_gt depth, BitVec.ult]

abbrev BudgetedChild {cfg : Config} {world : Journal} {live : Frame} {site : Operands} {kind : Kind}
    (place : Placement cfg world live site kind) (execute : ChildExecutor) :=
  CallPolicy.Budgeted execute cfg (warmAddress place.checkpoint site.destination) live.environment
    (site.message kind place.outputMemory) place.code

def budgetedOutcome {cfg : Config} {world : Journal} {live : Frame} {site : Operands} {kind : Kind}
    (place : Placement cfg world live site kind) (cut : PhysicalCall kind)
    (requested : Word) (gas : Nat) (reply : Nat → MessageOutcome) : CallPolicy.Boundary :=
  if gas < place.debit then CallPolicy.exhausted world
  else CallPolicy.observe (CallPolicy.budgetedBoundary cfg (site.message kind place.outputMemory)
    site.outputOffset.toNat site.outputSize.toNat requested.toNat place.checkpoint
    (prepared cut live site place.outputMemory (gas-place.debit)) reply)

/-- Decode a call, price its memory and account access, and check the child
reply at the supplied budget. Flag, data, effects and unused gas can vary. -/
theorem call_budgeted (place : Placement cfg world live site kind)
    (policy : BudgetedChild place child) (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :
    call cfg child world (cut.frame live site requested gas) =
      .ok (budgetedOutcome place cut requested gas policy.reply) := by
  rw [call_prepared place child cut requested gas]
  unfold budgetedOutcome
  split
  · rfl
  · rw [CallPolicy.advance_budgeted _ _ _ _ _ _ _ _ _ policy]
    rfl

/-- Check both instruction bytes. Below two units GAS itself halts the
parent. At every other budget its actual stack word supplies the request. -/
theorem sampled_exact (place : Placement cfg world live site kind)
    (policy : ChildContract place child) (cut : PhysicalCut kind) (gas : Nat) :
    (FundedCallWindow.execute cfg child world (cut.frame live site gas)).map CallPolicy.observe =
      .ok (if gas < 2 then CallPolicy.exhausted world
        else outcome place ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
          (BitVec.ofNat 256 (gas-2)) (gas-2) policy.debit policy.reply) := by
  have sampled := MessageBoundary.sample cfg world (cut.frame live site gas)
    cut.gasOpcode place.gasSchema place.space
  change instruction cfg world (cut.frame live site gas) =
    (if gas < 2 then stepExhausted world else _) at sampled
  unfold FundedCallWindow.execute
  rw [sampled]
  by_cases short : gas < 2
  · simp [short, stepExhausted, CallPolicy.observe, CallPolicy.exhausted,
      Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
  · simp only [short, ite_false, Bind.bind, Except.bind]
    exact call_exact place policy ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
      (BitVec.ofNat 256 (gas-2)) (gas-2)

/-- GAS writes the actual post-sample balance into the request. The
child contract applies to the EIP-150 budget after both memory charges. -/
theorem sampled_budgeted (place : Placement cfg world live site kind)
    (policy : BudgetedChild place child) (cut : PhysicalCut kind) (gas : Nat) :
    (FundedCallWindow.execute cfg child world (cut.frame live site gas)).map CallPolicy.observe =
      .ok (if gas < 2 then CallPolicy.exhausted world
        else budgetedOutcome place ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
          (BitVec.ofNat 256 (gas-2)) (gas-2) policy.reply) := by
  have sampled := MessageBoundary.sample cfg world (cut.frame live site gas)
    cut.gasOpcode place.gasSchema place.space
  change instruction cfg world (cut.frame live site gas) =
    (if gas < 2 then stepExhausted world else _) at sampled
  unfold FundedCallWindow.execute
  rw [sampled]
  by_cases short : gas < 2
  · simp [short, stepExhausted, CallPolicy.observe, CallPolicy.exhausted,
      Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
  · simp only [short, ite_false, Bind.bind, Except.bind]
    exact call_budgeted place policy ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
      (BitVec.ofNat 256 (gas-2)) (gas-2)

/-- Compare resumed state apart from relocation and gas. Source exhaustion
admits any result. A resumed source requires the same observable state. -/
def Refines (before after : CallPolicy.Boundary) : Prop :=
  match before, after with
  | .inl result, _ => result.stop = .outOfGas
  | .inr (oldWorld, old), .inr (newWorld, new) =>
    oldWorld = newWorld ∧
      old = {new with code := old.code, pc := old.pc, gas := old.gas} ∧ old.gas ≤ new.gas
  | .inr _, .inl _ => False

/-- Two decoded calls can be paired without a globally stable child.
The forwarded budgets, the relation on actual child replies and the bound
on the resumed balances are separate obligations. -/
theorem budgeted_pair (place : Placement cfg world live site kind)
    (oldPolicy : BudgetedChild place oldChild) (newPolicy : BudgetedChild place newChild)
    (before after : PhysicalCall kind) (oldRequest newRequest : Word)
    (oldGas newGas : Nat) (oldBudget newBudget : Calls.Budget)
    (oldPaid : place.debit ≤ oldGas) (newPaid : place.debit ≤ newGas)
    (oldForward : Calls.forwardGas cfg.fork (oldGas-place.debit) oldRequest.toNat
      (Calls.hasValue (site.message kind place.outputMemory)) = some oldBudget)
    (newForward : Calls.forwardGas cfg.fork (newGas-place.debit) newRequest.toNat
      (Calls.hasValue (site.message kind place.outputMemory)) = some newBudget)
    (related : CallPolicy.RelatedReplies (oldPolicy.reply oldBudget.supplied)
      (newPolicy.reply newBudget.supplied))
    (remaining : oldGas-place.debit-oldBudget.charged + (oldPolicy.reply oldBudget.supplied).gas ≤
      newGas-place.debit-newBudget.charged + (newPolicy.reply newBudget.supplied).gas) :
    ∃ left right,
      call cfg oldChild world (before.frame live site oldRequest oldGas) = .ok left ∧
      call cfg newChild world (after.frame live site newRequest newGas) = .ok right ∧
      Refines left right := by
  refine ⟨_, _, call_budgeted place oldPolicy before oldRequest oldGas,
    call_budgeted place newPolicy after newRequest newGas, ?_⟩
  have admitted : (decide (live.environment.depth ≥ 1024) ||
      ((site.message kind place.outputMemory).kind == .call ||
        (site.message kind place.outputMemory).kind == .callcode) &&
        (account place.checkpoint live.environment.address).balance.ult
          (site.message kind place.outputMemory).value) = false := by
    cases kind <;> simp [Operands.message, Kind.message, Nat.not_le_of_gt place.depth, BitVec.ult]
  have mapped : (prepared before live site place.outputMemory (oldGas-place.debit)) =
      {prepared after live site place.outputMemory (newGas-place.debit) with
        code := before.image, pc := before.pc+1, gas := oldGas-place.debit} := rfl
  simpa [budgetedOutcome, Nat.not_lt_of_ge oldPaid, Nat.not_lt_of_ge newPaid,
    CallPolicy.budgetedBoundary, CallPolicy.observe, Refines, prepared, admitted, oldForward,
    newForward] using (CallPolicy.resumedFrame_related
      (offset := site.outputOffset.toNat) (size := site.outputSize.toNat) related mapped remaining)

/-- A cheaper prefix may supply more gas. A funded source stays funded.
If both children exhaust, the amount withheld from the child must also
increase monotonically. Crossing from a failed child to a funded child
can change the reply, so that case requires a continuation proof. -/
theorem outcome_refines (place : Placement cfg world live site kind) (before after : PhysicalCall kind)
    (oldRequest newRequest : Word) (oldGas newGas debit : Nat) (reply : MessageOutcome)
    (more : oldGas ≤ newGas)
    (funding : min oldRequest.toNat (cap (oldGas-place.debit)) < debit ↔
      min newRequest.toNat (cap (newGas-place.debit)) < debit)
    (retained : min oldRequest.toNat (cap (oldGas-place.debit)) < debit →
      oldGas-place.debit-min oldRequest.toNat (cap (oldGas-place.debit)) ≤
      newGas-place.debit-min newRequest.toNat (cap (newGas-place.debit))) :
    Refines (outcome place before oldRequest oldGas debit reply)
      (outcome place after newRequest newGas debit reply) := by
  by_cases unpaid : oldGas < place.debit
  · simp [outcome, unpaid, Refines, CallPolicy.exhausted]
  · have admitted : ¬newGas < place.debit := by omega
    by_cases short : min oldRequest.toNat (cap (oldGas-place.debit)) < debit
    · have newShort := funding.mp short
      have gasLeft := retained short
      simp only [cap] at short newShort
      simpa [outcome, unpaid, admitted, Refines, CallPolicy.resume, prepared,
        cap, short, newShort] using gasLeft
    · have funded : ¬min newRequest.toNat (cap (newGas-place.debit)) < debit :=
        fun h => short (funding.mpr h)
      have gasLeft : oldGas-place.debit-debit ≤ newGas-place.debit-debit := by omega
      simp only [cap] at short funded
      simpa [outcome, unpaid, admitted, Refines, CallPolicy.resume, prepared, short, funded]
        using gasLeft

private theorem sampled_supplied (gas fee : Nat) (word : gas < 2^256) :
    min (BitVec.ofNat 256 gas).toNat (cap (gas-fee)) = cap (gas-fee) := by
  rw [BitVec.toNat_ofNat, Nat.mod_eq_of_lt word, Nat.min_eq_right]
  exact Nat.le_trans (Nat.sub_le ..) (Nat.sub_le ..)

/-- When GAS supplies the request, the child receives the full EIP-150
cap. A source that already exhausted at the caller still refines. -/
theorem sampled_refines (place : Placement cfg world live site kind) (before after : PhysicalCut kind)
    (oldGas newGas debit : Nat) (reply : MessageOutcome)
    (more : oldGas ≤ newGas) (word : newGas < 2^256)
    (funding : 2+place.debit ≤ oldGas →
      (cap (oldGas-2-place.debit) < debit ↔ cap (newGas-2-place.debit) < debit)) :
    Refines (if oldGas < 2 then CallPolicy.exhausted world else
      outcome place ⟨before.image,before.pc+1,before.messageOpcode⟩
        (BitVec.ofNat 256 (oldGas-2)) (oldGas-2) debit reply)
      (if newGas < 2 then CallPolicy.exhausted world else
      outcome place ⟨after.image,after.pc+1,after.messageOpcode⟩
        (BitVec.ofNat 256 (newGas-2)) (newGas-2) debit reply) := by
  by_cases gasShort : oldGas < 2
  · simp [gasShort, CallPolicy.exhausted, Refines]
  have newNotShort : ¬newGas < 2 := by omega
  simp only [gasShort, newNotShort, ite_false]
  by_cases callerShort : oldGas-2 < place.debit
  · simp [outcome, callerShort, CallPolicy.exhausted, Refines]
  refine outcome_refines place ⟨before.image,before.pc+1,before.messageOpcode⟩
    ⟨after.image,after.pc+1,after.messageOpcode⟩ _ _ _ _ debit reply (by omega) ?_ ?_
  · rw [sampled_supplied _ _ (by omega), sampled_supplied _ _ (by omega)]
    exact funding (by omega)
  · rw [sampled_supplied _ _ (by omega), sampled_supplied _ _ (by omega)]
    intro _
    simp only [cap]
    omega

/-- A zero-debit child returns the same result for arbitrary request
words, including the non-adjacent GAS sample at the callback. -/
theorem zero_debit_refines (place : Placement cfg world live site kind)
    (before after : PhysicalCall kind) (oldRequest newRequest : Word)
    (oldGas newGas : Nat) (reply : MessageOutcome) (more : oldGas ≤ newGas) :
    Refines (outcome place before oldRequest oldGas 0 reply)
      (outcome place after newRequest newGas 0 reply) := by
  exact outcome_refines place before after oldRequest newRequest oldGas newGas 0 reply
    more (by simp) (by simp)

/-- A mixed funding pair with a successful paid reply is distinguishable
even if its child policy is stable. A parent may still refine after it
consumes the different call results. -/
theorem different_funding (place : Placement cfg world live site kind) (before after : PhysicalCall kind)
    (oldRequest newRequest : Word) (oldGas newGas debit : Nat) (reply : MessageOutcome)
    (oldAdmitted : place.debit ≤ oldGas) (newAdmitted : place.debit ≤ newGas)
    (oldShort : min oldRequest.toNat (cap (oldGas-place.debit)) < debit)
    (newPaid : debit ≤ min newRequest.toNat (cap (newGas-place.debit)))
    (succeeded : reply.value ≠ 0) :
    ¬Refines (outcome place before oldRequest oldGas debit reply)
      (outcome place after newRequest newGas debit reply) := by
  have oldShort' := oldShort
  have newLong := Nat.not_lt.mpr newPaid
  simp only [cap] at oldShort' newLong
  simp only [outcome, Nat.not_lt.mpr oldAdmitted, Nat.not_lt.mpr newAdmitted, ite_false,
    CallPolicy.resume, prepared, oldShort', newLong, ite_true, Refines]
  intro ⟨_, frames, _⟩
  have stack := congrArg Frame.stack frames
  exact succeeded (List.cons.inj stack).1.symm

end SolarTV.EVM.CallBudgetProfile
