import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/keccak_encode.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.keccak_encode

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/keccak_encode.sol",
    sourceSha256 := "0f77b69f010c461b0236d1533206e63b81d7c250c843bf9b49ddc48df92df9af",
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
    { name := "C.words",
      selector := 0x884fc838,
      params := [(.uint 256)],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.keccak [(.arg 0), (.lit 2)]))],
      succeedsIf := [] },
    { name := "C.kinds",
      selector := 0x36003f19,
      params := [.address, (.int 8), .bool, (.fixedBytes 32)],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.keccak [(.arg 0), (.arg 1), (.arg 2), (.arg 3)]))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.keccak_encode
