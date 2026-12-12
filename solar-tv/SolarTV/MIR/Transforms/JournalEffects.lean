import SolarTV.EVMIR.State.StorageAccess
import SolarTV.MIR.Transforms.StateReadReuse
import SolarTV.MIR.Transforms.FreshHeap

/-! Alias-sensitive laws for the actual finite journals and byte memory used
by direct MIR. Accounts, keys, bytes and allocation extents are symbolic. -/

namespace SolarTV.MIR.JournalEffects
open EvmRules SolarTV.Execution
open EVM.State (StorageAccess)

theorem storageOperation (cfg : State.Config) (frame : State.Frame) (access : StorageAccess)
    (owner : access.owner = cfg.environment.address) :
    State.storageOperation cfg frame access.transient access.written.isSome
      (access.key :: access.written.toList) =
      if access.written.isSome && cfg.environment.isStatic then .ok .invalid
      else .ok (.returned (access.output frame.world,{frame with world := access.write frame.world})) := by
  cases access with
  | mk address key transient written =>
    simp only at owner
    subst address
    cases transient <;> cases written <;>
      simp [State.storageOperation, State.value, State.effect, StorageAccess.output,
        StorageAccess.read, StorageAccess.write, Pure.pure, Except.pure]
    all_goals split <;> rfl

private theorem accountAddress (world : Journal) (owner : Address) :
    (account world owner).address = owner := by
  unfold account
  cases found : world.accounts.find? (fun a => a.address == owner)
  · rfl
  · rename_i value
    have ok : (value.address == owner) = true := List.find?_some (p := fun a : Account => a.address == owner) found
    exact beq_iff_eq.mp ok

private theorem accountPut (world : Journal) (updated : Account) :
    account (putAccount world updated) updated.address = updated := by
  simp [account, putAccount]

private theorem accountOther (world : Journal) (updated : Account) (owner : Address)
    (other : updated.address ≠ owner) :
    account (putAccount world updated) owner = account world owner := by
  have keep : (fun a : Account => !decide (a.address = updated.address) && decide (a.address = owner)) =
      (fun a => a.address == owner) := by
    funext a
    by_cases same : a.address = owner <;> simp [same,Ne.symm other]
  simp [account, putAccount, other, List.find?_filter, keep]

@[simp] private theorem warmAccount (world : Journal) (owner query : Address) (key : Word) :
    account (warmSlot world owner key) query = account world query := rfl

/-- A symbolic read sees the last write precisely when the owner, storage
kind and slot all alias. The initial journal can contain arbitrary accounts. -/
theorem readWrite (query access : StorageAccess) (world : Journal) (word : Word)
    (written : access.written = some word) :
    query.read (access.write world) =
      if query.owner = access.owner ∧ query.transient = access.transient ∧ query.key = access.key
      then word else query.read world := by
  let old := account world access.owner
  let updated :=
    if access.transient then {old with transient := slotsWrite old.transient access.key word}
    else {old with storage := slotsWrite old.storage access.key word}
  let entered := if access.transient then world else warmSlot world access.owner access.key
  have address : updated.address = access.owner := by
    simp only [updated]
    split <;> exact accountAddress world access.owner
  have publish : access.write world = putAccount entered updated := by
    simp [StorageAccess.write, written, entered, updated, old]
  rw [publish]
  by_cases owner : query.owner = access.owner
  · have hit : account (putAccount entered updated) query.owner = updated := by
      rw [owner, ← address, accountPut]
    unfold StorageAccess.read
    rw [hit]
    simp only [owner, true_and]
    cases kind : access.transient <;> cases query.transient
    all_goals
      simp [kind, updated, old]
    all_goals
      by_cases key : query.key = access.key
      · simp [key]
      · simpa [key] using StateReadReuse.storage_write_other _ _ _ word key
  · have miss : account (putAccount entered updated) query.owner = account world query.owner := by
      rw [accountOther _ _ _ (by simpa only [address] using Ne.symm owner)]
      simp only [entered]
      split <;> simp
    simp [owner, StorageAccess.read, miss]

theorem readAfterTwoWrites (query first last : StorageAccess) (world : Journal)
    (firstWord lastWord : Word) (firstWrite : first.written = some firstWord)
    (lastWrite : last.written = some lastWord) :
    query.read (last.write (first.write world)) =
      if query.owner = last.owner ∧ query.transient = last.transient ∧ query.key = last.key then lastWord
      else if query.owner = first.owner ∧ query.transient = first.transient ∧ query.key = first.key then firstWord
      else query.read world := by
  rw [readWrite query last _ _ lastWrite, readWrite query first _ _ firstWrite]

/-- Failure restores the whole entry checkpoint, including transient slots,
warmth, receipt logs and the signed refund, after any number of effects. -/
theorem failedEntry (cfg : State.Config) (initial current : State.Frame)
    (completion : State.Completion)
    (failure : (∃ bytes, completion = .reverted bytes) ∨
      completion = .invalid ∨ completion = .outOfGas) :
    State.conclude cfg initial (.ok (State.finish completion current)) =
      .ok {State.finish completion current with world := initial.world} := by
  rcases failure with ⟨_, rfl⟩ | rfl | rfl <;> rfl

/-- A second write wins on its entire overlap with the first. Bytes outside
the active extent still read as zero, even if a write covered their address. -/
theorem readAfterOverlappingWrites (memory first last : List Byte)
    (a b start length : Nat) :
    readBytes (writeBytes (writeBytes memory a first) b last) start length =
      (List.range length).map fun i =>
        let index := start+i
        if index < memory.length then
          if b ≤ index ∧ index < b+last.length then last[index-b]?.getD 0
          else if a ≤ index ∧ index < a+first.length then first[index-a]?.getD 0
          else memory[index]?.getD 0
        else 0 := by
  unfold readBytes
  apply List.map_congr_left
  intro i _
  by_cases active : start+i < memory.length
  · simp [active, writeBytes_eq_spec, writeBytesSpec]
  · simp [active, writeBytes_length]

/-- Two admitted allocations reserve adjacent, disjoint ranges and publish
the second end. The producer's valid cursor and range obligations are explicit. -/
theorem consecutiveReservations (frame : State.Frame) (floor : Word) (size nextSize : Nat)
    (initial : FreshHeap.Contract frame floor (size+nextSize)) (aligned : size % 32 = 0) :
    ∃ middle finish : State.Frame, ∃ next : Word,
      State.allocate frame (BitVec.ofNat 256 size) false false = .ok (.returned (some floor,middle)) ∧
      State.allocate middle (BitVec.ofNat 256 nextSize) false false = .ok (.returned (some next,finish)) ∧
      floor.toNat+size = next.toNat ∧
      (readWord finish.memory 64).toNat = next.toNat+nextSize := by
  obtain ⟨valid,active,cursor,lower,alignment,range⟩ := initial
  let next := floor + BitVec.ofNat 256 size
  let middle := {frame with memory := writeBytes frame.memory 64 (wordBytes next)}
  let finish := {middle with memory := writeBytes middle.memory 64 (wordBytes (next+BitVec.ofNat 256 nextSize))}
  have step : next.toNat = floor.toNat+size := by
    simp [next,BitVec.toNat_add,Nat.mod_eq_of_lt (by omega : size < 2^256),
      Nat.mod_eq_of_lt (by omega : floor.toNat+size < 2^256)]
  have nextAligned : next.toNat % 32 = 0 := by omega
  have first : FreshHeap.Contract frame floor size :=
    ⟨valid,active,cursor,lower,alignment,by omega⟩
  have second : FreshHeap.Contract middle next nextSize :=
    FreshHeap.initialized frame next nextSize valid active (by omega) nextAligned (by omega)
  refine ⟨middle,finish,next,FreshHeap.reservation frame floor size first,
    FreshHeap.reservation middle next nextSize second,step.symm,?_⟩
  have covered : 64+32 ≤ middle.memory.length := by simpa [middle] using active
  simp [finish, readWord_writeWord _ _ _ covered, BitVec.toNat_add,
    Nat.mod_eq_of_lt (by omega : nextSize < 2^256), Nat.mod_eq_of_lt (by omega : next.toNat+nextSize < 2^256)]

end SolarTV.MIR.JournalEffects
