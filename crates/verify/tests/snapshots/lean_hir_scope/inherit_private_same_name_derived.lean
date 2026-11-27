import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_hir_scope/inherit_private_same_name_derived.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.inherit_private_same_name_derived

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_hir_scope/inherit_private_same_name_derived.sol",
    sourceSha256 := "208e3f5d2f6c40426e77579b8fdf12a2ff55ac16e37892d00ac6758e00a4d924",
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
    ] }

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
    { name := "Derived.set",
      selector := 0x60fe47b1,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 1) (.lit 0) 32 (.uint 256)) (.arg 0))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Derived_wf : Derived.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.inherit_private_same_name_derived
