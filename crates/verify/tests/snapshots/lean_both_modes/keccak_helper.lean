import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/keccak_helper.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.keccak_helper

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/keccak_helper.sol",
    sourceSha256 := "9087b98ddeec6b0c6c7087461d0ece9de031a8eac544d1b9930ecdfa935bc433",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 2
  spec :=
  { name := "C",
    fns := [
    { name := "pairHash",
      params := [("x", (.uint 256)), ("y", (.uint 256))],
      ret := (.fixedBytes 32),
      body := .keccak [(.var "x"), (.var "y")],
      isOpaque := false },
    { name := "viaPair",
      params := [("x", (.uint 256))],
      ret := (.fixedBytes 32),
      body := .call "pairHash" [(.var "x"), (.lit 2)],
      isOpaque := false }],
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
        (.bin .eq (.ret 0) (.call "pairHash" [(.arg 0), (.lit 2)])),
        (.bin .implies (.bin .gt (.arg 0) (.lit 0)) (.bin .eq (.ret 0) (.call "viaPair" [(.arg 0)]))),
        (.bin .and (.bin .eq (.ret 0) (.keccak [(.arg 0), (.lit 2)])) (.bin .eq (.call "viaPair" [(.arg 0)]) (.ret 0)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.keccak_helper
