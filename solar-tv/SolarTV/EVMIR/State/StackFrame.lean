import SolarTV.EVMIR.State.ControlFlow
import SolarTV.EVMIR.State.CodeChunks

/-! Check which words a physical region can touch above the stack suffix of
its suspended callers. Heights count only words owned by the current region. -/

namespace SolarTV.EVM.State
open EvmRules SolarTV.Execution

namespace StackFrame

def nextHeight (cfg : Config) (code : CodeChunks) (height pc : Nat) : Option Nat := do
  let opcode ← code.get? pc
  (stackMotion cfg pc opcode.toNat (code.immediate pc)).frameHeight height

def endHeight (cfg : Config) (code : CodeChunks) : List Nat → Nat → Option Nat
  | [], height => some height
  | pc :: pcs, height => do
    let next ← nextHeight cfg code height pc
    endHeight cfg code pcs next

/-- A path through decoded physical instructions. The list of PCs can vary
with input and includes the branch, call transfer, or return when taken. -/
inductive Path (cfg : Config) (code : CodeChunks) : List Nat → Frame → Frame → Prop where
  | nil (frame : Frame) : Path cfg code [] frame frame
  | step {before middle after : Frame} {world world' : Journal} {pcs : List Nat}
      (sameImage : before.code = code.bytes)
      (executed : instruction cfg world before = .ok (.next world' middle))
      (rest : Path cfg code pcs middle after) : Path cfg code (before.pc :: pcs) before after

theorem Path.suffix {cfg : Config} {code : CodeChunks} {pcs : List Nat} {before after : Frame}
    (path : Path cfg code pcs before after) (height next : Nat)
    (checked : endHeight cfg code pcs height = some next) :
    after.stack.drop next = before.stack.drop height := by
  induction path generalizing height with
  | nil frame =>
    simp only [endHeight, Option.some.injEq] at checked
    rw [checked]
  | @step before middle after world world' pcs same executed rest ih =>
    simp only [endHeight, Bind.bind, Option.bind] at checked
    cases h : nextHeight cfg code height before.pc with
    | none => simp [h] at checked
    | some middleHeight =>
      simp only [h] at checked
      rw [ih middleHeight checked]
      unfold nextHeight at h
      cases fetched : code.get? before.pc with
      | none => simp [fetched, Bind.bind, Option.bind] at h
      | some byte =>
        simp only [fetched, Bind.bind, Option.bind] at h
        have raw : instructionWithImage cfg world before before.code.length byte
            (pushValue before.code before.pc) (validJump before.code) = .ok (.next world' middle) := by
          have found : before.code[before.pc]? = some byte := by
            rw [same, ← CodeChunks.get_eq]
            exact fetched
          simpa only [instruction, found, Option.getD_some] using executed
        have effect := instruction_control cfg world before _ byte _ _ _ middle raw rfl
        have stack := effect.2.1 middle.stack rfl
        have literal : pushValue before.code before.pc = code.immediate before.pc := by
          rw [same]
          exact (funext (code.immediate_eq before.pc)).symm
        rw [literal] at stack
        exact StackMotion.frame_suffix _ _ _ _ _ h stack

end StackFrame
end SolarTV.EVM.State
