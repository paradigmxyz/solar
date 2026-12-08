import SolarTV.EVMIR.State.Transactions.AmsterdamAuthorization
import SolarTV.EVMIR.State.Transactions.Storage

/-! Decoded Amsterdam legacy, access-list and dynamic-fee transactions. The outer signer and the
initial accounts are fixture inputs. The admitted transaction owns the upfront
fee purchase and nonce increment. Its message owns value transfer, EIP-7708
logs, storage, and the refundable reservation for a newly funded account. -/

namespace SolarTV.EVM.Transaction.AmsterdamMessage
open EvmRules SolarTV.Execution EVM.State Reservoir

inductive EnvelopeKind where
  | legacy | accessList | dynamicFee | blob | setCode
  deriving DecidableEq

def EnvelopeKind.tag : EnvelopeKind → Byte
  | .legacy => 0
  | .accessList => 1
  | .dynamicFee => 2
  | .blob => 3
  | .setCode => 4

structure Envelope where
  signer : Address
  target : Option Address
  chain : Option Word
  nonce : Nat
  gasLimit : Nat
  maxFee : Word
  priorityFee : Word
  value : Word
  input : List Byte
  accessList : List (Address × List Word)
  kind : EnvelopeKind
  blobHashes : List Word
  maxBlobFee : Word
  authorizations : List SetCode.Authorization

def Envelope.blobGas (tx : Envelope) : Nat :=
  2^17 * tx.blobHashes.length

def Envelope.validBlobs (tx : Envelope) (baseFee : Word) : Bool :=
  if tx.kind = .blob then
    tx.target.isSome && !tx.blobHashes.isEmpty && tx.blobHashes.length ≤ 6 &&
      baseFee.toNat ≤ tx.maxBlobFee.toNat &&
      tx.blobHashes.all (fun digest => digest.toNat / 2^248 == 1)
  else tx.blobHashes.isEmpty

def Envelope.destination (tx : Envelope) : Address :=
  match tx.target with
  | some address => address
  | none => createAddress tx.signer tx.nonce

def Envelope.createdAddress (tx : Envelope) (stop : Stop) : Option Address :=
  if tx.target.isNone && decide (stop = .success) then some tx.destination else none

def baseCost (tx : Envelope) : Nat :=
  12000 + match tx.target with
    | none => Amsterdam.creationPrice 0 false
    | some address =>
      if address = tx.signer then 0 else 3000 + if tx.value = 0 then 0 else 6000

def slotCount (tx : Envelope) : Nat :=
  (tx.accessList.map (·.2.length)).sum

def intrinsic (tx : Envelope) : Nat :=
  baseCost tx + 4 * SetCode.tokens tx.input +
    (2900 + 20 * 64) * tx.accessList.length +
    (2000 + 32 * 64) * slotCount tx +
    AmsterdamAuthorization.intrinsicCost * tx.authorizations.length +
    (if tx.target.isNone then Amsterdam.creationPrice tx.input.length false -
      Amsterdam.creationPrice 0 false else 0)

def floorGas (tx : Envelope) : Nat :=
  baseCost tx + 64 * (tx.input.length + 20 * tx.accessList.length + 32 * slotCount tx)

structure Prepared where
  world : Journal
  meter : Meter
  price : Nat

def prepare (cfg : Config) (world : Journal) (tx : Envelope) : Option Prepared := do
  let sender := account world tx.signer
  if tx.chain.getD cfg.block.chainId ≠ cfg.block.chainId ||
      (tx.kind = .legacy && !tx.accessList.isEmpty) ||
      (tx.kind ≠ .legacy && tx.chain.isNone) ||
      !tx.validBlobs cfg.block.blobBaseFee ||
      (if tx.kind = .setCode then tx.target.isNone || tx.authorizations.isEmpty
       else !tx.authorizations.isEmpty) ||
      ((tx.kind ≠ .legacy && tx.kind ≠ .accessList) && tx.priorityFee.toNat > tx.maxFee.toNat) ||
      tx.maxFee.toNat < cfg.block.baseFee.toNat || tx.gasLimit > cfg.block.gasLimit.toNat ||
      tx.gasLimit < floorGas tx || floorGas tx > 2^24 ||
      (tx.target.isNone && tx.input.length > Amsterdam.maxInitcodeSize) ||
      sender.nonce ≠ tx.nonce || tx.nonce ≥ 2^64-1 ||
      !SetCode.eligible cfg.fork sender ||
      sender.balance.toNat <
        tx.gasLimit * tx.maxFee.toNat + tx.blobGas * tx.maxBlobFee.toNat + tx.value.toNat then none else
  let meter ← begin tx.gasLimit (intrinsic tx)
  let fixed := tx.kind = .legacy || tx.kind = .accessList
  let price := if fixed then tx.maxFee.toNat
    else min tx.maxFee.toNat (cfg.block.baseFee.toNat + tx.priorityFee.toNat)
  let updated := putAccount world {sender with
    nonce := sender.nonce+1
    balance := sender.balance - BitVec.ofNat 256
      (tx.gasLimit * price + tx.blobGas * cfg.block.blobBaseFee.toNat)}
  let warmed := warmAddress (warmAddress updated tx.signer) cfg.block.beneficiary
  let warmed := tx.target.elim warmed (warmAddress warmed)
  let precompiles := ((List.range 18).map (BitVec.ofNat 160) ++ [256]).filter (precompile cfg.fork)
  let world := tx.accessList.foldl SetCode.access (precompiles.foldl warmAddress warmed)
  return ⟨world,meter,price⟩

structure Dispatch where
  world : Journal
  code : ExecutionCode
  meter : Meter
  reserved : Nat
  accesses : List BlockAccess.Access

/-- EIP-2780 charges a new recipient reservation and delegation target access
before forwarding the transaction's remaining execution and reservoir pools. -/
def dispatch (tx : Envelope) (prepared : Prepared) : Except (List BlockAccess.Access) Dispatch := do
  let world := prepared.world
  let address := tx.destination
  let accesses : List BlockAccess.Access := [⟨address,none⟩]
  if tx.target.isNone then
    let reserved := if dead world address then Amsterdam.accountStateGas else 0
    let some meter := prepared.meter.spendState reserved | .error accesses
    return ⟨warmAddress world address,⟨address,tx.input,false⟩,meter,reserved,accesses⟩
  let reserved := Amsterdam.callReservation world ⟨.call,address,tx.value,tx.input⟩
  let some meter := prepared.meter.spendState reserved | .error accesses
  let (code,price,world) := Amsterdam.resolveCode world address
  let some meter := meter.spendExecution price | .error accesses
  let accesses := if code.delegated then ⟨code.address,none⟩ :: accesses else accesses
  return ⟨world,code,meter,reserved,accesses⟩

/-- At the transaction boundary an exceptional halt burns any execution gas
made available by releasing the failed frame's upfront account reservation. -/
def mergeRoot (parent child : FrameMeter) (reserved : Nat) (exit : Exit) : FrameMeter :=
  let parent := {parent with meter := {parent.meter with execution := 0}}
  let merged := parent.merge child exit
  match exit with
  | .success => merged
  | .revert => {merged with meter := merged.meter.refill reserved}
  | .halt => {merged with meter := {(merged.meter.refill reserved) with execution := 0}}

theorem halt_burns_restored_execution (parent child : FrameMeter) (reserved : Nat) :
    (mergeRoot parent child reserved .halt).meter.execution = 0 := rfl

theorem revert_discards_child_refund (parent child : FrameMeter) (reserved : Nat) :
    (mergeRoot parent child reserved .revert).refund = parent.refund := rfl

private def runRoot (fuel : Nat) (cfg : Config) (tx : Envelope) (price : Nat) (entry : Dispatch) :
    Except String Amsterdam.Outcome := do
  let cfg := {cfg with block := {cfg.block with blobs := tx.blobHashes}}
  let address := tx.destination
  let meter : Meter := ⟨entry.meter.execution,entry.meter.reservoir,0,0⟩
  let env : World.Environment := ⟨address,entry.code.address,tx.signer,tx.signer,tx.value,
    BitVec.ofNat 256 price,tx.input,false,0⟩
  if tx.target.isNone then
    if collision entry.world address then
      return ⟨⟨.exception,[],entry.world,0,0⟩,meter,[]⟩
    let some entered := Amsterdam.enterCreation entry.world tx.signer address tx.value
      | .error "validated transaction cannot fund its constructor"
    let constructor := {env with input := []}
    let outcome ← Amsterdam.run cfg fuel entered
      ⟨constructor,entry.code.bytes,0,[],[],[],meter.execution⟩ meter
    return Amsterdam.finishCreation outcome address
  let some entered := Amsterdam.transferValue entry.world tx.signer address tx.value
    | .error "validated transaction cannot fund its value transfer"
  if precompile cfg.fork address then
    -- The pinned Amsterdam registry uses Osaka's precompile activation and tariffs.
    let (stop,data,remaining) ← Precompiles.execute .osaka address tx.input meter.execution
    return ⟨⟨stop,data,entered,remaining,0⟩,{meter with execution := remaining},[]⟩
  Amsterdam.run cfg fuel entered ⟨env,entry.code.bytes,0,[],[],[],meter.execution⟩ meter

def runMessage (fuel : Nat) (cfg : Config) (tx : Envelope) (price : Nat) (entry : Dispatch) :
    Except String (Result × FrameMeter × List BlockAccess.Access) := do
  let outcome ← runRoot fuel cfg tx price entry
  let exit := Amsterdam.exitKind outcome.result.stop
  let root := mergeRoot ⟨entry.meter,entry.world.refund⟩
    ⟨outcome.meter,outcome.result.world.refund - entry.world.refund⟩ entry.reserved exit
  let world := if exit = .success then Amsterdam.finalize outcome.result.world else entry.world
  return ({outcome.result with world, gas := root.meter.execution},root,entry.accesses ++ outcome.accesses)

def executePrepared (fuel : Nat) (cfg : Config) (tx : Envelope) (prepared : Prepared) :
    Except String (Result × Settlement.Gas × List BlockAccess.Access) := do
  let resolved := do
    let (world,meter,accesses) ← AmsterdamAuthorization.apply cfg.block.chainId prepared.world
      prepared.meter tx.signer tx.destination tx.value tx.authorizations
    let entry ← (dispatch tx {prepared with world, meter}).mapError (accesses ++ ·)
    return {entry with accesses := accesses ++ entry.accesses}
  let (result,root,accesses) ← match resolved with
    | .error accesses => pure (⟨.outOfGas,[],prepared.world,0,0⟩,
        ⟨{prepared.meter with execution := 0},prepared.world.refund⟩,accesses)
    | .ok entry => runMessage fuel cfg tx prepared.price entry
  let gas := Settlement.finish tx.gasLimit (floorGas tx) root.meter root.refund 0 0
  let world := Settlement.fees result.world tx.signer cfg.block.beneficiary gas
    tx.gasLimit (BitVec.ofNat 256 prepared.price) cfg.block.baseFee
  return ({result with world},gas,
    ⟨tx.signer,none⟩ :: ⟨cfg.block.beneficiary,none⟩ :: accesses)

def executeWithAccess (fuel : Nat) (cfg : Config) (accounts : List Account) (tx : Envelope) :
    Except String (Option (Result × Settlement.Gas × List BlockAccess.Access)) := do
  if cfg.fork ≠ .amsterdam then .error "expected an Amsterdam transaction"
  else if tx.gasLimit ≥ 2^32 then .error "Amsterdam transaction fixture exceeds the gas model bound"
  else
    let world : Journal := ⟨accounts,accounts,[],[],[],0⟩
    match prepare cfg world tx with
    | none => return none
    | some prepared => return some (← executePrepared fuel cfg tx prepared)

def execute (fuel : Nat) (cfg : Config) (accounts : List Account) (tx : Envelope) :
    Except String (Option (Result × Settlement.Gas)) := do
  return (← executeWithAccess fuel cfg accounts tx).map (fun (result,gas,_) => (result,gas))

end SolarTV.EVM.Transaction.AmsterdamMessage
