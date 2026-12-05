import SolarTV.EVMIR.State.Transactions.AmsterdamMessage
import SolarTV.EVMIR.State.Transactions.AmsterdamHeader
import SolarTV.EVMIR.State.Transactions.AmsterdamSystem
import SolarTV.EVMIR.State.Transactions.BlockGas
import SolarTV.EVMIR.State.Transactions.SignedEnvelope
import SolarTV.EVMIR.State.Transactions.Withdrawals

/-! Amsterdam gas accounting across a sequence of decoded envelopes.
Each transaction starts with the previous committed accounts and
a fresh transaction journal. Receipt gas and the header counters have
separate definitions. -/

namespace SolarTV.EVM.Transaction.AmsterdamBlock
open SolarTV.Execution EVM.State AmsterdamMessage
open Settlement (BlockGas Gas)

structure Receipt where
  stop : Stop
  data : List Byte
  logs : List World.Log
  gas : Gas
  cumulativeGas : Nat
  createdAddress : Option World.Address
  envelopeType : World.Byte
  deriving DecidableEq

structure Result where
  accounts : List Account
  gas : BlockGas
  receipts : List Receipt
  withdrawals : List Withdrawals.Withdrawal
  blobGasUsed : Nat
  requestsHash : Option EvmRules.Word
  phases : List BlockAccess.Phase
  deriving DecidableEq

private def runFrom (fuel : Nat) (cfg : Config) :
    List Envelope → List Account → BlockGas → List Receipt → Nat → Nat →
      List BlockAccess.Phase → Except String (Option Result)
  | [],accounts,used,receipts,blobGas,_,phases =>
    .ok (some ⟨accounts,used,receipts.reverse,[],blobGas,none,phases.reverse⟩)
  | tx :: rest,accounts,used,receipts,blobGas,index,phases => do
    let blobGas := blobGas + tx.blobGas
    if ¬ used.CanInclude cfg.block.gasLimit.toNat tx.gasLimit || blobGas > 21 * 2^17 then
      return none
    let some (outcome,gas,accesses) ← AmsterdamMessage.executeWithAccess fuel cfg accounts tx | return none
    let used := used.record gas
    let receipt := ⟨outcome.stop,outcome.data,outcome.world.logs,gas,used.receipts,
      tx.createdAddress outcome.stop,tx.kind.tag⟩
    let phase : BlockAccess.Phase := ⟨index,accounts,outcome.world.accounts,accesses⟩
    runFrom fuel cfg rest outcome.world.accounts used (receipt :: receipts) blobGas (index+1)
      (phase :: phases)

def execute (fuel : Nat) (cfg : Config) (accounts : List Account) (transactions : List Envelope)
    (withdrawals : List Withdrawals.Withdrawal := [])
    (systemInputs : Option (EvmRules.Word × EvmRules.Word) := none)
    (sha : List Byte → List Byte := Precompiles.SHA256.hash) :
    Except String (Option Result) := do
  if cfg.fork ≠ .amsterdam then .error "expected an Amsterdam block"
  else if !Withdrawals.wellFormed withdrawals then return none
  else
    let (before,accesses) ← match systemInputs with
      | none => pure (accounts,[])
      | some (beacon,parent) => AmsterdamSystem.beforeTransactions cfg 4096 accounts beacon parent
    let pre : List BlockAccess.Phase := if systemInputs.isSome then [⟨0,accounts,before,accesses⟩] else []
    let some result ← runFrom fuel cfg transactions before {} [] 0 1 pre | return none
    let withdrawn ← Withdrawals.apply result.accounts withdrawals
    let some (accounts,requests,post) ← if systemInputs.isSome then
        AmsterdamSystem.afterWithdrawals cfg 4096 withdrawn (result.receipts.flatMap (·.logs)) sha
      else pure (some (withdrawn,0,[]))
      | return none
    let digest := if systemInputs.isSome then some requests else none
    let accesses := withdrawals.map (fun w => ⟨w.address,none⟩) ++ post
    let phase : BlockAccess.Phase := ⟨transactions.length+1,result.accounts,accounts,accesses⟩
    return some {result with
      accounts, withdrawals, requestsHash := digest
      phases := result.phases ++ [phase]}

def verifyHeader (result : Result) (expectedGasUsed : Nat) : Bool :=
  result.gas.header == expectedGasUsed

structure Commitments where
  stateRoot : EvmRules.Word
  receiptsRoot : EvmRules.Word
  logsBloom : BitVec 2048
  withdrawalsRoot : EvmRules.Word
  deriving DecidableEq

def commitments (result : Result) (hash : TrieRoots.Digest := Keccak.hash) :
    Except String Commitments := do
  let stateRoot ← TrieRoots.stateRoot result.accounts hash
  let encoded := result.receipts.map fun receipt =>
    TrieRoots.receiptBytes receipt.envelopeType (decide (receipt.stop = .success))
      receipt.cumulativeGas receipt.logs hash
  let receiptsRoot ← TrieRoots.orderedRoot encoded hash
  let logsBloom := TrieRoots.logsBloom (result.receipts.flatMap (·.logs)) hash
  let withdrawalsRoot ← Withdrawals.root result.withdrawals hash
  return ⟨stateRoot,receiptsRoot,logsBloom,withdrawalsRoot⟩

structure Header where
  gasUsed : Nat
  stateRoot : Option EvmRules.Word
  receiptsRoot : Option EvmRules.Word
  logsBloom : Option (BitVec 2048)
  withdrawalsRoot : Option EvmRules.Word
  blobGasUsed : Option Nat

def Header.matches (header : Header) (used blobs : Nat) (roots : Commitments) : Prop :=
  used = header.gasUsed ∧
    roots.stateRoot = header.stateRoot.getD roots.stateRoot ∧
    roots.receiptsRoot = header.receiptsRoot.getD roots.receiptsRoot ∧
    roots.logsBloom = header.logsBloom.getD roots.logsBloom ∧
    roots.withdrawalsRoot = header.withdrawalsRoot.getD roots.withdrawalsRoot ∧
    blobs = header.blobGasUsed.getD blobs

instance (header : Header) (used blobs : Nat) (roots : Commitments) :
    Decidable (header.matches used blobs roots) := by
  unfold Header.matches
  infer_instance

theorem checked_state_root (header : Header) (used blobs : Nat) (roots : Commitments)
    (expected : EvmRules.Word)
    (valid : header.matches used blobs roots) (required : header.stateRoot = some expected) :
    roots.stateRoot = expected := by
  simpa [required] using valid.2.1

theorem checked_receipts_root (header : Header) (used blobs : Nat) (roots : Commitments)
    (expected : EvmRules.Word)
    (valid : header.matches used blobs roots) (required : header.receiptsRoot = some expected) :
    roots.receiptsRoot = expected := by
  simpa [required] using valid.2.2.1

theorem checked_logs_bloom (header : Header) (used blobs : Nat) (roots : Commitments)
    (expected : BitVec 2048)
    (valid : header.matches used blobs roots) (required : header.logsBloom = some expected) :
    roots.logsBloom = expected := by
  simpa [required] using valid.2.2.2.1

theorem checked_withdrawals_root (header : Header) (used blobs : Nat) (roots : Commitments)
    (expected : EvmRules.Word)
    (valid : header.matches used blobs roots) (required : header.withdrawalsRoot = some expected) :
    roots.withdrawalsRoot = expected := by
  simpa [required] using valid.2.2.2.2.1

def Header.ofExecutionHeader (header : AmsterdamHeader.Header) : Header :=
  ⟨header.gasUsed,some header.stateRoot,some header.receiptsRoot,some header.logsBloom,
    some header.withdrawalsRoot,some header.blobGasUsed⟩

/-- Bind the transaction sequence to the supplied parent state and the child
environment. The history outside the checked parent is the fixture's history. -/
def executeFromHeader (fuel : Nat) (cfg : Config) (parent child : AmsterdamHeader.Header)
    (accounts : List Account) (transactions : List Envelope)
    (withdrawals : List Withdrawals.Withdrawal) (hash : TrieRoots.Digest := Keccak.hash)
    (systemCalls : Bool := false) (sha : List Byte → List Byte := Precompiles.SHA256.hash) :
    Except String (Option Result) := do
  if !(← AmsterdamHeader.check 256 parent child hash) then return none
  if !(cfg.block.hashes.all fun (number,_) =>
      number.toNat < parent.number && child.number - number.toNat ≤ 256) then return none
  if (← TrieRoots.stateRoot accounts hash) != parent.stateRoot then return none
  let some blobFee := AmsterdamHeader.blobBaseFee 256 child.excessBlobGas
    | .error "blob fee calculation exceeded its work bound"
  let block := { cfg.block with
    number := BitVec.ofNat 256 child.number
    beneficiary := child.beneficiary
    timestamp := BitVec.ofNat 256 child.timestamp
    gasLimit := BitVec.ofNat 256 child.gasLimit
    difficulty := BitVec.ofNat 256 child.difficulty
    randomness := child.randomness
    baseFee := BitVec.ofNat 256 child.baseFee
    blobBaseFee := BitVec.ofNat 256 blobFee
    slot := BitVec.ofNat 64 ((child.amsterdam.map Prod.snd).getD 0)
    hashes := (BitVec.ofNat 256 parent.number,child.parentHash) :: cfg.block.hashes }
  let inputs := if systemCalls then some (child.parentBeaconRoot,child.parentHash) else none
  execute fuel {cfg with block} accounts transactions withdrawals inputs sha

end SolarTV.EVM.Transaction.AmsterdamBlock
