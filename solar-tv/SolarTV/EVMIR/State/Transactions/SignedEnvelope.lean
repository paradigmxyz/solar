import SolarTV.EVMIR.State.Transactions.AmsterdamMessage
import SolarTV.EVMIR.State.Transactions.TrieRoots

/-! Canonical block wire envelopes and signer recovery. The checker can take
decoded fields from an importer when their reconstruction equals the actual
EIP-2718 bytes. The same fields feed the transaction interpreter. -/

namespace SolarTV.EVM.Transaction.SignedEnvelope
open EvmRules SolarTV.Execution EVM.State
open AmsterdamMessage (Envelope)
open Precompiles.Signatures (k1n recover)
open TrieRoots (rlpBytes rlpNat rlpList)

private def rlpWord (word : Word) : List Byte := rlpNat word.toNat

private def rlpAddress (address : Address) : List Byte := rlpBytes (addressBytes address)

private def access (items : List (Address × List Word)) : List Byte :=
  rlpList (items.map fun (address,keys) =>
    rlpList [rlpAddress address,rlpList (keys.map fun key => rlpBytes (wordBytes key))])

private def authorizations (items : List SetCode.Authorization) : List Byte :=
  rlpList (items.map fun auth => rlpList [rlpWord auth.chain,rlpAddress auth.target,
    rlpNat auth.nonce,rlpNat auth.parity.toNat,rlpWord auth.r,rlpWord auth.s])

private def fields (tx : Envelope) : List (List Byte) :=
  let core := [rlpNat tx.gasLimit,tx.target.elim (rlpBytes []) rlpAddress,
    rlpWord tx.value,rlpBytes tx.input]
  let chain := rlpWord (tx.chain.getD 0)
  let nonce := rlpNat tx.nonce
  let fee := rlpWord tx.maxFee
  let dynamicHead := [chain,nonce,rlpWord tx.priorityFee,fee]
  let list := [access tx.accessList]
  match tx.kind with
  | .legacy => [nonce,fee] ++ core
  | .accessList => [chain,nonce,fee] ++ core ++ list
  | .dynamicFee => dynamicHead ++ core ++ list
  | .blob => dynamicHead ++ core ++ list ++
      [rlpWord tx.maxBlobFee,rlpList (tx.blobHashes.map fun hash => rlpBytes (wordBytes hash))]
  | .setCode => dynamicHead ++ core ++ list ++ [authorizations tx.authorizations]

private def withTag (tx : Envelope) (payload : List (List Byte)) : List Byte :=
  let encoded := rlpList payload
  if tx.kind = .legacy then encoded else tx.kind.tag :: encoded

def signingBytes (tx : Envelope) : List Byte :=
  let extra := if tx.kind = .legacy then
      tx.chain.elim [] (fun chain => [rlpWord chain,rlpNat 0,rlpNat 0])
    else []
  withTag tx (fields tx ++ extra)

structure Signed where
  tx : Envelope
  parity : Bool
  r : Word
  s : Word

def Signed.encoded (signed : Signed) : List Byte :=
  let tx := signed.tx
  let base := if tx.kind = .legacy then tx.chain.elim 27 (fun chain => 35 + 2 * chain.toNat)
    else 0
  withTag tx (fields tx ++ [rlpNat (base + signed.parity.toNat),rlpWord signed.r,rlpWord signed.s])

def Signed.recoverSigner (signed : Signed) (hash : TrieRoots.Digest := Keccak.hash) : Option Address :=
  if signed.s.toNat > k1n / 2 then none else
  let message := hash (signingBytes signed.tx)
  let v := BitVec.ofNat 256 (27 + signed.parity.toNat)
  match recover (wordBytes message ++ wordBytes v ++ wordBytes signed.r ++ wordBytes signed.s) with
  | [] => none
  | output => some ((readWord output 0).setWidth 160)

def Signed.authenticate (signed : Signed) (hash : TrieRoots.Digest) : Option Envelope :=
  (signed.recoverSigner hash).map fun signer => {signed.tx with signer}

end SolarTV.EVM.Transaction.SignedEnvelope
