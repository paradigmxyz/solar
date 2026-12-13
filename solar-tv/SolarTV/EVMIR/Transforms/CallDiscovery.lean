import SolarTV.EVMIR.Transforms.CallPlacement

/-! Discover physical control flow from decoded bytecode and checked input
facts. The worklist proposes a graph. A separate closure check covers every
successful in-frame edge, including backedges, before the graph is used. -/

namespace SolarTV.EVM.InternalCallLayout
open EvmRules SolarTV.Execution EVM.State

namespace CallDiscovery

structure Point where
  pc : Nat
  facts : PlacementFacts := {}
  deriving DecidableEq

def Point.holds (point : Point) (inputs : Nat → Word) (frame : Frame) : Prop :=
  frame.pc = point.pc ∧ point.facts.matches inputs frame

private def nextPC (code : CodeChunks) (pc opcode : Nat) : Nat :=
  if (pushedWord opcode (code.immediate pc)).isSome then pc + 1 + pushWidth opcode
  else pc + 1

private def targets (cfg : Config) (code : CodeChunks) (point : Point) (opcode : Nat) :
    List Nat :=
  if 0 < (available cfg opcode).inputs then
    match point.facts.literal 0 with
    | some word => if (code.jumps 0).contains word.toNat then [word.toNat] else []
    | none => code.jumps 0
  else code.jumps 0

def successors (spec : CallInputs) (cfg : Config) (code : CodeChunks) (point : Point) :
    Option (List Point) := do
  if code.size ≤ point.pc then return [] else
  let byte ← code.get? point.pc
  let opcode := byte.toNat
  if stopsControl opcode then return [] else
  let facts ← placementStepWith spec cfg code point.facts point.pc
  let fall := Point.mk (nextPC code point.pc opcode) facts
  if opcode = 0x56 ∨ opcode = 0x57 then
    let taken := (targets cfg code point opcode).map fun pc => Point.mk pc facts
    return if opcode = 0x57 then fall :: taken else taken
  else
    return [fall]

private theorem targets_sound (cfg : Config) (code : CodeChunks) (point : Point)
    (opcode : Nat) (inputs : Nat → Word) (frame : Frame)
    (live : point.holds inputs frame) (image : frame.code = code.bytes)
    (valid : validJump frame.code ((frame.stack.take (available cfg opcode).inputs)[0]?.getD 0) = true) :
    (((frame.stack.take (available cfg opcode).inputs)[0]?.getD 0) : Word).toNat ∈
      targets cfg code point opcode := by
  rw [image, ← CodeChunks.jump_eq] at valid
  unfold targets
  split
  · rename_i hasOperand
    cases known : point.facts.literal 0 with
    | none => simpa [known] using valid
    | some word =>
      have stack := point.facts.literal_sound live.2 known
      rw [List.getElem?_take_of_lt hasOperand, stack, Option.getD_some] at valid ⊢
      simpa using valid
  · simpa using valid

/-- A successful in-frame step follows one of the computed edges. Every
edge carries its own stack and spill facts across a join or a loop. -/
theorem successor_sound (spec : CallInputs) (cfg : Config) (code : CodeChunks)
    (point : Point) (inputs : Nat → Word) (before after : Frame) (world world' : Journal)
    (edges : List Point) (valid : spec.Valid inputs before.environment.input)
    (live : point.holds inputs before) (image : before.code = code.bytes)
    (executed : instruction cfg world before = .ok (.next world' after))
    (computed : successors spec cfg code point = some edges) :
    (∃ edge ∈ edges, edge.holds inputs after ∧
      after.stack.drop edge.facts.stack.length = before.stack.drop point.facts.stack.length) ∧
      after.environment = before.environment := by
  have reaches : before.pc < code.size := by
    by_cases inside : before.pc < code.size
    · exact inside
    · have past : before.code.length ≤ before.pc := by
        rw [image, CodeChunks.size_eq]
        omega
      simp [instruction, instructionWithImage, past] at executed
  have inside : ¬ code.size ≤ point.pc := by rw [← live.1]; omega
  simp only [successors, inside, ite_false] at computed
  cases fetched : code.get? point.pc with
  | none => simp [fetched, Bind.bind, Option.bind] at computed
  | some byte =>
    simp only [fetched, Bind.bind, Option.bind] at computed
    have atPC : code.get? before.pc = some byte := by rw [live.1, fetched]
    have effect := decodedEffect cfg code before after world world' byte image executed atPC
    refine ⟨?_,effect.2.2.2.2.2.1.1⟩
    have control := effect.1
    let opcode := byte.toNat
    have continues : stopsControl opcode = false := by
      unfold ControlEffect at control
      split at control
      · rename_i pushed
        simp only [pushedWord] at pushed
        split at pushed
        · rename_i zero
          simp [stopsControl, opcode, zero]
        · split at pushed
          · rename_i range
            simp [stopsControl, opcode]
            omega
          · simp at pushed
      · split at control
        · rename_i branch
          rcases branch with branch | branch <;> simp [stopsControl, opcode, branch]
        · exact control.1
    simp only [show stopsControl byte.toNat = false from continues, Bool.false_eq_true, ite_false] at computed
    cases advanced : placementStepWith spec cfg code point.facts point.pc with
    | none => simp [advanced] at computed
    | some facts =>
      simp only [advanced] at computed
      have checked : placementStepWith spec cfg code point.facts before.pc = some facts := by
        rw [live.1, advanced]
      obtain ⟨matchAfter, suffix⟩ := placementStepWith_sound spec cfg code point.facts facts inputs
        before after world world' image executed valid live.2 checked
      by_cases isBranch : opcode = 0x56 ∨ opcode = 0x57
      · have branch : byte.toNat = 0x56 ∨ byte.toNat = 0x57 := isBranch
        have noPush : pushedWord byte.toNat (code.immediate before.pc) = none := by
          rcases branch with h | h <;> simp [pushedWord, h]
        simp only [ControlEffect, noPush, Option.isSome_none, Bool.false_eq_true,
          ite_false, branch, ite_true] at control
        simp only [branch, ite_true, Pure.pure, Option.some.injEq] at computed
        subst edges
        rcases control with ⟨jump,pc⟩ | ⟨conditional,pc⟩
        · have target := targets_sound cfg code point opcode inputs before live image jump
          refine ⟨⟨after.pc,facts⟩,?_,⟨rfl,matchAfter⟩,suffix⟩
          have inTaken : Point.mk after.pc facts ∈ (targets cfg code point opcode).map
              (fun pc => Point.mk pc facts) := by
            exact List.mem_map.mpr ⟨_,target,congrArg (fun p => Point.mk p facts) pc.symm⟩
          split
          · exact List.mem_cons_of_mem _ inTaken
          · exact inTaken
        · have fall : after.pc = nextPC code point.pc opcode := by
            rw [pc, live.1, nextPC, show opcode = 0x57 from conditional] <;> rfl
          exact ⟨⟨nextPC code point.pc opcode,facts⟩,by simp [opcode, conditional],⟨fall,matchAfter⟩,suffix⟩
      · have branch : ¬ (byte.toNat = 0x56 ∨ byte.toNat = 0x57) := isBranch
        have fall : after.pc = nextPC code point.pc opcode := by
          by_cases pushed : (pushedWord byte.toNat (code.immediate point.pc)).isSome = true
          · simpa [ControlEffect, live.1, pushed, nextPC, opcode] using control
          · simp only [ControlEffect, live.1, pushed, branch, ite_false] at control
            simpa [nextPC, opcode, pushed] using control.2
        simp only [branch, ite_false, Pure.pure, Option.some.injEq] at computed
        subst edges
        exact ⟨⟨nextPC code point.pc opcode,facts⟩,by simp [opcode],⟨fall,matchAfter⟩,suffix⟩

def Closed (spec : CallInputs) (cfg : Config) (code : CodeChunks)
    (root : Point) (graph : List Point) : Bool :=
  decide (root ∈ graph) && graph.all fun point =>
    ((successors spec cfg code point).map (fun edges =>
      edges.all (fun edge => decide (edge ∈ graph)))).getD false

private def explore (spec : CallInputs) (cfg : Config) (code : CodeChunks) :
    Nat → List Point → List Point → Option (List Point)
  | _, [], seen => some seen
  | 0, _ :: _, _ => none
  | fuel + 1, point :: todo, seen => do
    if point ∈ seen then explore spec cfg code fuel todo seen else
    let edges ← successors spec cfg code point
    explore spec cfg code fuel (edges ++ todo) (point :: seen)

/-- Search exact abstract states. Repeated states close loops. Fuel or a
failed transfer makes the search inconclusive. -/
def discover (spec : CallInputs) (cfg : Config) (code : CodeChunks)
    (fuel : Nat) (root : Point := ⟨0,{}⟩) : Option (List Point) := do
  let graph ← explore spec cfg code fuel [root] []
  if Closed spec cfg code root graph then some graph else none

theorem discover_closed {spec : CallInputs} {cfg : Config} {code : CodeChunks} {fuel : Nat}
    {root : Point} {graph : List Point} (found : discover spec cfg code fuel root = some graph) :
    Closed spec cfg code root graph = true := by
  unfold discover at found
  cases proposed : explore spec cfg code fuel [root] [] with
  | none => simp [proposed, Bind.bind, Option.bind] at found
  | some candidate =>
    simp only [proposed, Bind.bind, Option.bind] at found
    split at found
    · cases found
      assumption
    · contradiction

theorem reached {spec : CallInputs} {cfg : Config} {code : CodeChunks} {root : Point}
    {graph : List Point} {pcs : List Nat} {before after : Frame} (inputs : Nat → Word)
    (closed : Closed spec cfg code root graph = true)
    (path : StackFrame.Path cfg code pcs before after)
    (valid : spec.Valid inputs before.environment.input) (initial : root.holds inputs before) :
    ∃ point ∈ graph, point.holds inputs after ∧
      after.stack.drop point.facts.stack.length = before.stack.drop root.facts.stack.length := by
  simp only [Closed, Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true] at closed
  induction path generalizing root with
  | nil => exact ⟨root,closed.1,initial,rfl⟩
  | @step before middle after world world' pcs same executed rest ih =>
    have successorsClosed := closed.2 root closed.1
    cases found : successors spec cfg code root with
    | none => simp [found] at successorsClosed
    | some edges =>
      simp only [found, Option.map_some, Option.getD_some, List.all_eq_true,
        decide_eq_true_eq] at successorsClosed
      obtain ⟨⟨edge,member,live,saved⟩,envEq⟩ :=
        successor_sound spec cfg code root inputs before middle world world' edges
          valid initial same executed found
      obtain ⟨point,seen,final,tail⟩ :=
        ih (by simpa [envEq] using valid) live ⟨successorsClosed edge member,closed.2⟩
      exact ⟨point,seen,final,tail.trans saved⟩

/-- Universally lift a checked projection at a discovered PC to the
physical frame. This covers all incoming abstract states at that PC. -/
theorem atCut {spec : CallInputs} {cfg : Config} {code : CodeChunks} {root : Point}
    {graph : List Point} {pcs : List Nat} {before after : Frame} (inputs : Nat → Word)
    (closed : Closed spec cfg code root graph = true)
    (path : StackFrame.Path cfg code pcs before after)
    (valid : spec.Valid inputs before.environment.input) (initial : root.holds inputs before)
    (pc : Nat) (cut : after.pc = pc) (project : PlacementFacts → Prop)
    (checked : ∀ point ∈ graph, point.pc = pc → project point.facts) :
    ∃ facts, facts.matches inputs after ∧ project facts := by
  obtain ⟨point,member,live,_⟩ := reached inputs closed path valid initial
  exact ⟨point.facts,live.2,checked point member (live.1.symm.trans cut)⟩

structure CallSite where
  start : Nat
  callee : Nat
  resume : Nat
  deriving DecidableEq, Repr

private def pushAt (code : CodeChunks) (pc : Nat) : Option (Nat × Nat) := do
  let byte ← code.get? pc
  let word ← pushedWord byte.toNat (code.immediate pc)
  pure (word.toNat,pc + 1 + pushWidth byte.toNat)

/-- Recognize the emitted direct-call transfer in the discovered graph.
Both the callee and continuation must be decoded destinations. Computed
and spilled returns are followed by the successor analysis itself. -/
def callAt (code : CodeChunks) (pc : Nat) : Option CallSite := do
  let (resume,next) ← pushAt code pc
  let (callee,jump) ← pushAt code next
  if code.get? jump = some 0x56 && (code.jumps 0).contains resume &&
      (code.jumps 0).contains callee then some ⟨pc,callee,resume⟩ else none

def calls (code : CodeChunks) (graph : List Point) : List CallSite :=
  (graph.filterMap fun point => callAt code point.pc).eraseDups

end CallDiscovery
end SolarTV.EVM.InternalCallLayout
