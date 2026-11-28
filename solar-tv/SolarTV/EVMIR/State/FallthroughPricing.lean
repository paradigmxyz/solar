import SolarTV.EVMIR.State.SlotCarry

/-! Replay an ordinary fallthrough instruction at a different physical
position. A conditional branch must use its fallthrough edge. Memory and
account pricing use the full live state, including dynamic copy lengths. -/

namespace SolarTV.EVM.State.FallthroughPricing
open EvmRules SolarTV.Execution

def relocate (frame : Frame) (image : List Byte) (pc : Nat) : Frame :=
  {frame with code := image, pc}

private def mapNext (image : List Byte) (pc : Nat) : Action → Action
  | .ok (.next world frame) => .ok (.next world (relocate frame image pc))
  | other => other

private theorem map_if (image : List Byte) (pc : Nat) (test : Prop) [Decidable test]
    (yes no : Action) :
    mapNext image pc (if test then yes else no) =
      if test then mapNext image pc yes else mapNext image pc no := by
  split <;> rfl

/-- These ordinary operations only observe supplied data operands.
The trace construction additionally checks their actual stack and gas rules. -/
def admitted (opcode : Nat) : Bool :=
  (pureOp opcode).isSome || (0x60 ≤ opcode && opcode ≤ 0x9f) ||
    [0x30,0x33,0x34,0x35,0x36,0x37,0x3b,0x3d,0x3e,0x50,0x51,0x52,0x57,0x5b,0x5f,0xa3].contains opcode

theorem priced {opcode : Nat} (allowed : admitted opcode = true) :
    PrefixPricing.admitted opcode = true := by
  simp only [admitted, PrefixPricing.admitted, Bool.or_eq_true, List.contains_cons,
    List.contains_nil, Bool.or_false, beq_iff_eq] at *
  grind

/-- Check the data operand consumed by JUMPI. Ordinary instructions are
always eligible, and a taken branch needs a separate CFG certificate. -/
def fallsThrough (cfg : Config) (opcode : Nat) (frame : Frame) : Bool :=
  opcode != 0x57 || (frame.stack.take (available cfg opcode).inputs)[1]?.getD 0 == 0

set_option maxRecDepth 8192 in
set_option maxHeartbeats 4000000 in
private theorem decoded (cfg : Config) (world : Journal) (frame : Frame)
    (oldSize newSize : Nat) (byte : Byte)
    (oldImm newImm : Nat → Word) (oldJump newJump : Word → Bool)
    (image : List Byte) (pc : Nat) (fork : cfg.fork = .cancun)
    (oldInside : frame.pc < oldSize) (newInside : pc < newSize)
    (allowed : admitted byte.toNat = true)
    (fall : fallsThrough cfg byte.toNat frame = true)
    (literal : (0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x7f) →
      newImm (byte.toNat-0x5f) = oldImm (byte.toNat-0x5f)) :
    instructionWithImage cfg world (relocate frame image pc) newSize byte newImm newJump =
      mapNext image (pc+1+pushWidth byte.toNat)
        (instructionWithImage cfg world frame oldSize byte oldImm oldJump) := by
  generalize opcodeEq : byte.toNat = opcode at *
  have preAmsterdam : cfg.fork.atLeast .amsterdam = false := by rw [fork]; decide
  simp only [instructionWithImage, relocate, opcodeEq, preAmsterdam, Bool.false_and,
    Bool.false_eq_true, ite_false, ite_eq_right (Nat.not_le.mpr oldInside),
    ite_eq_right (Nat.not_le.mpr newInside)]
  by_cases unavailable : (!(available cfg opcode).available) = true
  · simp only [unavailable, ite_true]
    rfl
  simp only [ite_eq_right unavailable]
  by_cases badStack : (decide (frame.stack.length < (available cfg opcode).inputs) ||
      decide (frame.stack.length - (available cfg opcode).inputs + (available cfg opcode).outputs > 1024)) = true
  · simp only [badStack, ite_true]
    rfl
  simp only [ite_eq_right badStack]
  by_cases push : 0x60 ≤ opcode ∧ opcode ≤ 0x7f
  · have pure : pureOp opcode = none := by
      unfold pureOp
      split <;> first | rfl | omega
    have width : pushWidth opcode = opcode-0x5f := by simp [pushWidth, ite_eq_left push]
    simp only [pure, ite_eq_left push, width, literal push, map_if]
    split <;> rfl
  have width : pushWidth opcode = 0 := by simp [pushWidth, ite_eq_right push]
  simp only [width, Nat.add_zero]
  cases pure : pureOp opcode with
  | some op =>
    simp only [map_if]
    by_cases short : frame.gas < (available cfg opcode).base +
        (if opcode = 0x0a then (available cfg opcode).dynamic *
          ((256 - (frame.stack[1]?.getD 0).clz.toNat + 7) / 8) else 0)
    · simp only [short, ite_true]
      rfl
    · simp only [short, ite_false]
      cases EVM.step (.ofEnvironment frame.environment frame.returnData) op frame.stack <;> rfl
  | none =>
    simp only [ite_eq_right push]
    by_cases shuffle : 0x80 ≤ opcode ∧ opcode ≤ 0x9f
    · simp only [ite_eq_left shuffle, map_if]
      split
      · rfl
      · split <;> rfl
    simp only [ite_eq_right shuffle]
    clear opcodeEq
    have noPushOrShuffle : ¬(0x60 ≤ opcode ∧ opcode ≤ 0x9f) := by omega
    have cases : opcode = 0x30 ∨ opcode = 0x33 ∨ opcode = 0x34 ∨ opcode = 0x35 ∨
        opcode = 0x36 ∨ opcode = 0x37 ∨ opcode = 0x3b ∨ opcode = 0x3d ∨ opcode = 0x3e ∨
        opcode = 0x50 ∨ opcode = 0x51 ∨ opcode = 0x52 ∨ opcode = 0x57 ∨ opcode = 0x5b ∨
        opcode = 0x5f ∨ opcode = 0xa3 := by
      simpa [admitted,pure,Bool.or_eq_true,decide_eq_true_eq,noPushOrShuffle] using allowed
    rcases cases with h | h | h | h | h | h | h | h | h | h | h | h | h | h | h | h <;>
      subst opcode <;> simp [fallsThrough] at fall <;>
      simp [mapNext, next, relocate, withMemory, Bind.bind, Except.bind, fall]
    all_goals repeat' first | rfl | split

/-- A paired run binds both physical images and each PUSH operand before
evaluating the state. The length counts decoded instructions. -/
inductive Tape (old new : CodeChunks) : Nat → Nat → Nat → Nat → Nat → Type where
  | done (oldPc newPc : Nat) : Tape old new oldPc newPc oldPc newPc 0
  | step {oldPc newPc oldEnd newEnd count}
      (byte : Byte)
      (oldByte : old.get? oldPc = some byte)
      (newByte : new.get? newPc = some byte)
      (allowed : admitted byte.toNat = true)
      (literal : (0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x7f) →
        new.immediate newPc (byte.toNat-0x5f) = old.immediate oldPc (byte.toNat-0x5f))
      (rest : Tape old new (oldPc+1+pushWidth byte.toNat) (newPc+1+pushWidth byte.toNat)
        oldEnd newEnd count) :
      Tape old new oldPc newPc oldEnd newEnd (count+1)

def Tape.bind (old new : CodeChunks) (oldEnd newEnd : Nat) :
    (count oldPc newPc : Nat) → Option (Tape old new oldPc newPc oldEnd newEnd count)
  | 0, oldPc, newPc =>
    if a : oldPc = oldEnd then
      if b : newPc = newEnd then some (a ▸ b ▸ .done oldPc newPc)
      else none
    else none
  | count+1, oldPc, newPc => do
    match found : old.get? oldPc with
    | none => none
    | some byte =>
      if checked : new.get? newPc = some byte ∧ admitted byte.toNat = true ∧
          (0x60 ≤ byte.toNat ∧ byte.toNat ≤ 0x7f →
            new.immediate newPc (byte.toNat-0x5f) = old.immediate oldPc (byte.toNat-0x5f)) then
        let width := pushWidth byte.toNat
        let tail ← Tape.bind old new oldEnd newEnd count (oldPc+1+width) (newPc+1+width)
        return .step byte found checked.1 checked.2.1 checked.2.2 tail
      else none

structure Prefix (cfg : Config) (old new : CodeChunks) (world : Journal) (start : Frame)
    (oldPc newPc oldEnd newEnd count slot : Nat) where
  journal : Journal
  last : Frame
  lastSlot : Nat
  debit : Nat
  before : ∀ word, MeteredPrefix cfg world
    (relocate (SlotCarry.replace start slot word) old.bytes oldPc)
    journal (relocate (SlotCarry.replace last lastSlot word) old.bytes oldEnd) count debit
  after : ∀ word, MeteredPrefix cfg world
    (relocate (SlotCarry.replace start slot word) new.bytes newPc)
    journal (relocate (SlotCarry.replace last lastSlot word) new.bytes newEnd) count debit

private theorem fetched {code : CodeChunks} {pc : Nat} {byte : Byte}
    (found : code.get? pc = some byte) : code.bytes[pc]? = some byte := by
  rwa [← CodeChunks.get_eq]

private theorem inImage {code : CodeChunks} {pc : Nat} {byte : Byte}
    (found : code.get? pc = some byte) : pc < code.size := by
  rw [← CodeChunks.size_eq]
  exact (List.getElem?_eq_some_iff.mp (fetched found)).1

private theorem stepAt (cfg : Config) (world : Journal) (code : CodeChunks) (start : Frame)
    (pc : Nat) (byte : Byte) (found : code.get? pc = some byte) :
    instruction cfg world (relocate start code.bytes pc) =
      instructionWithImage cfg world (relocate start code.bytes pc) code.size byte
        (code.immediate pc) (fun target => (code.jumps 0).contains target.toNat) := by
  simpa only [relocate, found, Option.getD_some] using
    (code.instruction_eq cfg world (relocate start code.bytes pc))

/-- Compute a shared sequence of states. Successful reference steps yield
two physical steps with the same debit for every tracked word. A taken
branch, consumed word, model error, or short reference balance declines. -/
def Tape.replay {old new : CodeChunks} (cfg : Config) (fork : cfg.fork = .cancun)
    {oldPc newPc oldEnd newEnd count : Nat} (tape : Tape old new oldPc newPc oldEnd newEnd count)
    (world : Journal) (start : Frame) (slot : Nat) :
    Option (Prefix cfg old new world start oldPc newPc oldEnd newEnd count slot) :=
  match tape with
  | .done _ _ => some ⟨world,start,slot,0,fun _ => .done _ _,fun _ => .done _ _⟩
  | @Tape.step _ _ oldPc newPc _ _ _ byte oldByte newByte allowed literal rest =>
    if fall : fallsThrough cfg byte.toNat start = true then
      match carried : SlotCarry.nextSlot cfg byte.toNat slot with
      | none => none
      | some output =>
        let neutral := relocate start [] 0
        let reported := instructionWithImage cfg world neutral 1 byte (old.immediate oldPc) (fun _ => false)
        match paid : reported with
        | .ok (.next updated nextFrame) => do
          let width := pushWidth byte.toNat
          have oldDecoded := decoded cfg world neutral 1 old.size byte (old.immediate oldPc)
            (old.immediate oldPc) (fun _ => false) (fun target => (old.jumps 0).contains target.toNat)
            old.bytes oldPc fork (by change 0 < 1; decide) (inImage oldByte) allowed fall (fun _ => rfl)
          have newDecoded := decoded cfg world neutral 1 new.size byte (old.immediate oldPc)
            (new.immediate newPc) (fun _ => false) (fun target => (new.jumps 0).contains target.toNat)
            new.bytes newPc fork (by change 0 < 1; decide) (inImage newByte) allowed fall literal
          let result ← rest.replay cfg fork updated nextFrame output
          have step {code : CodeChunks} {pc : Nat} (found : code.get? pc = some byte)
              (same : instructionWithImage cfg world (relocate start code.bytes pc) code.size byte
                (code.immediate pc) (fun target => (code.jumps 0).contains target.toNat) =
                mapNext code.bytes (pc+1+width) reported) (word : Word) :=
            (stepAt cfg world code (SlotCarry.replace start slot word) pc byte found).trans
              (SlotCarry.paid_replaced cfg world updated (relocate start code.bytes pc)
                (relocate nextFrame code.bytes (pc+1+width)) code.size byte (code.immediate pc)
                (fun target => (code.jumps 0).contains target.toNat) slot output word fork carried
                (same.trans (congrArg (mapNext code.bytes (pc+1+width)) paid)))
          return ⟨result.journal,result.last,result.lastSlot,(start.gas-nextFrame.gas)+result.debit,
            fun word => .step (PrefixPricing.metered_step cfg world updated
              (relocate (SlotCarry.replace start slot word) old.bytes oldPc)
              (relocate (SlotCarry.replace nextFrame output word) old.bytes (oldPc+1+width)) fork
              (by simpa only [relocate,SlotCarry.replace,fetched oldByte,Option.getD_some] using priced allowed)
              (step oldByte oldDecoded word)) (result.before word),
            fun word => .step (PrefixPricing.metered_step cfg world updated
              (relocate (SlotCarry.replace start slot word) new.bytes newPc)
              (relocate (SlotCarry.replace nextFrame output word) new.bytes (newPc+1+width)) fork
              (by simpa only [relocate,SlotCarry.replace,fetched newByte,Option.getD_some] using priced allowed)
              (step newByte newDecoded word)) (result.after word)⟩
        | _ => none
    else none

end SolarTV.EVM.State.FallthroughPricing
