import WETHSymbolic.SourceModel
import WETHSymbolic.TreeBehavior

namespace Certified.WETHSymbolic.SourceProof

open SolarTV SolidCore.Refinement

def abiCallValue (sel : Nat) (args : List Nat) (value : Nat) (storage : List (Nat × Nat)) : Call :=
  ⟨Abi.calldata sel args, value, storage⟩

def receiveCall (value : Nat) (storage : List (Nat × Nat)) : Call :=
  ⟨(⟨#[]⟩ : ByteArray), value, storage⟩

def runs (caller gas sel : Nat) (args : List Nat) (value : Nat) (st : List (Nat × Nat))
    (obs : Observable) : Prop :=
  sourceResultValue caller value sel args st = some obs ∧
    agrees caller gas (abiCallValue sel args value st) obs

def runsReceive (caller gas value : Nat) (st : List (Nat × Nat)) (obs : Observable) : Prop :=
  sourceReceiveValue caller value st = some obs ∧
    agrees caller gas (receiveCall value st) obs

def Deposit : Prop :=
  ∀ caller value st gas, caller < 2^160 → caller ≠ selfAddress → value < 2^256 →
    gasBound ≤ gas →
    ∃ obs, runs caller gas 0xd0e30db0 [] value st obs

def Receive : Prop :=
  ∀ caller value st gas, caller < 2^160 → caller ≠ selfAddress → value < 2^256 →
    gasBound ≤ gas →
    ∃ obs, runsReceive caller gas value st obs

def Transfer : Prop :=
  ∀ caller dst amount st gas, caller < 2^160 → caller ≠ selfAddress → dst < 2^160 →
    amount < 2^256 → gasBound ≤ gas →
    ∃ obs, runs caller gas 0xa9059cbb [dst, amount] 0 st obs

def Statement : Prop :=
  runtime.data.toList.map UInt8.toNat = runtimeBytes ∧ Deposit ∧ Receive ∧ Transfer

end Certified.WETHSymbolic.SourceProof
