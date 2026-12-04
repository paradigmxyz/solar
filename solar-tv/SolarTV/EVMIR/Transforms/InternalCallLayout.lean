import SolarTV.EVMIR.Transforms.SpillLayout
import SolarTV.EVMIR.State.StackFrame
import SolarTV.MIR.State.Interpreter

/-! At an internal call boundary, the emitted stack and active spill words
supply the arguments of the typed MIR activation. A two-word return keeps
its first component on the stack and may publish its second in memory. -/

namespace SolarTV.EVM.InternalCallLayout
open EvmRules SolarTV.Execution EVM.State

inductive WordLocation where
  | stack (index : Nat)
  | spill (address : Nat)
  deriving DecidableEq

def WordLocation.read (frame : Frame) : WordLocation → Option Word
  | .stack index => frame.stack[index]?
  | .spill address =>
    if address + 32 ≤ frame.memory.length then some (readWord frame.memory address) else none

def arguments (frame : Frame) (locations : List WordLocation) : Option (List MIR.State.Value) :=
  locations.mapM fun location => (location.read frame).map (fun word => .scalar ⟨256,word⟩)

def pairMemory (memory : List Byte) (address extra : Word) : Except String (List Byte) := do
  let slot := (address+32).toNat
  let grown ← expand memory slot 32
  let stored := writeBytes grown slot (wordBytes extra)
  let active ← expand stored 32 32
  return writeBytes active 32 (wordBytes address)

/-- The direct MIR publication writes the extra component and its pointer
in the same order as the decoded physical publication window. -/
theorem publish_pair (cfg : MIR.State.Config) (frame : MIR.State.Frame)
    (name : String) (address first extra : Word) (params : List MIR.State.ValueType)
    (blocks : List MIR.State.Block)
    (binding : ((cfg.layout.functions.find? (·.1 == name)).bind (·.2.returnBuffer)) = some address)
    (placement : (MIR.State.placementBinding cfg name).map (·.returnBuffer) = .ok (some address)) :
    MIR.State.publishReturns cfg ⟨params,[.word 256,.word 256],blocks,some name⟩
      [.scalar ⟨256,first⟩,.scalar ⟨256,extra⟩] frame =
      (pairMemory frame.memory address extra).map (fun memory => {frame with memory}) := by
  cases lookup : MIR.State.placementBinding cfg name with
  | error => simp [lookup, Except.map] at placement
  | ok located =>
    have addressEq : located.returnBuffer = some address := by simpa [lookup, Except.map] using placement
    have leaf (word : Word) : MIR.State.returnLeaves 34 (.word 256) (.scalar ⟨256,word⟩) =
        .ok [.scalar ⟨256,word⟩] := rfl
    unfold MIR.State.publishReturns pairMemory
    simp [binding, lookup, addressEq, MIR.State.required, leaf, MIR.State.Value.word,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind,
      Pure.pure, Except.pure, Except.map]
    cases expanded : expand frame.memory ((address.toNat+32) % 2^256) 32 <;> simp [expanded]
    split <;> rfl

/-- A decoded recursive path with a checked private stack extent at each
edge. An inner activation can consume only the words it owns. -/
inductive Balanced (cfg : Config) (code : CodeChunks) (inputs outputs : Nat) :
    Frame → Frame → Prop where
  | leaf {before after pcs} : StackFrame.Path cfg code pcs before after →
      StackFrame.endHeight cfg code pcs inputs = some outputs → Balanced cfg code inputs outputs before after
  | nested {before childEntry childExit after entryPcs exitPcs saved} :
      StackFrame.Path cfg code entryPcs before childEntry →
      StackFrame.endHeight cfg code entryPcs inputs = some (inputs+saved) →
      Balanced cfg code inputs outputs childEntry childExit →
      StackFrame.Path cfg code exitPcs childExit after →
      StackFrame.endHeight cfg code exitPcs (outputs+saved) = some outputs →
      Balanced cfg code inputs outputs before after

theorem Balanced.suffix {cfg code inputs outputs before after}
    (path : Balanced cfg code inputs outputs before after) :
    after.stack.drop outputs = before.stack.drop inputs := by
  induction path with
  | leaf path shape => exact path.suffix inputs outputs shape
  | @nested before childEntry childExit after enterPcs exitPcs saved entry entryShape _ exit exitShape ih =>
    rw [exit.suffix (outputs+saved) outputs exitShape]
    have inner := congrArg (List.drop saved) ih
    rw [List.drop_drop, List.drop_drop] at inner
    exact inner.trans (entry.suffix inputs (inputs+saved) entryShape)

end SolarTV.EVM.InternalCallLayout
