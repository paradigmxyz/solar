import SolarTV.EVMIR.MemoryWrites
import SolarTV.EVMIR.State.ControlFlow

/-! Recover exact stack words from constant-address frame spills. Unknown
values still invalidate overlapping slots. Unclassified instructions
discard the slot facts, independent of whether they can resume a child. -/

namespace SolarTV.EVM.State
open EvmRules SolarTV.Execution

abbrev KnownSpills := List (Nat × Word)

def KnownSpills.matches (facts : KnownSpills) (memory : List Byte) : Prop :=
  ∀ pair ∈ facts, readWord memory pair.1 = pair.2 ∧ pair.1 + 32 ≤ memory.length

structure SpillFacts where
  words : KnownSpills := []
  extent : Option Nat := none
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq

def SpillFacts.matches (facts : SpillFacts) (memory : List Byte) : Prop :=
  facts.words.matches memory ∧ ∀ size, facts.extent = some size → memory.length = size

def KnownSpills.read (facts : KnownSpills) (offset : Nat) : Option Word :=
  (facts.find? (·.1 == offset)).map Prod.snd

theorem KnownSpills.read_sound {facts : KnownSpills} {memory : List Byte}
    {offset : Nat} {word : Word} (valid : facts.matches memory)
    (found : facts.read offset = some word) : readWord memory offset = word := by
  unfold KnownSpills.read at found
  cases picked : facts.find? (·.1 == offset) with
  | none => simp [picked] at found
  | some pair =>
    have address : pair.1 = offset := by simpa using List.find?_some picked
    have reached := (valid pair (List.mem_of_find?_eq_some picked)).1
    simpa [picked, address] using reached.trans (by simpa [picked] using found)

private def retained (facts : KnownSpills) (offset : Nat) : KnownSpills :=
  facts.filter fun pair => offset + 32 ≤ pair.1 || pair.1 + 32 ≤ offset

private def written (facts : KnownSpills) (offset : Nat) (word : Option Word) : KnownSpills :=
  match word with
  | none => retained facts offset
  | some value => (offset,value) :: retained facts offset

private theorem length_expanded {before grown : List Byte} {offset length : Nat}
    (expanded : expand before offset length = .ok grown) :
    before.length ≤ grown.length := by
  dsimp only [expand] at expanded
  split at expanded
  · contradiction
  · cases expanded
    simp

private theorem written_sound {facts : KnownSpills} {before grown : List Byte}
    {offset : Nat} {value : Word} (valid : facts.matches before)
    (expanded : expand before offset 32 = .ok grown)
    (known : ∀ word, candidate = some word → value = word) :
    (written facts offset candidate).matches (writeBytes grown offset (wordBytes value)) := by
  have preserved : (retained facts offset).matches (writeBytes grown offset (wordBytes value)) := by
    intro pair member
    have ⟨earlier,apart⟩ := List.mem_filter.mp member
    refine ⟨?_, ?_⟩
    · rw [readWord_writeBytes_disjoint _ _ _ _ (by simpa using apart),
        Memory.Projection.load_expanded _ _ _ _ _ expanded]
      exact (valid pair earlier).1
    · simpa only [writeBytes_length] using Nat.le_trans (valid pair earlier).2 (length_expanded expanded)
  cases candidate with
  | none => exact preserved
  | some word =>
    intro pair member
    simp only [written, List.mem_cons] at member
    rcases member with rfl | old
    · have active := Memory.Projection.expanded_active _ _ _ _ (by decide) expanded
      exact ⟨(readWord_writeWord _ _ _ active).trans (known word rfl),
        by simpa only [writeBytes_length] using active⟩
    · exact preserved pair old

private def grownExtent (size : Option Nat) (address : Option Word) : Option Nat := do
  let old ← size
  let offset ← address
  return old + (32 * max (old / 32) ((offset.toNat + 32 + 31) / 32) - old)

private theorem grown_extent_sound {size : Option Nat} {address : Option Word}
    {before after : List Byte} {offset : Nat}
    (initial : ∀ n, size = some n → before.length = n)
    (atAddress : ∀ a, address = some a → offset = a.toNat)
    (expanded : expand before offset 32 = .ok after) :
    ∀ n, grownExtent size address = some n → after.length = n := by
  intro n known
  cases size with
  | none => simp [grownExtent] at known
  | some size =>
    cases address with
    | none => simp [grownExtent] at known
    | some addr =>
      simp [grownExtent, Bind.bind, Option.bind] at known
      obtain rfl := known.symm
      dsimp only [expand] at expanded
      split at expanded
      · contradiction
      · cases expanded
        have old := initial size rfl
        have eq := atAddress addr rfl
        simp [old, eq, requiredWords, memoryWords]

/-- None selects stack-only analysis. Some tracks memory, even if no slot
is known at the current point. -/
def spillMotion (cfg : Config) (pc opcode : Nat) (immediate : Nat → Word)
    (words : KnownStack) (memory : Option SpillFacts) : StackMotion × Option SpillFacts :=
  let ordinary := stackMotion cfg pc opcode immediate
  match memory with
  | none => (ordinary, none)
  | some facts =>
    let inputs := (available cfg opcode).inputs
    let address := if 0 < inputs then words.word 0 else none
    if opcode = 0x51 then
      let loaded := address >>= fun offset => facts.words.read offset.toNat
      (loaded.map (fun value => .push value inputs) |>.getD ordinary,
        some {facts with extent := grownExtent facts.extent address})
    else if opcode = 0x52 then
      let value := if 1 < inputs then words.word 1 else none
      (ordinary, some ⟨(address.map (fun offset => written facts.words offset.toNat value)).getD [],
        grownExtent facts.extent address⟩)
    else if keepsSpillWords opcode then (ordinary, some facts)
    else (ordinary, some {})

def spillMatches (facts : Option SpillFacts) (memory : List Byte) : Prop :=
  match facts with
  | none => True
  | some facts => facts.matches memory

private theorem resumed_frame (cfg : Config) (execute : ChildExecutor) (signal : Step)
    (planned after : Frame) (world : Journal) (cost : Nat)
    (next : ∃ prior, signal = .next prior planned)
    (ran : advance cfg execute signal = .ok (.inr (cost,world,after))) :
    after = planned := by
  obtain ⟨prior,rfl⟩ := next
  simp [advance, Pure.pure, Except.pure] at ran
  exact ran.2.2.symm

private theorem concrete_offset {stack : EVM.Stack} {words : KnownStack}
    (related : words.matches stack) (inputs : Nat) :
    ∀ addr, (if 0 < inputs then words.word 0 else none) = some addr →
      ((stack.take inputs)[0]?.getD 0).toNat = addr.toNat := by
  intro addr found
  by_cases has : 0 < inputs
  · rw [List.getElem?_take_of_lt has, related 0 addr (by simpa [has] using found)]
    rfl
  · simp [has] at found

theorem spill_motion_sound (cfg : Config) (execute : ChildExecutor) (signal : Step)
    (before planned after : Frame) (world : Journal) (cost : Nat)
    (pc opcode : Nat) (immediate : Nat → Word) (words : KnownStack) (memory : Option SpillFacts)
    (related : words.matches before.stack) (placed : spillMatches memory before.memory)
    (ordinary : (stackMotion cfg pc opcode immediate).realizes before.stack after.stack)
    (effects : SpillEffect before planned signal opcode (available cfg opcode).inputs)
    (ran : advance cfg execute signal = .ok (.inr (cost,world,after))) :
    let motion := spillMotion cfg pc opcode immediate words memory
    motion.1.realizes before.stack after.stack ∧ spillMatches motion.2 after.memory := by
  cases memory with
  | none => exact ⟨ordinary, trivial⟩
  | some facts =>
    have valid : facts.matches before.memory := placed
    by_cases loads : opcode = 0x51
    · subst opcode
      simp only [SpillEffect, ite_true] at effects
      have fresh := resumed_frame cfg execute signal planned after world cost effects.1 ran
      subst after
      have preserved : facts.words.matches planned.memory := by
        intro pair member
        exact ⟨(Memory.Projection.load_expanded _ _ _ _ _ effects.2.1).trans (valid.1 pair member).1,
          Nat.le_trans (valid.1 pair member).2 (length_expanded effects.2.1)⟩
      simp only [spillMotion, ite_true, spillMatches]
      refine ⟨?_, preserved, grown_extent_sound valid.2
        (concrete_offset related _) effects.2.1⟩
      by_cases inputs : 0 < (available cfg 0x51).inputs
      · rw [ite_eq_left inputs]
        cases address : words.word 0 with
        | none => exact ordinary
        | some addr =>
          simp only [Bind.bind, Option.bind]
          cases found : facts.words.read addr.toNat with
          | none => exact ordinary
          | some value =>
            simp only [Option.map_some, Option.getD_some, StackMotion.push_realizes]
            have offset := related 0 addr address
            rw [List.getElem?_take_of_lt inputs, offset, Option.getD_some] at effects
            rw [effects.2.2, KnownSpills.read_sound preserved found]
      · simpa only [ite_eq_right inputs, Bind.bind, Option.bind, Option.map_none, Option.getD_none] using ordinary
    · by_cases stores : opcode = 0x52
      · subst opcode
        simp only [show (0x52 : Nat) ≠ 0x51 by decide, SpillEffect, ite_false, ite_true] at effects
        have fresh := resumed_frame cfg execute signal planned after world cost effects.1 ran
        subst after
        obtain ⟨grown, expanded, writtenMem⟩ := effects.2
        simp only [spillMotion, show (0x52 : Nat) ≠ 0x51 by decide, ite_false, ite_true,
          spillMatches]
        refine ⟨ordinary, ?_, ?_⟩
        · by_cases inputs : 0 < (available cfg 0x52).inputs
          · rw [ite_eq_left inputs]
            cases address : words.word 0 with
            | none => simp [KnownSpills.matches]
            | some addr =>
              simp only [Option.map_some, Option.getD_some]
              have offset := related 0 addr address
              rw [List.getElem?_take_of_lt inputs, offset, Option.getD_some] at expanded writtenMem
              rw [writtenMem]
              apply written_sound valid.1 expanded
              intro word known
              split at known
              · rename_i enough
                rw [List.getElem?_take_of_lt enough, related 1 word known, Option.getD_some]
              · contradiction
          · simp [ite_eq_right inputs, KnownSpills.matches]
        · rw [writtenMem, writeBytes_length]
          exact grown_extent_sound valid.2 (concrete_offset related _) expanded
      · by_cases kept : keepsSpillWords opcode = true
        · simp only [SpillEffect, loads, stores, kept, ite_false, ite_true] at effects
          have fresh := resumed_frame cfg execute signal planned after world cost effects.1 ran
          subst after
          simpa only [spillMotion, loads, stores, kept, ite_false, ite_true, spillMatches,
            effects.2] using And.intro ordinary valid
        · simp [spillMotion, loads, stores, kept, spillMatches, SpillFacts.matches,
            KnownSpills.matches, ordinary]

end SolarTV.EVM.State
