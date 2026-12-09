import SolarTV.EVMIR.State.SpillTracking
import SolarTV.MIR.Transforms.HeapCursor

/-! Physical memory facts for symbolic allocation and suspended spills.
Addresses and extents in a write window are natural byte indices. -/

namespace SolarTV.EVM.SymbolicPlacement
open EvmRules SolarTV.Execution State

structure WriteWindow where
  start : Nat
  stop : Nat
  deriving DecidableEq

def WriteWindow.covers (window : WriteWindow) (address width : Nat) : Prop :=
  width = 0 ∨ window.start ≤ address ∧ address + width ≤ window.stop

def WriteWindow.disjoint (window : WriteWindow) (slot : Nat) : Prop :=
  window.stop ≤ slot ∨ slot + 32 ≤ window.start

instance (window : WriteWindow) (slot : Nat) : Decidable (window.disjoint slot) :=
  inferInstanceAs (Decidable (window.stop ≤ slot ∨ slot + 32 ≤ window.start))

def retain (facts : KnownSpills) (window : WriteWindow) : KnownSpills :=
  facts.filter fun pair => decide (window.disjoint pair.1)

/-- Preserve only slots disjoint from a proved upper bound on the write.
The concrete destination, length, and bytes may all be symbolic. -/
theorem retain_write (facts : KnownSpills) (window : WriteWindow)
    (memory grown payload : List Byte) (destination offset count : Nat)
    (known : facts.matches memory)
    (expansion : expand memory offset count = .ok grown)
    (covers : window.covers destination payload.length) :
    (retain facts window).matches (writeBytes grown destination payload) := by
  intro pair member
  have ⟨present, separate⟩ := List.mem_filter.mp member
  have ⟨active, value⟩ := MIR.StateReadReuse.expanded_read memory grown offset count pair.1
    (known pair present).2 expansion
  refine ⟨?_, by simpa using active⟩
  rcases covers with empty | within
  · have nil := List.length_eq_zero_iff.mp empty
    rw [nil, writeBytes_existing _ _ _ (by rfl), value]
    exact (known pair present).1
  · have outside : destination + payload.length ≤ pair.1 ∨ pair.1 + 32 ≤ destination := by
      have apart : window.disjoint pair.1 := of_decide_eq_true separate
      rcases apart with left | right
      · exact Or.inl (Nat.le_trans within.2 left)
      · exact Or.inr (Nat.le_trans right within.1)
    rw [readWord_writeBytes_disjoint _ _ _ _ (by simpa using outside), value]
    exact (known pair present).1

theorem read_past_end (input : List Byte) (offset count : Nat)
    (outside : input.length ≤ offset) :
    readBytes input offset count = List.replicate count 0 := by
  apply List.ext_getElem (by simp [readBytes])
  intro index inRead inFill
  have within : index < count := by simpa [readBytes] using inRead
  have absent : input.length ≤ offset + index := by omega
  simp [readBytes, List.getElem?_eq_none absent]

def reservationMemory (memory : List Byte) (base size : Word) : List Byte :=
  writeBytes memory 64 (wordBytes (base + size))

def clearedMemory (memory : List Byte) (base size : Word) : List Byte :=
  let grown := 32 * requiredWords (reservationMemory memory base size) base.toNat size.toNat
  writeBytes (reservationMemory memory base size ++
    List.replicate (grown - memory.length) 0) base.toNat (List.replicate size.toNat 0)

theorem clear_expands (memory : List Byte) (base size : Word)
    (fits : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit) :
    expand (reservationMemory memory base size) base.toNat size.toNat =
      .ok (reservationMemory memory base size ++
        List.replicate (32 * requiredWords memory base.toNat size.toNat - memory.length) 0) := by
  have length : (reservationMemory memory base size).length = memory.length := by simp [reservationMemory]
  have words : requiredWords (reservationMemory memory base size) base.toNat size.toNat =
      requiredWords memory base.toNat size.toNat := by simp [requiredWords, memoryWords, length]
  simp [expand, words, length, Nat.not_lt.mpr fits]

/-- The destination and length need not be fixed. At the clear, any words
outside the proved footprint remain live in the physical frame. -/
theorem clear_retains (facts : KnownSpills) (window : WriteWindow)
    (memory : List Byte) (base size : Word)
    (known : facts.matches (reservationMemory memory base size))
    (fits : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit)
    (covers : window.covers base.toNat size.toNat) :
    (retain facts window).matches (clearedMemory memory base size) := by
  have length : (reservationMemory memory base size).length = memory.length := by simp [reservationMemory]
  have kept := retain_write facts window _ _ (List.replicate size.toNat 0) base.toNat
    base.toNat size.toNat known (clear_expands memory base size fits) (by simpa using covers)
  simpa [clearedMemory, requiredWords, memoryWords, length] using kept

/-- The lowered clear copies bytes starting at the end of calldata. Its
memory matches the semantic allocation even when the heap already has data. -/
theorem lowered_clear (cfg : MIR.State.Config) (frame : MIR.State.Frame)
    (memory : List Byte) (base size : Word)
    (reserved : frame.memory = reservationMemory memory base size)
    (fits : 32 * requiredWords memory base.toNat size.toNat ≤ memoryLimit)
    (calldataSize : (BitVec.ofNat 256 cfg.environment.input.length).toNat = cfg.environment.input.length) :
    MIR.State.memoryOperation cfg frame .calldataCopy
        [base,BitVec.ofNat 256 cfg.environment.input.length,size] =
      MIR.State.effect {frame with memory := clearedMemory memory base size} := by
  have length : (reservationMemory memory base size).length = memory.length := by simp [reservationMemory]
  simp [MIR.State.memoryOperation, reserved, calldataSize, clear_expands _ _ _ fits,
    read_past_end _ _ _ (Nat.le_refl _), clearedMemory, requiredWords, memoryWords, length,
    Bind.bind, Except.bind, Pure.pure, Except.pure]

/-- An active aligned frame needs no expansion for a covered word. -/
theorem active_word (memory : List Byte) (offset : Nat) (aligned : memory.length % 32 = 0)
    (bounded : memory.length ≤ memoryLimit) (covered : offset + 32 ≤ memory.length) :
    expand memory offset 32 = .ok memory ∧ memoryCharge memory offset 32 = 0 := by
  have length : 32 * (memory.length / 32) = memory.length := by omega
  have enough : (offset + 32 + 31) / 32 ≤ memory.length / 32 := by omega
  simp [expand, memoryCharge, requiredWords, memoryWords, Nat.max_eq_left enough, length,
    Nat.not_lt.mpr bounded]

/-- Relate the exact memory produced by the emitted cursor store and zero
copy to the direct MIR checked allocator, for symbolic base and size. -/
theorem allocate (frame : MIR.State.Frame) (base size : Word)
    (memory : MIR.Universal.MemoryValid frame) (active : 96 ≤ frame.memory.length)
    (cursor : readWord frame.memory 64 = base)
    (fits : ¬((base + size).toNat < base.toNat ∨ (base + size).toNat > 2^64 - 1) →
      32 * requiredWords frame.memory base.toNat size.toNat ≤ memoryLimit) :
    MIR.State.allocate frame size true true =
      if (base + size).toNat < base.toNat ∨ (base + size).toNat > 2^64 - 1 then
        .ok (.reverted (.panic 0x41))
      else .ok (.returned (some base, {frame with memory := clearedMemory frame.memory base size})) := by
  have expanded := MIR.FreshHeap.active_slot _ memory.1 memory.2 active
  simp only [MIR.State.allocate, expanded, cursor, Bind.bind, Except.bind, Pure.pure,
    Except.pure, Bool.or_eq_true, decide_eq_true_eq]
  by_cases overflow : (base + size).toNat < base.toNat ∨ (base + size).toNat > 2^64 - 1
  · simp only [overflow, ite_true]
  · simp only [overflow, ite_false]
    have cleared := clear_expands frame.memory base size (fits overflow)
    simp only [reservationMemory] at cleared
    rw [cleared]
    simp [clearedMemory, reservationMemory, requiredWords, memoryWords]

end SolarTV.EVM.SymbolicPlacement
