import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_straight_line_scope.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.lean_straight_line_scope

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_straight_line_scope.sol",
    sourceSha256 := "458254258f3646ff1aa6c6fbbdfa64b71dc0f97838df894a6cfc60d3aa421f4f",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 2
  spec :=
  { name := "C",
    fns := [
    { name := "id",
      params := [("x", (.uint 256))],
      ret := (.uint 256),
      body := .var "x",
      isOpaque := false },
    { name := "twice",
      params := [("x", (.uint 256))],
      ret := (.uint 256),
      body := .bin .add (.var "x") (.var "x"),
      isOpaque := false },
    { name := "outer",
      params := [("a", (.uint 256))],
      ret := (.uint 256),
      body := .bin .add (.bin .add (.bin .add (.call "id" [(.var "a")]) (.call "twice" [(.var "a")])) (.lit 7)) (.lit 3),
      isOpaque := false }],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "C.f",
      selector := 0xb3de648b,
      params := [(.uint 256)],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.call "outer" [(.arg 0)]))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.lean_straight_line_scope
