import SolarTV.MIR.Transforms.AmsterdamEntry
import SolarTV.EVMIR.State.Transactions.CallerTrace

/-! Relate an entire Amsterdam caller to direct MIR. Root events are derived
in execution order, including repeated sites. Each side prepares a message
from its own operands and memory before it can share the checked child.
The physical backend supplies the tariff for instructions with no MIR
gas charge. Its out-of-gas cut consumes only the logical prefix already
matched to reached events. -/

namespace SolarTV.MIR.AmsterdamCaller
open EvmRules SolarTV.Execution MIR.State
open EVM.State.Amsterdam.CallerTrace
  (Point Event FrameReport ChildTrace Charge tracked messageOpcode)
open EVM.Transaction.Reservoir (Meter)
open EVM.State.Amsterdam (CreationAddresses)
open MIR.PricedEntry (callOp creationOp)
open MIR.TransferFromEntry (instAt)

structure Binding where
  function : Nat
  block : Nat
  instruction : Nat
  pc : Nat
  opcode : Nat
  before : Meter
  after : Meter
  child : Option Meter
  sample : Option Word
  deriving DecidableEq

def Binding.charge (binding : Binding) : Charge :=
  ⟨binding.pc,binding.opcode,binding.before,binding.after,binding.child,binding.sample⟩

private def opcodeOf : Operation → Option Nat
  | .context .gasSample => some 0x5a
  | .context (.environment opcode) => if tracked opcode then some opcode else none
  | .storage false false => some 0x54
  | .storage false true => some 0x55
  | .storage true false => some 0x5c
  | .storage true true => some 0x5d
  | .log topics => some (0xa0 + topics)
  | _ => none

private def logicalFrame (cfg : Config) (before : Frame) (opcode : Nat) (words : List Word)
    (meter : Meter) : EVM.State.Frame :=
  {environment := cfg.environment,code := [BitVec.ofNat 8 opcode],stack := words,
    memory := before.memory,returnData := before.returnData,gas := meter.execution}

/-- A checked operand and memory match relates CREATE or CREATE2 from direct
MIR to the emitted preparation for every Amsterdam execution and state meter. -/
theorem creation_boundary (cfg : Config) (evm : EVM.State.Config) (mir prepared : Frame)
    (op : MessageOp) (args : List Operand) (words : List Word) (opcode : Byte)
    (physical : Point)
    (creation : opcode = 0xf0 ∨ opcode = 0xf5)
    (decoded : messageArguments cfg mir op args = .ok (opcode.toNat,words,prepared,none))
    (fetched : physical.frame.code[physical.frame.pc]? = some opcode)
    (inputs : (EVM.State.available evm opcode.toNat).inputs = if opcode = 0xf5 then 4 else 3)
    (outputs : (EVM.State.available evm opcode.toNat).outputs = 1)
    (depth : (EVM.State.available evm opcode.toNat).inputs ≤ physical.frame.stack.length)
    (height : physical.frame.stack.length ≤ 1024)
    (sameWords : words = physical.frame.stack.take (EVM.State.available evm opcode.toNat).inputs)
    (sameEnv : cfg.environment = physical.frame.environment)
    (sameWorld : prepared.world = physical.world)
    (sameMemory : prepared.memory = physical.frame.memory)
    (sameData : prepared.returnData = physical.frame.returnData) :
    EVM.State.Amsterdam.messageBoundary
      (EVM.State.Amsterdam.instruction evm physical.world physical.frame physical.meter) =
    EVM.State.Amsterdam.messageBoundary (do
      let (opcode,operands,frame,_) ← messageArguments cfg mir op args
      EVM.State.Amsterdam.instruction evm frame.world
        (logicalFrame cfg frame opcode operands physical.meter) physical.meter) := by
  rw [EVM.State.Amsterdam.creation_boundary evm physical.world physical.frame physical.meter
    opcode creation fetched inputs outputs depth height]
  simp only [decoded, Bind.bind, Except.bind, sameWorld]
  have frame : logicalFrame cfg prepared opcode.toNat words physical.meter =
      {physical.frame with
        code := [opcode]
        pc := 0
        stack := physical.frame.stack.take (EVM.State.available evm opcode.toNat).inputs
        gas := physical.meter.execution} := by
    rcases physical with ⟨_,physicalFrame,_⟩
    cases physicalFrame
    simp_all [logicalFrame]
  rw [frame]

/-- A raw CALL, CALLCODE, DELEGATECALL or STATICCALL with its explicit
requested execution gas and ordered operands has the same preparation
at the captured MIR and emitted boundary. -/
theorem call_boundary (cfg : Config) (evm : EVM.State.Config) (mir prepared : Frame)
    (op : MessageOp) (args : List Operand) (words : List Word) (opcode : Byte)
    (physical : Point) (request : Word)
    (call : opcode = 0xf1 ∨ opcode = 0xf2 ∨ opcode = 0xf4 ∨ opcode = 0xfa)
    (decoded : messageArguments cfg mir op args = .ok (opcode.toNat,words,prepared,some request))
    (fetched : physical.frame.code[physical.frame.pc]? = some opcode)
    (inputs : (EVM.State.available evm opcode.toNat).inputs =
      if opcode = 0xf1 ∨ opcode = 0xf2 then 7 else 6)
    (outputs : (EVM.State.available evm opcode.toNat).outputs = 1)
    (depth : (EVM.State.available evm opcode.toNat).inputs ≤ physical.frame.stack.length)
    (height : physical.frame.stack.length ≤ 1024)
    (sameWords : request :: words = physical.frame.stack.take (EVM.State.available evm opcode.toNat).inputs)
    (sameEnv : cfg.environment = physical.frame.environment)
    (sameWorld : prepared.world = physical.world)
    (sameMemory : prepared.memory = physical.frame.memory)
    (sameData : prepared.returnData = physical.frame.returnData) :
    EVM.State.Amsterdam.messageBoundary
      (EVM.State.Amsterdam.instruction evm physical.world physical.frame physical.meter) =
    EVM.State.Amsterdam.messageBoundary (do
      let (opcode,operands,frame,requested) ← messageArguments cfg mir op args
      let gas ← required requested "missing explicit MIR call request"
      EVM.State.Amsterdam.instruction evm frame.world
        (logicalFrame cfg frame opcode (gas :: operands) physical.meter) physical.meter) := by
  rw [EVM.State.Amsterdam.call_boundary evm physical.world physical.frame physical.meter
    opcode call fetched inputs outputs depth height]
  simp only [decoded, required, Bind.bind, Except.bind, sameWorld]
  have frame : logicalFrame cfg prepared opcode.toNat (request :: words) physical.meter =
      {physical.frame with
        code := [opcode]
        pc := 0
        stack := physical.frame.stack.take (EVM.State.available evm opcode.toNat).inputs
        gas := physical.meter.execution} := by
    rcases physical with ⟨_,physicalFrame,_⟩
    cases physicalFrame
    simp_all [logicalFrame]
  rw [frame]

/-- A funded physical SSTORE has the same journal write as direct MIR.
Amsterdam supplies the refund and metered execution outside the SSA step. -/
theorem sstore_resumed (cfg : Config) (evm : EVM.State.Config)
    (mir : Frame) (before after : Point) (key written : Word) (tail : EVM.Stack)
    (accesses : List EVM.Transaction.BlockAccess.Access)
    (fetched : before.frame.code[before.frame.pc]? = some 0x55)
    (stack : before.frame.stack = key :: written :: tail)
    (op : (EVM.State.available evm 0x55).available = true)
    (inputs : (EVM.State.available evm 0x55).inputs = 2)
    (outputs : (EVM.State.available evm 0x55).outputs = 0)
    (space : tail.length ≤ 1024)
    (environment : cfg.environment = before.frame.environment)
    (world : mir.world = before.world)
    (memory : mir.memory = before.frame.memory)
    (stored : EVM.State.Amsterdam.instruction evm before.world before.frame before.meter =
      .ok (.next after.world after.frame after.meter,accesses)) :
    storageOperation cfg mir false true [key,written] =
      .ok (.returned (none,{mir with world := {after.world with refund := mir.world.refund}})) ∧
    after.frame.memory = mir.memory := by
  rw [EVM.State.Amsterdam.sstore_instruction evm before.world before.frame before.meter
    key written tail fetched stack op inputs outputs space] at stored
  dsimp only at stored
  split at stored
  · simp [EVM.State.Amsterdam.fail] at stored
  · rename_i writable
    split at stored
    · simp [EVM.State.Amsterdam.fail] at stored
    · split at stored
      · simp [EVM.State.Amsterdam.fail] at stored
      · simp only [Except.ok.injEq,Prod.mk.injEq,EVM.State.Amsterdam.Step.next.injEq] at stored
        obtain ⟨⟨updated,resumed,_⟩,_⟩ := stored
        rw [← updated, ← resumed]
        simp [storageOperation, effect, environment, world, writable, putAccount, warmSlot, memory]

private def response (stop : EVM.State.Stop) (frame : Frame) : Except String Transition :=
  match stop with
  | .outOfGas => .ok (.finished (finish .outOfGas frame))
  | .exception => .ok (.finished (finish .invalid frame))
  | _ => .error "unexpected halt at Amsterdam metered effect"

private def localStep (cfg : Config) (evm : EVM.State.Config) (functions : Functions) (fuel : Nat)
    (machine : Machine) (inst : Instruction) (opcode : Nat) (event : Event) :
    Except String Transition := do
  let words ← inst.operands.mapM (read machine.frame)
  let physical := event.before
  unless opcode == physical.opcode && physical.frame.stack.take words.length == words &&
      physical.world == machine.frame.world do
    throw "Amsterdam local operands, opcode or journal differ from MIR"
  let (step,_) ← EVM.State.Amsterdam.instruction evm machine.frame.world
    (logicalFrame cfg machine.frame opcode words physical.meter) physical.meter
  match step,event.effect with
  | .done result after,.halted stop meter =>
    unless result.stop == stop && after == meter do
      throw "Amsterdam local effect halted at a different budget from MIR"
    response stop machine.frame
  | .next world frame meter,.resumed physical none =>
    unless physical.world == world && physical.meter == meter &&
        (inst.result.isNone || physical.frame.stack.head? == frame.stack.head?) do
      throw "Amsterdam local result, effects or meter differ from MIR"
    let priced := if opcode == 0x5a then
        {cfg with layout := {cfg.layout with gasBefore := some event.before.meter.execution}} else cfg
    let .next work next ← transition fuel priced functions machine
      | throw "direct MIR halted at a funded Amsterdam effect"
    -- SSTORE's gas refund lives on the priced journal, outside the ordinary
    -- MIR storage update. All other direct MIR effects must already agree.
    let updated := if opcode == 0x55 then {next.frame.world with refund := world.refund}
      else next.frame.world
    unless updated == world && next.frame.memory == frame.memory do
      throw "direct MIR execution differs from its priced Amsterdam effect"
    if let some id := inst.result then
      let value ← read next.frame ⟨.local id,inst.ty⟩
      unless some value == frame.stack.head? do
        throw "direct MIR result differs from its priced Amsterdam effect"
    return .next work {next with frame := {next.frame with world := updated}}
  | _,_ => throw "Amsterdam local continuation differs from MIR"

/-- Apply the settled message to the current MIR continuation. -/
def resumeMessage (machine : Machine) (inst : Instruction) (opcode : Nat) (work : Nat)
    (settled : Journal × EVM.State.Frame × Meter) : Except String Transition := do
  let (world,frame,meter) := settled
  let word ← required frame.stack.head? "missing Amsterdam message result"
  let next := {machine.frame with
    world
    memory := frame.memory
    returnData := frame.returnData
    creationIndex := machine.frame.creationIndex + (if creationOp opcode then 1 else 0)
    messageGas := machine.frame.messageGas ++ [meter.execution]}
  let .returned (_,frame) ← assign next inst.result inst.ty (inst.result.map fun _ => word)
    | throw "Amsterdam MIR message result assignment failed"
  return .next work {machine with cursor := advance machine.cursor,frame}

private theorem head_take_one (stack : List Word) : (stack.take 1).head? = stack.head? := by
  cases stack <;> rfl

/-- A matched settlement gives the same MIR continuation even when the
physical caller has additional private words below the message result. -/
theorem resumeMessage_boundary (machine : Machine) (inst : Instruction) (opcode work : Nat)
    (leftWorld rightWorld : Journal) (left right : EVM.State.Frame) (leftMeter rightMeter : Meter)
    (same : (EVM.State.Amsterdam.Step.next leftWorld left leftMeter).messageBoundary =
      (EVM.State.Amsterdam.Step.next rightWorld right rightMeter).messageBoundary) :
    resumeMessage machine inst opcode work (leftWorld,left,leftMeter) =
      resumeMessage machine inst opcode work (rightWorld,right,rightMeter) := by
  simp only [EVM.State.Amsterdam.Step.messageBoundary, EVM.State.Amsterdam.Step.next.injEq] at same
  obtain ⟨world,frame,meter⟩ := same
  have head := congrArg (fun frame : EVM.State.Frame => frame.stack.head?) frame
  have memory := congrArg (fun frame : EVM.State.Frame => frame.memory) frame
  have data := congrArg (fun frame : EVM.State.Frame => frame.returnData) frame
  change (left.stack.take 1).head? = (right.stack.take 1).head? at head
  rw [head_take_one, head_take_one] at head
  change left.memory = right.memory at memory
  change left.returnData = right.returnData at data
  simp only [resumeMessage, head, world, meter, memory, data]

private def acceptReply (machine : Machine) (inst : Instruction) (opcode : Nat) (work : Nat)
    (logical : Journal × EVM.State.Frame × Meter) (physical : Point) :
    Except String Transition := do
  let (world,frame,meter) := logical
  unless physical.world == world && physical.meter == meter &&
      physical.frame.stack.head? == frame.stack.head? && physical.frame.returnData == frame.returnData do
    throw "Amsterdam child result, journal or resumed pools differ from MIR"
  resumeMessage machine inst opcode work logical

private def messageStep (cfg : Config) (evm : EVM.State.Config) (addresses : CreationAddresses)
    (machine : Machine)
    (inst : Instruction) (op : MessageOp) (event : Event) : Except String Transition := do
  let (opcode,args,prepared,requested) ← messageArguments cfg machine.frame op inst.operands
  let before := event.before
  unless messageOpcode opcode && opcode == before.opcode && before.world == prepared.world do
    throw "Amsterdam message opcode or journal differs from MIR"
  let words ← if callOp opcode then do
      let stack := before.frame.stack
      let available := BitVec.ofNat 256 before.meter.execution
      if requested.isNone && available.toNat != before.meter.execution then
        throw "Amsterdam implicit request requires a word-sized execution budget"
      let request := requested.getD available
      unless (stack.drop 1).take args.length == args do
        throw "Amsterdam message operands differ from MIR"
      unless requested.all (fun word => stack.head? == some word) do
        throw "Amsterdam explicit request differs from MIR"
      -- For an implicit request, the logical side requests the whole cap.
      -- The actual split below checks that the emitted request reaches it.
      pure (request :: args)
    else
      if before.frame.stack.take args.length == args then pure args
      else throw "Amsterdam creation value, initcode range or salt differs from MIR"
  let (step,_) ← EVM.State.Amsterdam.instruction evm prepared.world
    (logicalFrame cfg prepared opcode words before.meter) before.meter addresses
  match step,event.effect with
  | .done result after,.halted stop meter =>
    unless result.stop == stop && after == meter do
      throw "Amsterdam message halted at a different budget from MIR"
    response stop machine.frame
  | .next world frame meter,.resumed physical none =>
    acceptReply machine inst opcode 0 (world,frame,meter) physical
  | .child entry,.resumed physical (some (emitted,outcome)) =>
    unless MIR.AmsterdamEntry.sameChild emitted entry &&
      outcome.meter.checkpoint == entry.gas.parent.reservoir do
      throw "Amsterdam child preparation, split gas or checkpoint differs from MIR"
    acceptReply machine inst opcode outcome.result.work (entry.finish outcome) physical
  | _,_ => throw "Amsterdam message continuation differs from MIR"

private structure CheckedStep (events : List Event) where
  transition : Transition
  rest : List Event
  binding : Option Binding
  ordered : binding.toList.map Binding.charge ++ rest.map Event.charge = events.map Event.charge

private def eventStep (cfg : Config) (evm : EVM.State.Config) (addresses : CreationAddresses)
    (functions : Functions)
    (fuel : Nat) (machine : Machine) (inst : Instruction) (events : List Event) :
    Except String (CheckedStep events) :=
  match events with
  | [] => .error "missing Amsterdam caller event"
  | event :: rest => do
    unless inst.opcode.all cfg.available.contains do
      throw "Amsterdam MIR opcode is unavailable"
    let step ← match inst.operation with
      | .external op => messageStep cfg evm addresses machine inst op event
      | op =>
        let opcode ← required (opcodeOf op) "expected Amsterdam metered MIR instruction"
        localStep cfg evm functions fuel machine inst opcode event
    let charge := event.charge
    let body ← function functions machine.cursor.function
    let block ← required body.blocks[machine.cursor.block]? "unknown Amsterdam MIR block"
    let binding : Binding := ⟨machine.cursor.function,machine.cursor.block,
      block.phis.length + machine.cursor.next,charge.pc,charge.opcode,
      charge.before,charge.after,charge.child,charge.sample⟩
    return ⟨step,rest,some binding,rfl⟩

private structure CheckedRun (events : List Event) where
  result : Result
  bindings : List Binding
  ordered : bindings.map Binding.charge = events.map Event.charge

private def run (cfg : Config) (evm : EVM.State.Config) (addresses : CreationAddresses)
    (functions : Functions)
    (fuel : Nat) (machine : Machine) (events : List Event) (backendOutOfGas : Bool) :
    Except String (CheckedRun events) := do
  if halted : backendOutOfGas && events.isEmpty then
    have empty : events = [] := List.isEmpty_iff.mp (Bool.and_eq_true_iff.mp halted).2
    return ⟨finish .outOfGas machine.frame,[],by simp [empty]⟩
  match fuel with
  | 0 => throw "Amsterdam priced MIR work limit"
  | fuel+1 =>
    let site := instAt functions machine.cursor
    let metered := site.any fun inst => match inst.operation with
      | .external _ => true
      | op => (opcodeOf op).isSome
    let step : CheckedStep events ← if metered then do
        let inst ← required site "missing Amsterdam metered MIR instruction"
        eventStep cfg evm addresses functions fuel machine inst events
      else pure ⟨← transition fuel cfg functions machine,events,none,rfl⟩
    match step.transition with
    | .finished result =>
      if empty : step.rest = [] then
        return ⟨result,step.binding.toList,by simpa [empty] using step.ordered⟩
      else throw "unconsumed Amsterdam caller events"
    | .next work next =>
      if work > fuel then throw "Amsterdam priced MIR work limit" else
        let checked ← run cfg evm addresses functions (fuel-work) next step.rest backendOutOfGas
        return ⟨checked.result,step.binding.toList ++ checked.bindings,by
          rw [List.map_append,checked.ordered,step.ordered]⟩
termination_by fuel
decreasing_by all_goals omega

private def rawExit (result : Result) : Except String EVM.State.BudgetedPath.Exit :=
  match result.completion with
  | .success data => .ok ⟨.success,data,result.world⟩
  | .reverted data => .ok ⟨.reverted,data,result.world⟩
  | .outOfGas => .ok ⟨.outOfGas,[],result.world⟩
  | .invalid => .ok ⟨.exception,[],result.world⟩
  | .returned _ => .error "expected Amsterdam caller completion"

private def observe (initial : Journal) (result : Result) : Except String EVM.State.BudgetedPath.Exit := do
  let raw ← rawExit result
  return {raw with world := if raw.stop = .success then EVM.State.Amsterdam.finalize raw.world else initial}

/-- Select a captured entry using the executing and code addresses and a
calldata prefix. A different image at that entry fails the check. -/
structure ChildMIR where
  owner : Address
  codeAddress : Address
  inputPrefix : List Byte
  image : List Byte
  functions : Functions
  entry : Nat
  fuel : Nat

private def ChildMIR.matches (capture : ChildMIR) (frame : EVM.State.Frame) : Bool :=
  frame.environment.address == capture.owner && frame.environment.codeAddress == capture.codeAddress &&
    frame.environment.input.take capture.inputPrefix.length == capture.inputPrefix

structure CheckedChild where
  trace : ChildTrace
  logical : EVM.State.BudgetedPath.Exit
  agrees : logical =
    ⟨trace.report.outcome.result.stop,trace.report.outcome.result.data,trace.report.outcome.result.world⟩
  events : List Binding
  ordered : events.map Binding.charge = trace.report.events.map Event.charge

private def checkChild (evm : EVM.State.Config) (addresses : CreationAddresses)
    (capture : ChildMIR) (trace : ChildTrace) : Except String CheckedChild := do
  let physical := trace.entry.frame
  unless physical.code == capture.image && physical.pc == 0 && physical.stack.isEmpty &&
      physical.memory.isEmpty && physical.returnData.isEmpty do
    throw "Amsterdam child image or entry frame differs from captured MIR"
  let cfg : Config :=
    {fork := evm.fork, context := evm.block, environment := physical.environment,
      available := (List.range 256).filter (fun op => (EVM.State.available evm op).available),
      entry := true}
  let initial : Frame := {world := trace.entry.world,memory := [],arguments := []}
  let frame ← start capture.functions capture.entry initial.arguments initial
  let checked ← run cfg evm addresses capture.functions capture.fuel
    ⟨{function := capture.entry},[],frame⟩ trace.report.events trace.report.backendOutOfGas
  let logical ← rawExit checked.result
  let actual := trace.report.outcome.result
  if agrees : logical = ⟨actual.stop,actual.data,actual.world⟩ then
    return ⟨trace,logical,agrees,checked.bindings,checked.ordered⟩
  else throw "Amsterdam child raw exit differs from captured MIR"

private def checkChildren (evm : EVM.State.Config) (addresses : CreationAddresses)
    (captures : List ChildMIR) (children : List ChildTrace) : Except String (List CheckedChild) :=
  children.filterMapM fun trace =>
    match captures.filter (fun capture => capture.matches trace.entry.frame) with
    | [] => pure none
    | [capture] => some <$> checkChild evm addresses capture trace
    | _ => throw "ambiguous Amsterdam child MIR capture"

structure Receipt where
  outcome : EVM.State.Amsterdam.Outcome
  logical : EVM.State.BudgetedPath.Exit
  agrees : logical = ⟨outcome.result.stop,outcome.result.data,outcome.result.world⟩
  events : List Binding
  physicalCharges : List Charge
  ordered : events.map Binding.charge = physicalCharges
  exhaustion : Option Nat
  children : List CheckedChild

private def verify (cfg : Config) (evm : EVM.State.Config) (addresses : CreationAddresses)
    (functions : Functions)
    (entry fuel : Nat) (initial : Frame) (trace : FrameReport)
    (children : List CheckedChild) : Except String Receipt := do
  let frame ← start functions entry initial.arguments initial
  let checked ← run cfg evm addresses functions fuel ⟨{function := entry},[],frame⟩
    trace.events trace.backendOutOfGas
  let logical ← observe initial.world checked.result
  let outcome := EVM.State.Amsterdam.settleRoot initial.world trace.outcome
  if agrees : logical = ⟨outcome.result.stop,outcome.result.data,outcome.result.world⟩ then
    let exhaustion := if trace.backendOutOfGas then some trace.last.before.frame.pc else none
    return ⟨outcome,logical,agrees,checked.bindings,trace.events.map Event.charge,
      checked.ordered,exhaustion,children⟩
  else throw "Amsterdam caller and direct MIR terminal observations differ"

def checkRoot (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (evmFuel : Nat) (meter : Meter)
    (addresses : CreationAddresses := .standard) (captures : List ChildMIR := []) : Except String Receipt := do
  unless cfg.fork == .amsterdam && evm.fork == .amsterdam && cfg.callDepth != 0 do
    throw "expected Amsterdam caller and MIR configuration"
  let root := MIR.PricedEntry.rootFrame cfg image meter.execution
  let trace ← EVM.State.Amsterdam.CallerTrace.scan evm evmFuel ⟨initial.world,root,meter⟩ addresses
    !captures.isEmpty
  let children ← checkChildren evm addresses captures trace.children
  verify cfg evm addresses functions entry mirFuel initial trace.toFrameReport children

private theorem verify_outcome (cfg : Config) (evm : EVM.State.Config) (addresses : CreationAddresses)
    (functions : Functions)
    (entry fuel : Nat) (initial : Frame) (trace : FrameReport) (children : List CheckedChild)
    (receipt : Receipt)
    (checked : verify cfg evm addresses functions entry fuel initial trace children = .ok receipt) :
    receipt.outcome = EVM.State.Amsterdam.settleRoot initial.world trace.outcome := by
  unfold verify at checked
  cases started : start functions entry initial.arguments initial with
  | error reason => simp [started, Bind.bind, Except.bind] at checked
  | ok frame =>
    cases ran : run cfg evm addresses functions fuel ⟨{function := entry},[],frame⟩
        trace.events trace.backendOutOfGas with
    | error reason => simp [started, ran, Bind.bind, Except.bind] at checked
    | ok result =>
      cases observed : observe initial.world result.result with
      | error reason => simp [started, ran, observed, Bind.bind, Except.bind] at checked
      | ok logical =>
        simp only [started, ran, observed, Bind.bind, Except.bind] at checked
        split at checked
        · cases checked
          rfl
        · contradiction

theorem root_with_children_sound (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (evmFuel : Nat) (meter : Meter) (receipt : Receipt)
    (addresses : CreationAddresses) (captures : List ChildMIR)
    (checked : checkRoot cfg functions entry mirFuel initial evm image evmFuel meter addresses captures = .ok receipt) :
    EVM.State.Amsterdam.execute evm evmFuel initial.world
      (MIR.PricedEntry.rootFrame cfg image meter.execution) meter = .ok receipt.outcome := by
  simp only [checkRoot, Bool.and_eq_true, beq_iff_eq] at checked
  split at checked
  · rename_i forks
    let root := MIR.PricedEntry.rootFrame cfg image meter.execution
    have erased := EVM.State.Amsterdam.CallerTrace.scan_execute evm evmFuel
      ⟨initial.world,root,meter⟩ addresses forks.1.2 !captures.isEmpty
    change (do
      let trace ← EVM.State.Amsterdam.CallerTrace.scan evm evmFuel ⟨initial.world,root,meter⟩ addresses
        !captures.isEmpty
      let children ← checkChildren evm addresses captures trace.children
      verify cfg evm addresses functions entry mirFuel initial trace.toFrameReport children) = .ok receipt at checked
    cases scanned : EVM.State.Amsterdam.CallerTrace.scan evm evmFuel ⟨initial.world,root,meter⟩ addresses
        !captures.isEmpty with
    | error reason => simp [scanned, Bind.bind, Except.bind] at checked
    | ok trace =>
      cases verified : checkChildren evm addresses captures trace.children with
      | error reason => simp [scanned, verified, Bind.bind, Except.bind] at checked
      | ok children =>
        have accepted : verify cfg evm addresses functions entry mirFuel initial trace.toFrameReport children =
            .ok receipt := by
          simpa only [scanned, verified, Bind.bind, Except.bind] using checked
        change EVM.State.Amsterdam.execute evm evmFuel initial.world root meter = _
        rw [← erased, scanned, verify_outcome _ _ _ _ _ _ _ _ _ _ accepted]
        rfl
  · simp [throw, Bind.bind, Except.bind] at checked

theorem root_sound (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (evmFuel : Nat) (meter : Meter) (receipt : Receipt)
    (addresses : CreationAddresses)
    (checked : checkRoot cfg functions entry mirFuel initial evm image evmFuel meter addresses = .ok receipt) :
    EVM.State.Amsterdam.execute evm evmFuel initial.world
      (MIR.PricedEntry.rootFrame cfg image meter.execution) meter = .ok receipt.outcome :=
  root_with_children_sound cfg functions entry mirFuel initial evm image evmFuel meter receipt
    addresses [] checked

end SolarTV.MIR.AmsterdamCaller
