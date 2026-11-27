import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_hir_scope/inherit_state_shadows_enum.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.inherit_state_shadows_enum

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_hir_scope/inherit_state_shadows_enum.sol",
    sourceSha256 := "423453a8ba0c99a9904fedeaada1fddf4c0c0f8007be2196a8ac29c827e80f12",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Base`. -/
def Base : Bundle where
  fuel := 0
  spec :=
  { name := "Base",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Base.f",
      selector := 0x26121ff0,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 1 (.uint 8)) (.lit 1))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Base_wf : Base.WF = true := by decide +kernel

/-- The specs of `Derived`. -/
def Derived : Bundle where
  fuel := 0
  spec :=
  { name := "Derived",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Derived.f",
      selector := 0x26121ff0,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 1 (.uint 8)) (.lit 1))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Derived_wf : Derived.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.inherit_state_shadows_enum
