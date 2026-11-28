import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/bytes_same_width.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.bytes_same_width

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/bytes_same_width.sol",
    sourceSha256 := "016fc9f2393aa7056a9f642e33b42a034036b87d6f80b780fa3e99ba1fd3555d",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 1
  spec :=
  { name := "C",
    fns := [
    { name := "isL",
      params := [("x", (.fixedBytes 32))],
      ret := .bool,
      body := .bin .eq (.var "x") (.lit 452312848583266388373324160190187140051835877600158453279131187530910662656),
      isOpaque := false }],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "C.f",
      selector := 0xe5ed8cd4,
      params := [(.fixedBytes 32), (.fixedBytes 32), .bool],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.ite (.arg 2) (.arg 0) (.arg 1))),
        (.call "isL" [(.lit 452312848583266388373324160190187140051835877600158453279131187530910662656)])],
      succeedsIf := [] },
    { name := "C.g",
      selector := 0x6a5c7bf4,
      params := [(.fixedBytes 32)],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.keccak [(.arg 0)]))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.bytes_same_width
