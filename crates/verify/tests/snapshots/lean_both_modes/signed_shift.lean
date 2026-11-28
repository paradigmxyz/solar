import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/signed_shift.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.signed_shift

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/signed_shift.sol",
    sourceSha256 := "600a6e254c12afc0b31183990602cc0d4375441d83361b8c3668f88013b3a2ae",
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
    { name := "C.negative_literal",
      selector := 0xedcf2e96,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.bin .mul (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.un .neg (.lit 1)) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)) (.lit 2)) (.un .neg (.lit 2)))],
      succeedsIf := [] },
    { name := "C.signed_param",
      selector := 0x7d620b99,
      params := [(.int 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .implies (.bin .lt (.arg 0) (.lit 0)) (.bin .lt (.bin .mul (.arg 0) (.lit 2)) (.lit 0)))],
      succeedsIf := [] },
    { name := "C.unsigned_param",
      selector := 0x53451ea6,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .and (.bin .eq (.shl (.arg 0) 1) (.shl (.arg 0) 1)) (.bin .le (.shr (.arg 0) 3) (.arg 0)))],
      succeedsIf := [] },
    { name := "C.wide_amount",
      selector := 0x7d0c98b4,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .lt (.bin .mul (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.un .neg (.lit 1)) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)) (.bin .pow (.lit 2) (.lit 300))) (.lit 0))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.signed_shift
