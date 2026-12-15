import WETHSymbolic.SourceStatement
import WETHSymbolic.Final
import WETHSymbolic.SourceChecks

namespace Certified.WETHSymbolic.SourceProof

open SolarTV SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

private theorem abiSelectorValue (sel : Nat) (hs : sel < 2^32) (args : List Nat)
    (hw : ∀ w ∈ args, w < 2^256) (value : Nat) (st : List (Nat × Nat)) :
    selector (abiCallValue sel args value st) = BitVec.ofNat 256 sel := by
  simpa [selector, abiCallValue, EvmRules.Evm.shr, Machine.calldataWord] using
    (callFacts sel hs args hw st).selector

private theorem depositCanonical (value : Nat) (hv : value < 2^256)
    (st : List (Nat × Nat)) :
    canonicalDeposit (abiCallValue 0xd0e30db0 [] value st) := by
  refine ⟨by simpa [abiCallValue] using hv, abiSelectorValue 0xd0e30db0 (by decide) [] (by simp)
    value st, ?_⟩
  have hsize := (callFacts 0xd0e30db0 (by decide) [] (by simp) st).size
  simp only [abiCallValue] at hsize ⊢
  rw [hsize]
  decide

private theorem receiveCanonical (value : Nat) (hv : value < 2^256)
    (st : List (Nat × Nat)) :
    canonicalReceive (receiveCall value st) := by
  exact ⟨by simpa [receiveCall] using hv, rfl⟩

theorem deposit : Deposit := by
  intro caller value st gas hc hn hv hg
  have hsrc := sourceResultValue_of_check caller value st hc hv depositRule deposit_check
  have hobs := evalDepositRule caller value hc hv st
    (abiCallValue 0xd0e30db0 [] value st) rfl rfl
  rw [show (⟨[], slotValue st, solHash, caller, value⟩ : Val) =
    valuationValue caller value [] st from rfl, hobs] at hsrc
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).1 _
    (depositCanonical value hv st)⟩

theorem receive : Receive := by
  intro caller value st gas hc hn hv hg
  have hsrc := sourceReceiveValue_of_check caller value st hc hv depositRule receive_check
  have hobs := evalDepositRule caller value hc hv st
    (receiveCall value st) rfl rfl
  rw [show (⟨[], slotValue st, solHash, caller, value⟩ : Val) =
    valuationValue caller value [] st from rfl, hobs] at hsrc
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2 _
    (receiveCanonical value hv st)⟩

theorem final : Statement :=
  ⟨rfl, deposit, receive⟩

#print axioms final

end Certified.WETHSymbolic.SourceProof
