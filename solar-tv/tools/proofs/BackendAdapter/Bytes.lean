import SolarTVBackend.EVMIR.State.SymbolicEntry
import SolidCore.Refinement.Solar.AssembleSim

/-! Byte encodings shared by the two interpreters and the captured backend. -/
namespace BackendAdapter
open EthLib.Base
open EthLib.Execution.Evm
set_option autoImplicit false

abbrev Byte := BitVec 8
abbrev Word := BitVec 256

def bytes (data : ByteArray) : List Byte := data.data.toList.map UInt8.toBitVec

def pack (data : List Byte) : ByteArray := ⟨(data.map UInt8.ofBitVec).toArray⟩

@[simp] theorem bytes_empty : bytes ByteArray.empty = [] := rfl

@[simp] theorem bytes_pack (data : List Byte) : bytes (pack data) = data := by
  simp [bytes, pack, List.map_map, Function.comp_def]

@[simp] theorem length_bytes (data : ByteArray) : (bytes data).length = data.size := by
  rw [bytes, List.length_map]
  rfl

private theorem flattenBytes (data : List UInt8) :
    (BitVec.flattenList (data.map UInt8.toBitVec)).toNat = bytesToNat data := by
  induction data with
  | nil => rfl
  | cons b rest ih =>
    rw [bytesToNat_cons, show (b :: rest).map UInt8.toBitVec =
      [b.toBitVec] ++ rest.map UInt8.toBitVec from rfl, BitVec.toNat_flattenList_append]
    rw [← Nat.shiftLeft_add_eq_or_of_lt (BitVec.isLt _), Nat.shiftLeft_eq, Nat.pow_mul]
    have one : (BitVec.flattenList [b.toBitVec]).toNat = b.toNat := by
      simp [BitVec.flattenList]
    simp only [List.length_map, ih, one]

private theorem getBytes (data : ByteArray) (i : Nat) :
    (bytes data)[i]?.getD 0 = (byteAt data i).toBitVec := by
  rw [byteAt_eq_getD]
  simp only [bytes, List.getElem?_map, Array.getElem?_toList, Array.getD_eq_getD_getElem?]
  cases data.data[i]? <;> rfl

@[simp] theorem loadWord_eq (data : ByteArray) (offset : Nat) :
    loadWord data offset 32 = SolarTVBackend.Execution.readWord (bytes data) offset := by
  have read : SolarTVBackend.Execution.readBytes (bytes data) offset 32 =
      (bufferRead data offset 32).map UInt8.toBitVec := by
    simp only [SolarTVBackend.Execution.readBytes, bufferRead, List.map_map, Function.comp_def]
    apply List.map_congr_left
    intro i _
    exact getBytes data (offset + i)
  rw [SolarTVBackend.Execution.readWord, loadWord, read, ← BitVec.flattenList_eq_flattenListFast]
  apply BitVec.eq_of_toNat_eq
  simp [BitVec.toNat_setWidth, flattenBytes]

open SolidCore.Refinement.Solar.Assemble in
@[simp] theorem wordBytes_eq (word : Word) :
    bytes (EthLib.Execution.Evm.wordBytes word) = SolarTVBackend.Execution.wordBytes word := by
  apply List.ext_getElem
  · simp [SolarTVBackend.Execution.wordBytes, size_wordBytes]
  · intro i hi _
    have bound : i < 32 := by simpa [size_wordBytes] using hi
    have inOutput : i < (EthLib.Execution.Evm.wordBytes word).size := by
      simpa only [size_wordBytes] using bound
    simpa only [bytes, SolarTVBackend.Execution.wordBytes, List.getElem_map, List.getElem_range,
      Array.getElem_toList, byteAt, dite_eq_left inOutput, ByteArray.getElem_eq_getElem_data,
      SolarTV.Memory.byte] using byteAt_wordBytes word i bound

end BackendAdapter
