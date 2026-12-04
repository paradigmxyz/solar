import SolarTV.EVMIR.State.Transactions.Storage
import SolarTV.MIR.Transforms.JournalEffects

/-! Stateful cut relations for Amsterdam. The owner, slot, journal, memory
windows and meters are inputs to the proofs. The loop law applies to funded
store cuts and the frame laws use the interpreter's actual settlement. -/

namespace SolarTV.EVM.State.Amsterdam.Stateful
open EvmRules SolarTV.Execution
open EVM.Transaction.Reservoir

private def cell (owner : Address) (key : Word) : StorageAccess :=
  ⟨owner,key,false,none⟩

def counterPrice (world : Journal) (owner : Address) (key : Word) : StorePrice :=
  let original := (world.original.find? (fun a => a.address == owner)).getD {address := owner}
  let current := (cell owner key).read world
  storePrice (world.warmSlots.contains (owner,key)) (slotsRead original.storage key) current (current+1)

def bump (world : Journal) (owner : Address) (key : Word) : Journal :=
  let access : StorageAccess := {cell owner key with written := some ((cell owner key).read world+1)}
  {access.write world with refund := world.refund + (counterPrice world owner key).refund}

/-- Relate a funded decoded store with the carried storage value. The caller
must establish the live key and increment on the operand stack. -/
theorem bump_instruction (cfg : Config) (world : Journal) (frame : Frame) (meter paid : Meter)
    (key : Word) (tail : EVM.Stack) (base dynamic : Nat)
    (fetched : frame.code[frame.pc]? = some 0x55)
    (stack : frame.stack = key :: ((cell frame.environment.address key).read world+1) :: tail)
    (schema : available cfg 0x55 = ⟨true,base,dynamic,2,0⟩)
    (space : tail.length ≤ 1024) (writeable : frame.environment.isStatic = false)
    (sentry : 2300 < meter.execution)
    (funded : (counterPrice world frame.environment.address key).debit meter = some paid) :
    (instruction cfg world frame meter).map Prod.fst = .ok
      (.next (bump world frame.environment.address key)
        {frame with pc := frame.pc+1,stack := tail,gas := paid.execution} paid) := by
  rw [sstore_instruction cfg world frame meter key ((cell frame.environment.address key).read world+1)
    tail fetched stack (by simp [schema]) (by simp [schema]) (by simp [schema]) space]
  simp only [writeable, Bool.false_eq_true, ite_false, Nat.not_le.mpr sentry]
  change ((match (counterPrice world frame.environment.address key).debit meter with
    | none => _
    | some _ => _) : Action).map Prod.fst = _
  rw [funded]
  rfl

/-- Each iteration consumes the current journal. A query aliases only on both
the account and slot, with persistent and transient storage kept distinct. -/
def bumpMany (owner : Address) (key : Word) (world : Journal) : Nat → Journal
  | 0 => world
  | n+1 => bump (bumpMany owner key world n) owner key

private theorem bump_read (query : StorageAccess) (owner : Address) (key : Word) (world : Journal) :
    query.read (bump world owner key) =
      if query.owner = owner ∧ query.transient = false ∧ query.key = key
      then (cell owner key).read world+1 else query.read world := by
  let access : StorageAccess := {cell owner key with written := some ((cell owner key).read world+1)}
  change query.read (access.write world) = _
  rw [MIR.JournalEffects.readWrite query access world _ rfl]
  rfl

theorem carriedCounter (owner : Address) (key : Word) (world : Journal) (n : Nat) :
    (cell owner key).read (bumpMany owner key world n) =
      (cell owner key).read world + BitVec.ofNat 256 n := by
  induction n with
  | zero => simp [bumpMany]
  | succ n ih =>
    rw [bumpMany, bump_read, ite_eq_left (by simp [cell]), ih, BitVec.add_assoc]
    change (cell owner key).read world + (BitVec.ofNat 256 n + BitVec.ofNat 256 1) = _
    rw [← BitVec.ofNat_add]

theorem otherCell (owner : Address) (key : Word) (query : StorageAccess) (world : Journal) (n : Nat)
    (other : ¬ (query.owner = owner ∧ query.transient = false ∧ query.key = key)) :
    query.read (bumpMany owner key world n) = query.read world := by
  induction n with
  | zero => rfl
  | succ n ih => simpa [bumpMany, bump_read, other] using ih

/-- MCOPY reads the source snapshot before updating any destination byte.
The pre-expanded memory may include zero padding and both ranges may overlap. -/
theorem copyWindow (memory : List Byte) (destination source count start length : Nat) :
    readBytes (writeBytes memory destination (readBytes memory source count)) start length =
      (List.range length).map fun i =>
        let atByte := start+i
        if atByte < memory.length then
          if destination ≤ atByte ∧ atByte < destination+count
          then memory[source+(atByte-destination)]?.getD 0
          else memory[atByte]?.getD 0
        else 0 := by
  unfold readBytes
  apply List.map_congr_left
  intro i _
  by_cases active : start+i < memory.length
  · by_cases copied : destination ≤ start+i ∧ start+i < destination+count
    · have index : start+i-destination < count := by omega
      simp [writeBytes_eq_spec, writeBytesSpec, active, copied, index]
    · simp [writeBytes_eq_spec, writeBytesSpec, active, copied]
  · simp [active, writeBytes_length]

theorem mirCopy (cfg : MIR.State.Config) (frame : MIR.State.Frame) (destination source count : Word)
    (intermediate expanded : List Byte)
    (destinationGrowth : expand frame.memory destination.toNat count.toNat = .ok intermediate)
    (sourceGrowth : expand intermediate source.toNat count.toNat = .ok expanded) :
    let copied := writeBytes expanded destination.toNat (readBytes expanded source.toNat count.toNat)
    MIR.State.memoryOperation cfg frame .copy [destination,source,count] =
      .ok (.returned (none,{frame with memory := copied})) := by
  simp [MIR.State.memoryOperation, destinationGrowth, sourceGrowth, MIR.State.effect, Bind.bind, Except.bind]

/-- The emitted copy uses the same snapshot as MIR. Both expansions and the
execution charge are explicit, including when the two ranges overlap. -/
theorem evmCopy (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (destination source count : Word) (tail : EVM.Stack) (base dynamic : Nat)
    (intermediate expanded : List Byte)
    (fetched : frame.code[frame.pc]? = some 0x5e)
    (stack : frame.stack = destination :: source :: count :: tail)
    (schema : available cfg 0x5e = ⟨true,base,dynamic,3,0⟩) (space : tail.length ≤ 1024)
    (destinationGrowth : expand frame.memory destination.toNat count.toNat = .ok intermediate)
    (sourceGrowth : expand intermediate source.toNat count.toNat = .ok expanded) :
    let destWords := requiredWords frame.memory destination.toNat count.toNat
    let sourceWords := requiredWords frame.memory source.toNat count.toNat
    let growth := memoryCost (max sourceWords destWords) - memoryCost destWords
    let cost := base + dynamic * ((count.toNat+31)/32) + growth +
      memoryCharge frame.memory destination.toNat count.toNat
    let copied := writeBytes expanded destination.toNat (readBytes expanded source.toNat count.toNat)
    let resumed := {frame with pc := frame.pc+1,stack := tail,memory := copied,gas := meter.execution-cost}
    (instruction cfg world frame meter).map Prod.fst =
      if meter.execution < cost then .ok (.done ⟨.outOfGas,[],world,0,0⟩ {meter with execution := 0})
      else .ok (.next world resumed {meter with execution := meter.execution-cost}) := by
  have inImage : frame.pc < frame.code.length := (List.getElem?_eq_some_iff.mp fetched).1
  have enoughStack : ¬tail.length+1+1+1 < 3 := by omega
  dsimp only
  unfold instruction EVM.State.instruction
  simp [fetched, isExtendedStack, instructionWithImage, Nat.not_le.mpr inImage, schema, stack,
    enoughStack, Nat.not_lt_of_ge space, pureOp, withMemory, destinationGrowth, sourceGrowth,
    stepExhausted, next, Bind.bind, Except.bind, Pure.pure, Except.pure]
  generalize base + dynamic*((count.toNat+31)/32) +
    (memoryCost (max (requiredWords frame.memory source.toNat count.toNat)
      (requiredWords frame.memory destination.toNat count.toNat)) -
      memoryCost (requiredWords frame.memory destination.toNat count.toNat)) +
    memoryCharge frame.memory destination.toNat count.toNat = charge
  by_cases short : meter.execution < charge <;> simp [short] <;> rfl

theorem callJournal (entry : Child) (outcome : Outcome) (offset size : Nat)
    (precompile : Option Address) (call : entry.resume = .call offset size precompile) :
    (entry.finish outcome).1 =
      if outcome.result.stop = .success then outcome.result.world else entry.checkpoint := by
  cases stopped : outcome.result.stop <;> simp [Child.finish, call, stopped, exitKind]

/-- A later sibling may have cleared a slot and accrued a negative ledger.
Its revert restores the checkpoint saved after the preceding sibling. -/
theorem revertedSibling (entry : Child) (outcome : Outcome) (offset size : Nat)
    (precompile : Option Address) (call : entry.resume = .call offset size precompile)
    (rolledBack : outcome.result.stop = .reverted) (query : StorageAccess) :
    query.read (entry.finish outcome).1 = query.read entry.checkpoint := by
  rw [callJournal entry outcome offset size precompile call, rolledBack]
  rfl

/-- A completed nested loop publishes its carried value only when the child
commits. A revert selects the entire checkpoint, including aliased accounts. -/
theorem nestedCounter (entry : Child) (outcome : Outcome) (offset size : Nat)
    (precompile : Option Address) (call : entry.resume = .call offset size precompile)
    (owner : Address) (key : Word) (count : Nat) (query : StorageAccess)
    (loop : outcome.result.world = bumpMany owner key entry.world count) :
    query.read (entry.finish outcome).1 =
      if outcome.result.stop = .success then
        if query.owner = owner ∧ query.transient = false ∧ query.key = key
        then query.read entry.world + BitVec.ofNat 256 count else query.read entry.world
      else query.read entry.checkpoint := by
  rw [callJournal entry outcome offset size precompile call]
  split
  · rw [loop]
    by_cases aliased : query.owner = owner ∧ query.transient = false ∧ query.key = key
    · obtain ⟨sameOwner,sameKind,sameKey⟩ := aliased
      cases query
      simp only at sameOwner sameKind sameKey
      subst_vars
      simp only [true_and, ite_true]
      exact carriedCounter _ _ entry.world count
    · simpa [aliased] using otherCell owner key query entry.world count aliased
  · rfl

theorem siblingRefill (parentExec childExec initialReservoir amount : Nat) (refund : Int)
    (spills : initialReservoir ≤ amount) :
    let parent : FrameMeter := ⟨⟨parentExec,0,amount,amount-initialReservoir⟩,0⟩
    let child : FrameMeter := ⟨(⟨childExec,0,0,0⟩ : Meter).refill amount,refund⟩
    parent.merge child .success =
      ⟨⟨parentExec+childExec+(amount-initialReservoir),initialReservoir,0,0⟩,refund⟩ ∧
    parent.merge child .revert = ⟨⟨parentExec+childExec,0,amount,amount-initialReservoir⟩,0⟩ := by
  have repaid : amount-initialReservoir ≤ amount := Nat.sub_le _ _
  constructor
  · simp [FrameMeter.merge, FrameMeter.settle, Meter.refill, Meter.repaySpill, Nat.min_eq_right repaid]
    omega
  · have zero : (amount : Int) + -↑amount = 0 := by omega
    simp [FrameMeter.merge, FrameMeter.settle, Meter.refill, Meter.repaySpill, Meter.rollback, zero]

end SolarTV.EVM.State.Amsterdam.Stateful
