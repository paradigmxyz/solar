import SolarTV.EVMIR.State.CallRefinement

/-! A budget-dependent child contract for zero-value calls. Above the stated
debit the child has a stable reply and returns the unused gas. Below it the
child exhausts its forwarded budget and the caller gets the EVM failure flag.
The caller's own admission and memory costs are separate. -/

namespace SolarTV.EVM.State.CallPolicy
open EvmRules SolarTV.Execution

abbrev Boundary := Result ⊕ (Journal × Frame)

def observe : Result ⊕ (Nat × Journal × Frame) → Boundary
  | .inl result => .inl {result with work := 0}
  | .inr (_, world, frame) => .inr (world, frame)

def exhausted (world : Journal) : Boundary :=
  .inl ⟨.outOfGas,[],world,0,0⟩

/-- A policy is certified for a particular call, with symbolic message data
allowed. Interpreter work is kept in the witness and excluded from the
boundary observation. -/
structure Stable (execute : ChildExecutor) (cfg : Config) (checkpoint : Journal)
    (parent : World.Environment) (message : Calls.Message) (code : ExecutionCode) where
  debit : Nat
  reply : MessageOutcome
  paid : ∀ supplied, debit ≤ supplied → ∃ work,
    executeCall execute cfg checkpoint parent message code supplied =
      .ok {reply with gas := supplied-debit, work}
  unpaid : ∀ supplied, supplied < debit → ∃ work,
    executeCall execute cfg checkpoint parent message code supplied = .ok ⟨0,[],checkpoint,0,work⟩

/-- The two observable outcomes at a paid parent boundary. A short child
budget produces a resumable CALL failure. A short parent budget is handled
before this point, by the instruction's gas check. -/
def resume (checkpoint : Journal) (parent : Frame) (requested offset size debit : Nat)
    (reply : MessageOutcome) : Boundary :=
  let supplied := min requested (parent.gas-parent.gas/64)
  if supplied < debit then
    .inr (checkpoint,{parent with
      stack := 0 :: parent.stack
      returnData := []
      gas := parent.gas-supplied})
  else
    .inr (reply.world,{parent with
      stack := reply.value :: parent.stack
      returnData := reply.data
      memory := writeBytes parent.memory offset (reply.data.take size)
      gas := parent.gas-debit})

theorem advance_stable (cfg : Config) (execute : ChildExecutor) (message : Calls.Message)
    (offset size requested : Nat) (code : ExecutionCode) (world : Journal) (parent : Frame)
    (fork : cfg.fork = .cancun) (noValue : Calls.hasValue message = false)
    (admitted : (decide (parent.environment.depth ≥ 1024) ||
      ((message.kind == .call || message.kind == .callcode) &&
       (account world parent.environment.address).balance.ult message.value)) = false)
    (policy : Stable execute cfg (warmAddress world message.destination) parent.environment message code) :
    (advance cfg execute (.call message offset size requested code world parent)).map observe =
      .ok (resume (warmAddress world message.destination) parent requested offset size
        policy.debit policy.reply) := by
  let supplied := min requested (parent.gas-parent.gas/64)
  have forward : Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message) =
      some ⟨supplied,supplied⟩ := by
    simp [Calls.forwardGas, fork, Fork.atLeast, Fork.ordinal, noValue, supplied]
  have bounded : supplied ≤ parent.gas := Nat.le_trans (Nat.min_le_right ..) (Nat.sub_le ..)
  by_cases short : supplied < policy.debit
  · obtain ⟨work, child⟩ := policy.unpaid supplied short
    have noWrite : writeBytes parent.memory offset [] = parent.memory :=
      writeBytes_existing _ _ _ (readBytes_zero _ _)
    simp [advance, admitted, forward, child, observe, resume, supplied, short, noWrite,
      Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]
  · obtain ⟨work, child⟩ := policy.paid supplied (by omega)
    have debitEq : parent.gas-supplied+(supplied-policy.debit) = parent.gas-policy.debit := by
      omega
    simp [advance, admitted, forward, child, observe, resume, supplied, short, debitEq,
      Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map]

/-- Cancun recovery is priced independently of its input. The returned
bytes are the actual precompile result, including empty invalid recovery. -/
def recovery (execute : ChildExecutor) (cfg : Config) (checkpoint : Journal)
    (parent : World.Environment) (input : List Byte)
    (fork : cfg.fork = .cancun) (known : cfg.unknownCode = none) (depth : parent.depth < 1024) :
    Stable execute cfg checkpoint parent ⟨.staticcall,1,0,input⟩ ⟨1,[],false⟩ where
  debit := 3000
  reply := ⟨1,Precompiles.Signatures.recover input,checkpoint,0,0⟩
  paid supplied paid := by
    refine ⟨0, ?_⟩
    simp [executeCall, Precompiles.execute, Precompiles.price, Precompiles.compute,
      fork, known, Nat.not_le_of_gt depth, Nat.not_lt_of_ge paid, precompile,
      Fork.atLeast, Fork.ordinal, Bind.bind, Except.bind, Pure.pure, Except.pure]
  unpaid supplied short := by
    refine ⟨0, ?_⟩
    simp [executeCall, Precompiles.execute, Precompiles.price, fork, known,
      Nat.not_le_of_gt depth, short, precompile, Fork.atLeast, Fork.ordinal,
      Bind.bind, Except.bind, Pure.pure, Except.pure]

theorem token_exhausted (cfg : Config) (checkpoint : Journal) (parent : World.Environment)
    (destination : Address) (input : List Byte) (fuel supplied : Nat)
    (known : cfg.unknownCode = none) (depth : parent.depth < 1024)
    (ordinary : precompile cfg.fork destination = false)
    (push : available cfg 0x60 = ⟨true,3,0,0,1⟩)
    (zero : available cfg 0x5f = ⟨true,2,0,0,1⟩)
    (store : available cfg 0x52 = ⟨true,3,0,2,0⟩)
    (returnOp : available cfg 0xf3 = ⟨true,0,0,2,0⟩) (short : supplied < 16) :
    ∃ work, work ≤ 5 ∧
      executeCall (run (fuel+6) cfg) cfg checkpoint parent ⟨.call,destination,0,input⟩
        ⟨destination,CallRefinement.returnTrueCode,false⟩ supplied =
        .ok ⟨0,[],checkpoint,0,work⟩ := by
  obtain ⟨result, executed, failed, work⟩ :=
    CallRefinement.returnTrueUnpaid cfg checkpoint
      {(Calls.childEnvironment parent ⟨.call,destination,0,input⟩) with codeAddress := destination}
      fuel supplied push zero store returnOp short
  refine ⟨result.work, work, ?_⟩
  simp [executeCall, known, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
    transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
  erw [executed]
  simp [failed]

/-- Both transfer sites admit this exact token implementation. It has no
state effects, accepts every input and needs 16 units of forwarded gas. -/
def token (cfg : Config) (checkpoint : Journal) (parent : World.Environment)
    (destination : Address) (input : List Byte) (fuel : Nat)
    (known : cfg.unknownCode = none) (depth : parent.depth < 1024)
    (ordinary : precompile cfg.fork destination = false)
    (push : available cfg 0x60 = ⟨true,3,0,0,1⟩)
    (zero : available cfg 0x5f = ⟨true,2,0,0,1⟩)
    (store : available cfg 0x52 = ⟨true,3,0,2,0⟩)
    (returnOp : available cfg 0xf3 = ⟨true,0,0,2,0⟩) :
    Stable (run (fuel+6) cfg) cfg checkpoint parent ⟨.call,destination,0,input⟩
      ⟨destination,CallRefinement.returnTrueCode,false⟩ where
  debit := 16
  reply := ⟨1,wordBytes 1,checkpoint,0,6⟩
  paid supplied paid := by
    refine ⟨6, ?_⟩
    simp [executeCall, known, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
      transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
    have executed := CallRefinement.returnTrueRun cfg checkpoint
      {(Calls.childEnvironment parent ⟨.call,destination,0,input⟩) with codeAddress := destination}
      fuel supplied push zero store returnOp paid
    erw [executed]
    rfl
  unpaid supplied short := by
    obtain ⟨work,_,reply⟩ :=
      token_exhausted cfg checkpoint parent destination input fuel supplied
        known depth ordinary push zero store returnOp short
    exact ⟨work,reply⟩

/-- The admitted borrower executes STOP and can succeed even at zero
forwarded gas. Its callback input is unrestricted. -/
def borrower (cfg : Config) (checkpoint : Journal) (parent : World.Environment)
    (destination : Address) (input : List Byte) (fuel : Nat)
    (known : cfg.unknownCode = none) (depth : parent.depth < 1024)
    (ordinary : precompile cfg.fork destination = false)
    (stop : available cfg 0 = ⟨true,0,0,0,0⟩) :
    Stable (run (fuel+1) cfg) cfg checkpoint parent ⟨.call,destination,0,input⟩
      ⟨destination,[0],false⟩ where
  debit := 0
  reply := ⟨1,[],checkpoint,0,1⟩
  paid supplied _ := by
    refine ⟨1, ?_⟩
    simp [executeCall, known, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
      transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
    have executed := CallRefinement.stopRun cfg checkpoint
      {(Calls.childEnvironment parent ⟨.call,destination,0,input⟩) with codeAddress := destination}
      fuel supplied stop
    erw [executed]
    rfl
  unpaid _ short := by omega

theorem revertingBorrowerPaid (cfg : Config) (checkpoint : Journal) (parent : World.Environment)
    (destination : Address) (input : List Byte) (fuel supplied : Nat)
    (known : cfg.unknownCode = none) (depth : parent.depth < 1024)
    (ordinary : precompile cfg.fork destination = false)
    (zero : available cfg 0x5f = ⟨true,2,0,0,1⟩)
    (revertOp : available cfg 0xfd = ⟨true,0,0,2,0⟩) (paid : 4 ≤ supplied) :
    executeCall (run (fuel+3) cfg) cfg checkpoint parent ⟨.call,destination,0,input⟩
      ⟨destination,CallRefinement.emptyRevertCode,false⟩ supplied =
      .ok ⟨0,[],checkpoint,supplied-4,3⟩ := by
  simp [executeCall, known, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
    transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
  have executed := CallRefinement.emptyRevertRun cfg checkpoint
    {(Calls.childEnvironment parent ⟨.call,destination,0,input⟩) with codeAddress := destination}
    fuel supplied zero revertOp paid
  erw [executed]
  rfl

theorem revertingBorrowerUnpaid (cfg : Config) (checkpoint : Journal) (parent : World.Environment)
    (destination : Address) (input : List Byte) (fuel supplied : Nat)
    (known : cfg.unknownCode = none) (depth : parent.depth < 1024)
    (ordinary : precompile cfg.fork destination = false)
    (zero : available cfg 0x5f = ⟨true,2,0,0,1⟩)
    (revertOp : available cfg 0xfd = ⟨true,0,0,2,0⟩) (short : supplied < 4) :
    ∃ work, work ≤ 2 ∧
      executeCall (run (fuel+3) cfg) cfg checkpoint parent ⟨.call,destination,0,input⟩
        ⟨destination,CallRefinement.emptyRevertCode,false⟩ supplied =
        .ok ⟨0,[],checkpoint,0,work⟩ := by
  obtain ⟨result, executed, failed, work⟩ := CallRefinement.emptyRevertUnpaid cfg checkpoint
    {(Calls.childEnvironment parent ⟨.call,destination,0,input⟩) with codeAddress := destination}
    fuel supplied zero revertOp short
  refine ⟨result.work, work, ?_⟩
  simp [executeCall, known, Nat.not_le_of_gt depth, ordinary, BitVec.ult,
    transfer, Bind.bind, Except.bind, Pure.pure, Except.pure]
  erw [executed]
  simp [failed]

/-- A reply indexed by the actual child budget. Input, value, code, caller
context and checkpoint are fixed by the message boundary. Effects and unused
gas may depend on the budget. The certificate checks the actual child
interpreter and retains its work for resuming the parent. -/
structure Budgeted (execute : ChildExecutor) (cfg : Config) (checkpoint : Journal)
    (parent : World.Environment) (message : Calls.Message) (code : ExecutionCode) where
  reply : Nat → MessageOutcome
  checked : ∀ supplied,
    executeCall execute cfg checkpoint parent message code supplied = .ok (reply supplied)

/-- Read the certified outcome, keeping the interpreter's actual work. -/
def Budgeted.ofRuns {execute : ChildExecutor} {cfg : Config} {checkpoint : Journal}
    {parent : World.Environment} {message : Calls.Message} {code : ExecutionCode}
    (runs : ∀ supplied, ∃ result, executeCall execute cfg checkpoint parent message code supplied =
      .ok result) : Budgeted execute cfg checkpoint parent message code where
  reply supplied := (executeCall execute cfg checkpoint parent message code supplied).toOption.getD
    ⟨0, [], checkpoint, 0, 0⟩
  checked supplied := by
    obtain ⟨result, ran⟩ := runs supplied
    simp [ran, Except.toOption]

def Stable.toBudgeted {execute : ChildExecutor} {cfg : Config} {checkpoint : Journal}
    {parent : World.Environment} {message : Calls.Message} {code : ExecutionCode}
    (policy : Stable execute cfg checkpoint parent message code) :
    Budgeted execute cfg checkpoint parent message code :=
  Budgeted.ofRuns fun supplied => by
    by_cases short : supplied < policy.debit
    · obtain ⟨_, ran⟩ := policy.unpaid supplied short
      exact ⟨_, ran⟩
    · obtain ⟨_, ran⟩ := policy.paid supplied (Nat.le_of_not_gt short)
      exact ⟨_, ran⟩

def resumedFrame (parent : Frame) (offset size : Nat) (budget : Calls.Budget)
    (reply : MessageOutcome) : Frame :=
  {parent with
    stack := reply.value :: parent.stack
    memory := writeBytes parent.memory offset (reply.data.take size)
    returnData := reply.data
    gas := parent.gas - budget.charged + reply.gas}

/-- The request is capped only after the caller's boundary charges. Value
calls can supply a stipend in addition to the charged amount. A rejected
call restores the unused stipend as specified by the interpreter. -/
def budgetedBoundary (cfg : Config) (message : Calls.Message) (offset size requested : Nat)
    (world : Journal) (parent : Frame) (reply : Nat → MessageOutcome) :
    Result ⊕ (Nat × Journal × Frame) :=
  let checkpoint := warmAddress world message.destination
  if parent.environment.depth ≥ 1024 ||
      ((message.kind == .call || message.kind == .callcode) &&
        (account world parent.environment.address).balance.ult message.value) then
    .inr (0, checkpoint, {parent with
      stack := 0 :: parent.stack
      returnData := []
      gas := parent.gas + if Calls.hasValue message then 2300 else 0})
  else
    match Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message) with
    | none => .inl ⟨.outOfGas, [], checkpoint, 0, 0⟩
    | some budget =>
      let result := reply budget.supplied
      .inr (result.work, result.world, resumedFrame parent offset size budget result)

theorem advance_budgeted (cfg : Config) (execute : ChildExecutor) (message : Calls.Message)
    (offset size requested : Nat) (code : ExecutionCode) (world : Journal) (parent : Frame)
    (policy : Budgeted execute cfg (warmAddress world message.destination)
      parent.environment message code) :
    advance cfg execute (.call message offset size requested code world parent) =
      .ok (budgetedBoundary cfg message offset size requested world parent policy.reply) := by
  simp only [advance, budgetedBoundary]
  split
  · rfl
  · cases Calls.forwardGas cfg.fork parent.gas requested (Calls.hasValue message) <;>
      simp [policy.checked, resumedFrame, Bind.bind, Except.bind, Pure.pure, Except.pure]

/-- A local witness can relate just the two reached budgets. In particular a
child that reads GAS need only agree on the returned flag, bytes and journal
at these budgets. The caller must separately bound its remaining gas. -/
structure RelatedReplies (before after : MessageOutcome) : Prop where
  value : before.value = after.value
  data : before.data = after.data
  world : before.world = after.world

theorem resumedFrame_related {old new : Frame} {offset size : Nat}
    {oldBudget newBudget : Calls.Budget} {before after : MessageOutcome}
    (related : RelatedReplies before after)
    (mapped : old = {new with code := old.code, pc := old.pc, gas := old.gas})
    (remaining : old.gas - oldBudget.charged + before.gas ≤
      new.gas - newBudget.charged + after.gas) :
    let left := resumedFrame old offset size oldBudget before
    let right := resumedFrame new offset size newBudget after
    before.world = after.world ∧
      left = {right with code := left.code, pc := left.pc, gas := left.gas} ∧
      left.gas ≤ right.gas := by
  refine ⟨related.world, ?_, remaining⟩
  rw [mapped]
  simp [resumedFrame, related.value, related.data]

end SolarTV.EVM.State.CallPolicy
