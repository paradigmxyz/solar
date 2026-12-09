import SolarTV.EVMIR.Transforms.InternalCallLayout
import SolarTV.EVMIR.Transforms.CallInputs
import SolarTV.EVMIR.MemoryWrites

/-! Symbolic word placement on reached bytecode paths. Names distinguish
incoming words even when a concrete replay happens to give them equal values.
The checker derives locations from instructions and admits only live spill
facts. It never takes a stackifier placement map as evidence. -/

namespace SolarTV.EVM.InternalCallLayout
open EvmRules SolarTV.Execution EVM.State

structure PlacementFacts where
  stack : List (Option Atom) := []
  spills : List (Nat × Atom) := []
  deriving DecidableEq

def PlacementFacts.lookup (facts : PlacementFacts) : WordLocation → Option Atom
  | .stack index => facts.stack[index]?.join
  | .spill address => (facts.spills.find? (·.1 == address)).map Prod.snd

def PlacementFacts.matches (facts : PlacementFacts) (inputs : Nat → Word) (frame : Frame) : Prop :=
  (∀ index atom, facts.lookup (.stack index) = some atom →
    frame.stack[index]? = some (atom.eval inputs)) ∧
  (∀ slot ∈ facts.spills, readWord frame.memory slot.1 = slot.2.eval inputs ∧
    slot.1 + 32 ≤ frame.memory.length)

def PlacementFacts.seed (atoms : List Atom) : PlacementFacts :=
  ⟨atoms.map some, []⟩

theorem PlacementFacts.seed_matches (atoms : List Atom) (inputs : Nat → Word)
    (frame : Frame) (suffix : List Word)
    (stack : frame.stack = atoms.map (Atom.eval inputs) ++ suffix) :
    (PlacementFacts.seed atoms).matches inputs frame := by
  refine ⟨?_, by simp [PlacementFacts.seed]⟩
  intro index atom known
  simp only [PlacementFacts.lookup, PlacementFacts.seed, List.getElem?_map] at known
  cases read : atoms[index]? with
  | none => simp [read] at known
  | some value =>
    have fits := (List.getElem?_eq_some_iff.mp read).1
    simp only [read, Option.map_some, Option.join_some, Option.some.injEq] at known
    rw [stack, List.getElem?_append_left (by simpa using fits), List.getElem?_map, read, known] <;> rfl

theorem PlacementFacts.read_sound {facts : PlacementFacts} {inputs : Nat → Word} {frame : Frame}
    (related : facts.matches inputs frame) {location : WordLocation} {atom : Atom}
    (known : facts.lookup location = some atom) : location.read frame = some (atom.eval inputs) := by
  cases location with
  | stack index => exact related.1 index atom known
  | spill address =>
    unfold PlacementFacts.lookup at known
    cases found : facts.spills.find? (·.1 == address) with
    | none => simp [found] at known
    | some slot =>
      have atAddress : slot.1 = address := by simpa using List.find?_some found
      have ⟨read,active⟩ := related.2 slot (List.mem_of_find?_eq_some found)
      have value : slot.2 = atom := by simpa [found] using known
      simpa [WordLocation.read, ← atAddress, active, value] using congrArg some read

def PlacementFacts.literal (facts : PlacementFacts) (index : Nat) : Option Word :=
  facts.lookup (.stack index) >>= Atom.constant

theorem PlacementFacts.literal_sound {facts : PlacementFacts} {inputs : Nat → Word}
    {frame : Frame} (related : facts.matches inputs frame) {index : Nat} {word : Word}
    (known : facts.literal index = some word) : frame.stack[index]? = some word := by
  unfold PlacementFacts.literal at known
  cases entry : facts.lookup (.stack index) with
  | none => simp [entry, Option.bind] at known
  | some atom =>
    cases atom with
    | literal value =>
      simp only [entry, Bind.bind, Option.bind, Atom.constant, Option.some.injEq] at known
      subst value
      exact related.1 index (.literal word) entry
    | input _ | offset _ _ => simp [entry, Bind.bind, Option.bind, Atom.constant] at known

private def stackOutput (facts : PlacementFacts) (motion : StackMotion) (index : Nat)
    (loaded : Option Atom) : Option Atom :=
  if index = 0 && loaded.isSome then loaded
  else if let some source := motion.source index then facts.lookup (.stack source)
  else if let .push word _ := motion then some (.literal word)
  else if let .binary eval := motion then do
    let left ← facts.literal 0
    let right ← facts.literal 1
    return .literal (eval left right)
  else none

private theorem stackOutput_sound {facts : PlacementFacts} {inputs : Nat → Word} {before after : Frame}
    (related : facts.matches inputs before) {motion : StackMotion}
    (runs : motion.realizes before.stack after.stack) {loaded : Option Atom}
    (load : ∀ atom, loaded = some atom → after.stack[0]? = some (atom.eval inputs))
    {index : Nat} {atom : Atom} (known : stackOutput facts motion index loaded = some atom) :
    after.stack[index]? = some (atom.eval inputs) := by
  unfold stackOutput at known
  split at known
  · rename_i condition
    have atTop : index = 0 := by simpa using (Bool.and_eq_true_iff.mp condition).1
    subst index
    exact load atom known
  · split at known
    · rename_i source sourceEq
      exact (motion.source_sound _ _ _ _ runs sourceEq).trans (related.1 source _ known)
    · rename_i absent
      cases motion with
      | push word consumed =>
        have atTop : index = 0 := by
          cases index <;> simp_all [StackMotion.source]
        subst index
        simp only [Option.some.injEq] at known
        have pushed : after.stack = word :: before.stack.drop consumed := runs
        rw [← known, pushed] <;> rfl
      | binary eval =>
        have atTop : index = 0 := by
          cases index <;> simp_all [StackMotion.source]
        subst index
        obtain ⟨left,right,tail,hbefore,hafter⟩ := runs
        cases first : facts.literal 0 with
        | none => simp [first, Option.bind] at known
        | some a =>
          cases second : facts.literal 1 with
          | none => simp [first, second, Bind.bind, Option.bind] at known
          | some b =>
            have eqA : left = a := by simpa [hbefore] using PlacementFacts.literal_sound related first
            have eqB : right = b := by simpa [hbefore] using PlacementFacts.literal_sound related second
            simp [first, second, Bind.bind, Option.bind, Pure.pure] at known
            simp [hafter, eqA, eqB, ← known, Atom.eval]
      | dup _ | swap _ | replace _ _ => contradiction

private def updatedSpills (facts : PlacementFacts) (opcode : Nat) (address : Option Word) :
    List (Nat × Atom) :=
  if opcode = 0x52 then
    match address with
    | none => []
    | some offset =>
      let retained := facts.spills.filter fun slot =>
        offset.toNat + 32 ≤ slot.1 || slot.1 + 32 ≤ offset.toNat
      match facts.lookup (.stack 1) with
      | none => retained
      | some atom => (offset.toNat,atom) :: retained
  else if opcode = 0x51 || keepsSpillWords opcode then facts.spills
  else []

private theorem expansion_retains {before grown : List Byte} {offset size : Nat}
    (expanded : expand before offset size = .ok grown) :
    before.length ≤ grown.length := by
  dsimp only [expand] at expanded
  split at expanded
  · contradiction
  · cases expanded
    simp

private theorem active_value {facts : PlacementFacts} {before : Frame} {inputs : Nat → Word}
    {index count : Nat} (fits : index < count) (related : facts.matches inputs before)
    {atom : Atom} (known : facts.lookup (.stack index) = some atom) :
    ((before.stack.take count)[index]?.getD 0) = atom.eval inputs := by
  rw [List.getElem?_take_of_lt fits, related.1 _ _ known, Option.getD_some]

private theorem literal_offset {facts : PlacementFacts} {before : Frame} {inputs : Nat → Word}
    {count : Nat} (fits : 0 < count) (related : facts.matches inputs before)
    {address : Word} (known : facts.literal 0 = some address) :
    ((before.stack.take count)[0]?.getD 0).toNat = address.toNat := by
  rw [List.getElem?_take_of_lt fits, PlacementFacts.literal_sound related known, Option.getD_some]

private theorem load_spills {facts : PlacementFacts} {inputs : Nat → Word} {before after : Frame}
    (related : facts.matches inputs before) {offset : Nat}
    (expanded : expand before.memory offset 32 = .ok after.memory) :
    ∀ slot ∈ facts.spills, readWord after.memory slot.1 = slot.2.eval inputs ∧
      slot.1 + 32 ≤ after.memory.length := by
  intro slot member
  have ⟨read,active⟩ := related.2 slot member
  exact ⟨(Memory.Projection.load_expanded _ _ _ _ _ expanded).trans read,
    Nat.le_trans active (expansion_retains expanded)⟩

private def emptyWidth (spec : CallInputs) (width : Option Atom) : Bool :=
  ((width >>= spec.range).map (·.high == 0)).getD false

private theorem emptyWidth_sound {spec : CallInputs} {inputs : Nat → Word} {data : List Byte}
    (valid : spec.Valid inputs data) {width : Option Atom} {count : Nat}
    (atWidth : ∀ atom, width = some atom → count = (atom.eval inputs).toNat)
    (empty : emptyWidth spec width = true) : count = 0 := by
  cases width with
  | none => simp [emptyWidth, Bind.bind, Option.bind] at empty
  | some width =>
    cases found : spec.range width with
    | none => simp [emptyWidth, found, Bind.bind, Option.bind] at empty
    | some bound =>
      have upper := (spec.range_sound valid found).2
      have zero : bound.high = 0 := by simpa [emptyWidth, found, Bind.bind, Option.bind] using empty
      rw [atWidth width rfl]
      omega

private def retainedSpills (facts : PlacementFacts) (spec : CallInputs)
    (offset width : Option Atom) : List (Nat × Atom) :=
  if emptyWidth spec width then facts.spills else
  let retained : Option (List (Nat × Atom)) := do
    let address ← offset
    let length ← width
    let window ← spec.writeWindow address length
    pure (facts.spills.filter fun slot => decide (window.disjoint slot.1))
  retained.getD []

private def PlacementFacts.operand (facts : PlacementFacts) (count index : Nat) : Option Atom :=
  if index < count then facts.lookup (.stack index) else none

private theorem operand_sound {facts : PlacementFacts} {before : Frame} {inputs : Nat → Word}
    (related : facts.matches inputs before) {count index : Nat} {atom : Atom}
    (known : facts.operand count index = some atom) :
    ((before.stack.take count)[index]?.getD 0).toNat = (atom.eval inputs).toNat := by
  unfold PlacementFacts.operand at known
  split at known
  · exact congrArg BitVec.toNat (active_value (by assumption) related known)
  · contradiction

private theorem retain_write_sound {facts : PlacementFacts} {before : Frame} {inputs : Nat → Word}
    {spec : CallInputs} (valid : spec.Valid inputs before.environment.input)
    (related : facts.matches inputs before) {address width : Option Atom}
    {offset : Nat} {bytes grown : List Byte}
    (atAddress : ∀ atom, address = some atom → offset = (atom.eval inputs).toNat)
    (atWidth : ∀ atom, width = some atom → bytes.length = (atom.eval inputs).toNat)
    (growing : before.memory.length ≤ grown.length)
    (preserve : ∀ slot, readWord grown slot = readWord before.memory slot) :
    ∀ slot ∈ retainedSpills facts spec address width,
      readWord (writeBytes grown offset bytes) slot.1 = slot.2.eval inputs ∧
        slot.1 + 32 ≤ (writeBytes grown offset bytes).length := by
  unfold retainedSpills
  by_cases empty : emptyWidth spec width = true
  · rw [ite_eq_left empty]
    have nil : bytes = [] := List.length_eq_zero_iff.mp (emptyWidth_sound valid atWidth empty)
    intro slot member
    have ⟨read,active⟩ := related.2 slot member
    simp only [nil, writeBytes, List.take_nil, List.append_nil, List.length_nil,
      Nat.add_zero, List.take_append_drop]
    exact ⟨(preserve _).trans read,Nat.le_trans active growing⟩
  · rw [ite_eq_right empty]
    cases address with
    | none => simp [Bind.bind, Option.bind]
    | some address =>
      cases width with
      | none => simp [Bind.bind, Option.bind]
      | some width =>
        cases windowEq : spec.writeWindow address width with
        | none => simp [windowEq, Bind.bind, Option.bind]
        | some window =>
          intro slot member
          simp only [windowEq, Bind.bind, Option.bind, Pure.pure,
            Option.getD_some, List.mem_filter, decide_eq_true_eq] at member
          have cover := spec.writeWindow_sound valid windowEq
          rw [← atAddress address rfl, ← atWidth width rfl] at cover
          have ⟨read,active⟩ := related.2 slot member.1
          refine ⟨?_, by simpa only [writeBytes_length] using Nat.le_trans active growing⟩
          have apart : offset + bytes.length ≤ slot.1 ∨ slot.1 + 32 ≤ offset := by
            have disjoint := member.2
            exact disjoint.elim (fun h => Or.inl (by omega)) (fun h => Or.inr (by omega))
          rw [readWord_writeBytes_disjoint _ _ _ _ apart, preserve, read]

private theorem store_spills {facts : PlacementFacts} {inputs : Nat → Word} {before after : Frame}
    (related : facts.matches inputs before) {count : Nat} {offset : Word}
    (hasAddress : 0 < count) (hasValue : 1 < count) (address : facts.literal 0 = some offset)
    (effects : SpillEffect before after signal 0x52 count) :
    ∀ slot ∈ updatedSpills facts 0x52 (some offset),
      readWord after.memory slot.1 = slot.2.eval inputs ∧ slot.1 + 32 ≤ after.memory.length := by
  simp only [SpillEffect, show (0x52 : Nat) ≠ 0x51 by decide, ite_false, ite_true] at effects
  obtain ⟨_,grown,expanded,stored⟩ := effects
  rw [literal_offset hasAddress related address] at expanded stored
  have retained slot (member : slot ∈ facts.spills)
      (apart : offset.toNat + 32 ≤ slot.1 ∨ slot.1 + 32 ≤ offset.toNat) :
      readWord after.memory slot.1 = slot.2.eval inputs ∧ slot.1 + 32 ≤ after.memory.length := by
    have ⟨read,active⟩ := related.2 slot member
    simp only [stored, writeBytes_length]
    refine ⟨?_, Nat.le_trans active (expansion_retains expanded)⟩
    rw [readWord_writeBytes_disjoint _ _ _ _ (by simpa using apart),
      Memory.Projection.load_expanded _ _ _ _ _ expanded, read]
  intro slot member
  simp only [updatedSpills, ite_true] at member
  cases value : facts.lookup (.stack 1) with
  | none =>
    simp only [value, List.mem_filter, Bool.or_eq_true, decide_eq_true_eq] at member
    exact retained slot member.1 member.2
  | some atom =>
    simp only [value, List.mem_cons, List.mem_filter, Bool.or_eq_true, decide_eq_true_eq] at member
    rcases member with rfl | ⟨member,apart⟩
    · have active := Memory.Projection.expanded_active _ _ _ _ (by decide) expanded
      simp only [stored, active_value hasValue related value, writeBytes_length]
      exact ⟨readWord_writeWord _ _ _ active, active⟩
    · exact retained slot member apart

private def computedTop (spec : CallInputs) (facts : PlacementFacts)
    (opcode : Nat) (address : Option Word) : Option Atom :=
  if opcode = 0x51 then address >>= fun offset => facts.lookup (.spill offset.toNat)
  else if opcode = 0x35 then address >>= fun offset => spec.load offset.toNat
  else if opcode = 1 then do
    let left ← facts.lookup (.stack 0)
    let right ← facts.lookup (.stack 1)
    left.plus right
  else none

private def placementSpills (spec : CallInputs) (facts : PlacementFacts)
    (opcode count : Nat) (address : Option Word) : List (Nat × Atom) :=
  if opcode = 0x52 then
    if count ≤ 1 then []
    else if address.isSome then updatedSpills facts opcode address
    else retainedSpills facts spec (facts.operand count 0) (some (.literal 32))
  else if opcode = 0x53 then retainedSpills facts spec (facts.operand count 0) (some (.literal 1))
  else if opcode = 0x5e then retainedSpills facts spec (facts.operand count 0) (facts.operand count 2)
  else updatedSpills facts opcode address

/-- Decode the next physical instruction, learning named calldata words and
keeping spill facts only where the write footprint has been ruled out. -/
def placementStepWith (spec : CallInputs) (cfg : Config) (code : CodeChunks)
    (facts : PlacementFacts) (pc : Nat) : Option PlacementFacts := do
  let byte ← code.get? pc
  let opcode := byte.toNat
  let count := (available cfg opcode).inputs
  let motion := stackMotion cfg pc opcode (code.immediate pc)
  let height ← motion.frameHeight facts.stack.length
  let address := if 0 < count then facts.literal 0 else none
  let loaded := computedTop spec facts opcode address
  return ⟨(List.range height).map (fun index => stackOutput facts motion index loaded),
    placementSpills spec facts opcode count address⟩

def placementStep (cfg : Config) (code : CodeChunks) (facts : PlacementFacts) (pc : Nat) :
    Option PlacementFacts :=
  placementStepWith {} cfg code facts pc

theorem decodedEffect (cfg : Config) (code : CodeChunks) (before after : Frame)
    (world world' : Journal) (byte : Byte) (sameImage : before.code = code.bytes)
    (executed : instruction cfg world before = .ok (.next world' after))
    (fetched : code.get? before.pc = some byte) :
    InstructionEffect cfg before after (.next world' after) byte.toNat
      (code.immediate before.pc) (validJump before.code) := by
  have found : before.code[before.pc]? = some byte := by
    rw [sameImage, ← CodeChunks.get_eq]
    exact fetched
  have raw : instructionWithImage cfg world before before.code.length byte
      (pushValue before.code before.pc) (validJump before.code) = .ok (.next world' after) := by
    simpa only [instruction, found, Option.getD_some] using executed
  have effect := instruction_control cfg world before _ byte _ _ _ after raw rfl
  have immediate : pushValue before.code before.pc = code.immediate before.pc := by
    rw [sameImage]
    exact (funext (code.immediate_eq before.pc)).symm
  rw [← immediate]
  exact effect

/-- A decoded internal JUMP uses the continuation found by the placement
scan, including a named return address reloaded from a proved live spill. -/
theorem jump_to_placed_word (cfg : Config) (code : CodeChunks) (before after : Frame)
    (world world' : Journal) (facts : PlacementFacts) (inputs : Nat → Word) (target : Atom)
    (sameImage : before.code = code.bytes)
    (executed : instruction cfg world before = .ok (.next world' after))
    (fetched : code.get? before.pc = some 0x56)
    (hasOperand : 0 < (available cfg 0x56).inputs)
    (valid : facts.matches inputs before)
    (placed : facts.lookup (.stack 0) = some target) :
    validJump before.code (target.eval inputs) = true ∧ after.pc = (target.eval inputs).toNat := by
  have effect := (decodedEffect cfg code before after world world' 0x56 sameImage executed fetched).1
  change ControlEffect before after 0x56 (available cfg 0x56).inputs
    (code.immediate before.pc) (validJump before.code) at effect
  simp [ControlEffect, pushedWord] at effect
  have value : ((before.stack.take (available cfg 0x56).inputs)[0]?.getD 0#256) =
      target.eval inputs := active_value hasOperand valid placed
  rw [value] at effect
  exact effect

private theorem computedTop_sound {spec : CallInputs} {facts : PlacementFacts}
    {inputs : Nat → Word} {before after : Frame} {cfg : Config} {immediate : Nat → Word}
    {opcode : Nat} (valid : spec.Valid inputs before.environment.input)
    (related : facts.matches inputs before)
    (writes : SpillEffect before after signal opcode (available cfg opcode).inputs)
    (calldata : CalldataEffect before after opcode (available cfg opcode).inputs)
    (moves : (stackMotion cfg before.pc opcode immediate).realizes before.stack after.stack)
    {atom : Atom} (computed : computedTop spec facts opcode
      (if 0 < (available cfg opcode).inputs then facts.literal 0 else none) = some atom) :
    after.stack[0]? = some (atom.eval inputs) := by
  by_cases isLoad : opcode = 0x51
  · simp only [computedTop, isLoad, ite_true] at computed
    split at computed
    · rename_i hasAddress
      cases offsetKnown : facts.literal 0 with
      | none => simp [offsetKnown, Bind.bind, Option.bind] at computed
      | some offset =>
        change (facts.literal 0 >>= fun offset => facts.lookup (.spill offset.toNat)) =
          some atom at computed
        rw [offsetKnown] at computed
        change facts.lookup (.spill offset.toNat) = some atom at computed
        have read := PlacementFacts.read_sound related computed
        simp only [WordLocation.read] at read
        split at read
        · simp only [SpillEffect, isLoad, ite_true] at writes
          rw [literal_offset hasAddress related offsetKnown] at writes
          rw [writes.2.2, List.getElem?_cons_zero,
            Memory.Projection.load_expanded _ _ _ _ _ writes.2.1]
          exact read
        · contradiction
    · simp [Bind.bind, Option.bind] at computed
  · by_cases isCalldata : opcode = 0x35
    · subst opcode
      simp only [computedTop, show (0x35 : Nat) ≠ 0x51 by decide, ite_false, ite_true] at computed
      split at computed
      · rename_i hasAddress
        cases offsetKnown : facts.literal 0 with
        | none => simp [offsetKnown, Bind.bind, Option.bind] at computed
        | some offset =>
          change (facts.literal 0 >>= fun offset => spec.load offset.toNat) = some atom at computed
          rw [offsetKnown] at computed
          change spec.load offset.toNat = some atom at computed
          have value := calldata.2 rfl
          rw [literal_offset hasAddress related offsetKnown] at value
          rw [value, List.getElem?_cons_zero, spec.load_sound valid computed]
      · simp [Bind.bind, Option.bind] at computed
    · by_cases isAdd : opcode = 1
      · simp [computedTop, isAdd, Bind.bind, Option.bind] at computed
        cases left : facts.lookup (.stack 0) with
        | none => simp [left] at computed
        | some a =>
          cases right : facts.lookup (.stack 1) with
          | none => simp [left, right] at computed
          | some b =>
            simp only [left, right] at computed
            subst opcode
            change (StackMotion.binary Evm.add).realizes before.stack after.stack at moves
            obtain ⟨x,y,tail,beforeEq,afterEq⟩ := moves
            have xEq : x = a.eval inputs := by simpa [beforeEq] using related.1 0 a left
            have yEq : y = b.eval inputs := by simpa [beforeEq] using related.1 1 b right
            rw [afterEq, List.getElem?_cons_zero, xEq, yEq, Atom.plus_sound inputs computed]
      · simp [computedTop, isLoad, isCalldata, isAdd] at computed

private theorem placementSpills_sound {spec : CallInputs} {facts : PlacementFacts}
    {inputs : Nat → Word} {before after : Frame} {opcode count : Nat}
    (valid : spec.Valid inputs before.environment.input)
    (related : facts.matches inputs before)
    (writes : SpillEffect before after signal opcode count)
    (other : OtherWriteEffect before after opcode count) :
    ∀ slot ∈ placementSpills spec facts opcode count
      (if 0 < count then facts.literal 0 else none),
      readWord after.memory slot.1 = slot.2.eval inputs ∧ slot.1 + 32 ≤ after.memory.length := by
  by_cases isWord : opcode = 0x52
  · subst opcode
    by_cases hasValue : 1 < count
    · have hasAddress : 0 < count := by omega
      have countOk : ¬ count ≤ 1 := by omega
      simp only [placementSpills, ite_true, countOk, ite_false, hasAddress]
      cases address : facts.literal 0 with
      | some offset =>
        simpa only [address, Option.isSome_some, ite_true] using
          store_spills related hasAddress hasValue address writes
      | none =>
        simp only [Option.isSome_none, Bool.false_eq_true, ite_false]
        simp only [SpillEffect, show (0x52 : Nat) ≠ 0x51 by decide, ite_false, ite_true] at writes
        obtain ⟨_,grown,expanded,stored⟩ := writes
        rw [stored]
        apply retain_write_sound valid related (fun _ => operand_sound related)
        · intro atom known
          cases known
          simp [Atom.eval]
        · exact expansion_retains expanded
        · intro slot
          exact Memory.Projection.load_expanded _ _ _ _ _ expanded
    · simp [placementSpills, show count ≤ 1 by omega]
  · by_cases isByte : opcode = 0x53
    · subst opcode
      simp [OtherWriteEffect] at other
      obtain ⟨grown,expanded,stored⟩ := other
      simp only [placementSpills, isWord, ite_false, ite_true, stored]
      apply retain_write_sound valid related (fun _ => operand_sound related)
      · intro atom known
        cases known
        rfl
      · exact expansion_retains expanded
      · intro slot
        exact Memory.Projection.load_expanded _ _ _ _ _ expanded
    · by_cases isCopy : opcode = 0x5e
      · subst opcode
        simp only [OtherWriteEffect, show (0x5e : Nat) ≠ 0x53 by decide, ite_false, ite_true] at other
        obtain ⟨first,grown,expanded,sourceExpanded,stored⟩ := other
        simp only [placementSpills, isWord, isByte, ite_false, ite_true, stored]
        apply retain_write_sound valid related (fun _ => operand_sound related)
        · intro atom known
          simpa [readBytes] using operand_sound related known
        · exact Nat.le_trans (expansion_retains expanded) (expansion_retains sourceExpanded)
        · intro slot
          rw [Memory.Projection.load_expanded _ _ _ _ _ sourceExpanded,
            Memory.Projection.load_expanded _ _ _ _ _ expanded]
      · simp only [placementSpills, isWord, isByte, isCopy, ite_false]
        by_cases isLoad : opcode = 0x51
        · simp only [SpillEffect, isLoad, ite_true] at writes
          simpa [updatedSpills, isWord, isLoad] using load_spills related writes.2.1
        · by_cases kept : keepsSpillWords opcode = true
          · simp only [SpillEffect, isLoad, isWord, kept, ite_false, ite_true] at writes
            simpa [updatedSpills, isLoad, isWord, kept, writes.2] using related.2
          · simp [updatedSpills, isLoad, isWord, kept]

theorem placementStepWith_sound (spec : CallInputs) (cfg : Config) (code : CodeChunks)
    (facts next : PlacementFacts) (inputs : Nat → Word) (before after : Frame) (world world' : Journal)
    (sameImage : before.code = code.bytes)
    (executed : instruction cfg world before = .ok (.next world' after))
    (valid : spec.Valid inputs before.environment.input)
    (related : facts.matches inputs before)
    (checked : placementStepWith spec cfg code facts before.pc = some next) :
    next.matches inputs after ∧ after.stack.drop next.stack.length = before.stack.drop facts.stack.length := by
  unfold placementStepWith at checked
  cases fetched : code.get? before.pc with
  | none => simp [fetched, Bind.bind, Option.bind] at checked
  | some byte =>
    simp only [fetched, Bind.bind, Option.bind] at checked
    let opcode := byte.toNat
    let count := (available cfg opcode).inputs
    let motion := stackMotion cfg before.pc opcode (code.immediate before.pc)
    let address := if 0 < count then facts.literal 0 else none
    let loaded := computedTop spec facts opcode address
    let spills := placementSpills spec facts opcode count address
    change (motion.frameHeight facts.stack.length).bind (fun height =>
      some ⟨(List.range height).map (fun index => stackOutput facts motion index loaded),spills⟩) =
      some next at checked
    cases height : motion.frameHeight facts.stack.length with
    | none => simp [height] at checked
    | some n =>
      simp only [height, Option.bind_some, Option.some.injEq] at checked
      subst next
      have effect := decodedEffect cfg code before after world world' byte sameImage executed fetched
      have moves : motion.realizes before.stack after.stack := effect.2.1 after.stack rfl
      have writes : SpillEffect before after (.next world' after) opcode count := effect.2.2.2.2.1
      have calldata : CalldataEffect before after opcode count := effect.2.2.2.2.2.1
      have other : OtherWriteEffect before after opcode count := effect.2.2.2.2.2.2
      refine ⟨⟨?_,?_⟩,?_⟩
      · intro index atom known
        have inside : index < n := by
          by_cases fits : index < n
          · exact fits
          · have outside := Nat.le_of_not_lt fits
            simp [PlacementFacts.lookup, List.getElem?_eq_none (by simpa using outside :
              ((List.range n).map (fun i => stackOutput facts motion i loaded)).length ≤ index)] at known
        have computed : stackOutput facts motion index loaded = some atom := by
          simpa [PlacementFacts.lookup, List.getElem?_range inside] using known
        apply stackOutput_sound related moves _ computed
        intro loadedAtom loadedFact
        apply computedTop_sound valid related writes calldata moves loadedFact
      · exact placementSpills_sound valid related writes other
      · simpa using motion.frame_suffix before.stack after.stack _ _ height moves


def derivePlacement (cfg : Config) (code : CodeChunks) (pcs : List Nat) (facts : PlacementFacts) :
    Option PlacementFacts :=
  pcs.foldlM (placementStep cfg code) facts

/-- For arbitrary incoming word values and suspended stack suffixes, a
successful scan describes the reached physical frame. The ownership check
also proves that the code did not touch suspended callers' stack words. -/
theorem derivePlacement_sound {cfg : Config} {code : CodeChunks} {pcs : List Nat}
    {before after : Frame} (path : StackFrame.Path cfg code pcs before after)
    (inputs : Nat → Word) {initial final : PlacementFacts}
    (related : initial.matches inputs before)
    (checked : derivePlacement cfg code pcs initial = some final) :
    final.matches inputs after ∧
      after.stack.drop final.stack.length = before.stack.drop initial.stack.length := by
  induction path generalizing initial with
  | nil frame =>
    simp only [derivePlacement, List.foldlM_nil, Pure.pure, Option.some.injEq] at checked
    subst final
    exact ⟨related,rfl⟩
  | @step before middle after world world' pcs image executed rest ih =>
    simp only [derivePlacement, List.foldlM_cons] at checked
    cases step : placementStep cfg code initial before.pc with
    | none => simp [step, Bind.bind, Option.bind] at checked
    | some facts =>
      have ⟨related,suffix⟩ := placementStepWith_sound {} cfg code initial facts inputs before middle
        world world' image executed (CallInputs.empty_valid _ _) related step
      have ⟨reached,restSuffix⟩ := ih related (by simpa [derivePlacement, step, Bind.bind, Option.bind] using checked)
      exact ⟨reached, restSuffix.trans suffix⟩

/-- The order comes from the MIR operands. Each physical location is found
by tracking that operand's name through the emitted instructions. -/
def PlacementFacts.arguments (facts : PlacementFacts) (operands : List Atom) :
    Option (List WordLocation) :=
  let stack := (List.range facts.stack.length).map WordLocation.stack
  let spills := facts.spills.map (fun slot => WordLocation.spill slot.1)
  operands.mapM fun atom => (stack ++ spills).find? (fun loc => decide (facts.lookup loc = some atom))

def readLocations (frame : Frame) (locations : List WordLocation) : Option (List Word) :=
  locations.mapM (WordLocation.read frame)

private theorem project_sound {facts : PlacementFacts} {inputs : Nat → Word} {frame : Frame}
    (valid : facts.matches inputs frame) (locations : List WordLocation) (operands : List Atom)
    (placed : locations.mapM facts.lookup = some operands) :
    readLocations frame locations = some (operands.map (Atom.eval inputs)) := by
  induction locations generalizing operands with
  | nil =>
    simp [List.mapM, List.mapM.loop, Pure.pure] at placed
    subst operands
    rfl
  | cons loc locations ih =>
    rw [List.mapM_cons] at placed
    cases found : facts.lookup loc with
    | none => simp [found, Bind.bind, Option.bind] at placed
    | some atom =>
      cases rest : locations.mapM facts.lookup with
      | none => simp [found, rest, Bind.bind, Option.bind] at placed
      | some tail =>
        simp [found, rest, Bind.bind, Option.bind, Pure.pure] at placed
        subst operands
        simp only [readLocations, List.mapM_cons, PlacementFacts.read_sound valid found,
          show locations.mapM (WordLocation.read frame) = some (tail.map (Atom.eval inputs))
            from ih tail rest, Bind.bind, Option.bind, Pure.pure, List.map_cons]

private theorem arguments_lookup (facts : PlacementFacts) (operands : List Atom)
    {locations : List WordLocation} (found : facts.arguments operands = some locations) :
    locations.mapM facts.lookup = some operands := by
  let candidates := (List.range facts.stack.length).map WordLocation.stack ++
    facts.spills.map (fun slot => WordLocation.spill slot.1)
  change operands.mapM (fun atom => candidates.find? (fun loc => decide (facts.lookup loc = some atom))) =
    some locations at found
  induction operands generalizing locations with
  | nil =>
    simp [List.mapM, List.mapM.loop, Pure.pure] at found
    subst locations
    rfl
  | cons head tail ih =>
    rw [List.mapM_cons] at found
    cases picked : candidates.find? (fun loc => decide (facts.lookup loc = some head)) with
    | none => simp [picked, Bind.bind, Option.bind] at found
    | some location =>
      cases rest : tail.mapM (fun atom => candidates.find? (fun loc => decide (facts.lookup loc = some atom))) with
      | none => simp [picked, rest, Bind.bind, Option.bind] at found
      | some locations' =>
        simp [picked, rest, Bind.bind, Option.bind, Pure.pure] at found
        subst locations
        have lookup : facts.lookup location = some head := by simpa using List.find?_some picked
        simp [List.mapM_cons, lookup, ih rest, Bind.bind, Option.bind, Pure.pure]

theorem PlacementFacts.arguments_sound {facts : PlacementFacts} {inputs : Nat → Word}
    {frame : Frame} {operands : List Atom} {locations : List WordLocation}
    (valid : facts.matches inputs frame) (found : facts.arguments operands = some locations) :
    readLocations frame locations = some (operands.map (Atom.eval inputs)) :=
  project_sound valid locations operands (arguments_lookup facts operands found)

/-- The MIR activation supplies typed operands at the cut. The derived
physical projection recovers their lowered word representation in order. -/
theorem arguments_bind_mir {facts : PlacementFacts} {inputs : Nat → Word} {frame : Frame}
    {atoms : List Atom} {locations : List WordLocation}
    (valid : facts.matches inputs frame) (found : facts.arguments atoms = some locations)
    (operands : List MIR.State.Value) (lowered : operands.mapM MIR.State.Value.word =
      .ok (atoms.map (Atom.eval inputs))) :
    (readLocations frame locations).elim (.error "missing physical operand") Except.ok =
      operands.mapM MIR.State.Value.word := by
  rw [PlacementFacts.arguments_sound valid found, lowered]
  rfl

/-- Physical conventions for an already flattened MIR result. In the
buffered convention the leading word is on the stack and the remaining
words use the published pointer at byte 32 and MIR's word arithmetic. -/
inductive ResultConvention where
  | stack
  | buffer

private def resultLocations (facts : PlacementFacts) (convention : ResultConvention)
    (leaves : List Atom) : Option (List WordLocation) :=
  match convention, leaves with
  | .stack, _ => some ((List.range leaves.length).map WordLocation.stack)
  | .buffer, [] => some []
  | .buffer, [_] => some [.stack 0]
  | .buffer, _ :: extra => do
    let base ← (facts.lookup (.spill 32)) >>= Atom.constant
    let slots := extra.zipIdx.map (fun (_,index) =>
      WordLocation.spill (base + BitVec.ofNat 256 ((index+1)*32)).toNat)
    some (.stack 0 :: slots)

def PlacementFacts.results (facts : PlacementFacts) (convention : ResultConvention)
    (leaves : List Atom) : Option (List WordLocation) := do
  let locations ← resultLocations facts convention leaves
  if locations.mapM facts.lookup = some leaves then some locations else none

theorem PlacementFacts.results_sound {facts : PlacementFacts} {inputs : Nat → Word}
    {frame : Frame} {convention : ResultConvention} {leaves : List Atom}
    {locations : List WordLocation}
    (valid : facts.matches inputs frame) (found : facts.results convention leaves = some locations) :
    readLocations frame locations = some (leaves.map (Atom.eval inputs)) := by
  unfold PlacementFacts.results at found
  cases layout : resultLocations facts convention leaves with
  | none => simp [layout, Bind.bind, Option.bind] at found
  | some candidate =>
    simp only [layout, Bind.bind, Option.bind] at found
    split at found
    · rename_i checked
      cases found
      exact project_sound valid _ _ checked
    · contradiction

def logicalResultWords (types : List MIR.State.ValueType) (values : List MIR.State.Value) :
    Except String (List Word) := do
  if types.length ≠ values.length then throw "MIR return owner arity mismatch"
  let leaves ← (types.zip values).mapM (fun (ty,value) => MIR.State.returnLeaves 34 ty value)
  leaves.flatten.mapM MIR.State.Value.word

/-- Return binding uses the logical leaf order from the MIR model, including
narrow words and pointers. The cut witness supplies the logical results;
the physical placement proof supplies the corresponding emitted words. -/
theorem results_bind_mir {facts : PlacementFacts} {inputs : Nat → Word} {frame : Frame}
    {convention : ResultConvention} {leaves : List Atom} {locations : List WordLocation}
    (valid : facts.matches inputs frame) (found : facts.results convention leaves = some locations)
    (types : List MIR.State.ValueType) (values : List MIR.State.Value) (logical : List (List MIR.State.Value))
    (arity : types.length = values.length)
    (shape : (types.zip values).mapM (fun (ty,value) => MIR.State.returnLeaves 34 ty value) = .ok logical)
    (words : logical.flatten.mapM MIR.State.Value.word = .ok (leaves.map (Atom.eval inputs))) :
    logicalResultWords types values =
        (readLocations frame locations).elim (.error "missing physical return word") Except.ok := by
  rw [PlacementFacts.results_sound valid found]
  simpa [logicalResultWords, arity, shape, Bind.bind, Except.bind] using words

end SolarTV.EVM.InternalCallLayout
