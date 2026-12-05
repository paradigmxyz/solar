import SolarTV.EVMIR.State.BackendEntry
import SolarTV.EVMIR.Transforms.RootRefinement
import SolarTV.MIR.State.Normalize

/-! Normalize symbolic ABI words and compose a checked physical path with
the first lowered MIR at a fixed work bound. -/

namespace SolarTV.EVM.State.SymbolicEntry
open EvmRules SolarTV.Execution BudgetedPath

theorem storeWord (memory : List Byte) (word : Word) (length : memory.length = 32) :
    writeBytes memory 0 (wordBytes word) = wordBytes word := by
  have dropped : memory.drop 32 = [] := by rw [← length, List.drop_length]
  simp only [writeBytes, List.take_zero, Nat.sub_zero, List.nil_append, Nat.zero_add,
    wordBytes_length, dropped, List.append_nil, length]
  apply List.take_of_length_le
  simp only [wordBytes_length, Nat.le_refl]

theorem readWordBytes (word : Word) : readBytes (wordBytes word) 0 32 = wordBytes word := by
  simpa only [wordBytes_length] using readBytes_entire (wordBytes word)

theorem loadWord (word : Word) : readWord (wordBytes word) 0 = word := by
  unfold readWord
  rw [readWordBytes, ← BitVec.flattenList_eq_flattenListFast]
  exact flatten_wordBytes word

theorem storeScratch (word : Word) :
    writeBytes (List.replicate 32 0#8) 0 (wordBytes word) = wordBytes word :=
  storeWord _ _ (by decide)

theorem expandWord (word : Word) : expand (wordBytes word) 0 32 = .ok (wordBytes word) := by
  simp [expand, requiredWords, memoryWords, wordBytes_length, memoryLimit]

theorem expandScratch (word : Word) :
    expand (writeBytes (List.replicate 32 0#8) 0 (wordBytes word)) 0 32 = .ok (wordBytes word) := by
  rw [storeScratch, expandWord]

theorem highAddressBits (word : Word) :
    word >>> (160 : Nat) = 0 ↔ (0xffffffffffffffffffffffffffffffffffffffff#256).ult word = false := by
  rw [← BitVec.toNat_inj]
  simp [BitVec.ult_eq_decide, Nat.shiftRight_eq_div_pow]
  omega

theorem subZero (a b : Word) : a - b = 0#256 ↔ a = b := by
  constructor
  · intro zero
    have same := congrArg (· + b) zero
    simpa [BitVec.sub_add_cancel] using same
  · rintro rfl
    simp

theorem ultFalse (a b : Word) : a.ult b = false ↔ b.toNat ≤ a.toNat := by
  simp [BitVec.ult_eq_decide]

theorem compose {cfg : Config} {world : Journal} {frame : Frame} {debits : List Debit} {exit : Exit}
    (path : Checked cfg world frame debits exit)
    (mir : MIR.State.Run) (agrees : BackendEntry.observeMir mir = some (BackendEntry.funded world exit))
    (bound fuel gas : Nat) (within : debits.length ≤ bound) :
    (State.execute (fuel + bound) cfg world {frame with gas}).map
      (fun result => {result with work := 0}) = BackendEntry.metered world debits mir gas := by
  have fit : fuel + (bound - debits.length) + debits.length = fuel + bound := by omega
  rw [← fit]
  exact BackendEntry.compose path mir agrees (fuel + (bound - debits.length)) gas

end SolarTV.EVM.State.SymbolicEntry
