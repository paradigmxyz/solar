import SolarTV.EVMIR.State.Transactions.TrieRoots

/-! Amsterdam execution header encoding and parent-derived checks. The
parent is a supplied, previously validated BPO5 or Amsterdam header. The
Amsterdam fields extend the parent RLP only where they are present.
https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/fork.py -/

namespace SolarTV.EVM.Transaction.AmsterdamHeader
open EvmRules SolarTV.Execution

structure Header where
  parentHash : Word
  ommersHash : Word
  beneficiary : Address
  stateRoot : Word
  transactionsRoot : Word
  receiptsRoot : Word
  logsBloom : BitVec 2048
  difficulty : Nat
  number : Nat
  gasLimit : Nat
  gasUsed : Nat
  timestamp : Nat
  extraData : List Byte
  randomness : Word
  nonce : BitVec 64
  baseFee : Nat
  withdrawalsRoot : Word
  blobGasUsed : Nat
  excessBlobGas : Nat
  parentBeaconRoot : Word
  requestsHash : Word
  amsterdam : Option (Word × Nat)

private def rlpWord (word : Word) : List Byte :=
  TrieRoots.rlpBytes (wordBytes word)

def Header.rlp (header : Header) : List Byte :=
  let fixed := [
    rlpWord header.parentHash, rlpWord header.ommersHash,
    TrieRoots.rlpBytes (EVM.State.addressBytes header.beneficiary),
    rlpWord header.stateRoot, rlpWord header.transactionsRoot, rlpWord header.receiptsRoot,
    TrieRoots.rlpBytes (TrieRoots.bloomBytes header.logsBloom),
    TrieRoots.rlpNat header.difficulty, TrieRoots.rlpNat header.number,
    TrieRoots.rlpNat header.gasLimit, TrieRoots.rlpNat header.gasUsed,
    TrieRoots.rlpNat header.timestamp, TrieRoots.rlpBytes header.extraData,
    rlpWord header.randomness,
    TrieRoots.rlpBytes ((wordBytes (header.nonce.setWidth 256)).drop 24),
    TrieRoots.rlpNat header.baseFee, rlpWord header.withdrawalsRoot,
    TrieRoots.rlpNat header.blobGasUsed, TrieRoots.rlpNat header.excessBlobGas,
    rlpWord header.parentBeaconRoot, rlpWord header.requestsHash]
  let extension := header.amsterdam.elim [] fun (accessListHash,slot) =>
    [rlpWord accessListHash,TrieRoots.rlpNat slot]
  TrieRoots.rlpList (fixed ++ extension)

def Header.baseFeeForChild (parent : Header) : Nat :=
  let target := parent.gasLimit / 2
  if parent.gasUsed = target then parent.baseFee
  else if target < parent.gasUsed then
    parent.baseFee + max 1 (parent.baseFee * (parent.gasUsed - target) / target / 8)
  else parent.baseFee - parent.baseFee * (target - parent.gasUsed) / target / 8

def gasLimitAllowed (parentLimit limit : Nat) : Prop :=
  let change := parentLimit / 1024
  5000 ≤ limit ∧ parentLimit - change < limit ∧ limit < parentLimit + change

instance (parentLimit limit : Nat) : Decidable (gasLimitAllowed parentLimit limit) := by
  unfold gasLimitAllowed
  infer_instance

private def taylor (excess denominator : Nat) : Nat → Nat → Nat → Nat → Option Nat
  | 0, _, term, sum => if term = 0 then some (sum / denominator) else none
  | fuel+1, i, term, sum =>
    if term = 0 then some (sum / denominator) else
      taylor excess denominator fuel (i+1) (term * excess / (denominator * i)) (sum+term)

def blobBaseFee (fuel excess : Nat) : Option Nat :=
  taylor excess 11_684_671 fuel 1 11_684_671 0

def Header.excessForChild (parent : Header) (fuel : Nat) : Option Nat := do
  let total := parent.excessBlobGas + parent.blobGasUsed
  let target := 14 * 2^17
  if total < target then return 0
  let blobPrice ← blobBaseFee fuel parent.excessBlobGas
  if 8192 * parent.baseFee > 2^17 * blobPrice then
    return parent.excessBlobGas + parent.blobGasUsed * (21 - 14) / 21
  return total - target

def Header.fieldsValid (parent child : Header) (excess : Nat)
    (hash : TrieRoots.Digest := Keccak.hash) : Prop :=
  child.parentHash = hash parent.rlp ∧ child.number = parent.number + 1 ∧
    parent.timestamp < child.timestamp ∧ gasLimitAllowed parent.gasLimit child.gasLimit ∧
    child.gasUsed ≤ child.gasLimit ∧ child.baseFee = parent.baseFeeForChild ∧
    child.excessBlobGas = excess ∧ child.extraData.length ≤ 32 ∧
    child.difficulty = 0 ∧ child.nonce = 0 ∧
    child.ommersHash = 0x1dcc4de8dec75d7aab85b567b6ccd41ad312451b948a7413f0a142fd40d49347 ∧
    child.amsterdam.isSome = true

instance (parent child : Header) (excess : Nat) (hash : TrieRoots.Digest) :
    Decidable (Header.fieldsValid parent child excess hash) := by
  unfold Header.fieldsValid
  infer_instance

def check (fuel : Nat) (parent child : Header) (hash : TrieRoots.Digest := Keccak.hash) :
    Except String Bool := do
  let some excess := parent.excessForChild fuel | .error "blob fee calculation exceeded its work bound"
  return decide (parent.fieldsValid child excess hash)

theorem checked_parent (fuel : Nat) (parent child : Header)
    (valid : check fuel parent child = .ok true) :
    child.parentHash = Keccak.hash parent.rlp := by
  unfold check at valid
  cases computed : parent.excessForChild fuel with
  | none => simp [computed] at valid
  | some excess =>
    simp only [computed] at valid
    have checked : parent.fieldsValid child excess Keccak.hash :=
      of_decide_eq_true (Except.ok.inj valid)
    exact checked.1

end SolarTV.EVM.Transaction.AmsterdamHeader
