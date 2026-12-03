import SolarTV.State.Journal

/-! Shared byte-addressed memory with zero extension, aligned active size and
overlap-safe copies. The 4 MiB work limit covers every expansion purchasable
from empty memory with the replay harness's 30 million gas budget. -/

namespace SolarTV.Execution
open EvmRules

def memoryWords (memory : List Byte) : Nat := memory.length / 32

def requiredWords (memory : List Byte) (offset count : Nat) : Nat :=
  if count = 0 then memoryWords memory else max (memoryWords memory) ((offset + count + 31) / 32)

abbrev memoryLimit : Nat := 4194304

theorem memoryLimit_of_small {size : Nat} (small : size ≤ 65536) : size ≤ memoryLimit :=
  Nat.le_trans small (by decide)

def expand (memory : List Byte) (offset count : Nat) : Except String (List Byte) :=
  let size := 32 * requiredWords memory offset count
  if size > memoryLimit then .error "world memory limit of 4 MiB"
  else .ok (memory ++ List.replicate (size - memory.length) 0)

def readBytes (bytes : List Byte) (offset count : Nat) : List Byte :=
  (List.range count).map (fun i => bytes[offset + i]?.getD 0)

private def readBytesSlice (bytes : List Byte) (offset count : Nat) : List Byte :=
  let read := (bytes.drop offset).take count
  read ++ List.replicate (count-read.length) 0

/-- Read a slice in a single traversal, padding unreadable bytes with zero.
The indexed specification remains available for proofs. -/
@[csimp] private theorem readBytes_eq_slice : @readBytes = @readBytesSlice := by
  funext bytes offset count
  apply List.ext_getElem?
  intro i
  have len : ((bytes.drop offset).take count).length = min count (bytes.length-offset) := by simp
  by_cases read : i < ((bytes.drop offset).take count).length
  · have within : i < count := by omega
    have present : offset+i < bytes.length := by omega
    simp [readBytes, readBytesSlice, List.getElem?_append_left read,
      List.getElem?_take_of_lt within, List.getElem?_drop, List.getElem?_range within,
      List.getElem?_eq_getElem present]
  · have suffix : ((bytes.drop offset).take count).length ≤ i := by omega
    rw [readBytesSlice, List.getElem?_append_right suffix, List.getElem?_replicate, len]
    by_cases within : i < count
    · have outside : bytes.length ≤ offset+i := by omega
      have pad : i - min count (bytes.length - offset) < count - min count (bytes.length - offset) := by omega
      simp [readBytes, List.getElem?_range within, List.getElem?_eq_none outside, pad]
    · have pad : ¬ i - min count (bytes.length - offset) < count - min count (bytes.length - offset) := by omega
      have absent : (List.range count).length ≤ i := by simpa using Nat.le_of_not_gt within
      simp [readBytes, List.getElem?_eq_none absent, pad]

def writeBytesSpec (memory : List Byte) (offset : Nat) (bytes : List Byte) : List Byte :=
  memory.mapIdx (fun i old => if offset ≤ i ∧ i < offset + bytes.length then
    bytes[i - offset]?.getD 0 else old)

/-- A bounded splice, retaining bytes beyond the write and never extending memory. -/
def writeBytes (memory : List Byte) (offset : Nat) (bytes : List Byte) : List Byte :=
  memory.take offset ++ bytes.take (memory.length-offset) ++ memory.drop (offset+bytes.length)

def wordBytes (word : Word) : List Byte :=
  (List.range 32).map (fun i => (word >>> (8 * (31 - i))).setWidth 8)

def readWord (bytes : List Byte) (offset : Nat) : Word :=
  (BitVec.flattenListFast (readBytes bytes offset 32)).setWidth 256


end SolarTV.Execution
