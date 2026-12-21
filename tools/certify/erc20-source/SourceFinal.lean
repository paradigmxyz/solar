import ERC20Symbolic.SourceStatement
import ERC20Symbolic.Final
import ERC20Symbolic.SourceChecks

namespace Certified.ERC20Symbolic.SourceProof

open SolarTV SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

theorem transfer : Transfer := by
  intro caller dst amount st gas hc hn hd hm hg
  have hw : ∀ w ∈ [dst, amount], w < 2^256 := by simp; omega
  have hsrc := sourceResult_of_check caller 0xa9059cbb [dst, amount] st hc (by decide)
    hw transferRule transfer_check
  rw [show (⟨[dst, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuation caller [dst, amount] st from rfl,
    evalTransferRule caller dst amount hc hd hm st] at hsrc
  have hcan := abiCanonical 0xa9059cbb (by decide) [dst, amount] hw st [0] (by
    intro i hi
    simp only [List.mem_singleton] at hi
    subst i
    exact ⟨by simp, by decide, hd⟩)
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).1 _
    (abiSelector _ (by decide) _ hw _) hcan⟩

theorem approve : Approve := by
  intro caller spender amount st gas hc hn hs hm hg
  have hw : ∀ w ∈ [spender, amount], w < 2^256 := by simp; omega
  have hsrc := sourceResult_of_check caller 0x095ea7b3 [spender, amount] st hc (by decide)
    hw approveRule approve_check
  rw [show (⟨[spender, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuation caller [spender, amount] st from rfl,
    evalApproveRule caller spender amount hc hs hm st] at hsrc
  have hcan := abiCanonical 0x095ea7b3 (by decide) [spender, amount] hw st [0] (by
    intro i hi
    simp only [List.mem_singleton] at hi
    subst i
    exact ⟨by simp, by decide, hs⟩)
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.1 _
    (abiSelector _ (by decide) _ hw _) hcan⟩

theorem transferFrom : TransferFrom := by
  intro caller owner dst amount st gas hc hn ho hd hm hg
  have hw : ∀ w ∈ [owner, dst, amount], w < 2^256 := by simp; omega
  have hsrc := sourceResult_of_check caller 0x23b872dd [owner, dst, amount] st hc (by decide)
    hw delegatedRule delegated_check
  rw [show (⟨[owner, dst, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuation caller [owner, dst, amount] st from rfl,
    evalDelegatedRule caller owner dst amount hc ho hd hm st] at hsrc
  have hcan := abiCanonical 0x23b872dd (by decide) [owner, dst, amount] hw st [0, 1] (by
    intro i hi
    simp only [List.mem_cons, List.not_mem_nil, or_false] at hi
    rcases hi with rfl | rfl
    · exact ⟨by simp, by decide, ho⟩
    · exact ⟨by simp, by decide, hd⟩)
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.2.1 _
    (abiSelector _ (by decide) _ hw _) hcan⟩

theorem mint : Mint := by
  intro caller account amount st gas hc hn ha hm hg
  have hw : ∀ w ∈ [account, amount], w < 2^256 := by simp; omega
  have hsrc := sourceResult_of_check caller 0x40c10f19 [account, amount] st hc (by decide)
    hw mintRule mint_check
  rw [show (⟨[account, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuation caller [account, amount] st from rfl,
    evalMintRule caller account amount hc ha hm st] at hsrc
  have hcan := abiCanonical 0x40c10f19 (by decide) [account, amount] hw st [0] (by
    intro i hi
    simp only [List.mem_singleton] at hi
    subst i
    exact ⟨by simp, by decide, ha⟩)
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.2.2.1 _
    (abiSelector _ (by decide) _ hw _) hcan⟩

theorem burn : Burn := by
  intro caller account amount st gas hc hn ha hm hg
  have hw : ∀ w ∈ [account, amount], w < 2^256 := by simp; omega
  have hsrc := sourceResult_of_check caller 0x9dc29fac [account, amount] st hc (by decide)
    hw burnRule burn_check
  rw [show (⟨[account, amount], slotValue st, solHash, caller, 0⟩ : Val) =
    valuation caller [account, amount] st from rfl,
    evalBurnRule caller account amount hc ha hm st] at hsrc
  have hcan := abiCanonical 0x9dc29fac (by decide) [account, amount] hw st [0] (by
    intro i hi
    simp only [List.mem_singleton] at hi
    subst i
    exact ⟨by simp, by decide, ha⟩)
  exact ⟨_, hsrc, (tokenEffects caller hc hn gas hg).2.2.2.2 _
    (abiSelector _ (by decide) _ hw _) hcan⟩

theorem approveThenTransferFrom : ApproveThenTransferFrom := by
  intro owner spender dst limit amount st ag tg ho hno hs hns hd hl hm hag htg
  obtain ⟨obs, hApprove⟩ := approve owner spender limit st ag ho hno hs hl hag
  refine ⟨obs, hApprove, ?_⟩
  intro next _
  exact transferFrom spender owner dst amount next tg hs hns ho hd hm htg

theorem final : Statement :=
  ⟨rfl, transfer, approve, transferFrom, mint, burn, approveThenTransferFrom,
    approvalFeedsTransfer⟩

#print axioms final

end Certified.ERC20Symbolic.SourceProof
