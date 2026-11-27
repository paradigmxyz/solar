import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_hir_scope/private_same_name_spec_fn.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.private_same_name_spec_fn

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_hir_scope/private_same_name_spec_fn.sol",
    sourceSha256 := "a1a7ce6b40eaa1a88086dc0313c11700639498f608070658bc36a00c274f042f",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Base`. -/
def Base : Bundle where
  fuel := 1
  spec :=
  { name := "Base",
    fns := [
    { name := "current",
      params := [],
      ret := (.uint 256),
      body := .load (.slot 0) (.lit 0) 32 (.uint 256),
      isOpaque := false }],
    invariants := [
    (.bin .le (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 100))],
    ghosts := [],
    specs := [
    { name := "Base.setBase",
      selector := 0x38e80f68,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [
        (.bin .le (.arg 0) (.lit 100))],
      ensures := [
        (.bin .eq (.call "current" []) (.arg 0))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Base_wf : Base.WF = true := by decide +kernel

/-- The specs of `Derived`. -/
def Derived : Bundle where
  fuel := 1
  spec :=
  { name := "Derived",
    fns := [
    { name := "current",
      params := [],
      ret := (.uint 256),
      body := .load (.slot 0) (.lit 0) 32 (.uint 256),
      isOpaque := false }],
    invariants := [
    (.bin .le (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 100))],
    ghosts := [],
    specs := [
    { name := "Derived.setBase",
      selector := 0x38e80f68,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [
        (.bin .le (.arg 0) (.lit 100))],
      ensures := [
        (.bin .eq (.call "current" []) (.arg 0))],
      succeedsIf := [] },
    { name := "Derived.set",
      selector := 0x60fe47b1,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 1) (.lit 0) 32 (.uint 256)) (.bin .add (.arg 0) (.lit 1)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Derived_wf : Derived.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.private_same_name_spec_fn
