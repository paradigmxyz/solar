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

private theorem transferCanonical (dst amount : Nat) (hd : dst < 2^160)
    (hm : amount < 2^256) (st : List (Nat × Nat)) :
    canonicalTransfer (abiCallValue 0xa9059cbb [dst, amount] 0 st) := by
  have hw : ∀ w ∈ [dst, amount], w < 2^256 := by simp; omega
  have hfacts := callFacts 0xa9059cbb (by decide) [dst, amount] hw st
  refine ⟨rfl, abiSelectorValue 0xa9059cbb (by decide) [dst, amount] hw 0 st, ?_, ?_⟩
  · have hsz : (abiCallValue 0xa9059cbb [dst, amount] 0 st).calldata.size = 68 := by
      simpa [abiCallValue, List.length_cons, List.length_nil] using hfacts.size
    change ¬ BitVec.ofNat 256 (abiCallValue 0xa9059cbb [dst, amount] 0 st).calldata.size < 68
    rw [hsz]
    decide
  · have harg := hfacts.args 0 (by simp) (by decide : (4 : Nat) < 2 ^ 256)
    have hval : (WExpr.arg 0).eval ⟨[dst, amount], slotValue st, solHash, callerWord, 0⟩ = dst := by
      have hd256 : dst < Generic.wordSize := by unfold Generic.wordSize; omega
      show ([dst, amount].getD 0 0) % Generic.wordSize = dst
      rw [show [dst, amount].getD 0 0 = dst by rfl, Nat.mod_eq_of_lt hd256]
    have harg' : (Machine.calldataWord (abiCallValue 0xa9059cbb [dst, amount] 0 st) 4).toNat = dst := by
      exact harg.trans (by simpa [abiCallValue] using hval)
    change ¬ (1461501637330902918203684832716283019655932542975 : EvmRules.Word) <
      Machine.calldataWord (abiCallValue 0xa9059cbb [dst, amount] 0 st) 4
    rw [BitVec.lt_def, harg']
    have hmax : (1461501637330902918203684832716283019655932542975 : EvmRules.Word).toNat =
        2^160 - 1 := by decide
    rw [hmax]
    omega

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
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.1 _
    (receiveCanonical value hv st)⟩

theorem transfer : Transfer := by
  intro caller dst amount st gas hc hn hd hm hg
  have hw : ∀ w ∈ [dst, amount], w < 2^256 := by simp; omega
  have hsrc := sourceTransferValue_of_check caller dst amount st hc hw transferRule transfer_check
  rw [show (⟨[dst, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuationValue caller 0 [dst, amount] st from rfl,
    evalTransferRule caller dst amount hc hd hm st] at hsrc
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.2 _
    (transferCanonical dst amount hd hm st)⟩

theorem final : Statement :=
  ⟨rfl, deposit, receive, transfer⟩

#print axioms final

end Certified.WETHSymbolic.SourceProof
