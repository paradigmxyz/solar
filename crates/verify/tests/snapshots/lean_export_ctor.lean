import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_export_ctor.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.Ctor

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_export_ctor.sol",
    sourceSha256 := "34fc91428b7825182cb3cbb165ec70270b6c4d4f9eebee8cabd97e1a893d0b36",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Counter`. -/
def Counter : Bundle where
  fuel := 0
  spec :=
  { name := "Counter",
    fns := [
    ],
    invariants := [
    (.bin .le (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.load (.slot 1) (.lit 0) 32 (.uint 256)))],
    ghosts := [],
    specs := [
    { name := "Counter.increment",
      selector := 0xd09de08a,
      params := [],
      rets := [],
      payable := false,
      requires := [
        (.bin .lt (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.load (.slot 1) (.lit 0) 32 (.uint 256)))],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.lit 1)))],
      succeedsIf := [] }],
    ctor := some { params := [(.uint 256)], requires := [], ensures := [
      (.bin .and (.bin .eq (.load (.slot 1) (.lit 0) 32 (.uint 256)) (.arg 0)) (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 0)))] } }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Counter_wf : Counter.WF = true := by decide +kernel

/-- The specs of `Bounded`. -/
def Bounded : Bundle where
  fuel := 0
  spec :=
  { name := "Bounded",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    ],
    ctor := some { params := [(.uint 256)], requires := [
      (.bin .gt (.arg 0) (.lit 0))], ensures := [
      (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.arg 0))] } }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Bounded_wf : Bounded.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.Ctor
