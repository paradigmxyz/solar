import ERC20Symbolic.Source
import ERC20Symbolic.TokenTrees
import SolidCore.Refinement.KernelTable
import Verify.VC.KernelIdx

namespace Certified.ERC20Symbolic.SourceProof

open SolidCore.Solidity SolidCore.Solidity.Source
open SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

-- GENERATED SELECTOR AND TOPIC TABLES
def contract? := TypeCheck.CheckedInput.contract Src.importedSourceUnit "ERC20Mock"

def sourceFuel : Nat := 256

def checkRule (sel : Nat) (n : Nat) (rule : Tree) : Bool :=
  (do
    let c ← contract?.toOption
    let fn ← c.core.findFunctionBySelector? sel
    let tree ← eraseFnSymValue .callValue (envOf c.core) sourceFuel fn
    pure (fn.params.length == n && Tree.agree tree rule)).getD false

def sourceResult (caller sel : Nat) (args : List Nat) (storage : List (Nat × Nat)) :
    Option SolarTV.Observable := do
  let c ← contract?.toOption
  Loop.runtimeRunFrom caller sourceFuel c
    { calldata := Abi.calldata sel args, callvalue := 0, storage := storage }

theorem sourceResult_of_check (caller sel : Nat) (args : List Nat) (storage : List (Nat × Nat))
    (ha : caller < 2^160) (hsel : sel < 2^32) (hargs : ∀ w ∈ args, w < 2^256)
    (rule : Tree) (h : checkRule sel args.length rule = true) :
    sourceResult caller sel args storage =
      some (rule.eval ⟨args, SolarTV.slotValue storage, solHash, caller, 0⟩).obs := by
  unfold checkRule at h
  unfold sourceResult
  cases hc : contract?.toOption with
  | none => simp [hc] at h
  | some c =>
    cases hf : c.core.findFunctionBySelector? sel with
    | none => simp [hc, hf] at h
    | some fn =>
      cases ht : eraseFnSymValue .callValue (envOf c.core) sourceFuel fn with
      | none => simp [hc, hf, ht] at h
      | some tree =>
        simp only [hc, hf, ht, bind, Option.bind, pure, Option.pure_def, Option.getD,
          Bool.and_eq_true, beq_iff_eq] at h
        simp only [hc, bind, Option.bind]
        rw [Loop.runtime_run_from caller ha hsel hf ht args h.1.symm hargs,
          Tree.eval_of_agree h.2]

end Certified.ERC20Symbolic.SourceProof
