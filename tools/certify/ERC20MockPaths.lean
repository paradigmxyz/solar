import SolidCore.Refinement.Generic.StageFrom
import SolidCore.Refinement.Solar.AssembleCtxGasFrom

/-!
# ERC20Mock execution observations

A step uses the deployed Solidity contract and the exact runtime bytecode. Feed the
full nonzero storage from each expected observation into the next step. The two
executions have to establish each expected observation independently.
-/

namespace SolarTV.ERC20MockPaths

open SolidCore.Refinement
open SolidCore.Solidity
open EthLib.Base EthLib.Execution EthLib.Execution.Evm EthLib.Execution.State

abbrev SlotValues := List (Nat × Nat)

structure Observation where
  success : Bool
  output : List Nat
  logs : List (List Nat × List Nat)
  storage : SlotValues
  deriving Repr

structure Step where
  caller : Nat
  calldata : List Nat
  expected : Observation

def bytes (data : List Nat) : ByteArray :=
  ⟨(data.map UInt8.ofNat).toArray⟩

def call (initial : SlotValues) (step : Step) : SolarTV.Call :=
  ⟨bytes step.calldata, 0, initial⟩

/-- Keep the last write for each slot, omit zero words, and order by slot. -/
def normalize (storage : SlotValues) : SlotValues :=
  let map := storage.foldl (fun (m : Std.ExtTreeMap Nat Nat) (k, v) => m.insert k v) ∅
  map.toList.filter (fun (_, v) => v != 0)

def source (contract : TypeCheck.CheckedContract) (initial : SlotValues) (step : Step) :
    Option Observation := do
  let input := call initial step
  let result ← Source.resultFrom? step.caller 4096 contract input
  let obs := Source.observe input result
  let storage := if obs.success then result.state.storage.toList else initial
  return ⟨obs.success, obs.output, obs.logs, normalize storage⟩

/-- Enumerate all candidate slots from the transaction, block and base storage.
`getStorage` applies the precedence of the writes and respects storage clears. -/
def storageAfter (state : TransactionState) : SlotValues :=
  let addr := Target.address selfAddress
  let keys (m : StorageMap) := (m[addr]?.getD ∅).toList.map Prod.fst
  let slots := keys state.storageWrites ++ keys state.parent.storageWrites ++
    keys state.parent.preState.storage
  normalize (slots.map (fun slot => (bytesToNat slot.toList, (state.getStorage addr slot).toNat)))

abbrev Frame := Evm .fusaka Nat

def observeFrame (initial : SlotValues) (evm : Frame) : Observation :=
  let success := evm.error.isNone
  let logs := if success then evm.substate.logs.toList.map fun log =>
    (log.topics.map fun topic => bytesToNat topic.toList, log.data.toList.map UInt8.toNat)
    else []
  let storage := if success then storageAfter evm.state else normalize initial
  ⟨success, evm.output.toList.map UInt8.toNat, logs, storage⟩

def target (code : ByteArray) (initial : SlotValues) (path : Step) : Option Observation :=
  let input := call initial path
  let msg := Target.messageFromWith path.caller gasLimit code input
  let pre := Target.preStateFrom path.caller code input
  match processMessage (Meter := Nat) .fusaka msg pre Substate.empty with
  | .error _ => none
  | .ok ⟨evm, _⟩ => some (observeFrame initial evm)

/-- The next scan position after a bounded number of opcodes. -/
def scanPc (code : ByteArray) : Nat → Nat → Nat
  | 0, pc => pc
  | n + 1, pc =>
    if pc < code.size then scanPc code n (nextOpcode code pc) else pc

theorem mark_done {code : ByteArray} {pc : Nat} (past : ¬pc < code.size)
    (fuel : Nat) (flags : Vector Bool code.size) :
    markJumpDestsFrom code fuel pc flags = flags := by
  cases fuel <;> simp [markJumpDestsFrom, past]

/-- Split the actual destination scan without changing its flags. -/
theorem mark_chunk (code : ByteArray) (chunk rest pc : Nat) (flags : Vector Bool code.size) :
    markJumpDestsFrom code (chunk + rest) pc flags =
      markJumpDestsFrom code rest (scanPc code chunk pc)
        (markJumpDestsFrom code chunk pc flags) := by
  induction chunk generalizing pc flags with
  | zero => simp [scanPc, markJumpDestsFrom]
  | succ chunk ih =>
    rw [Nat.succ_add]
    by_cases h : pc < code.size
    · simp only [markJumpDestsFrom, scanPc, h, ite_true, dite_true]
      exact ih _ _
    · simp only [markJumpDestsFrom, scanPc, h, ite_false, dite_false]
      exact (mark_done h rest flags).symm

/-- A bounded run of the same instruction semantics. The paths use no child call
or creation. If one occurs, the bounded run refuses it. -/
def advance : Nat → Frame → Option Frame
  | 0, frame => some frame
  | n + 1, frame =>
    if frame.running then
      match step .fusaka frame with
      | .ok (.next after) => advance n after
      | _ => none
    else some frame

theorem runFrame_of_advance {fuel bound : Nat} {runChild : MessageRunner .fusaka Nat bound}
    {frame final : Frame} (held : GasMeter.gasHeld frame.gas ≤ bound)
    (ran : advance fuel frame = some final) (stopped : final.running = false) :
    runFrame (step .fusaka) (step_decreases .fusaka) bound runChild frame held = .ok final := by
  induction fuel generalizing frame with
  | zero =>
    have eq : frame = final := Option.some.inj ran
    subst frame
    rw [runFrame.eq_def]
    simp only [stopped, Bool.false_eq_true, dite_false]
  | succ fuel ih =>
    by_cases running : frame.running = true
    · cases result : step .fusaka frame with
      | error error => simp [advance, running, result] at ran
      | ok next =>
        cases next with
        | next after =>
          simp only [advance, running, ite_true, result] at ran
          rw [runFrame.eq_def]
          simp only [running, dite_true]
          split <;> rename_i h <;> rw [result] at h <;> cases h
          exact ih _ ran
        | child => simp [advance, running, result] at ran
    · simp [advance, running] at ran
      subst frame
      rw [runFrame.eq_def]
      simp only [stopped, Bool.false_eq_true, dite_false]

/-- A reducible evaluator for the observed no-child paths. The final running
flag is checked before applying the message-call rollback. -/
def boundedTarget (fuel : Nat) (code : ByteArray) (initial : SlotValues) (path : Step) :
    Option Observation := do
  let input := call initial path
  let msg := Target.messageFromWith path.caller gasLimit code input
  let pre := Target.preStateFrom path.caller code input
  let frame : Frame := startFrame msg pre Substate.empty (GasMeter.start msg.gas msg.reservoir)
  let final ← advance fuel frame
  if final.running then none else some (observeFrame initial (rollbackOnError pre final))

theorem target_of_bounded {fuel : Nat} {code : ByteArray} {initial : SlotValues}
    {path : Step} {expected : Observation}
    (ran : boundedTarget fuel code initial path = some expected) :
    target code initial path = some expected := by
  let input := call initial path
  let msg := Target.messageFromWith path.caller gasLimit code input
  let pre := Target.preStateFrom path.caller code input
  let frame : Frame := startFrame msg pre Substate.empty (GasMeter.start msg.gas msg.reservoir)
  change (advance fuel frame >>= fun final =>
    if final.running then none else some (observeFrame initial (rollbackOnError pre final))) =
    some expected at ran
  cases ha : advance fuel frame with
  | none => simp [ha] at ran
  | some final =>
    cases stopped : final.running with
    | true => simp [ha, stopped] at ran
    | false =>
      rw [ha] at ran
      change (if final.running then none else
        some (observeFrame initial (rollbackOnError pre final))) = some expected at ran
      have observation : observeFrame initial (rollbackOnError pre final) = expected := by
        simpa only [stopped, Bool.false_eq_true, ite_false, Option.some.injEq] using ran
      change (match processMessage (Meter := Nat) .fusaka msg pre Substate.empty with
        | .error _ => none
        | .ok ⟨evm, _⟩ => some (observeFrame initial evm)) = some expected
      rw [processMessage.eq_def]
      have noTransfer : ¬(msg.shouldTransferValue = true ∧ msg.value ≠ 0) :=
        fun h => h.2 rfl
      have initialState : startState .fusaka msg pre = pre := rfl
      have noPrecompile : precompileAddress .fusaka msg = none :=
        SolidCore.Refinement.Solar.Assemble.precompileAddress_messageFromWith _ _ _ _
      simp only [initialState, noTransfer, ite_false, bind, Except.bind, pure,
        Except.pure, noPrecompile]
      have run_eq (runChild : MessageRunner .fusaka Nat msg.gas)
          (held : GasMeter.gasHeld frame.gas ≤ msg.gas) :
          runFrame (step .fusaka) (step_decreases .fusaka) msg.gas runChild frame held =
            .ok final := runFrame_of_advance held ha stopped
      split <;> rename_i hrolled
      all_goals
        simp only [Except.map] at hrolled
        split at hrolled <;> rename_i hresult
        all_goals
          split at hresult <;> rename_i hframe
          all_goals
            try simp only [noTransfer, ite_false] at hframe
            rw [run_eq] at hframe
            cases hframe <;> cases hresult <;> cases hrolled <;>
              exact congrArg some observation

/-- The bounded run with a checked destination table supplied up front. -/
def boundedTargetWithFlags (fuel : Nat) (code : ByteArray) (flags : Array Bool)
    (initial : SlotValues) (path : Step) : Option Observation := do
  let input := call initial path
  let msg := Target.messageFromWith path.caller gasLimit code input
  let pre := Target.preStateFrom path.caller code input
  let frame : Frame := startFrame msg pre Substate.empty (GasMeter.start msg.gas msg.reservoir)
  let final ← advance fuel { frame with validJumpDestinations := flags }
  if final.running then none else some (observeFrame initial (rollbackOnError pre final))

theorem target_of_flags {fuel : Nat} {code : ByteArray} {flags : Array Bool}
    {initial : SlotValues} {path : Step} {expected : Observation}
    (table : validJumpDestinations code = flags)
    (ran : boundedTargetWithFlags fuel code flags initial path = some expected) :
    target code initial path = some expected := by
  subst flags
  exact target_of_bounded (show boundedTarget fuel code initial path = some expected from ran)

def agrees (run : SlotValues → Step → Option Observation) : SlotValues → List Step → Prop
  | _, [] => True
  | initial, step :: rest =>
    run initial step = some step.expected ∧ agrees run step.expected.storage rest

end SolarTV.ERC20MockPaths
