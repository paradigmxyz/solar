import SolarTV.EVMIR.State.Interpreter

/-! A storage access over an arbitrary journal, including its transaction
original value and access warmth. The same quote is used at the physical
boundary and when certifying a logical storage operation. -/

namespace SolarTV.EVM.State
open EvmRules SolarTV.Execution

structure StorageAccess where
  owner : Address
  key : Word
  transient : Bool
  written : Option Word
  deriving DecidableEq

def StorageAccess.opcode (access : StorageAccess) : Nat :=
  if access.transient then
    if access.written.isSome then 0x5d else 0x5c
  else if access.written.isSome then 0x55 else 0x54

def StorageAccess.decode (opcode : Nat) (owner : Address) (stack : List Word) :
    Option StorageAccess :=
  match opcode, stack with
  | 0x54, key :: _ => some ⟨owner,key,false,none⟩
  | 0x55, key :: value :: _ => some ⟨owner,key,false,some value⟩
  | 0x5c, key :: _ => some ⟨owner,key,true,none⟩
  | 0x5d, key :: value :: _ => some ⟨owner,key,true,some value⟩
  | _, _ => none

def StorageAccess.read (access : StorageAccess) (world : Journal) : Word :=
  let owner := account world access.owner
  slotsRead (if access.transient then owner.transient else owner.storage) access.key

def StorageAccess.price (access : StorageAccess) (fork : Fork) (world : Journal) : Storage.Price :=
  let warm := world.warmSlots.contains (access.owner,access.key)
  if access.transient then ⟨100,0⟩ else
  match access.written with
  | none => ⟨Storage.readPrice fork warm,0⟩
  | some value =>
    let original := (world.original.find? (fun account => account.address == access.owner)).getD
      {address := access.owner}
    Storage.writePrice fork warm (slotsRead original.storage access.key) (access.read world) value

def StorageAccess.stop (access : StorageAccess) (fork : Fork) (world : Journal)
    (isStatic : Bool) (gas : Nat) : Option Stop :=
  if access.written.isSome && isStatic then some .exception
  else if !access.transient && access.written.isSome && fork.atLeast .istanbul && gas ≤ 2300 then
    some .outOfGas
  else if gas < (access.price fork world).gas then some .outOfGas
  else none

def StorageAccess.write (access : StorageAccess) (world : Journal) : Journal :=
  let entered := if access.transient then world else warmSlot world access.owner access.key
  match access.written with
  | none => entered
  | some word =>
    let old := account world access.owner
    putAccount entered (if access.transient then {old with transient := slotsWrite old.transient access.key word}
      else {old with storage := slotsWrite old.storage access.key word})

def StorageAccess.output (access : StorageAccess) (world : Journal) : Option Word :=
  if access.written.isNone then some (access.read world) else none

def StorageAccess.after (access : StorageAccess) (fork : Fork) (world : Journal) : Journal :=
  {access.write world with refund := world.refund + (access.price fork world).refund}

private def sane (cfg : Config) (opcode : Nat) (stack : List Word) : Bool :=
  let info := available cfg opcode
  info.available && !(decide (stack.length < info.inputs) ||
    decide (stack.length-info.inputs+info.outputs > 1024))

/-- A decoded storage step checks the symbolic journal price, the static
permission and the SSTORE sentry before publishing any effect. -/
theorem storageAccess_instruction (cfg : Config) (world : Journal) (frame : Frame)
    (size : Nat) (opcode : Byte) (immediate : Nat → Word) (jump : Word → Bool)
    (access : StorageAccess) (base dynamic : Nat)
    (fork : cfg.fork.atLeast .amsterdam = false) (inImage : frame.pc < size)
    (decoded : StorageAccess.decode opcode.toNat frame.environment.address frame.stack = some access)
    (schema : available cfg opcode.toNat =
      ⟨true,base,dynamic,
        (if access.written.isSome then 2 else 1), (if access.written.isSome then 0 else 1)⟩)
    (fits : sane cfg opcode.toNat frame.stack = true) :
    instructionWithImage cfg world frame size opcode immediate jump =
      match access.stop cfg.fork world frame.environment.isStatic frame.gas with
      | some .exception => stepFailed world
      | some _ => stepExhausted world
      | none => next (access.after cfg.fork world)
          {frame with gas := frame.gas-(access.price cfg.fork world).gas}
          ((access.output world).toList ++ frame.stack.drop (available cfg opcode.toNat).inputs) := by
  generalize opEq : opcode.toNat = op at *
  have guards : ¬ (decide (frame.stack.length < (available cfg op).inputs) ||
      decide (frame.stack.length-(available cfg op).inputs+(available cfg op).outputs > 1024)) = true := by
    simpa [sane, schema] using fits
  simp only [instructionWithImage, opEq, Nat.not_le_of_gt inImage, fork, Bool.false_and,
    Bool.false_eq_true, ite_false, guards, show (available cfg op).available = true by rw [schema],
    Bool.not_true]
  unfold StorageAccess.decode at decoded
  split at decoded <;> try contradiction
  all_goals
    cases decoded
    simp_all [StorageAccess.stop, StorageAccess.after, StorageAccess.write, StorageAccess.price,
      StorageAccess.output, StorageAccess.read, pureOp, putAccount, warmSlot]
  all_goals repeat' (split <;> simp_all)

end SolarTV.EVM.State
