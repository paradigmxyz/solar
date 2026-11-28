import SolarTV.EVMIR.State.Transactions.AmsterdamMessage
import SolarTV.EVMIR.State.Transactions.BlockGas
import SolarTV.EVMIR.State.Transactions.TrieRoots

/-! Amsterdam gas accounting across a sequence of decoded dynamic-fee
messages. Each transaction starts with the previous committed accounts and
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
  deriving DecidableEq

structure Result where
  accounts : List Account
  gas : BlockGas
  receipts : List Receipt
  deriving DecidableEq

private def runFrom (fuel : Nat) (cfg : Config) :
    List Envelope → List Account → BlockGas → List Receipt → Except String (Option Result)
  | [],accounts,used,receipts => .ok (some ⟨accounts,used,receipts.reverse⟩)
  | tx :: rest,accounts,used,receipts => do
    if ¬ used.CanInclude cfg.block.gasLimit.toNat tx.gasLimit then return none
    let some (outcome,gas) ← AmsterdamMessage.execute fuel cfg accounts tx | return none
    let used := used.record gas
    let receipt := ⟨outcome.stop,outcome.data,outcome.world.logs,gas,used.receipts,
      tx.createdAddress outcome.stop⟩
    runFrom fuel cfg rest outcome.world.accounts used (receipt :: receipts)

def execute (fuel : Nat) (cfg : Config) (accounts : List Account) (transactions : List Envelope) :
    Except String (Option Result) := do
  if cfg.fork ≠ .amsterdam then .error "expected an Amsterdam dynamic-fee block"
  else runFrom fuel cfg transactions accounts {} []

def verifyHeader (result : Result) (expectedGasUsed : Nat) : Bool :=
  result.gas.header == expectedGasUsed

structure Commitments where
  stateRoot : EvmRules.Word
  receiptsRoot : EvmRules.Word
  logsBloom : BitVec 2048
  deriving DecidableEq

def commitments (result : Result) (hash : TrieRoots.Digest := Keccak.hash) :
    Except String Commitments := do
  let stateRoot ← TrieRoots.stateRoot result.accounts hash
  let encoded := result.receipts.map fun receipt =>
    TrieRoots.receiptBytes 2 (decide (receipt.stop = .success)) receipt.cumulativeGas receipt.logs hash
  let receiptsRoot ← TrieRoots.orderedRoot encoded hash
  let logsBloom := TrieRoots.logsBloom (result.receipts.flatMap (·.logs)) hash
  return ⟨stateRoot,receiptsRoot,logsBloom⟩

structure Header where
  gasUsed : Nat
  stateRoot : Option EvmRules.Word
  receiptsRoot : Option EvmRules.Word
  logsBloom : Option (BitVec 2048)

def Header.matches (header : Header) (used : Nat) (roots : Commitments) : Prop :=
  used = header.gasUsed ∧
    roots.stateRoot = header.stateRoot.getD roots.stateRoot ∧
    roots.receiptsRoot = header.receiptsRoot.getD roots.receiptsRoot ∧
    roots.logsBloom = header.logsBloom.getD roots.logsBloom

instance (header : Header) (used : Nat) (roots : Commitments) :
    Decidable (header.matches used roots) := by
  unfold Header.matches
  infer_instance

theorem checked_state_root (header : Header) (used : Nat) (roots : Commitments)
    (expected : EvmRules.Word)
    (valid : header.matches used roots) (required : header.stateRoot = some expected) :
    roots.stateRoot = expected := by
  simpa [required] using valid.2.1

theorem checked_receipts_root (header : Header) (used : Nat) (roots : Commitments)
    (expected : EvmRules.Word)
    (valid : header.matches used roots) (required : header.receiptsRoot = some expected) :
    roots.receiptsRoot = expected := by
  simpa [required] using valid.2.2.1

theorem checked_logs_bloom (header : Header) (used : Nat) (roots : Commitments)
    (expected : BitVec 2048)
    (valid : header.matches used roots) (required : header.logsBloom = some expected) :
    roots.logsBloom = expected := by
  simpa [required] using valid.2.2.2

end SolarTV.EVM.Transaction.AmsterdamBlock
