import WETHSymbolic.Statement
import WETHSymbolic.Context
import WETHSymbolic.TokenProofs

set_option Elab.async false

namespace SolarTV.Export.WETHSymbolic.WETH.CtxGas

open SolarTV SolarTV.Machine SolarTV.Milestone.W1

def blockFuel : Nat := 20

set_option maxHeartbeats 12000000 in
set_option maxRecDepth 100000 in
theorem guard_run (o : Oracle) (call : Call) (h : Certified.WETHSymbolic.supported call) :
    EVM.Program.run o (SolidCore.Refinement.Solar.AssembleCtx.norm prog) call blockFuel =
      EVM.Program.run o
        (SolidCore.Refinement.Solar.AssembleCtxGas.guard F (SolidCore.Refinement.Solar.AssembleCtx.norm prog))
        call blockFuel := by
  rw [guarded_eq, SolidCore.Refinement.Solar.AssembleCtx.run_norm]
  unfold blockFuel
  rcases h with hsize | ⟨hsel, hsize⟩ | ⟨hv, hsel, hsize, haddr⟩
  · have hbit : BitVec.ofNat 256 call.calldata.size = 0 := by simp [hsize]
    simp only [hbit] at * <;> sym_exec
  · unfold Certified.WETHSymbolic.selector Certified.WETHSymbolic.depositSelector at hsel
    sym_exec
  · unfold Certified.WETHSymbolic.selector Certified.WETHSymbolic.transferSelector at hsel
    sym_exec

set_option maxHeartbeats 12000000 in
set_option maxRecDepth 100000 in
theorem guard_ends (o : Oracle) (call : Call) (h : Certified.WETHSymbolic.supported call) :
    (EVM.Program.run o
      (SolidCore.Refinement.Solar.AssembleCtxGas.guard F (SolidCore.Refinement.Solar.AssembleCtx.norm prog))
      call blockFuel).isSome = true := by
  rw [guarded_eq]
  unfold blockFuel
  rcases h with hsize | ⟨hsel, hsize⟩ | ⟨hv, hsel, hsize, haddr⟩
  · have hbit : BitVec.ofNat 256 call.calldata.size = 0 := by simp [hsize]
    simp only [hbit] at * <;> sym_exec
  · unfold Certified.WETHSymbolic.selector Certified.WETHSymbolic.depositSelector at hsel
    sym_exec
  · unfold Certified.WETHSymbolic.selector Certified.WETHSymbolic.transferSelector at hsel
    sym_exec

end SolarTV.Export.WETHSymbolic.WETH.CtxGas

namespace Certified.WETHSymbolic

open SolarTV SolarTV.Machine SolarTV.Milestone.W1 EvmRules
open SolidCore.Refinement SolidCore.Refinement.Shapes SolidCore.Refinement.Solar
open SolarTV.Export.WETHSymbolic.WETH.CtxGas

theorem bound_eq : AssembleLoop.gasBoundL cx.base blockFuel = gasBound := by decide +kernel

theorem single : Single := by
  intro caller ha hn gas hg call hc
  rw [← bound_eq] at hg
  obtain ⟨obs, hq, hb⟩ := gasEdge_ofXL check_ok rfl guard_ends guard_run
    caller ha hn (oracleFrom caller) (oracleFrom_ok ha) call hc gas hg
  exact ⟨obs, (AssembleCtx.sem_norm _ _ _).symm.trans hq, hb⟩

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
  refine ⟨?_, ?_, ?_⟩
  · intro call hv
    have hsupp : supported call := Or.inr (Or.inl ⟨hv.2.1, hv.2.2⟩)
    exact lift_observation ha hn hg hsupp
      (deposit_behavior _ call hv.2.1 hv.2.2)
  · intro call hv
    have hsupp : supported call := Or.inl hv.2
    exact lift_observation ha hn hg hsupp
      (receive_behavior (oracleFrom caller) call hv.2)
  · intro call hv
    have hsupp : supported call := Or.inr (Or.inr hv)
    exact lift_observation ha hn hg hsupp
      (transfer_behavior (oracleFrom caller) call hv.2.1 hv.1 hv.2.2.1 hv.2.2.2)

set_option maxRecDepth 100000 in
theorem final : Statement := ⟨rfl, single, tokenEffects⟩

#print axioms final

end Certified.WETHSymbolic
