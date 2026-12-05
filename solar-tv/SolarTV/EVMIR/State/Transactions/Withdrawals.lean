import SolarTV.EVMIR.State.Transactions.Settlement
import SolarTV.EVMIR.State.Transactions.TrieRoots

/-! EIP-4895 execution-layer withdrawals and their ordered trie commitment.
The consensus layer supplies the validator indices, recipients and amounts.
Withdrawals credit balances after transaction processing and charge no gas. -/

namespace SolarTV.EVM.Transaction.Withdrawals
open EvmRules SolarTV.Execution

structure Withdrawal where
  index : BitVec 64
  validatorIndex : BitVec 64
  address : Address
  amount : BitVec 64
  deriving DecidableEq

def Withdrawal.wei (withdrawal : Withdrawal) : Nat :=
  withdrawal.amount.toNat * 1_000_000_000

def wellFormed : List Withdrawal → Bool
  | [] => true
  | first :: rest =>
    first.amount != 0 &&
      ((rest.head?).all fun next => next.index.toNat == first.index.toNat + 1) &&
      wellFormed rest

def Withdrawal.encode (withdrawal : Withdrawal) : List Byte :=
  TrieRoots.rlpList [
    TrieRoots.rlpNat withdrawal.index.toNat,
    TrieRoots.rlpNat withdrawal.validatorIndex.toNat,
    TrieRoots.rlpBytes (EVM.State.addressBytes withdrawal.address),
    TrieRoots.rlpNat withdrawal.amount.toNat]

def root (withdrawals : List Withdrawal) (hash : TrieRoots.Digest := Keccak.hash) :
    Except String Word :=
  TrieRoots.orderedRoot (withdrawals.map Withdrawal.encode) hash

def applyOne (world : Journal) (withdrawal : Withdrawal) : Except String Journal :=
  let balance := (account world withdrawal.address).balance.toNat
  if balance + withdrawal.wei ≥ 2^256 then .error "withdrawal balance exceeds a word"
  else .ok (Settlement.credit world withdrawal.address (BitVec.ofNat 256 withdrawal.wei))

def apply (accounts : List Account) (withdrawals : List Withdrawal) :
    Except String (List Account) := do
  let initial : Journal := ⟨accounts,accounts,[],[],[],0⟩
  let settled ← withdrawals.foldlM applyOne initial
  return settled.accounts

theorem empty (accounts : List Account) : apply accounts [] = .ok accounts := rfl

theorem credited (world settled : Journal) (withdrawal : Withdrawal)
    (done : applyOne world withdrawal = .ok settled) :
    (account settled withdrawal.address).balance =
      (account world withdrawal.address).balance + BitVec.ofNat 256 withdrawal.wei := by
  by_cases overflow : (account world withdrawal.address).balance.toNat + withdrawal.wei ≥ 2^256
  · simp [applyOne, overflow] at done
  · simp [applyOne, overflow] at done
    subst settled
    exact Settlement.credited_balance world withdrawal.address (BitVec.ofNat 256 withdrawal.wei)

end SolarTV.EVM.Transaction.Withdrawals
