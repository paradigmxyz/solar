import SolarTV.EVMIR.State.FallthroughPricing

/-! Pair metered physical paths with different control-flow addresses.
Live address differences are confined to checked stack slots. Ordinary
instructions can only carry them, and jumps must consume them as targets. -/

namespace SolarTV.EVM.State.RelocatedPricing
open EvmRules SolarTV.Execution FallthroughPricing

abbrev Addresses := List (Nat × Word)

def patch (frame : Frame) (addresses : Addresses) : Frame :=
  addresses.foldl (fun state (slot, replacement) => SlotCarry.replace state slot replacement) frame

private theorem patch_cons (frame : Frame) (slot : Nat) (word : Word) (rest : Addresses) :
    patch frame ((slot,word)::rest) = patch (SlotCarry.replace frame slot word) rest := rfl

def carry (cfg : Config) (byte : Byte) : Addresses → Option Addresses
  | [] => some []
  | (slot,word)::rest => do
    return (← SlotCarry.nextSlot cfg byte.toNat slot, word) :: (← carry cfg byte rest)

private theorem paid_patched (cfg : Config) (world updated : Journal) (frame after : Frame)
    (size : Nat) (byte : Byte) (imm : Nat → Word) (jumps : Word → Bool)
    (old new : Addresses) (fork : cfg.fork = .cancun)
    (carried : carry cfg byte old = some new)
    (paid : instructionWithImage cfg world frame size byte imm jumps = .ok (.next updated after)) :
    instructionWithImage cfg world (patch frame old) size byte imm jumps =
      .ok (.next updated (patch after new)) := by
  induction old generalizing frame after new with
  | nil =>
    simp [carry] at carried
    subst new
    exact paid
  | cons item rest ih =>
    obtain ⟨slot,word⟩ := item
    cases position : SlotCarry.nextSlot cfg byte.toNat slot with
    | none => simp [carry,position] at carried
    | some output =>
      cases positions : carry cfg byte rest with
      | none => simp [carry,position,positions] at carried
      | some changes =>
        simp [carry,position,positions,Bind.bind,Option.bind] at carried
        subst new
        rw [patch_cons,patch_cons]
        exact ih _ _ changes positions
          (SlotCarry.paid_replaced cfg world updated frame after size byte imm jumps slot output word
            fork position paid)

structure Pair (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame)
    (left right : Nat) (addresses : Addresses) (count : Nat) where
  journal : Journal
  last : Frame
  oldEnd : Nat
  newEnd : Nat
  lastAddresses : Addresses
  debit : Nat
  before : MeteredPrefix cfg world (relocate start old.bytes left)
    journal (relocate last old.bytes oldEnd) count debit
  after : MeteredPrefix cfg world (relocate (patch start addresses) new.bytes right)
    journal (relocate (patch last lastAddresses) new.bytes newEnd) count debit

/-- One checked step on each image with a shared gas debit. -/
abbrev StepPair (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame)
    (left right : Nat) (addresses : Addresses) :=
  Pair cfg old new world start left right addresses 1

private theorem fetched {code : CodeChunks} {pc : Nat} {byte : Byte}
    (found : code.get? pc = some byte) : code.bytes[pc]? = some byte := by
  rwa [← CodeChunks.get_eq]

private theorem pricedStep (cfg : Config) (world live : Journal) (code : CodeChunks)
    (before after : Frame) (left right : Nat) (byte : Byte)
    (fork : cfg.fork = .cancun)
    (found : code.get? left = some byte) (allowed : PrefixPricing.admitted byte.toNat = true)
    (paid : instructionWithImage cfg world (relocate before code.bytes left) code.size byte
      (code.immediate left) (fun target => (code.jumps 0).contains target.toNat) =
      .ok (.next live (relocate after code.bytes right))) :
    MeteredPrefix cfg world (relocate before code.bytes left)
      live (relocate after code.bytes right) 1 (before.gas-after.gas) :=
  .step (PrefixPricing.metered_step cfg world live
    (relocate before code.bytes left) (relocate after code.bytes right) fork
    (by simpa only [relocate,fetched found,Option.getD_some] using allowed)
    ((stepAt cfg world code before left byte found).trans paid)) (.done _ _)

theorem patch_data (frame : Frame) (addresses : Addresses) :
    (patch frame addresses).environment = frame.environment ∧
      (patch frame addresses).memory = frame.memory ∧
      (patch frame addresses).returnData = frame.returnData ∧
      (patch frame addresses).gas = frame.gas := by
  induction addresses generalizing frame with
  | nil => exact ⟨rfl,rfl,rfl,rfl⟩
  | cons head rest ih =>
    obtain ⟨slot,word⟩ := head
    rw [patch_cons]
    exact ih (SlotCarry.replace frame slot word)

/-- One supported data instruction can be executed once. Its passive address
slots are transported by the metered instruction theorem in the second image. -/
def shared (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame)
    (left right : Nat) (addresses : Addresses) (byte : Byte)
    (fork : cfg.fork = .cancun)
    (oldByte : old.get? left = some byte) (newByte : new.get? right = some byte)
    (allowed : admitted byte.toNat = true) :
    Option (StepPair cfg old new world start left right addresses) := do
  if literal : (0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x7f) →
      new.immediate right (byte.toNat-0x5f) = old.immediate left (byte.toNat-0x5f) then
    if fall : fallsThrough cfg byte.toNat start = true then
      match carried : carry cfg byte addresses with
      | none => none
      | some output =>
        let neutral := relocate start [] 0
        let reported := instructionWithImage cfg world neutral 1 byte (old.immediate left) (fun _ => false)
        match paid : reported with
        | .ok (.next live last) =>
          let width := pushWidth byte.toNat
          have original := decoded cfg world neutral 1 old.size byte (old.immediate left)
            (old.immediate left) (fun _ => false) (fun target => (old.jumps 0).contains target.toNat)
            old.bytes left fork (by change 0 < 1; decide) (inImage oldByte) allowed fall (fun _ => rfl)
          have rewrite := decoded cfg world neutral 1 new.size byte (old.immediate left)
            (new.immediate right) (fun _ => false) (fun target => (new.jumps 0).contains target.toNat)
            new.bytes right fork (by change 0 < 1; decide) (inImage newByte) allowed fall literal
          let oldPaid := original.trans (congrArg (mapNext old.bytes (left+1+width)) paid)
          let newPaid := rewrite.trans (congrArg (mapNext new.bytes (right+1+width)) paid)
          have carriedStep := paid_patched cfg world live _ _ new.size byte (new.immediate right)
            (fun target => (new.jumps 0).contains target.toNat) addresses output fork carried newPaid
          have patchRelocate (frame : Frame) (sites : Addresses) (image : List Byte) (pc : Nat) :
              patch (relocate frame image pc) sites = relocate (patch frame sites) image pc := by
            induction sites generalizing frame with
            | nil => rfl
            | cons entry rest ih =>
              obtain ⟨slot,word⟩ := entry
              rw [patch_cons,patch_cons]
              exact ih (SlotCarry.replace frame slot word)
          have lifted := ((congrArg (fun f => instructionWithImage cfg world f new.size byte
            (new.immediate right) (fun target => (new.jumps 0).contains target.toNat))
            (patchRelocate start addresses new.bytes right)).symm.trans carriedStep).trans
            (congrArg (fun f => Except.ok (State.Step.next live f)) (patchRelocate last output new.bytes (right+1+width)))
          let newTrace := pricedStep cfg world live new (patch start addresses) (patch last output) right
            (right+1+width) byte fork newByte (priced allowed) lifted
          return ⟨live,last,left+1+width,right+1+width,output,start.gas-last.gas,
            pricedStep cfg world live old start last left (left+1+width) byte fork oldByte (priced allowed) oldPaid,
            by simpa only [(patch_data start addresses).2.2.2,(patch_data last output).2.2.2] using newTrace⟩
        | _ => none
    else none
  else none

/-- Decode only transfers and PUSHes in the separately checked control step.
These opcodes do not access the world, memory or returndata. -/
def control (byte : Byte) : Bool :=
  byte == 0x56 || byte == 0x57 || (0x60 ≤ byte.toNat && byte.toNat ≤ 0x7f)

private theorem control_priced {byte : Byte} (valid : control byte = true) :
    PrefixPricing.admitted byte.toNat = true := by
  simp only [control, Bool.or_eq_true, Bool.and_eq_true, beq_iff_eq, decide_eq_true_eq] at valid
  rcases valid with (rfl | rfl) | push
  · decide
  · decide
  · simp [PrefixPricing.admitted, push.1, Nat.le_trans push.2 (by decide : 0x7f ≤ 0x9f)]

private theorem control_live (cfg : Config) (world : Journal) (frame : Frame)
    (size : Nat) (byte : Byte) (imm : Nat → Word) (jumps : Word → Bool)
    (fork : cfg.fork = .cancun) (valid : control byte = true) (updated : Journal) (last : Frame)
    (paid : instructionWithImage cfg world frame size byte imm jumps = .ok (.next updated last)) :
    updated = world ∧ last = {frame with stack := last.stack, pc := last.pc, gas := last.gas} := by
  have preAmsterdam : cfg.fork.atLeast .amsterdam = false := by rw [fork]; decide
  simp only [control, Bool.or_eq_true, Bool.and_eq_true, beq_iff_eq, decide_eq_true_eq] at valid
  generalize opcode : byte.toNat = n at *
  have cases : n = 0x56 ∨ n = 0x57 ∨ (0x60 ≤ n ∧ n ≤ 0x7f) := by
    rcases valid with (h | h) | p
    · exact Or.inl (opcode.symm.trans (congrArg BitVec.toNat h))
    · exact Or.inr (Or.inl (opcode.symm.trans (congrArg BitVec.toNat h)))
    · exact Or.inr (Or.inr p)
  have pure : pureOp n = none := by
    unfold pureOp
    split <;> first | rfl | rcases cases with e | e | e <;> omega
  by_cases inside : frame.pc < size
  · have room := Nat.not_le.mpr inside
    by_cases unavailable : (!(available cfg n).available) = true
    · simp [instructionWithImage, opcode, room, unavailable, stepFailed] at paid
    by_cases badStack : (decide (frame.stack.length < (available cfg n).inputs) ||
        decide (frame.stack.length - (available cfg n).inputs + (available cfg n).outputs > 1024)) = true
    · simp only [instructionWithImage, opcode, room, ite_false, ite_eq_right unavailable,
        preAmsterdam, Bool.false_and, Bool.false_eq_true, badStack, ite_true, stepFailed] at paid
      cases paid
    simp only [instructionWithImage, opcode, room, ite_false, ite_eq_right unavailable,
      preAmsterdam, Bool.false_and, Bool.false_eq_true, ite_eq_right badStack, pure] at paid
    rcases cases with rfl | rfl | push
    · simp only [show ¬ (0x60 ≤ (0x56 : Nat) ∧ 0x56 ≤ 0x7f) by decide,
        show ¬ (0x80 ≤ (0x56 : Nat) ∧ 0x56 ≤ 0x9f) by decide, ite_false] at paid
      split at paid <;> try (simp [stepExhausted] at paid)
      split at paid <;> try (simp [stepFailed] at paid)
      obtain ⟨rfl,rfl⟩ := paid
      exact ⟨rfl,rfl⟩
    · simp only [show ¬ (0x60 ≤ (0x57 : Nat) ∧ 0x57 ≤ 0x7f) by decide,
        show ¬ (0x80 ≤ (0x57 : Nat) ∧ 0x57 ≤ 0x9f) by decide, ite_false] at paid
      split at paid <;> try (simp [stepExhausted] at paid)
      split at paid
      · cases paid
        exact ⟨rfl,rfl⟩
      · split at paid <;> try (simp [stepFailed] at paid)
        obtain ⟨rfl,rfl⟩ := paid
        exact ⟨rfl,rfl⟩
    · simp only [ite_eq_left push] at paid
      split at paid <;> try (simp [stepExhausted] at paid)
      obtain ⟨rfl,rfl⟩ := paid
      exact ⟨rfl,rfl⟩
  · rw [instructionWithImage, ite_eq_left (Nat.le_of_not_gt inside)] at paid
    cases paid

/-- Aligned control operations check their actual immediate, jump destination
and stack. Only the stack and successor can change between the two images.
The next data step must carry every differing word as a passive slot. -/
def transfer (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame)
    (left right : Nat) (addresses changes : Addresses) (byte : Byte)
    (fork : cfg.fork = .cancun)
    (oldByte : old.get? left = some byte) (newByte : new.get? right = some byte)
    (valid : control byte = true) :
    Option (StepPair cfg old new world start left right addresses) := do
  let oldFrame := relocate start old.bytes left
  let newFrame := relocate (patch start addresses) new.bytes right
  match h₁ : instructionWithImage cfg world oldFrame old.size byte (old.immediate left)
    (fun target => (old.jumps 0).contains target.toNat) with
  | .ok (.next oldWorld lastOld) =>
    match h₂ : instructionWithImage cfg world newFrame new.size byte (new.immediate right)
      (fun target => (new.jumps 0).contains target.toNat) with
    | .ok (.next newWorld lastNew) =>
      if fit : lastNew.stack = (patch lastOld changes).stack ∧ lastNew.gas = lastOld.gas then
        have original := control_live cfg world oldFrame old.size byte (old.immediate left)
          (fun target => (old.jumps 0).contains target.toNat) fork valid oldWorld lastOld h₁
        have rewritten := control_live cfg world newFrame new.size byte (new.immediate right)
          (fun target => (new.jumps 0).contains target.toNat) fork valid newWorld lastNew h₂
        have shape₁ : lastOld = relocate lastOld old.bytes lastOld.pc := by
          rw [original.2]
          rfl
        have shape₂ : lastNew = relocate (patch lastOld changes) new.bytes lastNew.pc := by
          have oldData : lastOld.environment = start.environment ∧
              lastOld.memory = start.memory ∧ lastOld.returnData = start.returnData := by
            have env := congrArg Frame.environment original.2
            have mem := congrArg Frame.memory original.2
            have ret := congrArg Frame.returnData original.2
            exact ⟨env,mem,ret⟩
          obtain ⟨env₁,mem₁,ret₁,_⟩ := patch_data start addresses
          obtain ⟨env₂,mem₂,ret₂,gas₂⟩ := patch_data lastOld changes
          refine rewritten.2.trans ?_
          simp only [newFrame,relocate,fit.1,fit.2,env₁,mem₁,ret₁,env₂,mem₂,ret₂,gas₂,
            oldData.1,oldData.2.1,oldData.2.2]
        let newTrace := pricedStep cfg world world new (patch start addresses) (patch lastOld changes) right
          lastNew.pc byte fork newByte (control_priced valid) (by
            have updated := h₂.trans (congrArg (fun w => Except.ok (State.Step.next w lastNew)) rewritten.1)
            rwa [← shape₂])
        return ⟨world,lastOld,lastOld.pc,lastNew.pc,changes,start.gas-lastOld.gas,
          pricedStep cfg world world old start lastOld left lastOld.pc byte fork oldByte (control_priced valid)
            (by
              have updated := h₁.trans (congrArg (fun w => Except.ok (State.Step.next w lastOld)) original.1)
              rwa [← shape₁]),
          by simpa only [(patch_data start addresses).2.2.2,(patch_data lastOld changes).2.2.2] using newTrace⟩
      else none
    | _ => none
  | _ => none

/-- Validate next PCs against the emitted control flow. A control row may
propose a changed stack slot at its successor. The kernel checks it by
executing both physical control instructions. -/
structure Cut where
  before : Nat
  after : Nat
  control : Option Addresses := none

def replay (cfg : Config) (old new : CodeChunks) (fork : cfg.fork = .cancun) :
    (cuts : List Cut) → (world : Journal) → (start : Frame) →
    (left right : Nat) → (addresses : Addresses) →
    Option (Pair cfg old new world start left right addresses cuts.length)
  | [], world, start, left, right, addresses =>
    some ⟨world,start,left,right,addresses,0,.done _ _,.done _ _⟩
  | cut::rest, world, start, left, right, addresses => do
    if left != cut.before || right != cut.after then none else
      let next ← match h₁ : old.get? left with
        | some byte =>
          if h₂ : new.get? right = some byte then
            match cut.control with
            | none =>
              if ok : admitted byte.toNat = true then
                shared cfg old new world start left right addresses byte fork h₁ h₂ ok
              else none
            | some changes =>
              if ok : control byte = true then
                transfer cfg old new world start left right addresses changes byte fork h₁ h₂ ok
              else none
          else none
        | none => none
      let tail ← replay cfg old new fork rest next.journal next.last next.oldEnd next.newEnd next.lastAddresses
      return ⟨tail.journal,tail.last,tail.oldEnd,tail.newEnd,tail.lastAddresses,next.debit+tail.debit,
        by simpa only [Nat.add_comm 1, List.length_cons] using next.before.append tail.before,
        by simpa only [Nat.add_comm 1, List.length_cons] using next.after.append tail.after⟩

end SolarTV.EVM.State.RelocatedPricing
