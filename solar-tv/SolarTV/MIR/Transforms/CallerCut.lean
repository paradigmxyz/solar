import SolarTV.MIR.Transforms.TransferFromEntry

/-! Observe the first requested instruction of a direct MIR execution.
The interpreter supplies all transitions before that instruction. -/

namespace SolarTV.MIR.CallerCut
open EvmRules SolarTV.Execution MIR.State
open MIR.TransferFromEntry (instAt)

abbrev Observation := Nat × List Word × EVM.State.Journal × List Byte × List Byte

def observe (cfg : Config) (functions : Functions) (stops : List Nat) :
    Nat → Machine → Except String Observation
  | 0, _ => .error "symbolic MIR cut fuel"
  | fuel+1, machine => do
    if let some inst := instAt functions machine.cursor then
      if let some opcode := inst.opcode then
        if stops.contains opcode then
          let words ← inst.operands.mapM (read machine.frame)
          return (opcode,words,machine.frame.world,machine.frame.memory,machine.frame.returnData)
    let .next work next ← transition fuel cfg functions machine
      | .error "MIR finished before the symbolic cut"
    if work > fuel then .error "symbolic MIR cut fuel"
    else observe cfg functions stops (fuel-work) next
termination_by fuel _ => fuel
decreasing_by omega

theorem observeNext (cfg : Config) (functions : Functions) (stops : List Nat)
    (fuel : Nat) (machine next : Machine)
    (notStop : ((instAt functions machine.cursor).bind (·.opcode)).all
      (fun opcode => !stops.contains opcode) = true)
    (work : Nat) (room : work ≤ fuel)
    (stepped : transition fuel cfg functions machine = .ok (.next work next)) :
    observe cfg functions stops (fuel+1) machine = observe cfg functions stops (fuel-work) next := by
  rw [observe]
  have enough : ¬ fuel < work := Nat.not_lt.mpr room
  cases site : instAt functions machine.cursor with
  | none => simp [stepped, enough, Bind.bind, Except.bind]
  | some inst =>
    cases op : inst.opcode with
    | none => simp [op, stepped, enough, Bind.bind, Except.bind]
    | some opcode =>
      have absent : opcode ∉ stops := by simpa [site, op] using notStop
      simp [op, absent, stepped, enough, Bind.bind, Except.bind]

end SolarTV.MIR.CallerCut
