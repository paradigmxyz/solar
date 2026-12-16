import WETHSymbolic.Source
import WETHSymbolic.Trees
import SolidCore.Refinement.KernelTable
import Verify.VC.KernelIdx

namespace Certified.WETHSymbolic.SourceProof

open SolidCore.Solidity SolidCore.Solidity.Source
open SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

-- GENERATED SELECTOR AND TOPIC TABLES

def contract? := TypeCheck.CheckedInput.contract Src.importedSourceUnit "WETH"

def sourceFuel : Nat := 256

def checkDepositRule (rule : Tree) : Bool :=
  (do
    let c ← contract?.toOption
    let fn ← c.core.findFunctionBySelector? 0xd0e30db0
    let tree ← eraseFnSymValue .callValue (envOf c.core) sourceFuel fn
    pure (fn.params.length == 0 && fn.returns.length == 0 && fn.payable &&
      Tree.agree tree rule)).getD false

def checkReceiveRule (rule : Tree) : Bool :=
  (do
    let c ← contract?.toOption
    let fn ← ABI.Contract.findReceive? c.core
    let tree ← eraseFnSymValue .callValue (envOf c.core) sourceFuel fn
    pure (fn.params.length == 0 && fn.returns.length == 0 && fn.payable &&
      Tree.agree tree rule)).getD false

def checkTransferRule (rule : Tree) : Bool :=
  (do
    let c ← contract?.toOption
    let fn ← c.core.findFunctionBySelector? 0xa9059cbb
    let tree ← eraseFnSymValue .callValue (envOf c.core) sourceFuel fn
    pure (fn.params.length == 2 && Tree.agree tree rule)).getD false

def sourceResultValue (caller value sel : Nat) (args : List Nat)
    (storage : List (Nat × Nat)) : Option SolarTV.Observable := do
  let c ← contract?.toOption
  Loop.runtimeRunFrom caller sourceFuel c
    { calldata := Abi.calldata sel args, callvalue := value, storage := storage }

def sourceReceiveValue (caller value : Nat) (storage : List (Nat × Nat)) :
    Option SolarTV.Observable := do
  let c ← contract?.toOption
  Loop.runtimeRunFrom caller sourceFuel c
    { calldata := (⟨#[]⟩ : ByteArray), callvalue := value, storage := storage }

theorem sourceResultValue_of_check (caller value : Nat)
    (storage : List (Nat × Nat)) (ha : caller < 2^160) (hv : value < 2^256)
    (rule : Tree) (h : checkDepositRule rule = true) :
    sourceResultValue caller value 0xd0e30db0 [] storage =
      some (rule.eval ⟨[], slotValue storage, solHash, caller, value⟩).obs := by
  unfold checkDepositRule at h
  unfold sourceResultValue
  cases hc : contract?.toOption with
  | none => simp [hc] at h
  | some c =>
    cases hf : c.core.findFunctionBySelector? 0xd0e30db0 with
    | none => simp [hc, hf] at h
    | some fn =>
      cases ht : eraseFnSymValue .callValue (envOf c.core) sourceFuel fn with
      | none => simp [hc, hf, ht] at h
      | some tree =>
        simp only [hc, hf, ht, bind, Option.bind, pure, Option.pure_def, Option.getD,
          Bool.and_eq_true, beq_iff_eq] at h
        obtain ⟨⟨⟨hlen, _⟩, hpay⟩, hagree⟩ := h
        simp only [hc, bind, Option.bind]
        have hacc : fn.acceptsValue value = true := by
          simp [FunctionDef.acceptsValue, hpay]
        rw [Loop.runtime_run_from_value caller ha value hv (by decide) hf ht [] (by simp [hlen])
          (by simp) hacc, Tree.eval_of_agree hagree]

theorem sourceReceiveValue_of_check (caller value : Nat) (storage : List (Nat × Nat))
    (ha : caller < 2^160) (hv : value < 2^256) (rule : Tree)
    (h : checkReceiveRule rule = true) :
    sourceReceiveValue caller value storage =
      some (rule.eval ⟨[], slotValue storage, solHash, caller, value⟩).obs := by
  unfold checkReceiveRule at h
  unfold sourceReceiveValue
  cases hc : contract?.toOption with
  | none => simp [hc] at h
  | some c =>
    cases hf : ABI.Contract.findReceive? c.core with
    | none => simp [hc, hf] at h
    | some fn =>
      cases ht : eraseFnSymValue .callValue (envOf c.core) sourceFuel fn with
      | none => simp [hc, hf, ht] at h
      | some tree =>
        simp only [hc, hf, ht, bind, Option.bind, pure, Option.pure_def, Option.getD,
          Bool.and_eq_true, beq_iff_eq] at h
        obtain ⟨⟨⟨hparams, _⟩, hpay⟩, hagree⟩ := h
        simp only [hc, bind, Option.bind]
        have hacc : fn.acceptsValue value = true := by
          simp [FunctionDef.acceptsValue, hpay]
        have hparams' : fn.params = [] := by
          cases hp : fn.params with
          | nil => rfl
          | cons _ _ => simp [hp] at hparams
        rw [Loop.runtime_run_from_receive_value caller ha value hv hf hparams' ht hacc,
          Tree.eval_of_agree hagree]

theorem sourceTransferValue_of_check (caller dst amount : Nat)
    (storage : List (Nat × Nat)) (ha : caller < 2^160)
    (hargs : ∀ w ∈ [dst, amount], w < 2^256)
    (rule : Tree) (h : checkTransferRule rule = true) :
    sourceResultValue caller 0 0xa9059cbb [dst, amount] storage =
      some (rule.eval ⟨[dst, amount], slotValue storage, solHash, caller, 0⟩).obs := by
  unfold checkTransferRule at h
  unfold sourceResultValue
  cases hc : contract?.toOption with
  | none => simp [hc] at h
  | some c =>
    cases hf : c.core.findFunctionBySelector? 0xa9059cbb with
    | none => simp [hc, hf] at h
    | some fn =>
      cases ht : eraseFnSymValue .callValue (envOf c.core) sourceFuel fn with
      | none => simp [hc, hf, ht] at h
      | some tree =>
        simp only [hc, hf, ht, bind, Option.bind, pure, Option.pure_def, Option.getD,
          Bool.and_eq_true, beq_iff_eq] at h
        simp only [hc, bind, Option.bind]
        rw [Loop.runtime_run_from caller ha (by decide) hf ht [dst, amount] h.1.symm hargs,
          Tree.eval_of_agree h.2]

end Certified.WETHSymbolic.SourceProof
