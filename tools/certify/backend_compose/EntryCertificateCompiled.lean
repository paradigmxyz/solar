import EntryMatch
import entry_f4f02513.Final
import SolidCore.Refinement.Generic.Value
import Verify.ShapeGeneric

/-!
# Entry: from the checked source to the exact runtime bytecode, through the backend proof

The certification driver's published theorem (`Certified.entry_f4f02513.Final.final`, the compiled
tier: no NatSpec) gives the source's result on every valid call; its generic source check
(`Lowering.check_stage0`, `checkValue_stage0`) is the stage from the source into the first lowered
MIR the driver exported (`stage0`); `stage_match` proves that `stage0` and the backend's first
lowered MIR (`stage`, from the solar-tv capture of the same compile) give the same result on every
call; and the backend's `full_composition` gives EthLib's Cancun frame on the exact runtime bytes
from that result, at every gas.
-/

namespace EntryCertificate
open BackendAdapter
open SolarTVBackend.Execution (Journal)
open SolarTVBackend.EVM.State (Stop)
open SolarTVBackend.EVM.State.BudgetedPath
open SolarTVBackend.EVM.State.SymbolicEntry
open EthLib.Base EthLib.Execution.State EthLib.Execution.Evm
set_option autoImplicit false

/-- The oracle the driver's source stage is stated under (any oracle suits the backend). -/
abbrev oracle := SolidCore.Refinement.Shapes.oracle
/-- A journal for the backend's MIR view; `Entry` neither reads nor writes it. -/
def journal0 : Journal := { accounts := [], original := [], warmAddresses := [], warmSlots := [] }

set_option maxRecDepth 100000 in
/-- The backend's runtime bytes are the bytes the driver's statement binds. -/
theorem runtime_bytes :
    runtime.data.toList.map (·.toNat) = Certified.entry_f4f02513.Final.runtimeBytes :=
  @of_decide_eq_true _ (instDecidableEqList _ _) (by decide +kernel)

/-- Two MIR results with the same view are observed alike. -/
theorem observe_of_view (call : SolarTV.Call) {r r' : SolarTV.Machine.Halt × SolarTV.Machine.State}
    (h : mirStateView r = mirStateView r') :
    SolarTV.Machine.observe call r.2 r.1 = SolarTV.Machine.observe call r'.2 r'.1 := by
  rcases r with ⟨a, s⟩
  rcases r' with ⟨b, t⟩
  simp only [mirStateView, Prod.mk.injEq] at h
  obtain ⟨hc, hs, -, hw⟩ := h
  have hl : SolarTV.Machine.logs s = SolarTV.Machine.logs t := by
    first | (unfold SolarTV.Machine.logs; rw [hw]) | simp [SolarTV.Machine.logs, hw]
  have ho : SolarTV.Machine.storageOf s = SolarTV.Machine.storageOf t := by
    first | (unfold SolarTV.Machine.storageOf; rw [hs]) | (funext slot; simp [SolarTV.Machine.storageOf, hs])
  cases a <;> cases b <;> simp_all [completion, SolarTV.Machine.observe]

/-- The backend's completion of a MIR result and its observable agree on status and data. -/
theorem completion_observe (call : SolarTV.Call) (r : SolarTV.Machine.Halt × SolarTV.Machine.State) :
    ((completion r.1).1 = .success ↔ (SolarTV.Machine.observe call r.2 r.1).success = true) ∧
      (completion r.1).2.map BitVec.toNat = (SolarTV.Machine.observe call r.2 r.1).output := by
  rcases r with ⟨h, s⟩
  cases h <;> simp [completion, SolarTV.Machine.observe]

/-- **Source to bytecode for `Entry`, through the backend proof.** For every message whose code is
the exact runtime bytes and every call the driver's statement covers (`echo(bool,uint256)` with clean
arguments, any value, any storage), SolidCore's checked `Entry` has a result `obs`, and at every gas
EthLib's Cancun frame ends with an observation `o`: below the path's gas threshold out of gas; from
it on with the source's status and output, and exactly the path's charge deducted. -/
theorem source_to_bytecode
    (msg : Message .dencun) (codeBound : msg.code = runtime)
    (state : TransactionState) (substate : Substate) (storage : List (Nat × Nat))
    (limit gas : Nat) (children : MessageRunner .dencun Nat limit) (fits : gas ≤ limit)
    (valid : SolidCore.Refinement.Shapes.genericValid Certified.entry_f4f02513.Lowering.fns
      Certified.entry_f4f02513.Lowering.storageLit (callOf msg storage)) :
    ∃ c obs, Certified.entry_f4f02513.Lowering.contract? = .ok c ∧
      (SolidCore.Refinement.solidCore Certified.entry_f4f02513.Lowering.fuel).run c
        (callOf msg storage) = some obs ∧
      ∃ o : Observation,
        ((run limit children (startFrame msg state substate gas) fits).map observe).toOption = some o ∧
        (gas < required (fees (environment msg)) → o = ⟨.outOfGas, [], 0⟩) ∧
        (¬ gas < required (fees (environment msg)) →
          (o.stop = .success ↔ obs.success = true) ∧ o.output.map BitVec.toNat = obs.output ∧
            o.gas = gas - charged (fees (environment msg))) := by
  -- The driver's published theorem: the source ends on every valid call.
  obtain ⟨-, c, hc, hcomp⟩ := Certified.entry_f4f02513.Final.final
  obtain ⟨obs, hrun, -⟩ := hcomp.terminates _ valid
  -- The driver's generic source stage into its first lowered MIR.
  obtain ⟨hcore, d, hd⟩ := Certified.entry_f4f02513.Lowering.deployed_of hc
  have hchk := Certified.entry_f4f02513.Lowering.check_stage0
  have hval := Certified.entry_f4f02513.Lowering.checkValue_stage0
  rw [← hcore] at hchk hval
  have hstage := SolidCore.Refinement.Generic.stageAtValueWith oracle hd
    SolidCore.Refinement.Shapes.oracle_sourceEnvOk.ask hchk hval
  have h0 := hstage _ valid obs hrun
  -- The driver's first lowered MIR has the backend's result.
  obtain ⟨r0, hr0, hobs0⟩ := Option.map_eq_some_iff.mp h0
  have hmatch := stage_match msg oracle storage journal0
  rw [hr0, Option.map_some] at hmatch
  obtain ⟨r, hr, hview⟩ := Option.map_eq_some_iff.mp hmatch.symm
  have hobs : SolarTV.Machine.observe (callOf msg storage) r.2 r.1 = obs :=
    (observe_of_view _ hview).trans hobs0
  -- The backend: EthLib's frame on the exact bytes against that MIR result.
  have hfull := full_composition msg codeBound state substate oracle storage journal0 limit gas
    children fits
  have hsrc : sourceResult msg oracle storage = some r := hr
  rw [meterSource, hsrc, Option.map_some] at hfull
  refine ⟨c, obs, hc, hrun, _, hfull, fun h => by simp [h], fun h => ?_⟩
  obtain ⟨hs, ho⟩ := completion_observe (callOf msg storage) r
  rw [hobs] at hs ho
  simp only [h, ite_false]
  exact ⟨hs, ho, by first | rfl | trivial⟩

#print axioms runtime_bytes
#print axioms source_to_bytecode

end EntryCertificate
