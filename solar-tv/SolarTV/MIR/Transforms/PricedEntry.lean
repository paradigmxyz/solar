import SolarTV.MIR.Transforms.TransferFromEntry
import SolarTV.MIR.State.GasTrace
import SolarTV.EVMIR.State.GasTrace
import SolarTV.EVMIR.State.BudgetedPath
import SolarTV.EVMIR.State.Reentry
import SolarTV.MIR.Transforms.JournalEffects

/-! Supply direct MIR's otherwise unpriced GAS and message operations from
an actual emitted execution. The binding checks the reached operation and
message operands, the independent logical price, and the resumed balance.
Root GAS, calls and creations are consumed in order. Child execution stays inside
the ordinary interpreters and does not generate root events. -/

namespace SolarTV.MIR.PricedEntry
open EvmRules SolarTV.Execution MIR.State
open MIR.TransferFromEntry (instAt)
open SolarTV.EVM.State.GasTrace (Debit)

def callOp (opcode : Nat) : Bool := [0xf1,0xf2,0xf4,0xfa].contains opcode

def creationOp (opcode : Nat) : Bool := opcode == 0xf0 || opcode == 0xf5

def messageOp (opcode : Nat) : Bool := callOp opcode || creationOp opcode

def schedule (rows : List Debit) : List Debit :=
  rows.filter fun row => row.opcode == 0x5a || messageOp row.opcode.toNat || row.state.isSome

structure Sample where
  function : Nat
  block : Nat
  instruction : Nat
  pc : Nat
  gasBefore : Nat
  deriving DecidableEq

structure MessageCut where
  machine : Machine
  fuel : Nat
  samples : List Sample

private def samplePricing (cfg : Config) (functions : Functions) (cursor : Cursor)
    (samples : List (Nat × Nat)) : Except String (Config × List (Nat × Nat) × Option Sample) :=
  match gasSite functions cursor with
  | none => .ok (cfg,samples,none)
  | some (_,index,_) => do
    let (pc,before) :: pending := samples | throw "missing emitted GAS sample"
    pure ({cfg with layout := {cfg.layout with gasBefore := some before}},pending,
      some ⟨cursor.function,cursor.block,index,pc,before⟩)

private def toMessageWithin (cfg : Config) (functions : Functions) :
    Nat → Nat → Machine → List (Nat × Nat) → Except String MessageCut
  | steps+1, fuel+1, machine, samples => do
    if let some ⟨_,_,_,.external _,_⟩ := instAt functions machine.cursor then
      unless samples.isEmpty do throw "unconsumed emitted GAS samples"
      return ⟨machine,fuel,[]⟩
    let (priced,pending,sample) ← samplePricing cfg functions machine.cursor samples
    match ← transition fuel priced functions machine with
    | .next work next =>
      if work > fuel then throw "MIR prefix work limit"
      let cut ← toMessageWithin cfg functions steps (fuel-work) next pending
      return {cut with samples := sample.toList ++ cut.samples}
    | .finished _ => throw "MIR did not reach its message"
  | _, _, _, _ => .error "MIR prefix work limit"

/-- Enter the reached MIR message using the earlier GAS observations in
execution order. The caller still has to check the resulting operands. -/
def toMessage (cfg : Config) (functions : Functions) (fuel : Nat) (machine : Machine)
    (samples : List (Nat × Nat)) : Except String MessageCut :=
  toMessageWithin cfg functions fuel fuel machine samples

private def ordinarySite (site : Option Instruction) : Bool :=
  site.all fun inst => match inst.operation with | .external _ => false | _ => true

private theorem toMessageWithin_enough (cfg : Config) (functions : Functions)
    (fuel steps : Nat) (machine : Machine) (samples : List (Nat × Nat)) (enough : fuel ≤ steps) :
    toMessageWithin cfg functions steps fuel machine samples =
      toMessageWithin cfg functions fuel fuel machine samples := by
  induction fuel using Nat.strongRecOn generalizing steps machine samples with
  | ind fuel ih =>
    cases fuel with
    | zero => cases steps <;> rfl
    | succ fuel =>
      cases steps with
      | zero => omega
      | succ steps =>
        simp only [toMessageWithin.eq_1]
        split
        · rfl
        · cases samplePricing cfg functions machine.cursor samples with
          | error => rfl
          | ok pricedSample =>
            obtain ⟨priced,pending,sample⟩ := pricedSample
            simp only [Bind.bind, Except.bind]
            cases transition fuel priced functions machine with
            | error => rfl
            | ok step =>
              cases step with
              | finished => rfl
              | next work next =>
                simp only
                split
                · rfl
                · rw [ih (fuel-work) (by omega) steps next pending (by omega),
                    ih (fuel-work) (by omega) fuel next pending (by omega)]

/-- Enter a block whose parallel phi assignments also consume the shared MIR fuel. -/
theorem toMessage_work (cfg : Config) (functions : Functions) (fuel work : Nat)
    (machine next : Machine) (samples : List (Nat × Nat))
    (localSite : ordinarySite (instAt functions machine.cursor) = true)
    (noGas : gasSite functions machine.cursor = none)
    (step : transition (fuel+work) cfg functions machine = .ok (.next work next)) :
    toMessage cfg functions (fuel+work+1) machine samples = toMessage cfg functions fuel next samples := by
  unfold toMessage
  rw [toMessageWithin]
  split
  · rename_i external
    simp [external, ordinarySite] at localSite
  · have funded : ¬ work > fuel+work := by omega
    simp [samplePricing, noGas, step, funded, Bind.bind, Except.bind, Pure.pure, Except.pure]
    rw [toMessageWithin_enough cfg functions fuel (fuel+work) next samples (by omega)]
    cases toMessageWithin cfg functions fuel fuel next samples <;> rfl

theorem toMessage_step (cfg : Config) (functions : Functions) (fuel : Nat) (machine next : Machine)
    (samples : List (Nat × Nat))
    (localSite : ordinarySite (instAt functions machine.cursor) = true)
    (noGas : gasSite functions machine.cursor = none)
    (step : transition fuel cfg functions machine = .ok (.next 0 next)) :
    toMessage cfg functions (fuel+1) machine samples = toMessage cfg functions fuel next samples :=
  toMessage_work cfg functions fuel 0 machine next samples localSite noGas step

theorem toMessage_sample (cfg : Config) (functions : Functions) (fuel : Nat) (machine next : Machine)
    (pending : List (Nat × Nat)) (pc before index : Nat) (body : Function) (inst : Instruction)
    (localSite : ordinarySite (instAt functions machine.cursor) = true)
    (site : gasSite functions machine.cursor = some (body,index,inst))
    (step : transition fuel {cfg with layout := {cfg.layout with gasBefore := some before}}
      functions machine = .ok (.next 0 next)) :
    toMessage cfg functions (fuel+1) machine ((pc,before) :: pending) =
      (toMessage cfg functions fuel next pending).map (fun cut =>
        {cut with samples := ⟨machine.cursor.function,machine.cursor.block,index,pc,before⟩ :: cut.samples}) := by
  unfold toMessage
  rw [toMessageWithin]
  split
  · rename_i external
    simp [external, ordinarySite] at localSite
  · simp [samplePricing, site, step, Bind.bind, Except.bind, Pure.pure, Except.pure]
    cases toMessageWithin cfg functions fuel fuel next pending <;> rfl

theorem toMessage_atCall (cfg : Config) (functions : Functions) (fuel : Nat) (machine : Machine)
    (dest opcode : Option Nat) (ty : ValueType) (op : MessageOp) (args : List Operand)
    (site : instAt functions machine.cursor = some ⟨dest,ty,opcode,.external op,args⟩) :
    toMessage cfg functions (fuel+1) machine [] = .ok ⟨machine,fuel,[]⟩ := by
  simp [toMessage, toMessageWithin, site, Pure.pure, Except.pure]

structure Receipt where
  result : EVM.State.Result
  samples : List Sample
  budgets : List Nat
  returned : List Nat
  deriving DecidableEq

private def terminal (result : MIR.State.Result) : Except String EVM.State.BudgetedPath.Exit :=
  match result.completion with
  | .success data => .ok ⟨.success,data,result.world⟩
  | .reverted data => .ok ⟨.reverted,data,result.world⟩
  | .outOfGas => .ok ⟨.outOfGas,[],result.world⟩
  | .invalid => .ok ⟨.exception,[],result.world⟩
  | .returned _ => .error "expected a runtime entry completion"

private def callEvent (cfg : Config) (mir : Frame) (opcode : Nat) (args : List Word)
    (requested : Option Word) (row : Debit) : Except String Unit := do
  let some reached := row.call | return ()
  let ext ← required cfg.externalConfig "missing MIR external execution configuration"
  let value := opcode == 0xf1 || opcode == 0xf2
  let start := if value then 2 else 1
  let kind := if opcode == 0xf1 then Calls.Kind.call else if opcode == 0xf2 then .callcode
    else if opcode == 0xf4 then .delegatecall else .staticcall
  let inputOffset := (args[start]?.getD 0).toNat
  let inputSize := (args[start+1]?.getD 0).toNat
  let outputOffset := (args[start+2]?.getD 0).toNat
  let outputSize := (args[start+3]?.getD 0).toNat
  let endInput ← expand mir.memory inputOffset inputSize
  let active ← expand endInput outputOffset outputSize
  let address := (args[0]?.getD 0).setWidth 160
  let (code,resolution,_) := EVM.State.executionCode cfg.fork mir.world address
  let message : Calls.Message :=
    ⟨kind,address,if value then args[1]?.getD 0 else 0,readBytes active inputOffset inputSize⟩
  let fee := EVM.State.callBoundaryCharge ext mir.world message opcode resolution
    (memoryWords mir.memory) (memoryWords active)
  unless message == reached.message && code.address == reached.codeAddress &&
      code.bytes == reached.code && code.delegated == reached.delegated &&
      outputSize == reached.outputSize && row.before ≥ fee &&
      row.before-fee == reached.prepared &&
      requested.all (fun word => word.toNat == reached.requested) do
    throw "physical message request or preparation differs from MIR"
  if let some priced := row.message then
    let budget ← callBudget cfg mir ext active message opcode resolution requested
    unless budget == some (priced.supplied,reached.prepared-priced.charged) do
      throw "physical forwarded or retained gas differs from MIR"

private def creationEvent (cfg : Config) (mir : Frame) (opcode : Nat) (args : List Word)
    (row : Debit) : Except String Unit := do
  let some (.creation reached) := row.state | return ()
  let amount :: offset :: size :: rest := args | throw "invalid MIR creation operands"
  let salt := rest.head?
  unless (if opcode == 0xf5 then rest.length == 1 else rest.isEmpty) &&
      reached.salt == salt && reached.value == amount do
    throw "physical creation salt or value differs from MIR"
  let ext ← required cfg.externalConfig "missing MIR external execution configuration"
  let active ← expand mir.memory offset.toNat size.toNat
  let fee := EVM.State.createBoundaryCharge ext (opcode == 0xf5) size.toNat
    (memoryWords mir.memory) (memoryWords active)
  let prepared := row.before-fee
  unless row.before ≥ fee && prepared == reached.prepared &&
      readBytes active offset.toNat size.toNat == reached.initcode do
    throw "physical creation initcode or preparation differs from MIR"
  let creator := account mir.world cfg.environment.address
  let forwarded :=
    if cfg.environment.depth ≥ 1024 || creator.balance.ult amount || creator.nonce ≥ 2^64-1
    then none
    else some (if cfg.fork.atLeast .tangerineWhistle then prepared-prepared/64 else prepared)
  unless reached.forwarded == forwarded do
    throw "physical creation forwarded gas differs from MIR"

private def messageEvent (cfg : Config) (frame : Frame) (op : MessageOp)
    (operands : List Operand) (row : Debit) : Except String Unit := do
  let (opcode,args,mir,requested) ← messageArguments cfg frame op operands
  unless messageOp opcode && row.opcode.toNat == opcode do
    throw "physical message opcode differs from MIR"
  if creationOp opcode then creationEvent cfg mir opcode args row
  else callEvent cfg mir opcode args requested row

private inductive Post where
  | message (row : Debit) (destination : Option (Nat × ValueType))
  | storage (expected : Journal) (refund : Int)
  | log (emitted : World.Log)
  | halt (completion : Completion)

private def paidEffect (row : Debit) (price : Nat) (halt : Option EVM.State.Stop) :
    Except String (Option Post) := do
  unless row.stopped == halt do
    throw "physical state effect halted at a different price or permission"
  match halt with
  | some .outOfGas => return some (.halt .outOfGas)
  | some .exception => return some (.halt .invalid)
  | some _ => throw "unexpected state effect halt"
  | none =>
    unless row.after == row.before-price do
      throw "physical state effect has a different debit"
    return none

private def bindStorage (cfg : Config) (frame : Frame) (transient write : Bool)
    (operands : List Operand) (row : Debit) : Except String Post := do
  let args ← operands.mapM (read frame)
  let (key,written) ← match write,args with
    | false,[key] => pure (key,none)
    | true,[key,word] => pure (key,some word)
    | _,_ => throw "invalid MIR storage operands"
  let logical : EVM.State.StorageAccess := ⟨cfg.environment.address,key,transient,written⟩
  let some (.storage physical loaded refund) := row.state | throw "missing emitted storage event"
  unless logical == physical && logical.opcode == row.opcode.toNat do
    throw "physical storage access differs from MIR"
  let price := logical.price cfg.fork frame.world
  if let some halted ← paidEffect row price.gas
      (logical.stop cfg.fork frame.world cfg.environment.isStatic row.before) then
    return halted
  unless refund == price.refund && loaded == logical.output frame.world do
    throw "physical storage value or refund differs from MIR"
  return .storage (logical.write frame.world) price.refund

private def bindLog (cfg : Config) (frame : Frame) (topics : Nat)
    (operands : List Operand) (row : Debit) : Except String Post := do
  let offset :: count :: values ← operands.mapM (read frame) | throw "invalid MIR log operands"
  let some (.log emitted) := row.state | throw "missing emitted log event"
  unless topics == values.length && row.opcode.toNat == 0xa0 + topics do
    throw "physical log arity differs from MIR"
  let ext ← required cfg.externalConfig "missing physical opcode prices"
  let info := EVM.State.available ext row.opcode.toNat
  let price := info.base + info.dynamic * count.toNat +
    EVM.State.memoryCharge frame.memory offset.toNat count.toNat
  let halt := if cfg.environment.isStatic then some EVM.State.Stop.exception
    else if row.before < price then some .outOfGas else none
  if let some stopped ← paidEffect row price halt then return stopped
  let memory ← expand frame.memory offset.toNat count.toNat
  let expected : World.Log := ⟨cfg.environment.address,values,readBytes memory offset.toNat count.toNat⟩
  unless emitted == some expected do
    throw "physical log data or topics differ from MIR"
  return .log expected

private def bindStep (cfg : Config) (functions : Functions) (machine : Machine) (events : List Debit) :
    Except String (Config × List Debit × Option Sample × Option Post) := do
  match instAt functions machine.cursor with
  | some ⟨_,_,_,.context .gasSample,_⟩ =>
    let row ← required events.head? "missing emitted GAS event"
    let (_,index,_) ← required (gasSite functions machine.cursor) "missing MIR GAS site"
    let cursor := machine.cursor
    let sample : Sample := ⟨cursor.function,cursor.block,index,row.pc,row.before⟩
    unless row.opcode == 0x5a && cfg.available.contains 0x5a do
      throw "physical GAS event differs from MIR"
    if row.stopped == some .outOfGas then
      unless row.before < 2 && row.after == 0 && row.sample.isNone do
        throw "physical GAS failed at a different price from MIR"
      return (cfg,events.drop 1,some sample,some (.halt .outOfGas))
    unless row.stopped.isNone && row.before ≥ 2 && row.after == row.before-2 &&
        row.sample == some (BitVec.ofNat 256 (row.before-2)) do
      throw "physical GAS sample did not execute"
    return ({cfg with layout := {cfg.layout with gasBefore := some row.before}},events.drop 1,
      some sample,none)
  | some ⟨destination,ty,_,.external op,operands⟩ =>
    let row ← required events.head? "missing emitted message event"
    let budgets := List.replicate machine.frame.messageGas.length 0 ++ [row.before]
    let priced := {cfg with messageGas := some budgets}
    messageEvent priced machine.frame op operands row
    return (priced,events.drop 1,none,some (.message row (destination.map (·,ty))))
  | some ⟨_,_,_,.storage transient write,operands⟩ =>
    let row ← required events.head? "missing emitted storage event"
    return (cfg,events.drop 1,none,some (← bindStorage cfg machine.frame transient write operands row))
  | some ⟨_,_,_,.log count,operands⟩ =>
    let row ← required events.head? "missing emitted log event"
    return (cfg,events.drop 1,none,some (← bindLog cfg machine.frame count operands row))
  | _ => return (cfg,events,none,none)

private def messageReply (row : Debit) : Option (Word × List Byte) :=
  match row.call,row.state with
  | some call,_ => some (call.flag,call.data)
  | _,some (.creation creation) => some (creation.result,creation.data)
  | _,_ => none

private def afterMessage (frame : Frame) (event : Debit × Option (Nat × ValueType)) :
    Except String Unit := do
  let (row,destination) := event
  let (result,data) ← required (messageReply row) "MIR resumed an unpaid physical message"
  unless frame.messageGas.getLast? == some row.after && frame.returnData == data do
    throw "physical message continuation differs from MIR"
  if let some (id,ty) := destination then
    let received ← read frame ⟨.local id,ty⟩
    unless received == result do
      throw "physical message result differs from MIR"

private def applyPost (frame : Frame) (post : Post) : Except String Frame := do
  match post with
  | .message row destination =>
    afterMessage frame (row,destination)
    return frame
  | .storage expected refund =>
    unless frame.world == expected do throw "direct MIR storage update differs from its checked effect"
    return {frame with world := {frame.world with refund := frame.world.refund+refund}}
  | .log emitted =>
    unless frame.world.logs.getLast? == some emitted do throw "direct MIR did not emit the checked log"
    return frame
  | .halt _ => throw "direct MIR resumed a halted effect"

private def run (cfg : Config) (functions : Functions) (fuel : Nat) (machine : Machine)
    (events : List Debit) (backendOutOfGas : Bool) :
    Except String (MIR.State.Result × List Sample) := do
  if backendOutOfGas && events.isEmpty then
    return (finish .outOfGas machine.frame,[])
  match fuel with
  | 0 => .error "MIR priced entry work limit"
  | remaining+1 =>
    let (priced,events,sample,post) ← bindStep cfg functions machine events
    let step ← match post with
      | some (.halt completion) => pure (.finished (finish completion machine.frame))
      | _ => transition remaining priced functions machine
    match step with
    | .finished result =>
      unless events.isEmpty do throw "unconsumed emitted GAS or messages"
      match post with
      | some (.message event _) =>
        unless (messageReply event).isNone && (match result.completion with
            | .outOfGas | .invalid => true
            | _ => false) do
          throw "physical message stopped at a different boundary from MIR"
      | some (.storage ..) | some (.log ..) => throw "MIR halted before a paid state effect"
      | _ => pure ()
      return (result,sample.toList)
    | .next work next =>
      if work > remaining then .error "MIR priced entry work limit"
      else
        let frame ← match post with
          | none => pure next.frame
          | some action => applyPost next.frame action
        let (result,samples) ← run cfg functions (remaining-work) {next with frame} events backendOutOfGas
        return (result,sample.toList ++ samples)
termination_by fuel
decreasing_by omega

private def executeWith (cfg : Config) (functions : Functions) (entry fuel : Nat) (initial : Frame)
    (rows : List Debit) (backendOutOfGas : Bool) : Except String (MIR.State.Result × List Sample) := do
  if cfg.callDepth = 0 then throw "MIR internal call depth limit"
  let frame ← start functions entry initial.arguments initial
  let (result,samples) ← run cfg functions fuel ⟨{function := entry},[],frame⟩
    (schedule rows) backendOutOfGas
  return (← conclude cfg initial (.ok result),samples)

def execute (cfg : Config) (functions : Functions) (entry fuel : Nat) (initial : Frame)
    (rows : List Debit) : Except String (MIR.State.Result × List Sample) :=
  executeWith cfg functions entry fuel initial rows false

/-- Exhaustion at a backend-only instruction truncates the metered logical
prefix. Exhaustion at a mapped operation is still checked at that operation. -/
def backendExhaustion (physical : EVM.State.GasTrace.Report) : Bool :=
  physical.debits.getLast?.any fun row =>
    row.stopped == some .outOfGas && (schedule [row]).isEmpty

/-- Check a full direct-MIR execution driven by the emitted trace. Charge the
physical remaining gas since root MIR has no instruction tariff. The logical
and physical journals, including accumulated child refunds, must agree. -/
def check (cfg : Config) (functions : Functions) (entry fuel : Nat) (initial : Frame)
    (physical : EVM.State.GasTrace.Report) : Except String Receipt := do
  let .halted result := physical.exit | throw "physical execution reached a cut instead of halting"
  let (logical,samples) ← executeWith cfg functions entry fuel initial physical.debits
    (backendExhaustion physical)
  let funded := EVM.State.BudgetedPath.settle initial.world result
  let observed ← terminal logical
  unless observed = ⟨funded.stop,funded.data,funded.world⟩ do
    throw "priced MIR and emitted terminal observations differ"
  let budgets := (schedule physical.debits).filterMap fun row =>
    if messageOp row.opcode.toNat then some row.before else none
  return ⟨observed.result funded.gas,samples,budgets,logical.messageGas⟩

/-- The priced MIR receipt observes the ordinary emitted interpreter run.
The trace consumes the same work as the ordinary interpreter. -/
theorem sound (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (root : EVM.State.Frame) (target evmFuel : Nat)
    (physical : EVM.State.GasTrace.Report) (receipt : Receipt)
    (ran : EVM.State.GasTrace.toBoundary evm target evmFuel initial.world root = .ok physical)
    (accepted : check cfg functions entry mirFuel initial physical = .ok receipt) :
    (EVM.State.execute evmFuel evm initial.world root).map (fun result => {result with work := 0}) =
      .ok receipt.result := by
  have resumed := EVM.State.GasTrace.resume_until evm target evmFuel initial.world root
  rw [ran] at resumed
  simp only [Bind.bind, Except.bind] at resumed
  unfold check at accepted
  cases exit : physical.exit with
  | reached => simp [exit, throw] at accepted
  | halted result =>
    simp only [exit, EVM.State.GasTrace.Exit.resume] at resumed
    simp only [exit, Bind.bind, Except.bind] at accepted
    cases mir : executeWith cfg functions entry mirFuel initial physical.debits
        (backendExhaustion physical) with
    | error _ => simp [mir] at accepted
    | ok execution =>
      obtain ⟨logical,samples⟩ := execution
      cases observed : terminal logical with
      | error _ => simp [mir, observed] at accepted
      | ok observation =>
        let settled := EVM.State.BudgetedPath.settle initial.world result
        by_cases identical : observation = ⟨settled.stop,settled.data,settled.world⟩
        · simp [mir, observed, ← show settled = EVM.State.BudgetedPath.settle initial.world result from rfl,
            identical, Pure.pure, Except.pure] at accepted
          subst receipt
          unfold settled EVM.State.execute EVM.State.BudgetedPath.settle
          rw [← resumed]
          simp only [Bind.bind, Except.bind, Pure.pure, Except.pure, Except.map,
            EVM.State.BudgetedPath.Exit.result]
          split <;> rfl
        · simp [mir, observed, ← show settled = EVM.State.BudgetedPath.settle initial.world result from rfl,
            identical, throw] at accepted

def rootFrame (cfg : Config) (image : List Byte) (gas : Nat) : EVM.State.Frame :=
  {environment := cfg.environment, code := image, gas}

def checkRoot (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (evmFuel gas : Nat) : Except String Receipt := do
  unless cfg.fork == evm.fork do
    throw "physical and logical forks differ"
  let report ← EVM.State.GasTrace.toBoundary evm (image.length+1) evmFuel
    initial.world (rootFrame cfg image gas)
  check {cfg with externalConfig := some evm} functions entry mirFuel initial report

theorem root_sound (cfg : Config) (functions : Functions) (entry mirFuel : Nat) (initial : Frame)
    (evm : EVM.State.Config) (image : List Byte) (evmFuel gas : Nat) (receipt : Receipt)
    (accepted : checkRoot cfg functions entry mirFuel initial evm image evmFuel gas = .ok receipt) :
    (EVM.State.execute evmFuel evm initial.world (rootFrame cfg image gas)).map
        (fun result => {result with work := 0}) = .ok receipt.result := by
  simp only [checkRoot] at accepted
  split at accepted
  · cases ran : EVM.State.GasTrace.toBoundary evm (image.length+1) evmFuel
      initial.world (rootFrame cfg image gas) with
    | error _ => simp [ran, Bind.bind, Except.bind] at accepted
    | ok report =>
      exact sound {cfg with externalConfig := some evm} functions entry mirFuel initial evm
        (rootFrame cfg image gas) (image.length+1) evmFuel report receipt ran
        (by simpa only [ran, Bind.bind, Except.bind] using accepted)
  · simp [throw, Bind.bind, Except.bind] at accepted

/-- Read the ABI-entry state from the freshly entered child frame and check
the whole direct MIR execution. The raw reply must also agree before the
owning message frame applies its checkpoint and refunds. -/
def checkChild (evm : EVM.State.Config) (functions : Functions) (entry mirFuel fuel : Nat)
    (world : Journal) (frame : EVM.State.Frame) :
    Except String (EVM.State.Result × Receipt) := do
  unless frame.pc == 0 && frame.stack.isEmpty && frame.memory.isEmpty &&
      frame.returnData.isEmpty do
    throw "expected an untouched child entry frame"
  let trace ← EVM.State.GasTrace.toBoundary evm (frame.code.length+1) fuel world frame
  let .halted actual := trace.exit | throw "expected a terminal child trace"
  let cfg : Config :=
    {fork := evm.fork, context := evm.block, environment := frame.environment,
      available := (List.range 256).filter (fun op => (EVM.State.available evm op).available),
      externalConfig := some evm, entry := true}
  let initial : Frame := {world, memory := [], arguments := []}
  let receipt ← check cfg functions entry mirFuel initial trace
  let proposed := {receipt.result with work := actual.work}
  unless proposed = actual do
    throw "child reply needs raw effects before message settlement"
  return (proposed,receipt)

theorem child_sound (evm : EVM.State.Config) (functions : Functions)
    (entry mirFuel fuel : Nat) (world : Journal) (frame : EVM.State.Frame)
    (result : EVM.State.Result) (receipt : Receipt)
    (accepted : checkChild evm functions entry mirFuel fuel world frame = .ok (result,receipt)) :
    EVM.State.run fuel evm world frame = .ok result := by
  have resumed := EVM.State.GasTrace.resume_until evm (frame.code.length+1) fuel world frame
  unfold checkChild at accepted
  split at accepted
  · cases ran : EVM.State.GasTrace.toBoundary evm (frame.code.length+1) fuel world frame with
    | error => simp [ran, Bind.bind, Except.bind] at accepted
    | ok trace =>
      simp only [ran, Bind.bind, Except.bind] at accepted resumed
      split at accepted
      · rename_i actual terminal
        simp only [terminal, EVM.State.GasTrace.Exit.resume] at resumed
        split at accepted
        · contradiction
        · split at accepted
          · simp_all [Pure.pure, Except.pure]
          · simp [throw] at accepted
      · simp [throw] at accepted
  · simp [throw, Bind.bind, Except.bind] at accepted

/-- Choose a writing or reading entry using the actual nested frame. A
declined entry is evaluated by the ordinary recursive interpreter. -/
def childRoute (evm : EVM.State.Config) (address : Address) (image selector : List Byte)
    (functions : Functions) (entry mirFuel : Nat) : EVM.State.Reentry.Route :=
  fun fuel _ world frame =>
    if frame.pc == 0 && frame.environment.depth > 0 && frame.environment.address == address &&
        frame.environment.input.take 4 == selector && frame.code == image then
      (checkChild evm functions entry mirFuel fuel world frame).toOption.map fun pair => .ok pair.1
    else none

theorem childRoute_sound (evm : EVM.State.Config) (address : Address) (image selector : List Byte)
    (functions : Functions) (entry mirFuel : Nat) :
    EVM.State.Reentry.Sound evm (childRoute evm address image selector functions entry mirFuel) := by
  intro fuel _ _ world frame result routed
  unfold childRoute at routed
  split at routed
  · cases checked : checkChild evm functions entry mirFuel (fuel+1) world frame with
    | error => simp [checked, Except.toOption] at routed
    | ok reply =>
      obtain ⟨physical,receipt⟩ := reply
      simp [checked, Except.toOption] at routed
      subst result
      exact (child_sound evm functions entry mirFuel (fuel+1) world frame physical receipt checked).symm
  · contradiction

end SolarTV.MIR.PricedEntry
