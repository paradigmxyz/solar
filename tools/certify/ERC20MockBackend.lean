import ERC20Symbolic.Statement
import ERC20Symbolic.Context
import ERC20Symbolic.TokenProofs

set_option Elab.async false

namespace SolarTV.Export.ERC20Symbolic.ERC20Mock.CtxGas

open SolarTV SolarTV.Machine SolarTV.Milestone.W1

def blockFuel : Nat := 20

set_option maxHeartbeats 12000000 in
set_option maxRecDepth 100000 in
theorem guard_run (o : Oracle) (call : Call) (h : Certified.ERC20Symbolic.supported call) :
    EVM.Program.run o (SolidCore.Refinement.Solar.AssembleCtx.norm prog) call blockFuel =
      EVM.Program.run o
        (SolidCore.Refinement.Solar.AssembleCtxGas.guard F (SolidCore.Refinement.Solar.AssembleCtx.norm prog))
        call blockFuel := by
  rw [guarded_eq, SolidCore.Refinement.Solar.AssembleCtx.run_norm]
  unfold blockFuel
  rcases h with hsel | hsel | hsel | hsel | hsel <;>
    unfold Certified.ERC20Symbolic.selector at hsel <;> sym_exec

set_option maxHeartbeats 12000000 in
set_option maxRecDepth 100000 in
theorem guard_ends (o : Oracle) (call : Call) (h : Certified.ERC20Symbolic.supported call) :
    (EVM.Program.run o
      (SolidCore.Refinement.Solar.AssembleCtxGas.guard F (SolidCore.Refinement.Solar.AssembleCtx.norm prog))
      call blockFuel).isSome = true := by
  rw [guarded_eq]
  unfold blockFuel
  rcases h with hsel | hsel | hsel | hsel | hsel <;>
    unfold Certified.ERC20Symbolic.selector at hsel <;> sym_exec

end SolarTV.Export.ERC20Symbolic.ERC20Mock.CtxGas

namespace Certified.ERC20Symbolic

open SolarTV SolarTV.Machine SolarTV.Milestone.W1 EvmRules
open SolidCore.Refinement SolidCore.Refinement.Shapes SolidCore.Refinement.Solar
open SolarTV.Export.ERC20Symbolic.ERC20Mock.CtxGas

theorem bound_eq : AssembleLoop.gasBoundL cx.base blockFuel = gasBound := by decide +kernel

theorem single : Single := by
  intro caller ha hn gas hg call hc
  rw [← bound_eq] at hg
  obtain ⟨obs, hq, hb⟩ := gasEdge_ofXL check_ok rfl guard_ends guard_run
    caller ha hn (oracleFrom caller) (oracleFrom_ok ha) call hc gas hg
  exact ⟨obs, (AssembleCtx.sem_norm _ _ _).symm.trans hq, hb⟩

theorem delegated : Delegated := by
  intro owner spender ho hno hs hns ag tg hag htg approve happrove
  obtain ⟨approved, h₁⟩ := single owner ho hno ag hag approve (Or.inr (Or.inl happrove))
  refine ⟨approved, h₁, ?_⟩
  intro call hcall _
  exact single spender hs hns tg htg call (Or.inr (Or.inr (Or.inl hcall)))

set_option maxRecDepth 100000

theorem lift_observation {caller gas : Nat} {call : Call} {obs : Observable}
    (ha : caller < 2 ^ 160) (hn : caller ≠ selfAddress) (hg : gasBound ≤ gas)
    (inScope : supported call) (ran : observed (oracleFrom caller) call = some obs) :
    agrees caller gas call obs := by
  obtain ⟨out, hr, hx⟩ := single caller ha hn gas hg call inScope
  unfold observed at ran
  cases h : EVM.Program.run (oracleFrom caller) program call 20 with
  | none => simp [h] at ran
  | some r =>
    rw [h] at ran
    have same := evmir_run_of_iterate h
    rw [same] at hr
    have first := Option.some.inj ran
    have second := Option.some.inj hr
    cases first
    cases second
    exact ⟨same, hx⟩

theorem tokenEffects : TokenEffects := by
  intro caller ha hn gas hg
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · intro call hsel hv
    exact lift_observation ha hn hg (Or.inl hsel)
      (transfer_behavior _ call hsel hv.1 hv.2.1 (hv.2.2 4 (by simp)))
  · intro call hsel hv
    exact lift_observation ha hn hg (Or.inr (Or.inl hsel))
      (approve_behavior _ call hsel hv.1 hv.2.1 (hv.2.2 4 (by simp)))
  · intro call hsel hv
    exact lift_observation ha hn hg (Or.inr (Or.inr (Or.inl hsel)))
      (delegated_behavior _ call hsel hv.1 hv.2.1
        (hv.2.2 4 (by simp)) (hv.2.2 36 (by simp)))
  · intro call hsel hv
    exact lift_observation ha hn hg (Or.inr (Or.inr (Or.inr (Or.inl hsel))))
      (mint_behavior _ call hsel hv.1 hv.2.1 (hv.2.2 4 (by simp)))
  · intro call hsel hv
    exact lift_observation ha hn hg (Or.inr (Or.inr (Or.inr (Or.inr hsel))))
      (burn_behavior _ call hsel hv.1 hv.2.1 (hv.2.2 4 (by simp)))

theorem approvalFeedsTransfer : ApprovalFeedsTransfer := by
  intro owner spender approve call hspender howner success hnext
  have hr : approveObservation (oracleFrom owner) approve = approved (oracleFrom owner) approve := by
    unfold approveObservation at success ⊢
    split
    · simp_all [rejected]
    · split
      · simp_all [rejected]
      · rfl
  let key := allowanceSlot (oracleFrom owner) ((oracleFrom owner).caller.setWidth 256)
    (calldataWord approve 4)
  have hkey : allowanceSlot (oracleFrom spender) (calldataWord call 4)
      ((oracleFrom spender).caller.setWidth 256) = key := by
    unfold key
    rw [howner, hspender]
    rfl
  have hn := hnext key.toNat
  rw [hr] at hn
  change slotValue call.storage key.toNat =
    (update (State.initial approve).storage key (calldataWord approve 36)
      (BitVec.ofNat 256 key.toNat)).toNat at hn
  have word_eq : BitVec.ofNat 256 key.toNat = key := by
    rw [BitVec.ofNat_toNat, BitVec.setWidth_eq]
  rw [word_eq, update, if_pos rfl] at hn
  rw [hkey]
  change BitVec.ofNat 256 (slotValue call.storage key.toNat) = calldataWord approve 36
  rw [hn, BitVec.ofNat_toNat, BitVec.setWidth_eq]

set_option maxRecDepth 100000 in
theorem final : Statement := ⟨rfl, single, delegated, tokenEffects, approvalFeedsTransfer⟩

#print axioms final

end Certified.ERC20Symbolic
