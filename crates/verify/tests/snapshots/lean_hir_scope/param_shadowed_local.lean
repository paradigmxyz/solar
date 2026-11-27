import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_hir_scope/param_shadowed_local.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.param_shadowed_local

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_hir_scope/param_shadowed_local.sol",
    sourceSha256 := "441d291887f858a9d9d984aba1782f797f4ffa1e8d4f205e29f80038d58bccbc",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 0
  spec :=
  { name := "C",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "C.f",
      selector := 0xb3de648b,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.arg 0) (.lit 1)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.param_shadowed_local
