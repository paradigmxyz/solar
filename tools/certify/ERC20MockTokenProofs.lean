import ERC20Symbolic.Statement
import W1Proofs.Tactic

set_option Elab.async false
set_option maxRecDepth 100000

namespace Certified.ERC20Symbolic

open SolarTV SolarTV.Machine SolarTV.Milestone.W1 EvmRules

def observed (o : Oracle) (call : Call) : Option Observable :=
  (EVM.Program.run o program call 20).map (fun (h, s) => observe call s h)

set_option maxHeartbeats 2500000 in
theorem approve_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0x095ea7b3) (hv : call.callvalue = 0)
    (hsize : ¬ (BitVec.ofNat 256 call.calldata.size) < 68)
    (haddr : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4) :
    observed o call = some (approveObservation o call) := by
  unfold selector at hsel
  unfold observed approveObservation rejected approved allowanceSlot pairHash payload program
  sym_exec

set_option maxHeartbeats 2500000 in
theorem transfer_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0xa9059cbb) (hv : call.callvalue = 0)
    (hsize : ¬ (BitVec.ofNat 256 call.calldata.size) < 68)
    (haddr : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4) :
    observed o call = some (transferObservation o call (State.initial call).storage
      (o.caller.setWidth 256) (calldataWord call 4) (calldataWord call 36)) := by
  unfold selector at hsel
  unfold observed transferObservation balanceSlot rejected pairHash payload program
  sym_exec

set_option maxHeartbeats 2500000 in
theorem mint_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0x40c10f19) (hv : call.callvalue = 0)
    (hsize : ¬ (BitVec.ofNat 256 call.calldata.size) < 68)
    (haddr : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4) :
    observed o call = some (mintObservation o call) := by
  unfold selector at hsel
  unfold observed mintObservation balanceSlot rejected pairHash payload program
  unfold totalSupplySlot
  sym_exec

set_option maxHeartbeats 2500000 in
theorem burn_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0x9dc29fac) (hv : call.callvalue = 0)
    (hsize : ¬ (BitVec.ofNat 256 call.calldata.size) < 68)
    (haddr : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4) :
    observed o call = some (burnObservation o call) := by
  unfold selector at hsel
  unfold observed burnObservation balanceSlot rejected pairHash payload program
  unfold totalSupplySlot
  sym_exec

set_option maxHeartbeats 15000000 in
theorem delegated_behavior (o : Oracle) (call : Call)
    (hsel : selector call = 0x23b872dd) (hv : call.callvalue = 0)
    (hsize : ¬ (BitVec.ofNat 256 call.calldata.size) < 100)
    (hfrom : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 4)
    (hto : ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      calldataWord call 36) :
    observed o call = some (delegatedObservation o call) := by
  have hMax (x : EvmRules.Word) : (Evm.not x = 0) =
      (x = 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff) := by
    apply propext
    constructor
    · intro h
      have hh := congrArg Evm.not h
      have maxWord : Evm.not 0 =
          0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff := by decide +kernel
      rw [maxWord] at hh
      simpa only [Evm.not, BitVec.not_not] using hh
    · rintro rfl
      rfl
  unfold selector at hsel
  unfold observed delegatedObservation transferObservation balanceSlot rejected
    allowanceSlot pairHash payload program
  sym_exec

end Certified.ERC20Symbolic
