"""Derive both creation paths from the settled Amsterdam value call."""

from check_caller_paths import Word, path_source
from check_caller_root import Frame, as_path, propose
from validator.common import Unsupported


def resume_source(image, decoded, opcodes, entry, branch_pc, condition):
    call = entry["call"]
    start = call["pc"] + 1
    extent = call["resumed_memory"]
    routes = propose(
        image,
        decoded,
        opcodes,
        Frame(start, (Word("first"), Word("selector")), "mem", extent),
        set(),
        stop_pc=branch_pc,
    )
    if len(routes) != 1 or routes[0].guard is not None:
        raise Unsupported("expected a straight-line continuation to the creation split")
    prefix = routes[0]
    if prefix.frames[-1].stack != (Word("first"), Word("selector")):
        raise Unsupported("creation split has an unexpected resumed stack")
    header = """import AmsterdamRootEntry
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix executionStep)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedVariables false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
private theorem length_word (value : Word) : (wordBytes value).length = 32 := wordBytes_length value
attribute [local irreducible] wordBytes readWord
"""
    path = path_source(
        "AfterCall",
        as_path(prefix, "returndata"),
        image,
        opcodes,
        ("first", "selector"),
        memory_extent=extent,
    )
    source = f"""
namespace AfterCall

def reachesCreation (journal : Journal) (env : World.Environment) (frame : Frame) : Prop :=
  let first := frame.stack.headD 0
  let selector := readWord env.input 0
  let mem := (endpoint env frame.memory frame.returnData first selector).memory
  if {condition} = 0#256 then
    ExecutionPrefix cfg journal {{frame with gas := 0}} journal
      (chooseCreationFallthrough.endpoint env mem frame.returnData first selector)
      (steps + chooseCreationFallthrough.steps) (cost + chooseCreationFallthrough.cost)
  else
    ExecutionPrefix cfg journal {{frame with gas := 0}} journal
      (chooseCreationTaken.endpoint env mem frame.returnData first selector)
      (steps + chooseCreationTaken.steps) (cost + chooseCreationTaken.cost)

private theorem fromLayout (journal : Journal) (env : World.Environment) (frame : Frame)
    (layout : frame.environment = env ∧ frame.code = image ∧ frame.pc = {start} ∧
      frame.stack = [frame.stack.headD 0, readWord env.input 0])
    (extent : frame.memory.length = {extent}) :
    reachesCreation journal env frame := by
  have startFrame : {{frame with gas := 0}} =
      stage0 env frame.memory frame.returnData (frame.stack.headD 0) (readWord env.input 0) := by
    rcases layout with ⟨envEq,codeEq,pcEq,stackEq⟩
    unfold stage0
    rw [← stackEq,← envEq,← codeEq,← pcEq]
  let first := frame.stack.headD 0
  let selector := readWord env.input 0
  let mem := (endpoint env frame.memory frame.returnData first selector).memory
  have path := checked journal env frame.memory frame.returnData first selector extent
  rw [← startFrame] at path
  unfold reachesCreation
  dsimp only
  split
  · rename_i ordinary
    exact path.append (chooseCreationFallthrough.checked journal env mem frame.returnData first selector ordinary)
  · rename_i salted
    exact path.append (chooseCreationTaken.checked journal env mem frame.returnData first selector salted)

theorem fromCall (journal : Journal) (env : World.Environment) (sample request : Word)
    (meter : Meter) (step : Amsterdam.Step) (accesses : List EVM.Transaction.BlockAccess.Access)
    (action : Amsterdam.instruction cfg journal (callFrame env sample request) meter = .ok (step,accesses)) :
    match step with
    | .done .. => True
    | .next world frame _ =>
      reachesCreation world env frame ∧ (frame.stack.headD 0 = 0 ∨ frame.stack.headD 0 = 1)
    | .child child => ∀ outcome,
      let (world,frame,_) := child.finish outcome
      reachesCreation world env frame ∧ (frame.stack.headD 0 = 0 ∨ frame.stack.headD 0 = 1) := by
  have continuation := callContinuation journal env sample request meter step accesses action
  have memory := callMemory journal env sample request meter step accesses action
  cases step
  · exact ⟨fromLayout _ _ _ continuation memory.1,memory.2⟩
  · intro outcome
    exact ⟨fromLayout _ _ _ (continuation outcome) (memory outcome).1,(memory outcome).2⟩
  · trivial

#print axioms fromCall

end AfterCall
"""
    metadata = {
        "pcs": [frame.pc for frame in prefix.frames],
        "debit_before_branch": prefix.amount,
    }
    return header + path + source, metadata
