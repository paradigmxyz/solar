import SolarTV.EVMIR.State.Transactions.AmsterdamPricing
import SolarTV.EVMIR.State.Transactions.BlockAccess
import SolarTV.State.MemoryLaws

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

private def callKind (opcode : Nat) : Calls.Kind :=
  if opcode = 0xf1 then .call else if opcode = 0xf2 then .callcode
  else if opcode = 0xf4 then .delegatecall else .staticcall

private def callHasValueOperand (kind : Calls.Kind) : Bool := kind == .call || kind == .callcode

private def callArity (kind : Calls.Kind) : Nat := if callHasValueOperand kind then 7 else 6

private inductive CallPreparation where
  | halted (result : Result) (meter : Meter)
  | rejected (world : Journal) (memory : List Byte) (meter : Meter)
  | entered (checkpoint world : Journal) (memory : List Byte) (child : Frame) (gas : Split) (resume : Resume)

private def prepareCall (cfg : Config) (kind : Calls.Kind) (world : Journal)
    (environment : World.Environment) (memory : List Byte) (operands : EVM.Stack) (meter : Meter) :
    Except String (CallPreparation × List Access) := do
  let failure (meter : Meter) (stop : Stop) (accesses : List Access := []) :=
    (.halted ⟨stop,[],world,0,0⟩ meter,accesses)
  let explicit := callHasValueOperand kind
  let arg := fun i => operands[i]?.getD 0
  let value := if explicit then arg 2 else 0
  if environment.isStatic && kind == .call && value != 0 then return failure meter .exception
  let first := if explicit then 3 else 2
  let inputOffset := (arg first).toNat
  let inputSize := (arg (first+1)).toNat
  let outOffset := (arg (first+2)).toNat
  let outSize := (arg (first+3)).toNat
  let some (paid,memory) ← resize meter memory inputOffset inputSize
    | return failure meter .outOfGas
  let some (paid,memory) ← resize paid memory outOffset outSize
    | return failure paid .outOfGas
  let destination := (arg 1).setWidth 160
  let (code,resolution,checkpoint) := resolveCode world destination
  if cfg.unknownCode == some code.address then throw "MIR root runtime code is unknown"
  let message : Calls.Message := ⟨kind,destination,value,readBytes memory inputOffset inputSize⟩
  -- The target is loaded before its delegated address is priced.
  let accesses : List Access := if paid.execution ≥ callPrice world message 0 then
      [⟨destination,none⟩] else []
  let some paid := paid.spendExecution (callPrice world message resolution)
    | return failure paid .outOfGas accesses
  let accesses := if code.delegated then ⟨code.address,none⟩ :: accesses else accesses
  let some gas := splitGas paid (callReservation world message) (arg 0).toNat
      (if Calls.hasValue message then callStipend else 0)
    | return failure paid .outOfGas accesses
  let env := {Calls.childEnvironment environment message with codeAddress := code.address}
  let entered := if kind == .delegatecall then some checkpoint
    else transferValue checkpoint env.caller env.address env.value
  if env.depth > 1024 || entered.isNone then
    let resumed := gas.finish gas.child .revert
    return (.rejected checkpoint memory resumed,accesses)
  else
    -- Native dispatch uses the original callee after charging code resolution.
    let pre := if precompile .osaka destination then some destination else none
    return (.entered checkpoint (entered.getD checkpoint) memory
      {environment := env,code := code.bytes,gas := gas.child.execution} gas (.call outOffset outSize pre),accesses)

private def CallPreparation.resumesWith (preparation : CallPreparation)
    (memory : List Byte) (offset size : Nat) : Prop :=
  match preparation with
  | .halted .. => True
  | .rejected _ active _ => active = memory
  | .entered _ _ active _ _ resume => active = memory ∧ ∃ pre, resume = .call offset size pre

private theorem resize_expanded (meter : Meter) (memory grown : List Byte) (offset count : Nat)
    (expanded : expand memory offset count = .ok grown) :
    resize meter memory offset count =
      .ok ((meter.spendExecution (memoryCharge memory offset count)).map (·,grown)) := by
  cases paid : meter.spendExecution (memoryCharge memory offset count) <;>
    simp [resize, paid, expanded, Bind.bind, Except.bind, Pure.pure, Except.pure]

set_option maxHeartbeats 2500000 in
set_option linter.unusedSimpArgs false in
private theorem prepareCall_resumesWith (cfg : Config) (kind : Calls.Kind) (world : Journal)
    (environment : World.Environment) (memory input active : List Byte) (operands : EVM.Stack)
    (meter : Meter) (preparation : CallPreparation) (accesses : List Access)
    (first : Nat) (first_eq : first = if callHasValueOperand kind then 3 else 2)
    (inputOffset inputSize outputOffset outputSize : Nat)
    (offsetIn : (operands[first]?.getD 0).toNat = inputOffset)
    (sizeIn : (operands[first+1]?.getD 0).toNat = inputSize)
    (offsetOut : (operands[first+2]?.getD 0).toNat = outputOffset)
    (sizeOut : (operands[first+3]?.getD 0).toNat = outputSize)
    (expandedIn : expand memory inputOffset inputSize = .ok input)
    (expandedOut : expand input outputOffset outputSize = .ok active)
    (prepared : prepareCall cfg kind world environment memory operands meter = .ok (preparation,accesses)) :
    preparation.resumesWith active outputOffset outputSize := by
  unfold prepareCall at prepared
  dsimp only at prepared
  simp only [← first_eq, offsetIn, sizeIn, offsetOut, sizeOut,
    resize_expanded _ _ _ _ _ expandedIn,
    Bind.bind, Except.bind, Pure.pure, Except.pure] at prepared
  cases firstPaid : meter.spendExecution (memoryCharge memory inputOffset inputSize) <;>
    simp only [firstPaid, Option.map] at prepared
  case' some paid =>
    simp only [resize_expanded _ _ _ _ _ expandedOut] at prepared
    cases secondPaid : paid.spendExecution (memoryCharge input outputOffset outputSize) <;>
      simp only [secondPaid, Option.map] at prepared
  all_goals
    repeat' first
      | contradiction
      | solve
        | simp only [Except.ok.injEq, Prod.mk.injEq] at prepared
          obtain ⟨rfl,-⟩ := prepared
          simp [CallPreparation.resumesWith]
      | split at prepared <;>
        try simp only [throw, Except.throw, Bind.bind, Except.bind] at prepared

private def CallPreparation.resumeParent (preparation : CallPreparation) (frame : Frame) (arity : Nat) : Step :=
  match preparation with
  | .halted result meter => .done result meter
  | .rejected world memory meter =>
    let parent := {frame with pc := frame.pc+1, stack := 0 :: frame.stack.drop arity, memory,
                              returnData := [], gas := meter.execution}
    .next world parent meter
  | .entered checkpoint world memory child gas resume =>
    .child ⟨checkpoint,world,{frame with pc := frame.pc+1, stack := frame.stack.drop arity, memory},
      child,gas,resume⟩

private def callStep (cfg : Config) (opcode : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) : Action := do
  if !ready cfg opcode frame.stack then return ← fail world meter .exception
  let kind := callKind opcode
  let arity := callArity kind
  let (prepared,accesses) ← prepareCall cfg kind world frame.environment frame.memory (frame.stack.take arity) meter
  return (prepared.resumeParent frame arity,accesses)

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
  if length > maxInitcodeSize then return ← fail world meter .outOfGas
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

/-- The reached SLOAD reads the current slot, updates access warmth, and
spends only the execution pool. The reservoir and state ledger stay on the meter. -/
theorem sload_instruction (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (key : Word) (tail : EVM.Stack)
    (fetched : frame.code[frame.pc]? = some 0x54)
    (stack : frame.stack = key :: tail)
    (availableOp : (available cfg 0x54).available = true)
    (inputs : (available cfg 0x54).inputs = 1)
    (outputs : (available cfg 0x54).outputs = 1)
    (space : tail.length + 1 ≤ 1024) :
    let owner := frame.environment.address
    let current := slotsRead (account world owner).storage key
    let charge := Storage.readPrice .amsterdam (world.warmSlots.contains (owner,key))
    instruction cfg world frame meter =
      match meter.spendExecution charge with
      | none => fail world meter .outOfGas
      | some paid => .ok (.next (warmSlot world owner key)
          {frame with pc := frame.pc+1,stack := current :: tail,gas := paid.execution} paid,
          [⟨owner,some key⟩]) := by
  have readyLoad : ready cfg 0x54 frame.stack = true := by
    simp [ready, availableOp, inputs, outputs, stack, space]
  dsimp only
  unfold instruction
  simp only [fetched, Option.getD_some]
  change storageStep cfg 0x54 world {frame with gas := meter.execution} meter = _
  rw [stack] at readyLoad
  simp [storageStep, readyLoad, stack, Pure.pure, Except.pure]

/-- The creation caller's subsequent store uses the current journal and
both gas pools. The source slot and word come from the reached stack. -/
theorem sstore_instruction (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (key value : Word) (tail : EVM.Stack)
    (fetched : frame.code[frame.pc]? = some 0x55)
    (stack : frame.stack = key :: value :: tail)
    (availableOp : (available cfg 0x55).available = true)
    (inputs : (available cfg 0x55).inputs = 2)
    (outputs : (available cfg 0x55).outputs = 0)
    (space : tail.length ≤ 1024) :
    let owner := frame.environment.address
    let old := account world owner
    let original := (world.original.find? (fun a => a.address == owner)).getD {address := owner}
    let warm := world.warmSlots.contains (owner,key)
    let price := storePrice warm (slotsRead original.storage key) (slotsRead old.storage key) value
    let accesses : List Access := if meter.execution ≥ Storage.readPrice .amsterdam warm then
      [⟨owner,some key⟩] else []
    instruction cfg world frame meter =
      if frame.environment.isStatic then fail world meter .exception
      else if meter.execution ≤ 2300 then fail world meter .outOfGas
      else match price.debit meter with
      | none => fail world meter .outOfGas accesses
      | some paid =>
        let warmed := warmSlot world owner key
        let updated := putAccount {warmed with refund := world.refund + price.refund}
          {old with storage := slotsWrite old.storage key value}
        .ok (.next updated {frame with pc := frame.pc+1,stack := tail,gas := paid.execution} paid,accesses) := by
  have readyStore : ready cfg 0x55 frame.stack = true := by
    simp [ready, availableOp, inputs, outputs, stack, space]
  dsimp only
  unfold instruction
  simp only [fetched, Option.getD_some]
  change storageStep cfg 0x55 world {frame with gas := meter.execution} meter = _
  rw [stack] at readyStore
  simp [storageStep, readyStore, stack, Pure.pure, Except.pure]

/-- Compare preparation without the private continuation position, code,
or unused stack tail. A resumed message keeps its result word. -/
def Step.messageBoundary : Step → Step
  | .next world frame meter =>
    .next world {frame with pc := 0, code := [], stack := frame.stack.take 1} meter
  | .child entry =>
    .child {entry with parent := {entry.parent with pc := 0, code := [], stack := []}}
  | .done result meter => .done result meter

def messageBoundary (action : Action) : Action :=
  action.map fun (step,accesses) => (step.messageBoundary,accesses)

private theorem instruction_creation (cfg : Config) (world : Journal) (frame : Frame)
    (meter : Meter) (opcode : Byte) (creation : opcode = 0xf0 ∨ opcode = 0xf5)
    (fetched : frame.code[frame.pc]? = some opcode) :
    instruction cfg world frame meter =
      createStep cfg opcode.toNat world {frame with gas := meter.execution} meter .standard := by
  rcases creation with rfl | rfl <;> simp [instruction, fetched]

set_option maxHeartbeats 1600000 in
/-- The creation price, prepared image and outcome depend on the operand
prefix and on the caller's world and memory. The physical continuation
may have a different PC, bytecode image and private stack tail. -/
theorem creation_boundary (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (opcode : Byte) (creation : opcode = 0xf0 ∨ opcode = 0xf5)
    (fetched : frame.code[frame.pc]? = some opcode)
    (inputs : (available cfg opcode.toNat).inputs = if opcode = 0xf5 then 4 else 3)
    (outputs : (available cfg opcode.toNat).outputs = 1)
    (depth : (available cfg opcode.toNat).inputs ≤ frame.stack.length)
    (height : frame.stack.length ≤ 1024) :
    let operands := frame.stack.take (available cfg opcode.toNat).inputs
    messageBoundary (instruction cfg world frame meter) =
    messageBoundary (instruction cfg world
      {frame with code := [opcode], pc := 0, stack := operands, gas := meter.execution} meter) := by
  dsimp only
  have ready_eq : ready cfg opcode.toNat frame.stack =
      (available cfg opcode.toNat).available := by
    unfold ready
    simp [depth, outputs, show frame.stack.length-(available cfg opcode.toNat).inputs+1 ≤ 1024 by
      rcases creation with h | h <;> simp [h] at inputs depth ⊢ <;> omega]
  have short_length : (frame.stack.take (available cfg opcode.toNat).inputs).length =
      (available cfg opcode.toNat).inputs := by
    simp [List.length_take, Nat.min_eq_left depth]
  have ready_short : ready cfg opcode.toNat (frame.stack.take (available cfg opcode.toNat).inputs) =
      (available cfg opcode.toNat).available := by
    simp [ready, short_length, outputs]
  have args : ∀ i, i < (available cfg opcode.toNat).inputs →
      (frame.stack.take (available cfg opcode.toNat).inputs)[i]? = frame.stack[i]? :=
    fun _ bound => List.getElem?_take_of_lt bound
  have get0 := args 0 (by rw [inputs]; split <;> omega)
  have get1 := args 1 (by rw [inputs]; split <;> omega)
  have get2 := args 2 (by rw [inputs]; split <;> omega)
  have get3 (salted : opcode = 0xf5) := args 3 (by rw [inputs, salted]; decide)
  rw [instruction_creation cfg world frame meter opcode creation fetched,
    instruction_creation _ _ _ _ opcode creation (by rfl)]
  rcases creation with rfl | rfl
  all_goals
    simp only [createStep, ready_eq, ready_short, get0, get1, get2]
    first
      | simp only [get3 rfl, show ((0xf5 : Byte).toNat == 0xf5) = true from rfl, ite_true]
      | simp only [show ((0xf0 : Byte).toNat == 0xf5) = false from rfl, Bool.false_eq_true, ite_false]
    by_cases limit : maxInitcodeSize < (frame.stack[2]?.getD 0).toNat
    <;> simp only [limit, ite_true, ite_false]
  all_goals
    cases resized : resize meter frame.memory (frame.stack[1]?.getD 0).toNat
        (frame.stack[2]?.getD 0).toNat with
    | error _ => simp only [Bind.bind, Except.bind]
    | ok result =>
      rcases result with _ | ⟨paid,memory⟩
      · simp only [Bind.bind, Except.bind]
      · simp only [Bind.bind, Except.bind]
        first
          | cases charged : paid.spendExecution (creationPrice (frame.stack[2]?.getD 0).toNat true)
            <;> simp only
          | cases charged : paid.spendExecution (creationPrice (frame.stack[2]?.getD 0).toNat false)
            <;> simp only
        all_goals
          by_cases unavailable : (decide (frame.environment.depth ≥ 1024) ||
            (account world frame.environment.address).balance.ult (frame.stack[0]?.getD 0) ||
            decide ((account world frame.environment.address).nonce ≥ 2^64-1)) = true
          <;> simp only [unavailable, Bool.false_eq_true, ite_true, ite_false]
        all_goals
          first
            | rfl
            | split <;> simp_all only [messageBoundary, Step.messageBoundary, fail, Except.map,
                Pure.pure, Except.pure, List.take_succ_cons, List.take_zero, ite_true]
        all_goals
          rename_i parentMeter _
          let creator := account world frame.environment.address
          let plain := CreationAddresses.standard.plain creator.address creator.nonce
          let salted := CreationAddresses.standard.salted creator.address (frame.stack[3]?.getD 0)
            (readBytes memory (frame.stack[1]?.getD 0).toNat (frame.stack[2]?.getD 0).toNat)
          first
            | cases forwarded : splitGas parentMeter (if dead world plain then accountStateGas else 0)
                parentMeter.execution 0 <;> simp only [plain, creator] at forwarded <;> simp only
            | cases forwarded : splitGas parentMeter (if dead world salted then accountStateGas else 0)
                parentMeter.execution 0 <;> simp only [salted, creator] at forwarded <;> simp only
          all_goals
            first
              | rfl
              | let checkpoint := fun address =>
                  warmAddress (putAccount world {creator with nonce := creator.nonce+1}) address
                first
                  | by_cases collides : collision (checkpoint plain) plain = true
                    <;> simp only [checkpoint, plain, creator] at collides
                    <;> simp only [collides, Bool.false_eq_true, ite_true, ite_false]
                  | by_cases collides : collision (checkpoint salted) salted = true
                    <;> simp only [checkpoint, salted, creator] at collides
                    <;> simp only [collides, Bool.false_eq_true, ite_true, ite_false]
                all_goals
                  first
                    | rfl
                    | first
                        | cases entered : enterCreation (checkpoint plain) creator.address plain (frame.stack[0]?.getD 0)
                          <;> simp only [checkpoint, plain, creator] at entered <;> simp only
                        | cases entered : enterCreation (checkpoint salted) creator.address salted (frame.stack[0]?.getD 0)
                          <;> simp only [checkpoint, salted, creator] at entered <;> simp only
                      all_goals rfl

private theorem instruction_call (cfg : Config) (world : Journal) (frame : Frame)
    (meter : Meter) (opcode : Byte)
    (call : opcode = 0xf1 ∨ opcode = 0xf2 ∨ opcode = 0xf4 ∨ opcode = 0xfa)
    (fetched : frame.code[frame.pc]? = some opcode) :
    instruction cfg world frame meter =
      callStep cfg opcode.toNat world {frame with gas := meter.execution} meter := by
  rcases call with rfl | rfl | rfl | rfl <;> simp [instruction, fetched]

/-- The prepared call depends on its ordered operands and current frame state.
Its continuation position, code, and unused stack tail are private. -/
theorem call_boundary (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (opcode : Byte) (call : opcode = 0xf1 ∨ opcode = 0xf2 ∨ opcode = 0xf4 ∨ opcode = 0xfa)
    (fetched : frame.code[frame.pc]? = some opcode)
    (inputs : (available cfg opcode.toNat).inputs = if opcode = 0xf1 ∨ opcode = 0xf2 then 7 else 6)
    (outputs : (available cfg opcode.toNat).outputs = 1)
    (depth : (available cfg opcode.toNat).inputs ≤ frame.stack.length)
    (height : frame.stack.length ≤ 1024) :
    let operands := frame.stack.take (available cfg opcode.toNat).inputs
    messageBoundary (instruction cfg world frame meter) =
    messageBoundary (instruction cfg world
      {frame with code := [opcode], pc := 0, stack := operands, gas := meter.execution} meter) := by
  dsimp only
  have positive : 1 ≤ (available cfg opcode.toNat).inputs := by rw [inputs]; split <;> decide
  have ready_eq : ready cfg opcode.toNat frame.stack =
      (available cfg opcode.toNat).available := by
    unfold ready
    simp [depth, outputs, show frame.stack.length-(available cfg opcode.toNat).inputs+1 ≤ 1024 by omega]
  have short_length : (frame.stack.take (available cfg opcode.toNat).inputs).length =
      (available cfg opcode.toNat).inputs := by
    simp [List.length_take, Nat.min_eq_left depth]
  have ready_short : ready cfg opcode.toNat (frame.stack.take (available cfg opcode.toNat).inputs) =
      (available cfg opcode.toNat).available := by
    simp [ready, short_length, outputs]
  have arity : callArity (callKind opcode.toNat) = (available cfg opcode.toNat).inputs := by
    rw [inputs]
    rcases call with rfl | rfl | rfl | rfl <;> rfl
  rw [instruction_call cfg world frame meter opcode call fetched,
    instruction_call _ _ _ _ opcode call (by rfl)]
  simp only [callStep, ready_eq, ready_short, arity, List.take_take, Nat.min_self]
  split
  · rfl
  generalize prepareCall cfg (callKind opcode.toNat) world frame.environment frame.memory
    (frame.stack.take (available cfg opcode.toNat).inputs) meter = prepared
  cases prepared with
  | error _ => rfl
  | ok result =>
    rcases result with ⟨result,accesses⟩
    cases result <;> rfl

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

/-- Child settlement places the returned word above the saved caller stack.
The continuation keeps its environment, code and return PC. -/
theorem Child.finish_layout (entry : Child) (outcome : Outcome) :
    let frame := (entry.finish outcome).2.1
    frame.environment = entry.parent.environment ∧ frame.code = entry.parent.code ∧
      frame.pc = entry.parent.pc ∧ frame.stack = frame.stack.headD 0 :: entry.parent.stack := by
  cases continuation : entry.resume <;> simp [Child.finish, continuation]

/-- Every resumed CALL keeps the actual next PC and the untouched stack
tail. The child case describes the frame after normal settlement. -/
theorem call_resume_layout (cfg : Config) (world : Journal) (frame : Frame)
    (meter : Meter) (opcode : Byte) (step : Step) (accesses : List Access)
    (call : opcode = 0xf1 ∨ opcode = 0xf2 ∨ opcode = 0xf4 ∨ opcode = 0xfa)
    (fetched : frame.code[frame.pc]? = some opcode)
    (acted : instruction cfg world frame meter = .ok (step,accesses)) :
    let arity := if opcode = 0xf1 ∨ opcode = 0xf2 then 7 else 6
    let preserves := fun (after : Frame) =>
      after.environment = frame.environment ∧ after.code = frame.code ∧
        after.pc = frame.pc+1 ∧ after.stack = after.stack.headD 0 :: frame.stack.drop arity
    match step with
    | .done .. => True
    | .next _ after _ => preserves after
    | .child entry => ∀ outcome, preserves (entry.finish outcome).2.1 := by
  have arity : callArity (callKind opcode.toNat) =
      if opcode = 0xf1 ∨ opcode = 0xf2 then 7 else 6 := by
    rcases call with rfl | rfl | rfl | rfl <;> rfl
  rw [instruction_call cfg world frame meter opcode call fetched] at acted
  unfold callStep at acted
  split at acted
  · cases acted
    trivial
  · simp only [Bind.bind, Except.bind] at acted
    generalize prepared : prepareCall cfg (callKind opcode.toNat) world frame.environment frame.memory
      (frame.stack.take (callArity (callKind opcode.toNat))) meter = result at acted
    cases result with
    | error reason => contradiction
    | ok value =>
      obtain ⟨before,used⟩ := value
      simp only [Pure.pure, Except.pure, Except.ok.injEq, Prod.mk.injEq] at acted
      obtain ⟨rfl,-⟩ := acted
      cases before with
      | halted => trivial
      | rejected => simp [CallPreparation.resumeParent, arity]
      | entered =>
        dsimp only [CallPreparation.resumeParent]
        intro outcome
        simpa only [CallPreparation.resumeParent, arity] using
          (Child.finish_layout ⟨_,_,_,_,_,_⟩ outcome)

private theorem expand_of_resize (meter paid : Meter) (memory grown : List Byte)
    (offset count : Nat) (resized : resize meter memory offset count = .ok (some (paid,grown))) :
    expand memory offset count = .ok grown := by
  cases debit : meter.spendExecution (memoryCharge memory offset count) <;>
    simp only [resize, debit, Bind.bind, Except.bind, Pure.pure, Except.pure] at resized
  · simp at resized
  · cases expanded : expand memory offset count <;> simp_all

set_option maxHeartbeats 2500000 in
set_option linter.unusedSimpArgs false in
/-- A resumed creation keeps the caller's code and stack tail. The initcode
window determines the active memory, which child settlement preserves. -/
theorem creation_resume_layout (cfg : Config) (world : Journal) (frame : Frame)
    (meter : Meter) (opcode : Byte) (step : Step) (accesses : List Access)
    (creation : opcode = 0xf0 ∨ opcode = 0xf5)
    (fetched : frame.code[frame.pc]? = some opcode)
    (acted : instruction cfg world frame meter = .ok (step,accesses)) :
    let arity := if opcode = 0xf5 then 4 else 3
    let preserves := fun (after : Frame) =>
      after.environment = frame.environment ∧ after.code = frame.code ∧
        after.pc = frame.pc+1 ∧ after.stack = after.stack.headD 0 :: frame.stack.drop arity ∧
        expand frame.memory (frame.stack[1]?.getD 0).toNat
          (frame.stack[2]?.getD 0).toNat = .ok after.memory
    match step with
    | .done .. => True
    | .next _ after _ => preserves after
    | .child entry => ∀ outcome, preserves (entry.finish outcome).2.1 := by
  rw [instruction_creation cfg world frame meter opcode creation fetched] at acted
  unfold createStep at acted
  dsimp only at acted
  simp only [Bind.bind, Except.bind, Pure.pure, Except.pure] at acted
  rcases creation with rfl | rfl
  all_goals
    try simp only [show ((240 : Byte).toNat == 245) = false by rfl,
      show ((245 : Byte).toNat == 245) = true by rfl, Bool.false_eq_true, ite_false, ite_true] at acted
    generalize resizeStep : resize meter frame.memory (frame.stack[1]?.getD 0).toNat
        (frame.stack[2]?.getD 0).toNat = result at acted
    cases result
    case' ok resized =>
      cases resized
      case' some saved =>
        obtain ⟨paid,active⟩ := saved
        have grown := expand_of_resize _ paid _ active _ _ resizeStep
  all_goals
    repeat' split at acted <;> try simp only [fail, Bind.bind, Except.bind, Pure.pure, Except.pure] at acted
  all_goals
    first | contradiction | skip
  all_goals
    simp only [fail, Except.ok.injEq, Prod.mk.injEq] at acted
    obtain ⟨rfl,-⟩ := acted
    simp [Child.finish, show (240 : Byte) ≠ 245 by decide] <;>
      first
      | exact grown
      | intro outcome
        exact grown

/-- A resumed call's active extent comes from the captured input and output
windows. Copying the child reply changes bytes within that extent. -/
theorem call_resume_memory (cfg : Config) (world : Journal) (frame : Frame)
    (meter : Meter) (opcode : Byte) (step : Step) (accesses : List Access)
    (call : opcode = 0xf1 ∨ opcode = 0xf2 ∨ opcode = 0xf4 ∨ opcode = 0xfa)
    (fetched : frame.code[frame.pc]? = some opcode)
    (inputOffset inputSize outputOffset outputSize : Nat) (input active : List Byte)
    (windows :
      let kind := callKind opcode.toNat
      let operands := frame.stack.take (callArity kind)
      let first := if callHasValueOperand kind then 3 else 2
      ((operands[first]?.getD 0).toNat,(operands[first+1]?.getD 0).toNat,
        (operands[first+2]?.getD 0).toNat,(operands[first+3]?.getD 0).toNat) =
        (inputOffset,inputSize,outputOffset,outputSize))
    (expandedIn : expand frame.memory inputOffset inputSize = .ok input)
    (expandedOut : expand input outputOffset outputSize = .ok active)
    (acted : instruction cfg world frame meter = .ok (step,accesses)) :
    let resumed := fun (after : Frame) =>
      after.memory.length = active.length ∧ (after.stack.headD 0 = 0 ∨ after.stack.headD 0 = 1)
    match step with
    | .done .. => True
    | .next _ after _ => resumed after
    | .child entry => ∀ outcome, resumed (entry.finish outcome).2.1 := by
  rw [instruction_call cfg world frame meter opcode call fetched] at acted
  unfold callStep at acted
  split at acted
  · cases acted
    trivial
  · simp only [Bind.bind, Except.bind] at acted
    generalize prepared : prepareCall cfg (callKind opcode.toNat) world frame.environment frame.memory
      (frame.stack.take (callArity (callKind opcode.toNat))) meter = result at acted
    cases result with
    | error reason => contradiction
    | ok value =>
      obtain ⟨preparation,used⟩ := value
      simp only [Pure.pure, Except.pure, Except.ok.injEq, Prod.mk.injEq] at acted
      obtain ⟨rfl,-⟩ := acted
      simp only [Prod.mk.injEq] at windows
      have memory := prepareCall_resumesWith cfg _ world frame.environment frame.memory input active
        _ meter preparation used _ rfl inputOffset inputSize outputOffset outputSize
        windows.1 windows.2.1 windows.2.2.1 windows.2.2.2 expandedIn expandedOut prepared
      cases preparation with
      | halted => trivial
      | rejected => simp [CallPreparation.resumeParent, CallPreparation.resumesWith] at memory ⊢; exact congrArg List.length memory
      | entered =>
        obtain ⟨grown,pre,resume⟩ := memory
        dsimp only [CallPreparation.resumeParent]
        intro outcome
        simp [Child.finish, resume, grown, writeBytes_length]
        exact (Classical.em _).symm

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

/-- A precompile completes without entering the bytecode interpreter. -/
def Child.precompileOutcome (entry : Child) : Option (Except String Outcome) :=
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

/-- An agreed preparation supplies the same actual executable child. Its
reply needs no assumption about how the child uses its forwarded budget. -/
theorem Child.run_boundary (left right : Child) (cfg : Config) (fuel : Nat)
    (same : (Step.child left).messageBoundary = (Step.child right).messageBoundary) :
    left.run cfg fuel = right.run cfg fuel := by
  have equal := Step.child.inj same
  have frame := congrArg Child.frame equal
  have world := congrArg Child.world equal
  have gas := congrArg Child.gas equal
  have resume := congrArg Child.resume equal
  exact Child.run_congr left right cfg fuel frame world gas resume

/-- Agreement at preparation survives child refunds, code deposit, and
rollback. The resumed parent still owns its private continuation. -/
theorem Child.finish_boundary (left right : Child) (outcome : Outcome)
    (same : (Step.child left).messageBoundary = (Step.child right).messageBoundary) :
    (let (world,frame,meter) := left.finish outcome; (Step.next world frame meter).messageBoundary) =
    (let (world,frame,meter) := right.finish outcome; (Step.next world frame meter).messageBoundary) := by
  have equal := Step.child.inj same
  have resume := congrArg Child.resume equal
  have gas := congrArg Child.gas equal
  have checkpoint := congrArg Child.checkpoint equal
  have env := congrArg (fun entry => entry.parent.environment) equal
  have memory := congrArg (fun entry => entry.parent.memory) equal
  change left.resume = right.resume at resume
  change left.gas = right.gas at gas
  change left.checkpoint = right.checkpoint at checkpoint
  change left.parent.environment = right.parent.environment at env
  change left.parent.memory = right.parent.memory at memory
  cases continuation : right.resume <;>
    simp [Child.finish, Step.messageBoundary, resume, gas, checkpoint, env, memory, continuation]

/-- Relate prepared messages through the actual child execution and its
settlement. Halted and rejected preparations agree at the boundary. -/
structure MessageAgreement (cfg : Config) (physical logical : Action) : Prop where
  preparation : messageBoundary physical = messageBoundary logical
  child : ∀ (fuel : Nat) (left right : Child) (accesses emitted : List Access),
    physical = .ok (.child left,accesses) →
    logical = .ok (.child right,emitted) →
    left.run cfg fuel = right.run cfg fuel ∧
      ∀ outcome : Outcome,
        (let (world,frame,meter) := left.finish outcome; (Step.next world frame meter).messageBoundary) =
        (let (world,frame,meter) := right.finish outcome; (Step.next world frame meter).messageBoundary)

theorem MessageAgreement.of_boundary (cfg : Config) (physical logical : Action)
    (prepare : messageBoundary physical = messageBoundary logical) :
    MessageAgreement cfg physical logical := by
  refine ⟨prepare,?_⟩
  intro fuel left right accesses emitted physicalChild logicalChild
  rw [physicalChild, logicalChild] at prepare
  have same : (Step.child left).messageBoundary = (Step.child right).messageBoundary := by
    simp only [messageBoundary, Except.map, Except.ok.injEq, Prod.mk.injEq] at prepare
    exact prepare.1
  exact ⟨Child.run_boundary left right cfg fuel same,fun outcome => Child.finish_boundary left right outcome same⟩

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

/-- Adding interpreter steps preserves any completed execution, including
out of gas. The metered execution budget is fixed. -/
theorem run_more_fuel (cfg : Config) (fuel spare : Nat) (world : Journal) (frame : Frame)
    (meter : Meter) (outcome : Outcome) (ran : run cfg fuel world frame meter = .ok outcome) :
    run cfg (fuel+spare) world frame meter = .ok outcome := by
  induction fuel using Nat.strongRecOn generalizing world frame meter outcome with
  | ind fuel smaller =>
    cases fuel with
    | zero => simp [run.eq_def] at ran
    | succ fuel =>
      rw [Nat.succ_add]
      cases action : instruction cfg world frame meter with
      | error reason =>
        rw [run.eq_def] at ran
        simp [action, Bind.bind, Except.bind] at ran
      | ok product =>
        obtain ⟨step,accesses⟩ := product
        cases step with
        | done result returned =>
          rw [run.eq_def] at ran ⊢
          simpa only [action, Bind.bind, Except.bind] using ran
        | next nextWorld nextFrame nextMeter =>
          rw [run.eq_def] at ran ⊢
          simp only [action, Bind.bind, Except.bind] at ran ⊢
          cases after : run cfg fuel nextWorld nextFrame nextMeter with
          | error reason => simp [after] at ran
          | ok continued =>
            rw [smaller fuel (by omega) nextWorld nextFrame nextMeter continued after]
            simpa only [after, Except.bind] using ran
        | child entry =>
          rw [run_child cfg fuel world frame meter entry accesses action] at ran
          rw [run_child cfg (fuel+spare) world frame meter entry accesses action]
          cases didChild : entry.run cfg fuel with
          | error reason => simp [didChild, Bind.bind, Except.bind] at ran
          | ok child =>
            have moreChild : entry.run cfg (fuel+spare) = .ok child := by
              cases mode : entry.precompileOutcome with
              | none =>
                have did : run cfg fuel entry.world entry.frame entry.gas.child = .ok child := by
                  simpa [Child.run,mode] using didChild
                simpa [Child.run,mode] using smaller fuel (by omega) entry.world entry.frame entry.gas.child child did
              | some precompiled => simpa [Child.run,mode] using didChild
            simp only [didChild, moreChild, Bind.bind, Except.bind] at ran ⊢
            let settled := entry.finish child
            change (do
                let rest ← run cfg (fuel-child.result.work) settled.1 settled.2.1 settled.2.2
                pure {rest with
                  result := {rest.result with work := rest.result.work+child.result.work+1}
                  accesses := accesses ++ child.accesses ++ rest.accesses}) = .ok outcome at ran
            change (do
                let rest ← run cfg (fuel+spare-child.result.work) settled.1 settled.2.1 settled.2.2
                pure {rest with
                  result := {rest.result with work := rest.result.work+child.result.work+1}
                  accesses := accesses ++ child.accesses ++ rest.accesses}) = .ok outcome
            cases didRest : run cfg (fuel-child.result.work) settled.1 settled.2.1 settled.2.2 with
            | error reason => simp [didRest, Bind.bind, Except.bind] at ran
            | ok rest =>
              have worked : child.result.work ≤ fuel := by
                by_cases enough : child.result.work ≤ fuel
                · exact enough
                exfalso
                have zero : fuel-child.result.work = 0 := by omega
                rw [zero, run.eq_def] at didRest
                contradiction
              have moreRest := smaller (fuel-child.result.work) (by omega) settled.1 settled.2.1 settled.2.2 rest didRest
              have fuelEq : fuel+spare-child.result.work = (fuel-child.result.work)+spare := by omega
              rw [fuelEq, moreRest]
              simpa only [didRest, Bind.bind, Except.bind] using ran

/-- Two completed evaluations agree even when allotted different work limits. -/
theorem run_agrees (cfg : Config) (world : Journal) (frame : Frame) (meter : Meter)
    (left right : Nat) (a b : Outcome) (ranLeft : run cfg left world frame meter = .ok a)
    (ranRight : run cfg right world frame meter = .ok b) : a = b := by
  have first := run_more_fuel cfg left right world frame meter a ranLeft
  have second := run_more_fuel cfg right left world frame meter b ranRight
  rw [Nat.add_comm right left, first] at second
  exact Except.ok.inj second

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
