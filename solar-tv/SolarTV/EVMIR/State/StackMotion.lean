import SolarTV.EVMIR.State.Interpreter

/-! Stack effects for physical control-flow proofs. A replacement retains the
suffix below the consumed operands. PUSH, DUP and SWAP retain exact words,
and word arithmetic with known operands can resolve a computed JUMP. -/

namespace SolarTV.EVM.State
open EvmRules

inductive StackMotion where
  | push (word : Word) (inputs : Nat)
  | dup (depth : Fin 256)
  | swap (depth : Fin 256)
  | replace (inputs outputs : Nat)
  | binary (eval : Word → Word → Word)

def StackMotion.realizes (motion : StackMotion) (before after : EVM.Stack) : Prop :=
  match motion with
  | .push word inputs => after = word :: before.drop inputs
  | .dup depth => EVM.step ⟨0,0,0,[],0⟩ (.dup depth) before = some after
  | .swap depth => EVM.step ⟨0,0,0,[],0⟩ (.swap depth) before = some after
  | .replace inputs outputs =>
    ∃ words : EVM.Stack, words.length = outputs ∧ after = words ++ before.drop inputs
  | .binary eval =>
    ∃ first second tail, before = first :: second :: tail ∧ after = eval first second :: tail

@[simp] theorem StackMotion.push_realizes (value : Word) (inputs : Nat) (before after : EVM.Stack) :
    (.push value inputs : StackMotion).realizes before after ↔
      after = value :: before.drop inputs :=
  Iff.rfl

@[simp] theorem StackMotion.replace_zero (inputs : Nat) (before after : EVM.Stack) :
    (.replace inputs 0 : StackMotion).realizes before after ↔ after = before.drop inputs := by
  simp [StackMotion.realizes]

@[simp] theorem StackMotion.replace_one (inputs : Nat) (before after : EVM.Stack) :
    (.replace inputs 1 : StackMotion).realizes before after ↔
      ∃ word, after = word :: before.drop inputs := by
  constructor
  · rintro ⟨words,length,rfl⟩
    obtain ⟨word,rfl⟩ := List.length_eq_one_iff.mp length
    exact ⟨word,rfl⟩
  · rintro ⟨word,rfl⟩
    exact ⟨[word],rfl,rfl⟩

abbrev KnownStack := List (Option Word)

def KnownStack.word (words : KnownStack) (depth : Nat) : Option Word :=
  words[depth]?.join

def KnownStack.matches (words : KnownStack) (stack : EVM.Stack) : Prop :=
  ∀ depth word, words.word depth = some word → stack[depth]? = some word

theorem KnownStack.empty_matches (stack : EVM.Stack) : KnownStack.matches [] stack := by
  simp [KnownStack.matches, KnownStack.word]

private def swappedIndex (index depth : Nat) : Nat :=
  if index = 0 then depth else if index = depth then 0 else index

/-- The pre-instruction position of a word carried without computation.
Results made by the instruction have no source position. -/
def StackMotion.source (motion : StackMotion) (depth : Nat) : Option Nat :=
  match motion with
  | .push _ inputs => if depth = 0 then none else some (depth-1+inputs)
  | .dup index => some (if depth = 0 then index.val else depth-1)
  | .swap index => some (swappedIndex depth (index.val+1))
  | .replace inputs outputs => if depth < outputs then none else some (depth-outputs+inputs)
  | .binary _ => if depth = 0 then none else some (depth+1)

theorem StackMotion.source_sound (motion : StackMotion) (before after : EVM.Stack)
    (depth sourceDepth : Nat) (realized : motion.realizes before after)
    (source : motion.source depth = some sourceDepth) :
    after[depth]? = before[sourceDepth]? := by
  cases motion with
  | push word inputs =>
    subst after
    cases depth <;> simp_all [StackMotion.source, List.getElem?_drop, Nat.add_comm]
  | dup index =>
    simp only [StackMotion.realizes, EVM.step] at realized
    cases read : before[index.val]? with
    | none => simp [read] at realized
    | some value =>
      simp only [read, Option.map_some, Option.some.injEq] at realized
      subst after
      cases depth <;> simp_all [StackMotion.source]
  | swap index =>
    cases before with
    | nil => simp [StackMotion.realizes, EVM.step] at realized
    | cons top tail =>
      simp only [StackMotion.realizes, EVM.step] at realized
      cases read : tail[index.val]? with
      | none => simp [read] at realized
      | some value =>
        simp only [read, Option.map_some, Option.some.injEq] at realized
        subst after
        cases depth with
        | zero =>
          simp only [StackMotion.source, swappedIndex, ite_true, Option.some.injEq] at source
          subst sourceDepth
          simpa using read.symm
        | succ depth =>
          by_cases atIndex : depth = index.val
          · subst depth
            have fits := (List.getElem?_eq_some_iff.mp read).1
            simp [StackMotion.source, swappedIndex] at source
            subst sourceDepth
            simp [List.getElem?_set_self fits]
          · simp [StackMotion.source, swappedIndex, atIndex] at source
            subst sourceDepth
            simp [List.getElem?_set_ne (Ne.symm atIndex)]
  | replace inputs outputs =>
    obtain ⟨words,length,rfl⟩ := realized
    by_cases overwritten : depth < outputs
    · simp [StackMotion.source, overwritten] at source
    · simp only [StackMotion.source, ite_eq_right overwritten, Option.some.injEq] at source
      subst sourceDepth
      rw [List.getElem?_append_right (by omega), length, List.getElem?_drop, Nat.add_comm]
  | binary eval =>
    obtain ⟨first,second,tail,rfl,rfl⟩ := realized
    cases depth with
    | zero => simp [StackMotion.source] at source
    | succ depth =>
      simp [StackMotion.source] at source
      subst sourceDepth
      rfl

private def KnownStack.binary (words : KnownStack) (eval : Word → Word → Word) : Option Word := do
  let first ← words.word 0
  (eval first) <$> words.word 1

private def StackMotion.move (motion : StackMotion) (words : KnownStack) : KnownStack :=
  match motion with
  | .push word inputs => some word :: words.drop inputs
  | .dup depth => words.word depth.val :: words
  | .swap depth =>
    (List.range (max words.length (depth.val+2))).map
      (fun index => words.word (swappedIndex index (depth.val+1)))
  | .replace inputs outputs => List.replicate outputs none ++ words.drop inputs
  | .binary eval => words.binary eval :: words.drop 2

/-- A wider estimated stack is sound when an instruction succeeds. The
untracked suffix carries no facts, including about its length. -/
def StackMotion.carry (motion : StackMotion) (words : KnownStack) : KnownStack :=
  (motion.move words).take 32

private theorem moved (motion : StackMotion) (words : KnownStack) (before after : EVM.Stack)
    (related : words.matches before) (realized : motion.realizes before after) :
    (motion.move words).matches after := by
  intro index value known
  cases motion with
  | push word inputs =>
    subst after
    cases index with
    | zero => simpa [StackMotion.move, KnownStack.word] using known
    | succ index =>
      simpa [List.getElem?_drop] using
        related (inputs+index) value (by
          simpa [StackMotion.move, KnownStack.word, List.getElem?_drop] using known)
  | dup depth =>
    simp only [StackMotion.realizes, EVM.step] at realized
    cases copied : before[depth.val]? with
    | none => simp [copied] at realized
    | some word =>
      simp only [copied, Option.map_some, Option.some.injEq] at realized
      subst after
      cases index with
      | zero =>
        have source := related depth.val value (by
          simpa [StackMotion.move, KnownStack.word] using known)
        simpa [copied] using source
      | succ index =>
        apply related
        simpa [StackMotion.move, KnownStack.word] using known
  | swap depth =>
    cases before with
    | nil => simp [StackMotion.realizes, EVM.step] at realized
    | cons top tail =>
      simp only [StackMotion.realizes, EVM.step] at realized
      cases distant : tail[depth.val]? with
      | none => simp [distant] at realized
      | some word =>
        simp only [distant, Option.map_some, Option.some.injEq] at realized
        subst after
        have above : index < max words.length (depth.val+2) := by
          by_cases fits : index < max words.length (depth.val+2)
          · exact fits
          · have absent : (List.range (max words.length (depth.val+2)))[index]? = none := by
              apply List.getElem?_eq_none_iff.mpr
              simpa using Nat.le_of_not_lt fits
            simp [StackMotion.move, KnownStack.word, absent] at known
        have atValue : words.word (swappedIndex index (depth.val+1)) = some value := by
          simpa [StackMotion.move, KnownStack.word, List.getElem?_range above] using known
        have source := related _ _ atValue
        cases index with
        | zero =>
          simpa [swappedIndex, distant] using source
        | succ index =>
          by_cases atDepth : index = depth.val
          · subst index
            have fits : depth.val < tail.length := (List.getElem?_eq_some_iff.mp distant).1
            simpa [swappedIndex, List.getElem?_set_self fits] using source
          · have outside : index + 1 ≠ depth.val + 1 := by omega
            rw [List.getElem?_cons_succ, List.getElem?_set_ne (Ne.symm atDepth)]
            simpa [swappedIndex, outside, atDepth] using source
  | replace inputs outputs =>
    obtain ⟨result,length,rfl⟩ := realized
    simp only [StackMotion.move, KnownStack.word, List.getElem?_append,
      List.length_replicate] at known
    by_cases inside : index < outputs
    · simp [inside] at known
    · simp [inside, List.getElem?_drop] at known
      have kept := related (inputs + (index-outputs)) value known
      simpa [List.getElem?_append, length, inside, List.getElem?_drop] using kept
  | binary eval =>
    obtain ⟨first,second,tail,rfl,rfl⟩ := realized
    cases index with
    | zero =>
      change words.binary eval = some value at known
      cases left : words.word 0 with
      | none => simp [KnownStack.binary, left, Bind.bind, Option.bind] at known
      | some a =>
        cases right : words.word 1 with
        | none => simp [KnownStack.binary, left, right, Bind.bind, Option.bind] at known
        | some b =>
          have firstEq : first = a := by simpa using related 0 a left
          have secondEq : second = b := by simpa using related 1 b right
          simpa [KnownStack.binary, left, right, Bind.bind, Option.bind, firstEq, secondEq] using known
    | succ index =>
      have source := related (2+index) value (by
        simpa [StackMotion.move, KnownStack.word, List.getElem?_drop] using known)
      simpa [Nat.add_comm 2 index] using source

theorem StackMotion.carry_matches (motion : StackMotion) (words : KnownStack)
    (before after : EVM.Stack) (related : words.matches before)
    (realized : motion.realizes before after) : (motion.carry words).matches after := by
  intro index value known
  have bound : index < 32 := by
    by_cases fits : index < 32
    · exact fits
    · simp [StackMotion.carry, KnownStack.word, List.getElem?_take_eq_none (Nat.le_of_not_lt fits)] at known
  apply moved motion words before after related realized index value
  simpa [StackMotion.carry, KnownStack.word, List.getElem?_take_of_lt bound] using known

def StackMotion.frameHeight (motion : StackMotion) (height : Nat) : Option Nat :=
  match motion with
  | .push _ inputs => if inputs ≤ height then some (height - inputs + 1) else none
  | .dup index => if index.val < height then some (height + 1) else none
  | .swap index => if index.val + 1 < height then some height else none
  | .replace inputs outputs => if inputs ≤ height then some (height - inputs + outputs) else none
  | .binary _ => if 2 ≤ height then some (height - 1) else none

private theorem StackMotion.frame_source (motion : StackMotion) (height next offset : Nat)
    (checked : motion.frameHeight height = some next) :
    motion.source (next + offset) = some (height + offset) := by
  cases motion <;> simp only [StackMotion.frameHeight] at checked
  all_goals split at checked <;> try contradiction
  all_goals rename_i inside; cases checked
  all_goals simp [StackMotion.source, swappedIndex] <;> (repeat' split) <;> omega

theorem StackMotion.frame_suffix (motion : StackMotion) (before after : EVM.Stack)
    (height next : Nat) (checked : motion.frameHeight height = some next)
    (realized : motion.realizes before after) :
    after.drop next = before.drop height := by
  apply List.ext_getElem?
  intro offset
  simpa only [List.getElem?_drop] using motion.source_sound before after (next + offset)
    (height + offset) realized (motion.frame_source height next offset checked)

end SolarTV.EVM.State
