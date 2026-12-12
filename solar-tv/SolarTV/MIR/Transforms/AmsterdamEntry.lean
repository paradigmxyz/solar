import SolarTV.MIR.Transforms.PricedEntry
import SolarTV.EVMIR.State.Transactions.Storage

/-! A priced Amsterdam runtime entry with one root message. Follow the
emitted prefix to obtain the execution gas and the state meter. Execute MIR
to its own message, supplying reached GAS samples in order. Compare the
two preparations, run the agreed child, and check the resumed and terminal
observations. Nested messages run through the ordinary Amsterdam interpreter. -/

namespace SolarTV.MIR.AmsterdamEntry
open EvmRules SolarTV.Execution MIR.State
open EVM.State.Amsterdam (Child Split Resume)
open EVM.Transaction.Reservoir (Meter)
open MIR.PricedEntry (callOp creationOp messageOp Sample)
open MIR.TransferFromEntry (instAt)

structure Cut where
  world : Journal
  frame : EVM.State.Frame
  meter : Meter
  fuel : Nat
  samples : List (Nat × Nat)

def toMessage (cfg : EVM.State.Config) :
    Nat → Journal → EVM.State.Frame → Meter → Except String Cut
  | 0, _, _, _ => .error "Amsterdam caller prefix work limit"
  | fuel+1, world, frame, meter => do
    let opcode := (frame.code[frame.pc]?.getD 0).toNat
    if messageOp opcode then return ⟨world,frame,meter,fuel,[]⟩
    match ← EVM.State.Amsterdam.instruction cfg world frame meter with
    | (.next world next after, _) =>
      let cut ← toMessage cfg fuel world next after
      return if opcode = 0x5a then {cut with samples := (frame.pc,meter.execution) :: cut.samples}
        else cut
    | _ => throw "Amsterdam runtime did not reach the root message"

/-- The child frame, entry journal, reservation, and forwarding must agree
before the child can be shared. Each side resumes using its own private
parent memory and continuation stack. -/
def sameChild (physical logical : Child) : Bool :=
  physical.frame == logical.frame && physical.world == logical.world &&
    physical.checkpoint == logical.checkpoint && physical.gas == logical.gas &&
    physical.resume == logical.resume

theorem sameChild_run (physical logical : Child) (evm : EVM.State.Config) (fuel : Nat)
    (matched : sameChild physical logical = true) :
    physical.run evm fuel = logical.run evm fuel := by
  simp only [sameChild, Bool.and_eq_true, beq_iff_eq] at matched
  exact Child.run_congr physical logical evm fuel
    matched.1.1.1.1 matched.1.1.1.2 matched.1.2 matched.2

structure Nested where
  gas : Split
  outcome : EVM.State.Amsterdam.Outcome
  deposited : Option EVM.State.Amsterdam.Outcome

private inductive Boundary where
  | stopped (stop : EVM.State.Stop) (meter : Meter)
  | resumed (world : Journal) (frame : EVM.State.Frame) (meter : Meter) (nested : Option Nested)

private def compareResume (physical logical : Journal × EVM.State.Frame × Meter)
    (nested : Option Nested) : Except String Boundary := do
  let (evmWorld,evmFrame,evmMeter) := physical
  let (mirWorld,mirFrame,mirMeter) := logical
  unless evmWorld == mirWorld && evmMeter == mirMeter &&
      evmFrame.stack.head? == mirFrame.stack.head? && evmFrame.returnData == mirFrame.returnData do
    throw "Amsterdam message reply or resumed meter differs from MIR"
  return .resumed mirWorld mirFrame mirMeter nested

private def bindBoundary (cfg : Config) (evm : EVM.State.Config) (physical : Cut)
    (machine : Machine) (op : MessageOp) (operands : List Operand) : Except String Boundary := do
  let (opcode,args,prepared,requested) ← messageArguments cfg machine.frame op operands
  unless messageOp opcode && physical.frame.code[physical.frame.pc]? == some (BitVec.ofNat 8 opcode) do
    throw "Amsterdam physical message opcode differs from MIR"
  let stack ← if callOp opcode then do
      let gas ← required requested "Amsterdam call requires an explicit gas request"
      pure (gas :: args)
    else pure args
  unless physical.frame.stack.take stack.length == stack && physical.world == prepared.world do
    throw "Amsterdam physical message operands or journal differ from MIR"
  let logical : EVM.State.Frame :=
    {environment := cfg.environment, code := [BitVec.ofNat 8 opcode], stack,
      memory := prepared.memory, returnData := prepared.returnData, gas := physical.meter.execution}
  let (left,_) ← EVM.State.Amsterdam.instruction evm physical.world physical.frame physical.meter
  let (right,_) ← EVM.State.Amsterdam.instruction evm prepared.world logical physical.meter
  match left,right with
  | .child physicalEntry,.child logicalEntry =>
    unless sameChild physicalEntry logicalEntry do
      throw "Amsterdam message input, child frame or split budget differs from MIR"
    let outcome ← physicalEntry.run evm physical.fuel
    unless outcome.meter.checkpoint == physicalEntry.gas.parent.reservoir do
      throw "Amsterdam child did not preserve its inherited checkpoint"
    let deposited := match physicalEntry.resume with
      | .create address => some (EVM.State.Amsterdam.finishCreation outcome address)
      | .call .. => none
    compareResume (physicalEntry.finish outcome) (logicalEntry.finish outcome)
      (some ⟨physicalEntry.gas,outcome,deposited⟩)
  | .next leftWorld leftFrame leftMeter,.next rightWorld rightFrame rightMeter =>
    compareResume (leftWorld,leftFrame,leftMeter) (rightWorld,rightFrame,rightMeter) none
  | .done a leftMeter,.done b rightMeter =>
    unless a == b && leftMeter == rightMeter do
      throw "Amsterdam message preparation halted differently from MIR"
    return .stopped b.stop rightMeter
  | _,_ => throw "Amsterdam message preparation differs from MIR"

private def observeMir (initial : Journal) (result : MIR.State.Result) :
    Except String EVM.State.BudgetedPath.Exit :=
  match result.completion with
  | .success data => .ok ⟨.success,data,EVM.State.Amsterdam.finalize result.world⟩
  | .reverted data => .ok ⟨.reverted,data,initial⟩
  | .outOfGas => .ok ⟨.outOfGas,[],initial⟩
  | .invalid => .ok ⟨.exception,[],initial⟩
  | .returned _ => .error "expected an Amsterdam runtime completion"

structure Binding (outcome : EVM.State.Amsterdam.Outcome) where
  opcode : Nat
  pc : Nat
  before : Meter
  after : Meter
  nested : Option Nested
  samples : List Sample
  logical : EVM.State.BudgetedPath.Exit
  agrees : logical = ⟨outcome.result.stop,outcome.result.data,outcome.result.world⟩

structure Receipt where
  outcome : EVM.State.Amsterdam.Outcome
  binding : Binding outcome

private def check (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (root : EVM.State.Frame) (fuel : Nat) (meter : Meter)
    (outcome : EVM.State.Amsterdam.Outcome) : Except String (Binding outcome) := do
  unless cfg.fork == .amsterdam && cfg.callDepth != 0 do
    throw "expected an Amsterdam MIR runtime"
  let cut ← toMessage evm fuel initial.world root meter
  let initialFrame ← start functions entry initial.arguments initial
  let logical ← MIR.PricedEntry.toMessage cfg functions mirFuel
    ⟨{function := entry},[],initialFrame⟩ cut.samples
  let machine := logical.machine
  let some ⟨destination,ty,annotation,.external op,operands⟩ := instAt functions machine.cursor
    | throw "missing Amsterdam MIR message site"
  unless annotation.all cfg.available.contains do
    throw "Amsterdam MIR message opcode is unavailable"
  let opcode := (cut.frame.code[cut.frame.pc]?.getD 0).toNat
  let (observed,after,nested) ← match ← bindBoundary cfg evm cut machine op operands with
    | .stopped .outOfGas meter => pure (⟨.outOfGas,[],initial.world⟩,meter,none)
    | .stopped .exception meter => pure (⟨.exception,[],initial.world⟩,meter,none)
    | .stopped .. => throw "unexpected Amsterdam message halt"
    | .resumed world frame meter nested =>
      let value ← required frame.stack.head? "missing Amsterdam MIR message result"
      let next := {machine.frame with
        world
        memory := frame.memory
        returnData := frame.returnData
        creationIndex := machine.frame.creationIndex + (if creationOp opcode then 1 else 0)
        messageGas := machine.frame.messageGas ++ [meter.execution]}
      let .returned (_,next) ← assign next destination ty (destination.map fun _ => value)
        | throw "Amsterdam MIR message result assignment failed"
      let work := ((nested.map (·.outcome.result.work)).getD 0)
      let result ← MIR.State.run (logical.fuel-work) cfg functions
        {machine with cursor := advance machine.cursor, frame := next}
      pure (← observeMir initial.world result,meter,nested)
  if agrees : observed = ⟨outcome.result.stop,outcome.result.data,outcome.result.world⟩ then
    return ⟨opcode,cut.frame.pc,cut.meter,after,nested,logical.samples,observed,agrees⟩
  else throw "Amsterdam priced MIR and emitted terminal observations differ"

def checkRoot (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (fuel : Nat) (meter : Meter) :
    Except String Receipt := do
  let root := MIR.PricedEntry.rootFrame cfg image meter.execution
  let outcome ← EVM.State.Amsterdam.execute evm fuel initial.world root meter
  let binding ← check cfg functions entry mirFuel initial evm root fuel meter outcome
  return ⟨outcome,binding⟩

theorem root_sound (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (fuel : Nat) (meter : Meter) (receipt : Receipt)
    (accepted : checkRoot cfg functions entry mirFuel initial evm image fuel meter = .ok receipt) :
    EVM.State.Amsterdam.execute evm fuel initial.world
      (MIR.PricedEntry.rootFrame cfg image meter.execution) meter = .ok receipt.outcome := by
  let root := MIR.PricedEntry.rootFrame cfg image meter.execution
  change EVM.State.Amsterdam.execute evm fuel initial.world root meter = .ok receipt.outcome
  change (do
    let outcome ← EVM.State.Amsterdam.execute evm fuel initial.world root meter
    let binding ← check cfg functions entry mirFuel initial evm root fuel meter outcome
    pure (Receipt.mk outcome binding)) = .ok receipt at accepted
  cases ran : EVM.State.Amsterdam.execute evm fuel initial.world root meter with
  | error _ => simp [ran, Bind.bind, Except.bind] at accepted
  | ok outcome =>
    cases matched : check cfg functions entry mirFuel initial evm root fuel meter outcome with
    | error _ => simp [ran, matched, Bind.bind, Except.bind] at accepted
    | ok binding =>
      simp [ran, matched, Bind.bind, Except.bind, Pure.pure, Except.pure] at accepted
      subst receipt
      rfl

end SolarTV.MIR.AmsterdamEntry
