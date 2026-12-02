import SolarTV.MIR.State.Interpreter

/-! Execute ordinary MIR with explicit pre-GAS observations from the caller.
Internal transfers keep the trace in execution order, outside SSA frames. -/

namespace SolarTV.MIR.State

structure GasSample where
  function : String
  block : Nat
  instruction : Nat
  budget : Nat

def gasSite (functions : Functions) (cursor : Cursor) :
    Option (Function × Nat × Instruction) := do
  if !cursor.entered then none else
  let body ← (function functions cursor.function).toOption
  let block ← body.blocks[cursor.block]?
  let inst ← block.instructions[cursor.next]?
  match inst.operation with
  | .context .gasSample => some (body,block.phis.length + cursor.next,inst)
  | _ => none

def gasTraceStep (fuel : Nat) (cfg : Config) (functions : Functions)
    (machine : Machine) (trace : List GasSample) :
    Except String (Transition × List GasSample) := do
  let some (body,index,inst) := gasSite functions machine.cursor |
    return (← transition fuel cfg functions machine,trace)
  let sample :: rest := trace | throw "missing MIR GAS sample"
  unless body.returnBuffer == some sample.function &&
      machine.cursor.block == sample.block && index == sample.instruction do
    throw "MIR GAS sample site mismatch"
  if sample.budget < 2 && !inst.opcode.any (fun opcode => !cfg.available.contains opcode) then
    return (.finished (finish .outOfGas machine.frame),rest)
  let priced := {cfg with layout := {cfg.layout with gasBefore := some sample.budget}}
  return (← transition fuel priced functions machine,rest)

def runGasTrace (fuel : Nat) (cfg : Config) (functions : Functions)
    (machine : Machine) (trace : List GasSample) : Run := do
  match fuel with
  | 0 => throw "MIR evaluation work limit"
  | remaining+1 =>
    let (step,trace) ← gasTraceStep remaining cfg functions machine trace
    match step with
    | .finished result =>
      unless trace.isEmpty do throw "MIR execution ended with unused GAS samples"
      return result
    | .next extra next =>
      if extra > remaining then throw "MIR evaluation work limit"
      else runGasTrace (remaining-extra) cfg functions next trace
termination_by fuel
decreasing_by omega

def executeGasTrace (fuel : Nat) (cfg : Config) (functions : Functions) (entry : Nat)
    (frame : Frame) (trace : List GasSample) : Run := do
  if cfg.callDepth = 0 then throw "MIR internal call depth limit" else
  let initial ← start functions entry frame.arguments frame
  conclude cfg frame (runGasTrace fuel cfg functions ⟨{function := entry},[],initial⟩ trace)

end SolarTV.MIR.State
