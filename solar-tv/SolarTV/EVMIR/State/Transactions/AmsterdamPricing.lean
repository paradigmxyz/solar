import SolarTV.EVMIR.State.Interpreter
import SolarTV.EVMIR.State.Transactions.NestedReservoir

/-! Account, call and creation tariffs of the pinned Amsterdam revision.
The tariff source is `evm2` 9b03744, `version/mod.rs` and
`interpreter/instructions/system.rs`. The pools meet at a state debit or refill. -/

namespace SolarTV.EVM.State.Amsterdam
open EvmRules SolarTV.Execution
open EVM.Transaction.Reservoir (Meter FrameMeter Exit)

def stateByteGas : Nat := 1530
def accountStateGas : Nat := 120 * stateByteGas
def warmAccessGas : Nat := 100
def coldAccessGas : Nat := 3000
def accountWriteGas : Nat := 9000
def callStipend : Nat := 2300

def accessPrice (world : Journal) (address : Address) : Nat :=
  if world.warmAddresses.contains address then warmAccessGas else coldAccessGas

def accountPrice (world : Journal) (address : Address) (opcode : Nat) : Nat :=
  accessPrice world address + if opcode = 0x3b || opcode = 0x3c then warmAccessGas else 0

def resolveCode (world : Journal) (address : Address) : ExecutionCode × Nat × Journal :=
  let (code,_,entered) := executionCode .amsterdam world address
  let resolution := if code.delegated then accessPrice (warmAddress world address) code.address else 0
  (code,resolution,entered)

def callPrice (world : Journal) (message : Calls.Message) (resolution : Nat) : Nat :=
  accessPrice world message.destination + resolution +
    if Calls.hasValue message then accountWriteGas + callStipend else 0

def callReservation (world : Journal) (message : Calls.Message) : Nat :=
  if message.kind == .call && message.value != 0 && dead world message.destination then
    accountStateGas else 0

def creationPrice (size : Nat) (create2 : Bool) : Nat :=
  accountWriteGas + coldAccessGas + (2 + if create2 then 6 else 0) * ((size+31)/32)

def maxCodeSize : Nat := 65536
def maxInitcodeSize : Nat := 2 * maxCodeSize

def deposit (meter : Meter) (size : Nat) : Option Meter := do
  let paid ← meter.spendExecution (6 * ((size+31)/32))
  paid.spendState (stateByteGas * size)

def logTransfer (world : Journal) (source destination : Address) (value : Word) : Journal :=
  if source = destination || value == 0 then world else
  let topic : Word := 0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef
  let event : World.Log := ⟨0xfffffffffffffffffffffffffffffffffffffffe,
    [topic,source.setWidth 256,destination.setWidth 256],wordBytes value⟩
  {world with logs := world.logs ++ [event]}

/-- EIP-161 clears a touched dead recipient at transaction end. The finite
journal can erase it at the value boundary: it has no executable code and
reads the same as an absent account. Frame rollback restores the checkpoint. -/
def transferValue (world : Journal) (source destination : Address) (value : Word) :
    Option Journal := do
  if value = 0 then
    return if dead world destination then
      {world with accounts := world.accounts.filter (·.address != destination)} else world
  let sender := account world source
  if sender.balance.ult value then none
  else if source = destination then some world
  else
    let recipient := account world destination
    let debit := putAccount world {sender with balance := sender.balance-value}
    let amount := min (2^256-1) (recipient.balance.toNat+value.toNat)
    let paid := putAccount debit {recipient with balance := BitVec.ofNat 256 amount}
    some (logTransfer paid source destination value)

def destruct (world : Journal) (owner beneficiary : Address) : Journal :=
  let original := account world owner
  let accessed := warmAddress world beneficiary
  let transferred := if owner = beneficiary then accessed
    else (transferValue accessed owner beneficiary original.balance).getD accessed
  if original.created then
    putAccount transferred {(account transferred owner) with destroyed := true}
  else transferred

/-- EIP-8246 keeps funds a destroyed account still holds. Internal lifetime
flags and transient slots never carry into the next transaction. -/
def finalize (world : Journal) : Journal :=
  let accounts := world.accounts.filterMap fun account =>
    if !account.destroyed then some {account with transient := [],created := false}
    else if account.balance = 0 then none
    else some {address := account.address,balance := account.balance}
  {world with accounts}

def exitKind : Stop → Exit
  | .success => .success
  | .reverted => .revert
  | .exception | .outOfGas => .halt

structure Split where
  parent : Meter
  child : Meter
  reservation : Nat
  deriving DecidableEq

/-- Pay the upfront state charge before applying the execution-only EIP-150
cap. The child starts with the shared reservoir and a fresh signed ledger. -/
def splitGas (meter : Meter) (reserved requested stipend : Nat) : Option Split := do
  let charged ← meter.spendState reserved
  let forwarded := min requested (charged.execution - charged.execution / 64)
  let parent ← charged.spendExecution forwarded
  return ⟨parent,⟨forwarded+stipend,parent.reservoir,0,0⟩,reserved⟩

def Split.finish (boundary : Split) (child : Meter) (exit : Exit) : Meter :=
  let result := (FrameMeter.mk boundary.parent 0).merge ⟨child,0⟩ exit
  if exit = .success then result.meter else result.meter.refill boundary.reservation

/-- On both CALL and CREATE, any execution spill from the reservation is
deducted before computing the cap. The remaining reservoir is inherited
separately and never contributes to forwarded execution gas. -/
theorem split_exact (meter : Meter) (reserved requested stipend : Nat) :
    splitGas meter reserved requested stipend =
      if meter.available < reserved then none else
        let spill := reserved - meter.reservoir
        let execution := meter.execution - spill
        let forwarded := min requested (execution - execution / 64)
        let reservoir := meter.reservoir - reserved
        some ⟨⟨execution-forwarded,reservoir,meter.stateSpent+reserved,meter.stateSpilled+spill⟩,
          ⟨forwarded+stipend,reservoir,0,0⟩,reserved⟩ := by
  have affordable (execution : Nat) :
      min requested (execution - execution / 64) ≤ execution :=
    Nat.le_trans (Nat.min_le_right ..) (Nat.sub_le ..)
  by_cases short : meter.available < reserved <;>
    simp [splitGas, Meter.spendState, Meter.spendExecution, short, Nat.not_lt.mpr (affordable _)]

/-- An emitted request reaching the post-reservation cap agrees with
an implicit MIR request for all of the caller's execution gas. -/
theorem split_saturated (meter : Meter) (reserved requested stipend : Nat)
    (covers : let execution := meter.execution - (reserved - meter.reservoir)
      execution - execution / 64 ≤ requested) :
    splitGas meter reserved requested stipend = splitGas meter reserved meter.execution stipend := by
  simp only [split_exact]
  split
  · rfl
  · have sufficient : let execution := meter.execution - (reserved - meter.reservoir)
        execution - execution / 64 ≤ meter.execution := by
      dsimp
      omega
    rw [Nat.min_eq_right covers, Nat.min_eq_right sufficient]

theorem finish_success_state (boundary : Split) (child : Meter) :
    (boundary.finish child .success).stateSpent = boundary.parent.stateSpent + child.stateSpent :=
  rfl

theorem split_checkpoint (meter : Meter) (reserved requested stipend : Nat) (split : Split)
    (entered : splitGas meter reserved requested stipend = some split) :
    split.parent.checkpoint = meter.checkpoint ∧ split.child.checkpoint = split.parent.reservoir := by
  cases paid : meter.spendState reserved with
  | none => simp [splitGas,paid] at entered
  | some charged =>
    cases debit : charged.spendExecution (min requested (charged.execution - charged.execution / 64)) with
    | none => simp [splitGas,paid,debit] at entered
    | some parent =>
      simp [splitGas,paid,debit] at entered
      subst split
      exact ⟨(EVM.Transaction.Reservoir.execution_spend_checkpoint _ _ _ debit).trans
        (EVM.Transaction.Reservoir.state_spend_checkpoint _ _ _ paid), by simp [Meter.checkpoint]⟩

theorem finish_checkpoint (boundary : Split) (child : Meter) (exit : Exit)
    (valid : child.checkpoint = boundary.parent.reservoir) :
    (boundary.finish child exit).checkpoint = boundary.parent.checkpoint := by
  have merged := EVM.Transaction.Reservoir.merged_checkpoint
    ⟨boundary.parent,0⟩ ⟨child,0⟩ exit valid
  unfold Split.finish
  split
  · exact merged
  · exact (EVM.Transaction.Reservoir.state_refill_checkpoint _ _).trans merged

theorem finish_revert (boundary : Split) (child : Meter)
    (valid : child.checkpoint = boundary.parent.reservoir) :
    boundary.finish child .revert =
      ({boundary.parent with execution := boundary.parent.execution + child.execution + child.stateSpilled}
        : Meter).repaySpill.refill boundary.reservation := by
  have merged := EVM.Transaction.Reservoir.reverted_merge
    ⟨boundary.parent,0⟩ ⟨child,0⟩ valid
  simp only [Split.finish, show Exit.revert ≠ Exit.success by decide, ite_false, merged]

theorem finish_halt (boundary : Split) (child : Meter)
    (valid : child.checkpoint = boundary.parent.reservoir) :
    boundary.finish child .halt = boundary.parent.repaySpill.refill boundary.reservation := by
  have merged := EVM.Transaction.Reservoir.halted_merge ⟨boundary.parent,0⟩ ⟨child,0⟩ valid
  simp only [Split.finish, show Exit.halt ≠ Exit.success by decide, ite_false, merged]

theorem deposit_checkpoint (before after : Meter) (size : Nat)
    (spent : deposit before size = some after) : after.checkpoint = before.checkpoint := by
  cases debit : before.spendExecution (6 * ((size+31)/32)) with
  | none => simp [deposit,debit] at spent
  | some paid =>
    have state : paid.spendState (stateByteGas * size) = some after := by
      simpa [deposit,debit] using spent
    exact (EVM.Transaction.Reservoir.state_spend_checkpoint _ _ _ state).trans
      (EVM.Transaction.Reservoir.execution_spend_checkpoint _ _ _ debit)

end SolarTV.EVM.State.Amsterdam
