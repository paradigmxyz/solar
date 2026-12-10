import SolarTV.EVMIR.State.Transactions.Storage
import SolarTV.EVMIR.Precompiles.SHA256

/-! Amsterdam's block-scoped system calls and execution requests. System
calls start fresh journals and do not create user receipts or pay fees.
https://github.com/ethereum/execution-specs/blob/master/src/ethereum/forks/amsterdam/fork.py -/

namespace SolarTV.EVM.Transaction.AmsterdamSystem
open EvmRules SolarTV.Execution EVM.State

def sender : Address := 0xfffffffffffffffffffffffffffffffffffffffe

def beaconRoots : Address := 0x000f3df6d732807ef1319fb7b8bb8522d0beac02

def historyStorage : Address := 0x0000f90827f1c53a10cb7a02335b175320002935

def requestTargets : List (Byte × Address) := [
  (1,0x00000961ef480eb55e80d19ad83579a64c007002),
  (2,0x0000bbddc7ce488642fb579f8b00f3a590007251),
  (3,0x0000bff46984e3725691fa540a8c7589300d8282),
  (4,0x000064d678505ad48f8ccb093bc65613800e8282)]

private def executionGas : Nat := 30_000_000

private def call (cfg : Config) (fuel : Nat) (accounts : List Account) (target : Address)
    (input : List Byte) (checked : Bool) :
    Except String (Option (List Account × List Byte × List BlockAccess.Access)) := do
  let initial : Journal := ⟨accounts,accounts,[],[],[],0⟩
  if checked && (account initial target).code.isEmpty then return none
  let (code,cost,world) := Amsterdam.resolveCode (warmAddress initial target) target
  let execution := executionGas - cost
  let meter : Reservoir.Meter := ⟨execution,16 * Amsterdam.slotStateGas,0,0⟩
  let environment : World.Environment :=
    ⟨target,code.address,sender,sender,0,cfg.block.baseFee,input,false,0⟩
  let result ← Amsterdam.execute cfg fuel world ⟨environment,code.bytes,0,[],[],[],execution⟩ meter
  let accesses : List BlockAccess.Access := ⟨target,none⟩ :: result.accesses
  let accesses := if code.delegated then ⟨code.address,none⟩ :: accesses else accesses
  if result.result.stop = .success then
    return some (result.result.world.accounts,result.result.data,accesses)
  if checked then return none
  return some (accounts,[],accesses)

def beforeTransactions (cfg : Config) (fuel : Nat) (accounts : List Account)
    (beacon parent : Word) : Except String (List Account × List BlockAccess.Access) := do
  let some (accounts,_,beaconAccess) ← call cfg fuel accounts beaconRoots (wordBytes beacon) false
    | .error "missing unchecked beacon root outcome"
  let some (accounts,_,historyAccess) ← call cfg fuel accounts historyStorage (wordBytes parent) false
    | .error "missing unchecked history storage outcome"
  return (accounts,beaconAccess ++ historyAccess)

def depositContract : Address := 0x00000000219ab540356cbb839cbe05303d7705fa

def depositTopic : Word := 0x649bbc62d0e31342afea4e5cd82d4049e7e1ee912fc0889aa790803be39038c5

private def depositField (data : List Byte) (index offset size : Nat) : Option (List Byte) := do
  if readWord data (32 * index) != BitVec.ofNat 256 offset ||
      readWord data offset != BitVec.ofNat 256 size then none else
    some ((data.drop (offset + 32)).take size)

def depositData (data : List Byte) : Option (List Byte) := do
  if data.length ≠ 576 then none else
  let fields ← [(0,160,48),(1,256,32),(2,320,8),(3,384,96),(4,512,8)].mapM
    fun (index,offset,size) => depositField data index offset size
  return fields.flatten

def depositRequest (logs : List World.Log) : Option (List Byte) := do
  let deposits := logs.filter fun log => log.address == depositContract && log.topics.head? == some depositTopic
  let rows ← deposits.mapM (fun log => depositData log.data)
  return 0 :: rows.flatten

def requestsHash (requests : List (List Byte))
    (sha : List Byte → List Byte := Precompiles.SHA256.hash) : Word :=
  readWord (sha ((requests.filter (fun request => request.length > 1)).flatMap sha)) 0

def afterWithdrawals (cfg : Config) (fuel : Nat) (accounts : List Account)
    (logs : List World.Log) (sha : List Byte → List Byte := Precompiles.SHA256.hash) :
    Except String (Option (List Account × Word × List BlockAccess.Access)) := do
  let some deposits := depositRequest logs | return none
  let mut accounts := accounts
  let mut requests := [deposits]
  let mut accesses := []
  for (tag,target) in requestTargets do
    let some (committed,data,calls) ← call cfg fuel accounts target [] true | return none
    accounts := committed
    requests := requests ++ [tag :: data]
    accesses := accesses ++ calls
  return some (accounts,requestsHash requests sha,accesses)

end SolarTV.EVM.Transaction.AmsterdamSystem
