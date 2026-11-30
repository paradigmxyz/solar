import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/succeeds_value.sol`, exported by solar-verify 0.3.1 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.succeeds_value

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/succeeds_value.sol",
    sourceSha256 := "fab897801e4f2c32e8e11300df38567c1944f76297cdcc58463700180ee50191",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Value`. -/
def Value : Bundle where
  fuel := 0
  spec :=
  { name := "Value",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Value.spend",
      selector := 0x1dbf3bc7,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.entry (.slot 1) (.env .sender)) (.lit 0) 32 (.uint 256)) (.bin .sub (.old (.load (.entry (.slot 1) (.env .sender)) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [
        (.bin .and (.bin .eq (.env .value) (.lit 0)) (.bin .le (.arg 0) (.load (.entry (.slot 1) (.env .sender)) (.lit 0) 32 (.uint 256))))] },
    { name := "Value.allowance",
      selector := 0x3e5beab9,
      params := [.address],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.load (.entry (.entry (.slot 2) (.arg 0)) (.env .sender)) (.lit 0) 32 (.uint 256)))],
      succeedsIf := [
        (.bin .eq (.lit 0) (.env .value))] },
    { name := "Value.give",
      selector := 0x9e96a23a,
      params := [],
      rets := [],
      payable := true,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.env .value)))],
      succeedsIf := [
        (.bin .eq (.env .value) (.lit 0))] },
    { name := "Value.either",
      selector := 0xfc790384,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [
        (.bin .or (.bin .eq (.env .value) (.lit 0)) (.bin .eq (.arg 0) (.lit 0)))] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Value_wf : Value.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.succeeds_value
