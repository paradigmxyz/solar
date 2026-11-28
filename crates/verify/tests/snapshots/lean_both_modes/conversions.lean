import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/conversions.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.conversions

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/conversions.sol",
    sourceSha256 := "df71a08ef79dd3e5bc016b3085b2f0439aca11786d5d3ff46a91796fbd4ebb79",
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
    { name := "C.narrow",
      selector := 0x0ebb6188,
      params := [(.uint 256)],
      rets := [(.uint 8)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.bin .mod (.bin .add (.bin .mod (.arg 0) (.lit 256)) (.lit 256)) (.lit 256)))],
      succeedsIf := [] },
    { name := "C.widen",
      selector := 0xa40eefef,
      params := [(.uint 8)],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.arg 0))],
      succeedsIf := [] },
    { name := "C.narrow_signed",
      selector := 0xc696d050,
      params := [(.int 256)],
      rets := [(.int 8)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.arg 0) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)))],
      succeedsIf := [] },
    { name := "C.widen_signed",
      selector := 0x91a124b6,
      params := [(.int 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .and (.bin .eq (.arg 0) (.arg 0)) (.bin .eq (.arg 0) (.arg 0)))],
      succeedsIf := [] },
    { name := "C.unsigned_to_wider_signed",
      selector := 0xeba70f61,
      params := [(.uint 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.arg 0) (.arg 0))],
      succeedsIf := [] },
    { name := "C.computed",
      selector := 0x83f62ae4,
      params := [(.uint 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.bin .mod (.bin .add (.bin .mod (.bin .sub (.arg 0) (.lit 1)) (.lit 256)) (.lit 256)) (.lit 256)) (.ite (.bin .eq (.arg 0) (.lit 0)) (.lit 255) (.bin .sub (.arg 0) (.lit 1))))],
      succeedsIf := [] },
    { name := "C.literal_and_address",
      selector := 0xf3c7e4e3,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .and (.bin .eq (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.un .neg (.lit 1)) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)) (.un .neg (.lit 1))) (.bin .eq (.env .self) (.env .self)))],
      succeedsIf := [] },
    { name := "C.state",
      selector := 0xc19d93fb,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.load (.slot 1) (.lit 0) 2 (.int 16)) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)) (.bin .sub (.bin .mod (.bin .add (.bin .mod (.bin .add (.old (.load (.slot 1) (.lit 0) 2 (.int 16))) (.lit 128)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 128)))],
      succeedsIf := [] },
    { name := "C.nested",
      selector := 0x4ce2d543,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .le (.bin .mod (.bin .add (.bin .mod (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 256)) (.lit 256)) (.lit 256)) (.lit 255))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.conversions
