import ERC20Symbolic.Evm13
import ERC20Symbolic.Bytecode
import Verify.ShapeCtxGasFrom

namespace Certified.ERC20Symbolic

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Shapes EvmRules

abbrev program := SolarTV.Export.ERC20Symbolic.ERC20Mock.evm13

def runtimeBytes : List Nat := SolarTV.Export.ERC20Symbolic.ERC20Mock.bytecode

def runtime : ByteArray := ⟨(runtimeBytes.map UInt8.ofNat).toArray⟩

def selector (call : Call) : EvmRules.Word :=
  EvmRules.Evm.shr 224 (calldataWord call 0)

def supported (call : Call) : Prop :=
  selector call = 0xa9059cbb ∨ selector call = 0x095ea7b3 ∨ selector call = 0x23b872dd ∨
    selector call = 0x40c10f19 ∨ selector call = 0x9dc29fac

def gasBound : Nat := 26078021

def agrees (caller gas : Nat) (call : Call) (obs : Observable) : Prop :=
  (evmirSem (oracleFrom caller)).run program call = some obs ∧
    Final.Target.runWithFrom caller gas runtime call = some obs

/-- The second call takes the full storage of the first call, including a revert's rollback. -/
def follows (first : Observable) (next : Call) : Prop :=
  ∀ slot, slotValue next.storage slot = first.storage slot

/-- The actual runtime agrees with the final EVM IR for every call in these routes. -/
def Single : Prop :=
  ∀ caller, caller < 2 ^ 160 → caller ≠ selfAddress →
    ∀ gas, gasBound ≤ gas → ∀ call, supported call → ∃ obs, agrees caller gas call obs

/-- Start a delegated transfer from the exact observed storage of the approval. -/
def Delegated : Prop :=
  ∀ owner spender, owner < 2 ^ 160 → owner ≠ selfAddress →
    spender < 2 ^ 160 → spender ≠ selfAddress →
    ∀ approveGas transferGas, gasBound ≤ approveGas → gasBound ≤ transferGas →
    ∀ approve, selector approve = 0x095ea7b3 →
      ∃ approved, agrees owner approveGas approve approved ∧
        ∀ delegated, selector delegated = 0x23b872dd → follows approved delegated →
          ∃ transferred, agrees spender transferGas delegated transferred

def pairHash (o : Oracle) (key slot : EvmRules.Word) : EvmRules.Word :=
  o.keccak (((Mem.initial.store 0 key).store 32 slot).read 0 64)

def allowanceSlot (o : Oracle) (owner spender : EvmRules.Word) : EvmRules.Word :=
  pairHash o spender (pairHash o owner 1)

def payload (w : EvmRules.Word) : List Nat :=
  ((Mem.initial.store 0 w).read 0 32).map BitVec.toNat

def approved (o : Oracle) (call : Call) : Observable :=
  let owner : EvmRules.Word := o.caller.setWidth 256
  let spender := calldataWord call 4
  let amount := calldataWord call 36
  let slot := allowanceSlot o owner spender
  ⟨true, payload 1,
    [([0x8c5be1e5ebec7d5bd14f71427d1e84f3dd0314c0f7b2291e5b200ac8c7c3b925,
      owner.toNat, spender.toNat], payload amount)],
    fun i => (update (State.initial call).storage slot amount (BitVec.ofNat 256 i)).toNat⟩

def rejected (call : Call) (err : EvmRules.Word) (args : List EvmRules.Word) : Observable :=
  ⟨false, ((Mem.initial.store 0 err).read 28 4).map BitVec.toNat ++ args.flatMap payload, [],
    slotValue call.storage⟩

def approveObservation (o : Oracle) (call : Call) : Observable :=
  if (o.caller.setWidth 256 : EvmRules.Word) = 0 then rejected call 0xe602df05 [0]
  else if calldataWord call 4 = 0 then rejected call 0x94280d62 [0]
  else approved o call

def balanceSlot (o : Oracle) (addr : EvmRules.Word) : EvmRules.Word :=
  pairHash o addr 0

/-- The credit reads the state after the debit, so this includes self-transfers. -/
def transferObservation (o : Oracle) (call : Call) (st : EvmRules.Word → EvmRules.Word)
    (sender dst amount : EvmRules.Word) : Observable :=
  if sender = 0 then rejected call 0x96c6fd1e [0]
  else if dst = 0 then rejected call 0xec442f05 [0]
  else
    let fromSlot := balanceSlot o sender
    let dstSlot := balanceSlot o dst
    let fromBalance := st fromSlot
    if fromBalance < amount then rejected call 0xe450d38c [sender, fromBalance, amount]
    else
      let debited := update st fromSlot (Evm.sub fromBalance amount)
      let stored := update debited dstSlot (Evm.add (debited dstSlot) amount)
      ⟨true, payload 1,
        [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
          sender.toNat, dst.toNat], payload amount)],
        fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

/-- Spending an unlimited allowance skips the write. Finite allowance is spent before
the transfer. Every rejection uses the original call storage. -/
def delegatedObservation (o : Oracle) (call : Call) : Observable :=
  let sender := calldataWord call 4
  let dst := calldataWord call 36
  let amount := calldataWord call 68
  let spender : EvmRules.Word := o.caller.setWidth 256
  let st := (State.initial call).storage
  let slot := allowanceSlot o sender spender
  let available := st slot
  if available = 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff then
    transferObservation o call st sender dst amount
  else if available < amount then rejected call 0xfb8f41b2 [spender, available, amount]
  else if sender = 0 then rejected call 0xe602df05 [0]
  else if spender = 0 then rejected call 0x94280d62 [0]
  else transferObservation o call (update st slot (Evm.sub available amount)) sender dst amount

def totalSupplySlot : EvmRules.Word := 2

/-- Mint rejects the zero account, then checks total supply overflow before crediting. -/
def mintObservation (o : Oracle) (call : Call) : Observable :=
  let account := calldataWord call 4
  let amount := calldataWord call 36
  let st := (State.initial call).storage
  if account = 0 then rejected call 0xec442f05 [0]
  else
    let supply := st totalSupplySlot
    let sum := Evm.add supply amount
    if sum < supply then rejected call 0x4e487b71 [0x11]
    else
      let withSupply := update st totalSupplySlot sum
      let slot := balanceSlot o account
      let stored := update withSupply slot (Evm.add (withSupply slot) amount)
      ⟨true, [],
        [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
          0, account.toNat], payload amount)],
        fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

/-- Burn rejects the zero account, then checks the balance before debiting and reducing supply. -/
def burnObservation (o : Oracle) (call : Call) : Observable :=
  let account := calldataWord call 4
  let amount := calldataWord call 36
  let st := (State.initial call).storage
  if account = 0 then rejected call 0x96c6fd1e [0]
  else
    let slot := balanceSlot o account
    let balance := st slot
    if balance < amount then rejected call 0xe450d38c [account, balance, amount]
    else
      let debited := update st slot (Evm.sub balance amount)
      let stored := update debited totalSupplySlot (Evm.sub (debited totalSupplySlot) amount)
      ⟨true, [],
        [([0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef,
          account.toNat, 0], payload amount)],
        fun i => (stored (BitVec.ofNat 256 i)).toNat⟩

/-- A nonpayable call with enough input bytes and canonical addresses. -/
def canonical (size : Nat) (addressOffsets : List EvmRules.Word) (call : Call) : Prop :=
  call.callvalue = 0 ∧ ¬ BitVec.ofNat 256 call.calldata.size < BitVec.ofNat 256 size ∧
    ∀ offset ∈ addressOffsets,
      ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
        calldataWord call offset

/-- The exact runtime realizes the token observations for every canonical call. -/
def TokenEffects : Prop :=
  ∀ caller, caller < 2 ^ 160 → caller ≠ selfAddress → ∀ gas, gasBound ≤ gas →
    (∀ call, selector call = 0xa9059cbb → canonical 68 [4] call →
      agrees caller gas call (transferObservation (oracleFrom caller) call
        (State.initial call).storage ((oracleFrom caller).caller.setWidth 256)
        (calldataWord call 4) (calldataWord call 36))) ∧
    (∀ call, selector call = 0x095ea7b3 → canonical 68 [4] call →
      agrees caller gas call (approveObservation (oracleFrom caller) call)) ∧
    (∀ call, selector call = 0x23b872dd → canonical 100 [4, 36] call →
      agrees caller gas call (delegatedObservation (oracleFrom caller) call)) ∧
    (∀ call, selector call = 0x40c10f19 → canonical 68 [4] call →
      agrees caller gas call (mintObservation (oracleFrom caller) call)) ∧
    (∀ call, selector call = 0x9dc29fac → canonical 68 [4] call →
      agrees caller gas call (burnObservation (oracleFrom caller) call))

/-- A successful approved write supplies the exact initial allowance of the next call. -/
def ApprovalFeedsTransfer : Prop :=
  ∀ owner spender approve call,
    calldataWord approve 4 = (oracleFrom spender).caller.setWidth 256 →
    calldataWord call 4 = (oracleFrom owner).caller.setWidth 256 →
    (approveObservation (oracleFrom owner) approve).success = true →
    follows (approveObservation (oracleFrom owner) approve) call →
    (State.initial call).storage (allowanceSlot (oracleFrom spender)
      (calldataWord call 4) ((oracleFrom spender).caller.setWidth 256)) =
      calldataWord approve 36

def Statement : Prop :=
  runtime.data.toList.map UInt8.toNat = runtimeBytes ∧
    Single ∧ Delegated ∧ TokenEffects ∧ ApprovalFeedsTransfer

end Certified.ERC20Symbolic
