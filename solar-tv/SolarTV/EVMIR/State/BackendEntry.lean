import SolarTV.EVMIR.State.ExactPath
import SolarTV.MIR.State.Interpreter

/-! Compose reflected physical paths with the first lowered MIR dispatcher.
MIR supplies the outcome and journal. The bytecode execution supplies the gas
threshold and the charge. -/

namespace SolarTV.EVM.State.BackendEntry
open SolarTV.Execution BudgetedPath

def observeMir (run : MIR.State.Run) : Option Exit := do
  let result ← run.toOption
  match result.completion with
  | .success data => some ⟨.success, data, result.world⟩
  | .reverted data => some ⟨.reverted, data, result.world⟩
  | _ => none

def funded (world : Journal) (exit : Exit) : Exit :=
  let result := settle world (exit.result 0)
  ⟨result.stop,result.data,result.world⟩

def metered (world : Journal) (debits : List Debit) (mir : MIR.State.Run) (gas : Nat) : Run :=
  match observeMir mir with
  | none => .error "no success or revert from the first lowered MIR dispatcher"
  | some exit =>
    let result := expected debits exit world gas
    .ok (if result.stop = .exception || result.stop = .outOfGas then {result with gas := 0} else result)

theorem compose {cfg : Config} {world : Journal} {frame : Frame} {debits : List Debit} {exit : Exit}
    (path : Checked cfg world frame debits exit)
    (mir : MIR.State.Run) (agrees : observeMir mir = some (funded world exit))
    (fuel gas : Nat) :
    (State.execute (fuel + debits.length) cfg world {frame with gas}).map
      (fun result => {result with work := 0}) = metered world debits mir gas := by
  rw [path.execute fuel gas]
  simp only [metered, agrees]
  by_cases short : gas < required debits
  · simp [expected, short, settle]
  · cases h : exit.stop <;> simp [funded, expected, short, settle, Exit.result, h]

/-- Compose a continuation's MIR observation with a checked physical prefix
and tail. The prefix contributes one exact charge to the gas schedule, while
the work bound includes every instruction in both certificates. -/
theorem composeAfterPrefix {cfg : Config} {world middle : Journal} {frame cut : Frame}
    {count price : Nat} {debits : List Debit} {exit : Exit}
    (head : MeteredPrefix cfg world frame middle cut count price)
    (tail : Checked cfg middle cut debits exit)
    (mir : MIR.State.Run) (agrees : observeMir mir = some (funded world exit))
    (fuel gas : Nat) :
    (State.execute (fuel + (count + debits.length)) cfg world {frame with gas := gas}).map
      (fun result => {result with work := 0}) =
      metered world (⟨price,price⟩ :: debits) mir gas := by
  rw [tail.executeAfterPrefix head fuel gas]
  have cost : charged (⟨price,price⟩ :: debits) = price + charged debits := rfl
  simp only [metered, agrees, expected, required_exact, cost]
  by_cases short : gas < price + required debits
  · simp [short]
  · cases h : exit.stop <;> simp [funded, short, settle, Exit.result, h]

/-- The logical Solidity heap starts at 0x80. A physical prologue can
reserve private space by publishing a higher aligned pointer. It must
establish the zeroed bootstrap image with only that reserved pointer changed. -/
def entryMemory (bootstrap : Option (List Byte)) : Option (List Byte) :=
  match bootstrap with
  | none => some []
  | some physical =>
    let empty := List.replicate 96 0
    let floor := readWord physical 64
    if 128 ≤ floor.toNat ∧ floor.toNat % 32 = 0 ∧
        physical = writeBytes empty 64 (wordBytes floor) then
      some (writeBytes empty 64 (wordBytes 128))
    else none

end SolarTV.EVM.State.BackendEntry
