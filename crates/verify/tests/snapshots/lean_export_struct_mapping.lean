import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_export_struct_mapping.sol`, exported by solar-verify 0.3.1 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.StructMapping

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_export_struct_mapping.sol",
    sourceSha256 := "496f6f04134ff6eee6f6b7278bd5a90ca7c992a40247aa26e7caa9e9ac0d886c",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Ledger`. -/
def Ledger : Bundle where
  fuel := 0
  spec :=
  { name := "Ledger",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Ledger.owe",
      selector := 0x2cc4e8de,
      params := [.address, (.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.entry (.offset (.slot 2) (.lit 1)) (.arg 0)) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.entry (.offset (.slot 2) (.lit 1)) (.arg 0)) (.lit 0) 32 (.uint 256))) (.arg 1))),
        (.bin .eq (.load (.entry (.slot 0) (.arg 0)) (.lit 0) 32 (.uint 256)) (.old (.load (.entry (.slot 0) (.arg 0)) (.lit 0) 32 (.uint 256)))),
        (.bin .eq (.load (.entry (.entry (.slot 1) (.arg 0)) (.env .sender)) (.lit 0) 32 (.uint 256)) (.old (.load (.entry (.entry (.slot 1) (.arg 0)) (.env .sender)) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "Ledger.pay",
      selector := 0xc4076876,
      params := [.address, (.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.entry (.slot 0) (.arg 0)) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.entry (.slot 0) (.arg 0)) (.lit 0) 32 (.uint 256))) (.arg 1)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Ledger_wf : Ledger.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.StructMapping
