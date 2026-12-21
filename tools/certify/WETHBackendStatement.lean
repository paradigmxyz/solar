import WETHSymbolic.Evm11
import WETHSymbolic.Bytecode
import Verify.ShapeCtxGasFrom

namespace Certified.WETHSymbolic

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Shapes EvmRules

abbrev program := SolarTV.Export.WETHSymbolic.WETH.evm11

def runtimeBytes : List Nat := SolarTV.Export.WETHSymbolic.WETH.bytecode

def runtime : ByteArray := ⟨(runtimeBytes.map UInt8.ofNat).toArray⟩

def selector (call : Call) : EvmRules.Word :=
  EvmRules.Evm.shr 224 (calldataWord call 0)

def depositSelector : EvmRules.Word := 0xd0e30db0

def transferSelector : EvmRules.Word := 0xa9059cbb

/-- A nonpayable transfer call with enough input bytes and a canonical address argument. -/
def canonicalTransfer (call : Call) : Prop :=
  call.callvalue = 0 ∧ selector call = transferSelector ∧
    ¬ BitVec.ofNat 256 call.calldata.size < 68 ∧
    ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4

/-- Empty calldata takes the receive route, the deposit selector takes the deposit route, and a
canonical transfer call takes the transfer route. -/
def supported (call : Call) : Prop :=
  call.calldata.size = 0 ∨
    (selector call = depositSelector ∧
      ¬ BitVec.ofNat 256 call.calldata.size < 4) ∨
    canonicalTransfer call

def gasBound : Nat := 25636006

def agrees (caller gas : Nat) (call : Call) (obs : Observable) : Prop :=
  (evmirSem (oracleFrom caller)).run program call = some obs ∧
    Final.Target.runWithFrom caller gas runtime call = some obs

/-- The actual runtime agrees with the final EVM IR for every supported call. -/
def Single : Prop :=
  ∀ caller, caller < 2 ^ 160 → caller ≠ selfAddress →
    ∀ gas, gasBound ≤ gas → ∀ call, supported call → ∃ obs, agrees caller gas call obs

def totalSupplySlot : EvmRules.Word := BitVec.ofNat 256 96006856662521017420

def payload (w : EvmRules.Word) : List Nat :=
  ((Mem.initial.store 0 w).read 0 32).map BitVec.toNat

def rejected (call : Call) (err : EvmRules.Word) (args : List EvmRules.Word) : Observable :=
  ⟨false, ((Mem.initial.store 0 err).read 28 4).map BitVec.toNat ++ args.flatMap payload, [],
    slotValue call.storage⟩

/-- Keccak-256 of the 32 big-endian bytes of `w`. -/
def wordHash (o : Oracle) (w : EvmRules.Word) : EvmRules.Word :=
  o.keccak ((Mem.initial.store 0 w).read 0 32)

def balanceSlot (o : Oracle) (addr : EvmRules.Word) : EvmRules.Word :=
  wordHash o (Evm.or (Evm.shl 96 addr) (BitVec.ofNat 256 2275545506))

/-- Both `deposit` and `receive` mint `call.callvalue` to the caller. Overflow of the total
supply reverts with the custom error before any write. -/
def mintObservation (o : Oracle) (call : Call) : Observable :=
  let dst : EvmRules.Word := o.caller.setWidth 256
  let amount : EvmRules.Word := BitVec.ofNat 256 call.callvalue
  let st := (State.initial call).storage
  let supply := st totalSupplySlot
  let sum := Evm.add supply amount
  if sum < supply then rejected call (BitVec.ofNat 256 0xe5cfe957) []
  else
    let withSupply := update st totalSupplySlot sum
    let slot := balanceSlot o dst
    let stored := update withSupply slot (Evm.add (withSupply slot) amount)
    ⟨true, [],
      [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
        0, dst.toNat], payload amount)],
      fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

/-- Transfer debits the caller and credits the destination, in that order, so a self-transfer
leaves the balance unchanged. An insufficient balance reverts with the custom error before any
write. -/
def transferObservation (o : Oracle) (call : Call) : Observable :=
  let sender : EvmRules.Word := o.caller.setWidth 256
  let dst : EvmRules.Word := calldataWord call 4
  let amount : EvmRules.Word := calldataWord call 36
  let st := (State.initial call).storage
  let fromSlot := balanceSlot o sender
  let fromBalance := st fromSlot
  if fromBalance < amount then rejected call (BitVec.ofNat 256 0xf4d678b8) []
  else
    let debited := update st fromSlot (Evm.sub fromBalance amount)
    let dstSlot := balanceSlot o dst
    let stored := update debited dstSlot (Evm.add (debited dstSlot) amount)
    ⟨true, payload 1,
      [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
        sender.toNat, dst.toNat], payload amount)],
      fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

def canonicalDeposit (call : Call) : Prop :=
  call.callvalue < 2 ^ 256 ∧ selector call = depositSelector ∧
    ¬ BitVec.ofNat 256 call.calldata.size < 4

def canonicalReceive (call : Call) : Prop :=
  call.callvalue < 2 ^ 256 ∧ call.calldata.size = 0

/-- The exact runtime realizes the mint and transfer observations for the supported paths. -/
def TokenEffects : Prop :=
  ∀ caller, caller < 2 ^ 160 → caller ≠ selfAddress → ∀ gas, gasBound ≤ gas →
    (∀ call, canonicalDeposit call →
      agrees caller gas call (mintObservation (oracleFrom caller) call)) ∧
    (∀ call, canonicalReceive call →
      agrees caller gas call (mintObservation (oracleFrom caller) call)) ∧
    (∀ call, canonicalTransfer call →
      agrees caller gas call (transferObservation (oracleFrom caller) call))

def Statement : Prop :=
  runtime.data.toList.map UInt8.toNat = runtimeBytes ∧ Single ∧ TokenEffects

end Certified.WETHSymbolic
