import SolarTV.EVMIR.Transforms.IndexedEntry
import SolarTV.MIR.State.Interpreter

/-! Relate a decoded indirect transfer to its selected logical continuation.
Every admitted target has its own stack-to-SSA relation and MIR edge proof.
Separate certificates establish the pre-transfer invariants. -/

namespace SolarTV.EVM.ContinuationLayout
open EvmRules SolarTV.Execution State

structure Route where
  pc : Nat
  cursor : MIR.State.Cursor

def lookup (routes : List Route) (pc : Nat) : Option Route :=
  routes.find? (·.pc == pc)

theorem lookup_pc {routes : List Route} {pc : Nat} {route : Route}
    (found : lookup routes pc = some route) : route.pc = pc := by
  have eq := List.find?_some (by simpa only [lookup] using found)
  exact beq_iff_eq.mp eq

/-- All possible successful targets at a checked point must have a binding.
An unknown target ranges over the whole complete image's decoded labels. -/
def covers (code : CodeChunks) (cut : Nat) (points : List IndexedEntry.Point)
    (routes : List Route) : Bool :=
  points.all fun point => point.pc != cut ||
    match point.words.word 0 with
    | some word => !(code.jumps 0).contains word.toNat || (lookup routes word.toNat).isSome
    | none => (code.jumps 0).all fun pc => (lookup routes pc).isSome

theorem resolves (code : CodeChunks) (cfg : Config) (cuts : List Nat)
    (roots seen : List IndexedEntry.Point) (routes : List Route) (cut : Nat)
    (closed : IndexedEntry.Closed code cfg true cuts roots seen [] = true)
    (coverage : covers code cut seen routes = true)
    (inputs : ∀ opcode, IndexedEntry.isJump opcode = true → 0 < (available cfg opcode).inputs)
    (frame : Frame) (path : IndexedEntry.FramePrefix cfg (code.bytes ++ []) cuts roots frame)
    (atCut : frame.pc = cut) (target : Word) (stack : frame.stack[0]? = some target)
    (valid : validJump code.bytes target = true) :
    ∃ route, lookup routes target.toNat = some route := by
  obtain ⟨point, found, matchFrame⟩ := IndexedEntry.reached code cfg [] true cuts roots seen []
    (fun _ => rfl) closed inputs frame path
  have selected := List.all_eq_true.mp coverage point found
  have atPoint : point.pc = cut := matchFrame.1.symm.trans atCut
  simp only [atPoint, bne_self_eq_false, Bool.false_or] at selected
  rw [← CodeChunks.jump_eq] at valid
  have checked : (lookup routes target.toNat).isSome = true := by
    cases word : point.words.word 0 with
    | none =>
      rw [word] at selected
      exact List.all_eq_true.mp selected _ (by simpa using valid)
    | some wordValue =>
      have equal : target = wordValue := Option.some.inj (stack.symm.trans (matchFrame.2.1 0 _ word))
      simpa only [word, ← equal, valid, Bool.not_true, Bool.false_or] using selected
  cases binding : lookup routes target.toNat with
  | none => simp [binding] at checked
  | some route => exact ⟨route, rfl⟩

/-- On the admitted branch an indirect transfer consumes exactly its target.
The same physical instruction may select a different route in another frame. -/
theorem jump (cfg : Config) (world : Journal) (frame : Frame) (target : Word)
    (rest : List Word) (base dynamic : Nat)
    (opcode : available cfg 0x56 = ⟨true,base,dynamic,1,0⟩)
    (fetched : frame.code[frame.pc]? = some (0x56 : Byte))
    (words : frame.stack = target :: rest) (fits : rest.length ≤ 1024)
    (dest : validJump frame.code target = true) :
    instruction cfg world frame = if frame.gas < base then stepExhausted world else
      .ok (.next world {frame with pc := target.toNat, stack := rest, gas := frame.gas-base}) := by
  have inCode : frame.pc < frame.code.length := (List.getElem?_eq_some_iff.mp fetched).1
  simp [instruction, instructionWithImage, fetched, Nat.not_le_of_gt inCode, opcode, pureOp,
    words, Nat.not_lt.mpr fits, dest]

/-- Compose the physical edge with the actual one-step MIR interpreter.
The caller supplies the per-destination relation that connects payload words,
live memory and typed locals. A route absent from the map cannot be certified. -/
theorem corresponds (cfg : Config) (mcfg : MIR.State.Config) (functions : MIR.State.Functions)
    (world : Journal) (frame : Frame) (mir : MIR.State.Machine) (target : Word)
    (rest : List Word) (base dynamic work : Nat) (routes : List Route) (route : Route)
    (found : lookup routes target.toNat = some route)
    (opcode : available cfg 0x56 = ⟨true,base,dynamic,1,0⟩)
    (fetched : frame.code[frame.pc]? = some (0x56 : Byte))
    (words : frame.stack = target :: rest) (fits : rest.length ≤ 1024)
    (dest : validJump frame.code target = true)
    (related : Route → Frame → MIR.State.Machine → Prop)
    (edge : ∃ after extra, MIR.State.transition work mcfg functions mir = .ok (.next extra after) ∧
      after.cursor = route.cursor ∧ related route
        {frame with pc := route.pc, stack := rest, gas := frame.gas-base} after) :
    if frame.gas < base then instruction cfg world frame = stepExhausted world else
    ∃ physical logical extra,
      instruction cfg world frame = .ok (.next world physical) ∧
      MIR.State.transition work mcfg functions mir = .ok (.next extra logical) ∧
      physical.pc = route.pc ∧ logical.cursor = route.cursor ∧ related route physical logical := by
  rw [jump cfg world frame target rest base dynamic opcode fetched words fits dest]
  split
  · rfl
  · obtain ⟨after, extra, step, cursor, binding⟩ := edge
    have pc := lookup_pc found
    exact ⟨_, after, extra, rfl, step, pc.symm, cursor, by simpa only [pc] using binding⟩

end SolarTV.EVM.ContinuationLayout
