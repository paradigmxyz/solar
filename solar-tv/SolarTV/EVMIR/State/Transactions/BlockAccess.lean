import SolarTV.EVMIR.State.Transactions.TrieRoots

/-! EIP-7928 block access lists. Each phase supplies replayed state accesses
and its committed state boundary. Changes compare consecutive boundaries;
the observed accesses include reads from reverted frames.
https://eips.ethereum.org/EIPS/eip-7928 -/

namespace SolarTV.EVM.Transaction.BlockAccess
open EvmRules SolarTV.Execution
open TrieRoots (rlpBytes rlpNat rlpList)

structure Access where
  address : Address
  slot : Option Word := none
  deriving DecidableEq

structure Phase where
  index : Nat
  before : List Account
  after : List Account
  accesses : List Access
  deriving DecidableEq

structure Changes where
  address : Address
  storageWrites : List (Word × List (Nat × Word))
  storageReads : List Word
  balances : List (Nat × Word)
  nonces : List (Nat × Nat)
  codes : List (Nat × List Byte)
  deriving DecidableEq

private def atAddress (accounts : List Account) (address : Address) : Account :=
  (accounts.find? (·.address == address)).getD {address}

private def changes [BEq α] (phases : List Phase) (address : Address) (read : Account → α) :
    List (Nat × α) := phases.filterMap fun phase =>
  let start := read (atAddress phase.before address)
  let final := read (atAddress phase.after address)
  if start == final then none else some (phase.index,final)

private def keys (accesses : List Access) (address : Address) : List Word :=
  accesses.filterMap fun access => if access.address == address then access.slot else none

private def collect (phases : List Phase) (address : Address) : Option Changes := do
  let reads := phases.flatMap (fun phase => keys phase.accesses address)
  let candidates := reads ++ phases.flatMap fun phase =>
    ((atAddress phase.before address).storage ++ (atAddress phase.after address).storage).map Prod.fst
  let writes := (ordered BitVec.ule candidates.eraseDups).filterMap fun slot =>
    let rows := changes phases address (fun account => slotsRead account.storage slot)
    if rows.isEmpty then none else some (slot,rows)
  let reads := (ordered BitVec.ule reads.eraseDups).filter fun slot =>
    !(writes.any (·.1 == slot))
  let balances := changes phases address (·.balance)
  let nonces := changes phases address (·.nonce)
  let codes := changes phases address (·.code)
  if (phases.any fun phase => phase.accesses.any (·.address == address)) ||
      !reads.isEmpty || !writes.isEmpty || !balances.isEmpty || !nonces.isEmpty || !codes.isEmpty then
    some ⟨address,writes,reads,balances,nonces,codes⟩
  else none

def build (phases : List Phase) : List Changes :=
  let candidates := phases.flatMap fun phase =>
    phase.accesses.map (·.address) ++ (phase.before ++ phase.after).map (·.address)
  (ordered BitVec.ule candidates.eraseDups).filterMap (collect phases)

private def indexed (encode : α → List Byte) (entries : List (Nat × α)) : List Byte :=
  rlpList (entries.map fun (index,value) => rlpList [rlpNat index,encode value])

private def word (value : Word) : List Byte := rlpNat value.toNat

def Changes.encoded (row : Changes) : List Byte :=
  let storage := row.storageWrites.map fun (slot,writes) => rlpList [word slot,indexed word writes]
  rlpList [rlpBytes (EVM.State.addressBytes row.address), rlpList storage,
    rlpList (row.storageReads.map word), indexed word row.balances,
    indexed rlpNat row.nonces, indexed rlpBytes row.codes]

def encoded (rows : List Changes) : List Byte := rlpList (rows.map Changes.encoded)

def itemCount (rows : List Changes) : Nat :=
  rows.foldl (fun count row => count + 1 + row.storageReads.length + row.storageWrites.length) 0

def fits (rows : List Changes) (blockGas : Nat) : Bool := decide (itemCount rows ≤ blockGas / 2000)

theorem fits_sound (rows : List Changes) (blockGas : Nat) (valid : fits rows blockGas = true) :
    2000 * itemCount rows ≤ blockGas := by
  have bounded : itemCount rows ≤ blockGas / 2000 := of_decide_eq_true valid
  omega

end SolarTV.EVM.Transaction.BlockAccess
