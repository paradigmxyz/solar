import SolarTV.EVMIR.State.Create
import SolarTV.KeccakBlocks

/-! Canonical RLP and Ethereum hexary trie commitments for finite block
fixtures. A branch has sixteen child references and a terminal value.
Paths use hex-prefix encoding. Roots hash the entire top node even when
the encoding would be short enough to inline as a child. -/

namespace SolarTV.EVM.Transaction.TrieRoots
open EvmRules SolarTV.Execution

private def bigEndian (n : Nat) : List Byte :=
  if n = 0 then [] else
    (List.range (n.log2 / 8 + 1)).reverse.map fun i => BitVec.ofNat 8 (n >>> (8 * i))

private def lengthPrefix (base length : Nat) : List Byte :=
  if length < 56 then [BitVec.ofNat 8 (base + length)] else
    let bytes := bigEndian length
    BitVec.ofNat 8 (base + 55 + bytes.length) :: bytes

def rlpBytes (bytes : List Byte) : List Byte :=
  match bytes with
  | [b] => if b.toNat < 128 then [b] else [0x81,b]
  | _ => lengthPrefix 0x80 bytes.length ++ bytes

def rlpNat (n : Nat) : List Byte := rlpBytes (bigEndian n)

/-- Each list item is already RLP encoded. Embedded trie nodes use this
interface to remain lists in their parent's encoding. -/
def rlpList (items : List (List Byte)) : List Byte :=
  let bytes := items.flatten
  lengthPrefix 0xc0 bytes.length ++ bytes

abbrev Nibbles := List Nat
abbrev Entry := Nibbles × List Byte
abbrev Digest := List Byte → Word
abbrev HashRows (α : Type) := List (List Byte × α)

def CheckedHashes (hash : List Byte → α) : HashRows α → Prop
  | [] => True
  | (bytes,digest) :: rest => hash bytes = digest ∧ CheckedHashes hash rest

def lookupHash (hash : List Byte → α) : HashRows α → List Byte → α
  | [], bytes => hash bytes
  | (input,digest) :: rest, bytes =>
    if input = bytes then digest else lookupHash hash rest bytes

theorem lookupHash_eq (hash : List Byte → α) (rows : HashRows α) (valid : CheckedHashes hash rows) :
    lookupHash hash rows = hash := by
  funext bytes
  induction rows with
  | nil => rfl
  | cons entry rest ih =>
    obtain ⟨input,digest⟩ := entry
    simp only [lookupHash]
    split
    · rename_i same
      simpa [same] using valid.1.symm
    · exact ih valid.2

def nibbles (bytes : List Byte) : Nibbles :=
  bytes.flatMap fun b => [b.toNat / 16, b.toNat % 16]

private def pack : Nibbles → List Byte
  | a :: b :: rest => BitVec.ofNat 8 (16 * a + b) :: pack rest
  | _ => []

def compact (leaf : Bool) (path : Nibbles) : List Byte :=
  let flag := if leaf then 2 else 0
  if path.length % 2 = 0 then pack (flag :: 0 :: path)
  else pack ((flag + 1) :: path)

private def commonPrefix (path : Nibbles) (entries : List Entry) : Nibbles :=
  entries.foldl (fun shared entry =>
    ((shared.zip entry.1).takeWhile (fun (a,b) => a == b)).map Prod.fst) path

private def reference (hash : Digest) (node : List Byte) : List Byte :=
  if node.length < 32 then node else rlpBytes (wordBytes (hash node))

private def descendants (digit : Nat) (entries : List Entry) : List Entry :=
  entries.filterMap fun
    | (first :: path, value) => if first = digit then some (path,value) else none
    | ([], _) => none

private def encodeNode (hash : Digest) : Nat → List Entry → Except String (List Byte)
  | _, [] => .ok (rlpBytes [])
  | _, [(path,value)] => .ok (rlpList [rlpBytes (compact true path),rlpBytes value])
  | 0, _ => .error "trie path bound exhausted"
  | fuel+1, (first :: rest) => do
    let shared := commonPrefix first.1 rest
    let entries := first :: rest
    if shared.isEmpty then
      let children ← (List.range 16).mapM fun digit => encodeNode hash fuel (descendants digit entries)
      let value := (entries.find? (·.1.isEmpty)).map Prod.snd |>.getD []
      return rlpList (children.map (reference hash) ++ [rlpBytes value])
    else
      let child ← encodeNode hash fuel (entries.map fun (path,value) => (path.drop shared.length,value))
      return rlpList [rlpBytes (compact false shared),reference hash child]

def root (values : List (List Byte × List Byte)) (hash : Digest := Keccak.hash) :
    Except String Word := do
  if ¬ (values.map Prod.fst).Nodup then throw "duplicate trie key"
  if values.any (·.2.isEmpty) then throw "trie values must be nonempty"
  let entries := values.map fun (key,value) => (nibbles key,value)
  let height := entries.foldl (fun bound row => max bound row.1.length) 0
  return hash (← encodeNode hash (height + 1) entries)

def orderedRoot (encoded : List (List Byte)) (hash : Digest := Keccak.hash) : Except String Word :=
  root (encoded.zipIdx.map fun (value,index) => (rlpNat index,value)) hash

def storageRoot (slots : Slots) (hash : Digest := Keccak.hash) : Except String Word :=
  root ((normalizedSlots slots).map fun (key,value) =>
    (wordBytes (hash (wordBytes key)),rlpNat value.toNat)) hash

def stateRoot (accounts : List Account) (hash : Digest := Keccak.hash) : Except String Word := do
  let values ← accounts.mapM fun account => do
    let storage ← storageRoot account.storage hash
    let entry := rlpList [rlpNat account.nonce,rlpNat account.balance.toNat,
      rlpBytes (wordBytes storage),rlpBytes (wordBytes (hash account.code))]
    return (wordBytes (hash (EVM.State.addressBytes account.address)),entry)
  root values hash

private def markBloom (hash : Digest) (bits : BitVec 2048) (data : List Byte) : BitVec 2048 :=
  let digest := wordBytes (hash data)
  (List.range 3).foldl (fun bits pair =>
    let index := 2 * pair
    let value := 256 * (digest[index]?.getD 0).toNat + (digest[index+1]?.getD 0).toNat
    bits ||| (1 <<< (value % 2048))) bits

def logsBloom (logs : List World.Log) (hash : Digest := Keccak.hash) : BitVec 2048 :=
  logs.foldl (fun bits log =>
    log.topics.foldl (fun bits topic => markBloom hash bits (wordBytes topic))
      (markBloom hash bits (EVM.State.addressBytes log.address))) 0

def bloomBytes (bits : BitVec 2048) : List Byte :=
  (List.range 256).reverse.map fun index => BitVec.ofNat 8 (bits.toNat >>> (8 * index))

private def encodeLog (log : World.Log) : List Byte :=
  rlpList [rlpBytes (EVM.State.addressBytes log.address),
    rlpList (log.topics.map fun topic => rlpBytes (wordBytes topic)),rlpBytes log.data]

/-- EIP-2718 prefixes the receipt with its transaction type. A legacy
receipt has no prefix. Post-Byzantium status encodes as zero or one. -/
def receiptBytes (tag : Byte) (success : Bool) (cumulative : Nat)
    (logs : List World.Log) (hash : Digest := Keccak.hash) : List Byte :=
  let encoded := rlpList [rlpNat (if success then 1 else 0),rlpNat cumulative,
    rlpBytes (bloomBytes (logsBloom logs hash)),rlpList (logs.map encodeLog)]
  if tag = 0 then encoded else tag :: encoded

theorem empty_root :
    (root []).toOption =
      some 0x56e81f171bcc55a6ff8345e692c0f86e5b48e01b996cadc001622fb5e363b421 := by
  decide +kernel

end SolarTV.EVM.Transaction.TrieRoots
