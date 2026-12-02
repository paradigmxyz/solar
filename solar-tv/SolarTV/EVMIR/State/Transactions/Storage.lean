import SolarTV.EVMIR.State.Transactions.AmsterdamPricing
import SolarTV.EVMIR.State.Transactions.BlockAccess

/-! Amsterdam account, storage and message execution. Ordinary instructions
retain the bytecode semantics of the shared interpreter. Each child owns
private memory and a fresh signed state ledger, while inheriting the parent's
reservoir. Gas and journal settlement occur at the same frame boundary. -/

namespace SolarTV.EVM.State.Amsterdam
open EvmRules SolarTV.Execution
open SolarTV.EVM.Transaction.Reservoir (Meter FrameMeter Exit)
open SolarTV.EVM.Transaction.BlockAccess (Access)

def slotStateGas : Nat := 64 * stateByteGas

structure StorePrice where
  execution : Nat
  state : Nat
  refill : Nat
  refund : Int
  deriving DecidableEq

def storePrice (warm : Bool) (original current value : Word) : StorePrice :=
  let load := if warm then 100 else 2100
  let write := 10000
  let clear : Int := 11616
  if current = value then ⟨load,0,0,0⟩
  else if original = current then
    ⟨load+write,if original = 0 then slotStateGas else 0,0,
      if value = 0 then clear else 0⟩
  else
    let remove := if original ≠ 0 ∧ current = 0 then -clear else 0
    let add := if original ≠ 0 ∧ value = 0 then clear else 0
    let restored : Int := if original = value then write else 0
    ⟨load,0,if original = 0 ∧ value = 0 then slotStateGas else 0,
      remove + add + restored⟩

def StorePrice.debit (price : StorePrice) (meter : Meter) : Option Meter := do
  let meter ← meter.spendExecution price.execution
  let meter ← meter.spendState price.state
  return meter.refill price.refill

theorem new_cold_slot (value : Word) (changed : value ≠ 0) :
    storePrice false 0 0 value = ⟨12100,97920,0,0⟩ := by
  have nonzero : value ≠ 0#256 := changed
  simp [storePrice,slotStateGas,stateByteGas,Ne.symm nonzero,nonzero]

theorem restore_zero_slot (value : Word) (changed : value ≠ 0) :
    storePrice true 0 value 0 = ⟨100,0,97920,10000⟩ := by
  have nonzero : value ≠ 0#256 := changed
  simp [storePrice,slotStateGas,stateByteGas,Ne.symm nonzero,nonzero]

theorem cannot_pay_execution_from_reservoir (price : StorePrice) (meter : Meter)
    (short : meter.execution < price.execution) : price.debit meter = none := by
  simp [StorePrice.debit,Meter.spendExecution,short]

inductive Resume where
  | call (outOffset outSize : Nat) (precompile : Option Address)
  | create (address : Address)
  deriving DecidableEq

structure Child where
  checkpoint : Journal
  world : Journal
  parent : Frame
  frame : Frame
  gas : Split
  resume : Resume

inductive Step where
  | next (world : Journal) (frame : Frame) (meter : Meter)
  | child (entry : Child)
  | done (result : Result) (meter : Meter)

abbrev Action := Except String (Step × List Access)

def fail (world : Journal) (meter : Meter) (stop : Stop) (accesses : List Access := []) : Action :=
  .ok (.done ⟨stop,[],world,0,0⟩ meter,accesses)

private def ready (cfg : Config) (opcode : Nat) (stack : EVM.Stack) : Bool :=
  let info := available cfg opcode
  info.available && info.inputs ≤ stack.length && stack.length-info.inputs+info.outputs ≤ 1024

private def storageStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) : Action := do
  if !ready cfg opcode frame.stack then
    fail world meter .exception
  else
    let key := frame.stack.headD 0
    let owner := frame.environment.address
    let old := account world owner
    let current := slotsRead old.storage key
    let warm := world.warmSlots.contains (owner,key)
    if opcode = 0x54 then
      match meter.spendExecution (Storage.readPrice .amsterdam warm) with
      | none => fail world meter .outOfGas
      | some paid =>
        let resumed := {frame with
          pc := frame.pc+1
          stack := current :: frame.stack.drop 1
          gas := paid.execution}
        return (.next (warmSlot world owner key) resumed paid,[⟨owner,some key⟩])
    else if frame.environment.isStatic then fail world meter .exception
    else if meter.execution ≤ 2300 then fail world meter .outOfGas
    else
      let original := (world.original.find? (fun a => a.address == owner)).getD {address := owner}
      let value := frame.stack[1]?.getD 0
      let price := storePrice warm (slotsRead original.storage key) current value
      let accesses : List Access := if meter.execution ≥ Storage.readPrice .amsterdam warm then
          [⟨owner,some key⟩] else []
      match price.debit meter with
      | none => fail world meter .outOfGas accesses
      | some paid =>
        let worlds := warmSlot world owner key
        let updated := putAccount {worlds with refund := world.refund + price.refund}
          {old with storage := slotsWrite old.storage key value}
        return (.next updated
          {frame with pc := frame.pc+1, stack := frame.stack.drop 2, gas := paid.execution} paid,
          accesses)

private def resize (meter : Meter) (memory : List Byte) (offset count : Nat) :
    Except String (Option (Meter × List Byte)) := do
  let some paid := meter.spendExecution (memoryCharge memory offset count) | return none
  return some (paid, ← expand memory offset count)

private def accountStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) : Action := do
  if !ready cfg opcode frame.stack then return ← fail world meter .exception
  let address := (frame.stack.headD 0).setWidth 160
  if opcode != 0x31 && cfg.unknownCode == some address then
    throw "MIR root runtime code is unknown"
  let accessed := warmAddress world address
  let count := (frame.stack[3]?.getD 0).toNat
  let copied := if opcode = 0x3c then (available cfg 0x37).dynamic * ((count+31)/32) else 0
  let some paid := meter.spendExecution (accountPrice world address opcode + copied)
    | return ← fail world meter .outOfGas
  let old := account world address
  if opcode = 0x3c then
    let destination := (frame.stack[1]?.getD 0).toNat
    let source := (frame.stack[2]?.getD 0).toNat
    let some (paid,memory) ← resize paid frame.memory destination count
      | return ← fail world paid .outOfGas
    return (.next accessed {frame with
      pc := frame.pc+1
      stack := frame.stack.drop 4
      memory := writeBytes memory destination (readBytes old.code source count)
      gas := paid.execution} paid,[⟨address,none⟩])
  else
    let value := if opcode = 0x31 then old.balance
      else if opcode = 0x3b then BitVec.ofNat 256 old.code.length
      else if dead world address then 0 else Keccak.hash old.code
    return (.next accessed {frame with
      pc := frame.pc+1
      stack := value :: frame.stack.drop 1
      gas := paid.execution} paid,[⟨address,none⟩])

private def selfdestructStep (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter) : Action := do
  if !ready cfg 0xff frame.stack || frame.environment.isStatic then return ← fail world meter .exception
  let owner := frame.environment.address
  let beneficiary := (frame.stack.headD 0).setWidth 160
  let topup := (account world owner).balance != 0 && dead world beneficiary
  let accessCost := (available cfg 0xff).base +
    (if world.warmAddresses.contains beneficiary then 0 else coldAccessGas)
  let accesses : List Access := if meter.execution ≥ accessCost then
      [⟨owner,none⟩,⟨beneficiary,none⟩] else []
  let some paid := meter.spendExecution (accessCost + if topup then accountWriteGas else 0)
    | return ← fail world meter .outOfGas accesses
  let some paid := paid.spendState (if topup then accountStateGas else 0)
    | return ← fail world paid .outOfGas accesses
  return (.done ⟨.success,[],destruct world owner beneficiary,paid.execution,0⟩ paid,accesses)

private def callStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) : Action := do
  if !ready cfg opcode frame.stack then return ← fail world meter .exception
  let kind : Calls.Kind := if opcode = 0xf1 then .call else if opcode = 0xf2 then .callcode
    else if opcode = 0xf4 then .delegatecall else .staticcall
  let explicit := kind == .call || kind == .callcode
  let arg := fun i => frame.stack[i]?.getD 0
  let value := if explicit then arg 2 else 0
  if frame.environment.isStatic && kind == .call && value != 0 then return ← fail world meter .exception
  let first := if explicit then 3 else 2
  let inputOffset := (arg first).toNat
  let inputSize := (arg (first+1)).toNat
  let outOffset := (arg (first+2)).toNat
  let outSize := (arg (first+3)).toNat
  let some (paid,memory) ← resize meter frame.memory inputOffset inputSize
    | return ← fail world meter .outOfGas
  let some (paid,memory) ← resize paid memory outOffset outSize
    | return ← fail world paid .outOfGas
  let destination := (arg 1).setWidth 160
  let (code,resolution,checkpoint) := resolveCode world destination
  if cfg.unknownCode == some code.address then throw "MIR root runtime code is unknown"
  let message : Calls.Message := ⟨kind,destination,value,readBytes memory inputOffset inputSize⟩
  -- The target is loaded before its delegated address is priced.
  let accesses : List Access := if paid.execution ≥ callPrice world message 0 then
      [⟨destination,none⟩] else []
  let some paid := paid.spendExecution (callPrice world message resolution)
    | return ← fail world paid .outOfGas accesses
  let accesses := if code.delegated then ⟨code.address,none⟩ :: accesses else accesses
  let some gas := splitGas paid (callReservation world message) (arg 0).toNat
      (if Calls.hasValue message then callStipend else 0)
    | return ← fail world paid .outOfGas accesses
  let parent := {frame with pc := frame.pc+1, stack := frame.stack.drop (first+4), memory}
  let env := {Calls.childEnvironment parent.environment message with codeAddress := code.address}
  let entered := if kind == .delegatecall then some checkpoint
    else transferValue checkpoint env.caller env.address env.value
  if env.depth > 1024 || entered.isNone then
    let resumed := gas.finish gas.child .revert
    return (.next checkpoint {parent with stack := 0 :: parent.stack,returnData := [],gas := resumed.execution} resumed,
      accesses)
  else
    let pre := if code.address == destination && precompile .osaka code.address then some code.address else none
    return (.child ⟨checkpoint,entered.getD checkpoint,parent,
      {environment := env,code := code.bytes,gas := gas.child.execution},gas,.call outOffset outSize pre⟩,
      accesses)

def enterCreation (world : Journal) (creator address : Address) (value : Word) :
    Option Journal := do
  let fresh := {address,balance := (account world address).balance,nonce := 1,created := true : Account}
  let entered := putAccount world fresh
  let entered := {entered with original := fresh :: entered.original.filter (·.address != address)}
  transferValue entered creator address value

/-- A checker may reuse kernel-checked concrete creation addresses.
Every implementation of this interface is extensionally the ordinary hash
calculation, including the fallback for all other operands. -/
structure CreationAddresses where
  plain : Address → Nat → Address
  salted : Address → Word → List Byte → Address
  plain_eq : plain = createAddress
  salted_eq : salted = create2Address

def CreationAddresses.standard : CreationAddresses :=
  ⟨createAddress,create2Address,rfl,rfl⟩

private def createStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) (addresses : CreationAddresses) : Action := do
  if !ready cfg opcode frame.stack || frame.environment.isStatic then return ← fail world meter .exception
  let arg := fun i => frame.stack[i]?.getD 0
  let value := arg 0
  let length := (arg 2).toNat
  if length > maxInitcodeSize then return ← fail world meter .exception
  let offset := (arg 1).toNat
  let some (paid,memory) ← resize meter frame.memory offset length | return ← fail world meter .outOfGas
  let isCreate2 := opcode == 0xf5
  let some paid := paid.spendExecution (creationPrice length isCreate2) | return ← fail world paid .outOfGas
  let creator := account world frame.environment.address
  let parent := {frame with pc := frame.pc+1, stack := frame.stack.drop (if isCreate2 then 4 else 3),memory}
  if frame.environment.depth ≥ 1024 || creator.balance.ult value || creator.nonce ≥ 2^64-1 then
    return (.next world {parent with stack := 0 :: parent.stack,returnData := [],gas := paid.execution} paid,
      [⟨creator.address,none⟩])
  let input := readBytes memory offset length
  let address := if isCreate2 then addresses.salted creator.address (arg 3) input
    else addresses.plain creator.address creator.nonce
  let reserved := if dead world address then accountStateGas else 0
  let accesses : List Access := [⟨creator.address,none⟩,⟨address,none⟩]
  let some gas := splitGas paid reserved paid.execution 0 | return ← fail world paid .outOfGas accesses
  let checkpoint := warmAddress (putAccount world {creator with nonce := creator.nonce+1}) address
  if collision checkpoint address then
    let resumed := gas.finish gas.child .halt
    return (.next checkpoint {parent with stack := 0 :: parent.stack,returnData := [],gas := resumed.execution} resumed,
      accesses)
  let some entered := enterCreation checkpoint creator.address address value
    | return ← fail checkpoint paid .exception accesses
  let env := {frame.environment with
    address
    codeAddress := address
    caller := creator.address
    value
    input := []
    depth := frame.environment.depth+1}
  return (.child ⟨checkpoint,entered,parent,{environment := env,code := input,gas := gas.child.execution},gas,.create address⟩,
    accesses)

private def extendedStackStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) : Action := do
  let info := available cfg opcode
  if !info.available || !cfg.fork.atLeast .amsterdam then return ← fail world meter .exception
  let some paid := meter.spendExecution info.base | return ← fail world meter .outOfGas
  let some op := extendedStackOp opcode (frame.code[frame.pc+1]?.getD 0)
    | return ← fail world paid .exception
  match EVM.stepChecked (.ofEnvironment frame.environment frame.returnData) op frame.stack with
  | .error _ => return ← fail world paid .exception
  | .ok stack =>
    return (.next world {frame with pc := frame.pc+2, gas := paid.execution, stack} paid,[])

def instruction (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (addresses : CreationAddresses := .standard) : Action := do
  let frame := {frame with gas := meter.execution}
  let opcode := (frame.code[frame.pc]?.getD 0).toNat
  if opcode = 0x54 || opcode = 0x55 then storageStep cfg opcode world frame meter
  else if [0x31,0x3b,0x3c,0x3f].contains opcode then accountStep cfg opcode world frame meter
  else if [0xf1,0xf2,0xf4,0xfa].contains opcode then callStep cfg opcode world frame meter
  else if opcode = 0xf0 || opcode = 0xf5 then createStep cfg opcode world frame meter addresses
  else if opcode = 0xff then selfdestructStep cfg world frame meter
  else if isExtendedStack opcode then extendedStackStep cfg opcode world frame meter
  else
    -- These regular opcodes retain the Osaka semantics and execution tariffs.
    let regular := if [0x47,0x5c,0x5d,0xa0,0xa1,0xa2,0xa3,0xa4].contains opcode then
      {cfg with fork := .osaka} else cfg
    match ← SolarTV.EVM.State.instruction regular world frame with
    | .next world frame =>
      let accesses := if opcode = 0x47 then [⟨frame.environment.address,none⟩] else []
      return (.next world frame {meter with execution := frame.gas},accesses)
    | .done result => return (.done result {meter with execution := result.gas},[])
    | .call .. | .create .. => .error "Amsterdam message escaped the two-resource boundary"

theorem instruction_addressing (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (addresses : CreationAddresses) :
    instruction cfg world frame meter addresses = instruction cfg world frame meter := by
  obtain ⟨plain,salted,hPlain,hSalted⟩ := addresses
  subst plain
  subst salted
  rfl

structure Outcome where
  result : Result
  meter : Meter
  accesses : List Access
  deriving DecidableEq

def finishCreation (child : Outcome) (address : Address) : Outcome :=
  if child.result.stop ≠ .success then child
  else if child.result.data.length > maxCodeSize || child.result.data.headD 0 == 0xef then
    {child with result := {child.result with stop := .exception,data := []}}
  else match deposit child.meter child.result.data.length with
    | none => {child with result := {child.result with stop := .outOfGas,data := []}}
    | some meter =>
      let old := account child.result.world address
      let world := putAccount child.result.world {old with code := child.result.data}
      {child with result := {child.result with world},meter}

def Child.finish (entry : Child) (outcome : Outcome) : Journal × Frame × Meter :=
  let outcome := match entry.resume with
    | .call .. => outcome
    | .create address => finishCreation outcome address
  let exit := exitKind outcome.result.stop
  let meter := entry.gas.finish outcome.meter exit
  let world := if exit = .success then outcome.result.world else entry.checkpoint
  let (value,data,memory) := match entry.resume with
    | .call offset size _ =>
      let data := if exit = .halt then [] else outcome.result.data
      (if exit = .success then 1 else 0,data,writeBytes entry.parent.memory offset (data.take size))
    | .create address =>
      (if exit = .success then address.setWidth 256 else 0,
        if exit = .revert then outcome.result.data else [],entry.parent.memory)
  (world,{entry.parent with
    stack := value :: entry.parent.stack
    returnData := data
    memory
    gas := meter.execution},meter)

private theorem finishCreation_checkpoint (outcome : Outcome) (address : Address) :
    (finishCreation outcome address).meter.checkpoint = outcome.meter.checkpoint := by
  unfold finishCreation
  split
  · rfl
  · split
    · rfl
    · split
      · rfl
      · apply deposit_checkpoint
        assumption

/-- Resuming a bytecode caller preserves its frame checkpoint after every
child exit, including a failed code deposit on the creation path. -/
theorem Child.finish_checkpoint (entry : Child) (outcome : Outcome)
    (inherited : outcome.meter.checkpoint = entry.gas.parent.reservoir) :
    (entry.finish outcome).2.2.checkpoint = entry.gas.parent.checkpoint := by
  cases continuation : entry.resume with
  | call offset size precompile =>
    simpa only [Child.finish, continuation] using
      Amsterdam.finish_checkpoint entry.gas outcome.meter (exitKind outcome.result.stop) inherited
  | create address =>
    simpa only [Child.finish, continuation] using
      Amsterdam.finish_checkpoint entry.gas (finishCreation outcome address).meter
        (exitKind (finishCreation outcome address).result.stop)
        ((finishCreation_checkpoint outcome address).trans inherited)

theorem Child.finish_failed (entry : Child) (outcome : Outcome)
    (failed : outcome.result.stop ≠ .success) : (entry.finish outcome).1 = entry.checkpoint := by
  cases stop : outcome.result.stop with
  | success => contradiction
  | reverted | outOfGas | exception =>
    cases continuation : entry.resume <;> simp [Child.finish, continuation, finishCreation, stop, exitKind]

private def Child.precompileOutcome (entry : Child) : Option (Except String Outcome) :=
  match entry.resume with
  | .call _ _ (some address) => some (do
      let (stop,data,remaining) ← Precompiles.execute .osaka address entry.frame.environment.input
        entry.gas.child.execution
      pure ⟨⟨stop,data,entry.world,remaining,0⟩,{entry.gas.child with execution := remaining},[]⟩)
  | _ => none

def run (cfg : Config) : Nat → Journal → Frame → Meter → Except String Outcome
  | 0, _, _, _ => .error "Amsterdam world instruction evaluation limit"
  | fuel + 1, world, frame, meter => do
    match ← instruction cfg world frame meter with
    | (.done result meter,accesses) => return ⟨{result with work := result.work+1},meter,accesses⟩
    | (.next world frame meter,accesses) =>
      let result ← run cfg fuel world frame meter
      return {result with
        result := {result.result with work := result.result.work+1}
        accesses := accesses ++ result.accesses}
    | (.child entry,accesses) =>
      let child ← match entry.precompileOutcome with
        | some outcome => outcome
        | none => run cfg fuel entry.world entry.frame entry.gas.child
      let (world,frame,meter) := entry.finish child
      let result ← run cfg (fuel-child.result.work) world frame meter
      return {result with
        result := {result.result with work := result.result.work+child.result.work+1}
        accesses := accesses ++ child.accesses ++ result.accesses}
termination_by fuel _ _ _ => fuel
decreasing_by all_goals omega

def Child.run (entry : Child) (cfg : Config) (fuel : Nat) : Except String Outcome :=
  match entry.precompileOutcome with
  | some outcome => outcome
  | none => Amsterdam.run cfg fuel entry.world entry.frame entry.gas.child

/-- Private parent memory and return destinations on the stack cannot
change a child that has the same prepared frame, journal and split. -/
theorem Child.run_congr (left right : Child) (cfg : Config) (fuel : Nat)
    (frame : left.frame = right.frame) (world : left.world = right.world)
    (gas : left.gas = right.gas) (resume : left.resume = right.resume) :
    left.run cfg fuel = right.run cfg fuel := by
  simp [Child.run, Child.precompileOutcome, frame, world, gas, resume]

theorem run_child (cfg : Config) (fuel : Nat) (world : Journal) (frame : Frame) (meter : Meter)
    (entry : Child) (accesses : List Access)
    (action : instruction cfg world frame meter = .ok (.child entry,accesses)) :
    run cfg (fuel+1) world frame meter = (do
      let child ← entry.run cfg fuel
      let (world,frame,meter) := entry.finish child
      let result ← run cfg (fuel-child.result.work) world frame meter
      pure {result with
        result := {result.result with work := result.result.work+child.result.work+1}
        accesses := accesses ++ child.accesses ++ result.accesses}) := by
  rw [run.eq_def]
  simp only [action, Bind.bind, Except.bind]
  unfold Child.run
  cases entry.precompileOutcome <;> rfl

def settleRoot (world : Journal) (outcome : Outcome) : Outcome :=
  let exit := exitKind outcome.result.stop
  let gas := ((⟨outcome.meter,0⟩ : FrameMeter).settle exit).meter
  {outcome with meter := gas, result := {outcome.result with
    gas := gas.execution
    world := if exit = .success then finalize outcome.result.world else world}}

def execute (cfg : Config) (fuel : Nat) (world : Journal) (frame : Frame) (meter : Meter) :
    Except String Outcome := do
  if cfg.fork ≠ .amsterdam then .error "Amsterdam transaction meter requires Amsterdam" else
    return settleRoot world (← run cfg fuel world frame meter)

end SolarTV.EVM.State.Amsterdam
