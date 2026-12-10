import SolarTV.EVMIR.State.ControlFlow
import SolarTV.EVMIR.State.PrefixPricing

/-! Check a single distinguished stack word without evaluating it. Ordinary
instructions may read the other operands. Stack shuffles may move the word
but the certificate rejects a duplication of the word itself. -/

namespace SolarTV.EVM.State.SlotCarry
open EvmRules SolarTV.Execution

def replace (frame : Frame) (slot : Nat) (value : Word) : Frame :=
  {frame with stack := frame.stack.set slot value}

private def mapAction (slot : Nat) (value : Word) : Action → Action
  | .ok (.next world frame) => .ok (.next world (replace frame slot value))
  | other => other

private theorem map_action_ite (slot : Nat) (value : Word) (condition : Prop)
    [Decidable condition] (yes no : Action) :
    mapAction slot value (if condition then yes else no) =
      if condition then mapAction slot value yes else mapAction slot value no := by
  split <;> rfl

private def swapSlot (d slot : Nat) : Nat :=
  if slot = 0 then d+1 else if slot = d+1 then 0 else slot

private theorem dup_replace (ctx : EVM.Context) (d : Fin 256) (s : EVM.Stack)
    (slot : Nat) (v : Word) (safe : slot ≠ d.val) :
    EVM.step ctx (.dup d) (s.set slot v) =
      (EVM.step ctx (.dup d) s).map (fun out => out.set (slot+1) v) := by
  simp only [EVM.step, List.getElem?_set_ne safe, Option.map_map, Function.comp_def, List.set_cons_succ]

private theorem swap_replace (ctx : EVM.Context) (d : Fin 256) (s : EVM.Stack)
    (slot : Nat) (v : Word) :
    EVM.step ctx (.swap d) (s.set slot v) =
      (EVM.step ctx (.swap d) s).map (fun out => out.set (swapSlot d.val slot) v) := by
  cases s with
  | nil => simp [EVM.step]
  | cons top tail =>
    cases idx : tail[d.val]? with
    | none =>
      have absent := List.getElem?_eq_none_iff.mp idx
      cases slot with
      | zero => simp [EVM.step, idx]
      | succ slot =>
        have gone : (tail.set slot v)[d.val]? = none := by simpa using absent
        simp [EVM.step, idx, gone]
    | some distant =>
      have fits := (List.getElem?_eq_some_iff.mp idx).1
      cases slot with
      | zero => simp [EVM.step, idx, swapSlot, List.set_set]
      | succ slot =>
        by_cases same : slot = d.val
        · subst slot
          simp [EVM.step, swapSlot, fits, List.set_set]
        · simp [EVM.step, idx, swapSlot, same, List.getElem?_set_ne same, List.set_comm _ _ same]

private theorem pure_replace (opcode : Nat) (op : EVM.Op) (decoded : pureOp opcode = some op)
    (ctx : EVM.Context) (s : EVM.Stack) (slot : Nat) (v : Word) (safe : pureInputs op ≤ slot) :
    (EVM.step ctx op (s.set slot v)) =
      (EVM.step ctx op s).map (fun out => out.set (slot-pureInputs op+1) v) := by
  unfold pureOp at decoded
  split at decoded <;> try contradiction
  all_goals
    cases decoded
    obtain ⟨offset, rfl⟩ := Nat.exists_eq_add_of_le safe
    simp only [Nat.add_sub_cancel_left, pureInputs]
    rw [Nat.add_comm _ offset]
    rcases s with _ | ⟨a,_ | ⟨b,_ | ⟨c,rest⟩⟩⟩ <;> rfl

private def ordinaryOutputs (opcode : Nat) : Option Nat :=
  if [0x33,0x34,0x35,0x36,0x37,0x3b,0x3d,0x3e,0x50,0x51,0x52,0x56,0x57,0x5b,0x5f].contains opcode
  then some (if noResult opcode then 0 else 1)
  else none

/-- Decode the output position of the word using the actual byte and stack
admission schema. An instruction that can use the distinguished word has
no certificate. -/
def nextSlot (cfg : Config) (opcode slot : Nat) : Option Nat :=
  if let some op := pureOp opcode then
    if pureInputs op ≤ slot && (opcode != 0x0a || 2 ≤ slot) then some (slot-pureInputs op+1) else none
  else if 0x60 ≤ opcode ∧ opcode ≤ 0x7f then some (slot+1)
  else if 0x80 ≤ opcode ∧ opcode ≤ 0x8f then
    if slot ≠ opcode-0x80 then some (slot+1) else none
  else if 0x90 ≤ opcode ∧ opcode ≤ 0x9f then some (swapSlot (opcode-0x90) slot)
  else if (available cfg opcode).inputs ≤ slot then
    (ordinaryOutputs opcode).map (fun count => slot-(available cfg opcode).inputs+count)
  else none

set_option maxRecDepth 4096 in
set_option maxHeartbeats 6000000 in
theorem decoded (cfg : Config) (world : Journal) (frame : Frame)
    (length : Nat) (byte : Byte) (immediate : Nat → Word) (jump : Word → Bool)
    (slot output : Nat) (v : Word)
    (fork : cfg.fork = .cancun) (checked : nextSlot cfg byte.toNat slot = some output) :
    instructionWithImage cfg world (replace frame slot v) length byte immediate jump =
      mapAction output v (instructionWithImage cfg world frame length byte immediate jump) := by
  generalize byteEq : byte.toNat = opcode at *
  have preAmsterdam : cfg.fork.atLeast .amsterdam = false := by rw [fork]; decide
  simp only [instructionWithImage, replace, List.length_set, byteEq, preAmsterdam,
    Bool.false_and, Bool.false_eq_true, ite_false]
  by_cases outside : frame.pc ≥ length
  · simp only [outside, ite_true]
    rfl
  simp only [ite_eq_right outside]
  by_cases unavailable : (!(available cfg opcode).available) = true
  · simp only [unavailable, ite_true]
    rfl
  simp only [ite_eq_right unavailable]
  by_cases badStack : (decide (frame.stack.length < (available cfg opcode).inputs) ||
      decide (frame.stack.length - (available cfg opcode).inputs + (available cfg opcode).outputs > 1024)) = true
  · simp only [badStack, ite_true]
    rfl
  simp only [ite_eq_right badStack]
  cases pure : pureOp opcode with
  | some op =>
    simp only [nextSlot, pure] at checked
    split at checked
    · rename_i usable
      have ⟨live, exp⟩ := Bool.and_eq_true_iff.mp usable
      have ar : pureInputs op ≤ slot := of_decide_eq_true live
      cases checked
      have exponent : opcode = 0x0a → 1 ≠ slot := by
        intro h
        simp [h] at exp
        omega
      have dynamic :
          (if opcode = 0x0a then (available cfg opcode).dynamic *
            ((256 - ((frame.stack.set slot v)[1]?.getD 0).clz.toNat + 7) / 8) else 0) =
          (if opcode = 0x0a then (available cfg opcode).dynamic *
            ((256 - (frame.stack[1]?.getD 0).clz.toNat + 7) / 8) else 0) := by
        split
        · rename_i h
          rw [List.getElem?_set_ne (Ne.symm (exponent h))]
        · rfl
      simp only [dynamic, map_action_ite, pure_replace _ _ pure _ _ _ _ ar]
      by_cases paid : frame.gas < (available cfg opcode).base +
          (if opcode = 0x0a then (available cfg opcode).dynamic *
            ((256 - (frame.stack[1]?.getD 0).clz.toNat + 7) / 8) else 0)
      · simp only [paid, ite_true]
        rfl
      simp only [paid, ite_false]
      cases EVM.step (.ofEnvironment frame.environment frame.returnData) op frame.stack <;> rfl
    · contradiction
  | none =>
    simp only [nextSlot, pure] at checked
    by_cases range : 0x60 ≤ opcode ∧ opcode ≤ 0x7f
    · simp only [ite_eq_left range, Option.some.injEq] at checked ⊢
      subst output
      simp only [map_action_ite]
      split <;> rfl
    · simp only [ite_eq_right range]
      by_cases shuffle : 0x80 ≤ opcode ∧ opcode ≤ 0x9f
      · simp only [ite_eq_left shuffle]
        by_cases dup : opcode < 0x90
        · have dupRange : 0x80 ≤ opcode ∧ opcode ≤ 0x8f := by omega
          simp only [ite_eq_right range, ite_eq_left dupRange] at checked
          split at checked
          · rename_i unchanged
            cases checked
            simp only [dup, ite_true, map_action_ite]
            rw [dup_replace _ ⟨opcode - 0x80, by omega⟩ _ _ _ unchanged]
            split
            · rfl
            · cases EVM.step ⟨0, 0, 0, [], 0⟩ (.dup ⟨opcode - 0x80, by omega⟩) frame.stack <;> rfl
          · contradiction
        · have notDup : ¬ (0x80 ≤ opcode ∧ opcode ≤ 0x8f) := by omega
          have swap : 0x90 ≤ opcode ∧ opcode ≤ 0x9f := by omega
          simp only [ite_eq_right range, ite_eq_right notDup, ite_eq_left swap] at checked
          cases checked
          simp only [dup, ite_false, map_action_ite, swap_replace]
          split
          · rfl
          · cases EVM.step ⟨0, 0, 0, [], 0⟩ (.swap ⟨opcode - 0x90, by omega⟩) frame.stack <;> rfl
      · simp only [ite_eq_right shuffle]
        clear byteEq
        have noDup : ¬ (0x80 ≤ opcode ∧ opcode ≤ 0x8f) := by omega
        have noSwap : ¬ (0x90 ≤ opcode ∧ opcode ≤ 0x9f) := by omega
        simp only [ite_eq_right range, ite_eq_right noDup, ite_eq_right noSwap] at checked
        split at checked
        · rename_i safe
          have sameInputs := List.take_set_of_le (a := v) (l := frame.stack) safe
          have sameTail : (frame.stack.set slot v).drop (available cfg opcode).inputs =
              (frame.stack.drop (available cfg opcode).inputs).set (slot-(available cfg opcode).inputs) v := by
            rw [List.drop_set, ite_eq_right (Nat.not_lt.mpr safe)]
          simp only [sameInputs, sameTail]
          have cases :
              opcode = 0x33 ∨ opcode = 0x34 ∨ opcode = 0x35 ∨ opcode = 0x36 ∨ opcode = 0x37 ∨
              opcode = 0x3b ∨ opcode = 0x3d ∨ opcode = 0x3e ∨ opcode = 0x50 ∨ opcode = 0x51 ∨
              opcode = 0x52 ∨ opcode = 0x56 ∨ opcode = 0x57 ∨ opcode = 0x5b ∨ opcode = 0x5f := by
            have admitted := Option.isSome_of_eq_some checked
            unfold ordinaryOutputs at admitted
            split at admitted
            · rename_i present
              simpa using present
            · contradiction
          rcases cases with h | h | h | h | h | h | h | h | h | h | h | h | h | h | h <;> subst opcode <;>
            simp [ordinaryOutputs, noResult] at checked <;> subst output <;>
            simp [mapAction, next, replace, withMemory, Bind.bind, Except.bind]
          all_goals
            repeat' first | rfl | split
        · contradiction

/-- Transport a paid physical step at any value of the tracked word. -/
theorem paid_replaced (cfg : Config) (world updated : Journal) (frame after : Frame)
    (size : Nat) (byte : Byte) (immediate : Nat → Word) (jump : Word → Bool)
    (slot output : Nat) (word : Word) (fork : cfg.fork = .cancun)
    (carried : nextSlot cfg byte.toNat slot = some output)
    (paid : instructionWithImage cfg world frame size byte immediate jump = .ok (.next updated after)) :
    instructionWithImage cfg world (replace frame slot word) size byte immediate jump =
      .ok (.next updated (replace after output word)) := by
  rw [decoded _ _ _ _ _ _ _ _ _ _ fork carried, paid]
  rfl

/-- A metered prefix whose path and charge are unchanged for every
replacement of the distinguished input word. -/
structure Prefix (cfg : Config) (world : Journal) (frame : Frame) (slot : Nat) where
  journal : Journal
  last : Frame
  lastSlot : Nat
  work : Nat
  debit : Nat
  image : last.code = frame.code
  checked : ∀ word, MeteredPrefix cfg world (replace frame slot word)
    journal (replace last lastSlot word) work debit

private theorem instructionAt (cfg : Config) (world : Journal) (frame : Frame) (code : CodeChunks)
    (image : frame.code = code.bytes) {byte : Byte} (found : code.get? frame.pc = some byte) :
    instruction cfg world frame = instructionWithImage cfg world frame code.size byte
      (code.immediate frame.pc) (fun target => (code.jumps 0).contains target.toNat) := by
  have decode := code.instruction_eq cfg world frame
  have same : ({frame with code := code.bytes} : Frame) = frame := by cases frame; simp_all
  rw [same, found, Option.getD_some] at decode
  exact decode

/-- Follow the reference execution to the indicated boundary. The certificate
uses the ordinary decoder and refuses any instruction which reads the word. -/
def scan (cfg : Config) (code : CodeChunks) (fork : cfg.fork = .cancun)
    (boundary : Byte → Bool) (fuel : Nat) (world : Journal) (frame : Frame) (slot : Nat)
    (image : frame.code = code.bytes) : Option (Prefix cfg world frame slot) :=
  match found : code.get? frame.pc with
  | none => none
  | some byte => do
    if boundary byte then
      return ⟨world,frame,slot,0,0,rfl,fun _ => .done _ _⟩
    else
      match fuel with
      | 0 => none
      | fuel+1 =>
        if allowed : PrefixPricing.admitted byte.toNat = true then
          match carried : nextSlot cfg byte.toNat slot with
          | none => none
          | some output =>
            let action := instructionWithImage cfg world frame code.size byte
              (code.immediate frame.pc) (fun target => (code.jumps 0).contains target.toNat)
            match ran : action with
            | .ok (.next nextWorld nextFrame) =>
              have step := (instructionAt cfg world frame code image found).trans ran
              have nextImage := (instruction_control cfg world frame frame.code.length
                (frame.code[frame.pc]?.getD 0) (pushValue frame.code frame.pc) (validJump frame.code)
                (.next nextWorld nextFrame) nextFrame step rfl).2.2.1
              let rest ← scan cfg code fork boundary fuel nextWorld nextFrame output (nextImage.trans image)
              return ⟨rest.journal,rest.last,rest.lastSlot,rest.work+1,
                (frame.gas-nextFrame.gas)+rest.debit,rest.image.trans nextImage,fun word => by
                  have transported := decoded cfg world frame code.size byte
                    (code.immediate frame.pc) (fun target => (code.jumps 0).contains target.toNat)
                    slot output word fork carried
                  change _ = mapAction output word action at transported
                  rw [ran] at transported
                  have changed := (instructionAt cfg world (replace frame slot word) code image found).trans transported
                  have fetched : frame.code[frame.pc]? = some byte := by
                    rw [image, ← CodeChunks.get_eq, found]
                  exact .step (PrefixPricing.metered_step cfg world nextWorld
                    (replace frame slot word) (replace nextFrame output word) fork
                    (by change PrefixPricing.admitted (frame.code[frame.pc]?.getD 0).toNat = true
                        simpa [fetched] using allowed) changed) (rest.checked word)⟩
            | _ => none
        else none

end SolarTV.EVM.State.SlotCarry
