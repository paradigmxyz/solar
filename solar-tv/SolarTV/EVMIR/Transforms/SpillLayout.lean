import SolarTV.EVMIR.State.BudgetedPath
import SolarTV.State.MemoryLaws

/-! Physical placement of word-aligned frame slots. A store establishes the
slot's value and preserves all other slot reads, including zero reads past the
active memory. A verifier can use these laws to check each live interval
without examining the stored words or trusting backend allocation metadata. -/

namespace SolarTV.EVM.SpillLayout
open EvmRules SolarTV.Execution State

def pad (memory : List Byte) (size : Nat) : List Byte :=
  memory ++ List.replicate (size - memory.length) 0

def put (memory : List Byte) (size address : Nat) (value : Word) : List Byte :=
  writeBytes (pad memory size) address (wordBytes value)

theorem length_put (memory : List Byte) (size address : Nat) (value : Word)
    (fits : memory.length ≤ size) : (put memory size address value).length = size := by
  simp only [put, pad, writeBytes_length, List.length_append, List.length_replicate]
  omega

theorem expand_at (memory : List Byte) (size address count : Nat)
    (extent : 32 * requiredWords memory address count = size) (bounded : size ≤ 65536) :
    expand memory address count = .ok (pad memory size) := by
  simp [expand, extent, pad, Nat.not_lt.mpr (memoryLimit_of_small bounded)]

theorem read_padded (memory : List Byte) (address : Nat) :
    readWord (pad memory size) address = readWord memory address := by
  unfold pad readWord readBytes
  congr 2
  apply List.map_congr_left
  intro index _
  by_cases inside : address + index < memory.length
  · rw [List.getElem?_append_left inside]
  · have outside : memory.length ≤ address + index := by omega
    rw [List.getElem?_append_right outside, List.getElem?_eq_none outside]
    rw [List.getElem?_replicate]
    split <;> rfl

theorem read_put (memory : List Byte) (size address : Nat) (value : Word)
    (inside : address + 32 ≤ size) : readWord (put memory size address value) address = value := by
  apply readWord_writeWord
  simp only [pad, List.length_append, List.length_replicate]
  omega

theorem read_put_disjoint (memory : List Byte) (size address other : Nat) (value : Word)
    (disjoint : address + 32 ≤ other ∨ other + 32 ≤ address) :
    readWord (put memory size address value) other = readWord memory other := by
  unfold put
  rw [readWord_writeBytes_disjoint _ _ _ _ (by simpa using disjoint), read_padded]

end SolarTV.EVM.SpillLayout
