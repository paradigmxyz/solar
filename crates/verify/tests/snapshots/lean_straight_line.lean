import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_straight_line.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.lean_straight_line

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_straight_line.sol",
    sourceSha256 := "22c6d12608f927917ec149ad440d757570ae72b5ac03855075797b1517f2801d",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 2
  spec :=
  { name := "C",
    fns := [
    { name := "payout",
      params := [("a", (.uint 256)), ("f", (.uint 256)), ("b", (.uint 256))],
      ret := (.uint 256),
      body := .bin .add (.bin .sub (.var "a") (.bin .div (.bin .mul (.var "a") (.var "f")) (.lit 10000))) (.var "b"),
      isOpaque := false },
    { name := "steps",
      params := [("a", (.uint 256)), ("b", (.uint 256))],
      ret := (.uint 256),
      body := .ite (.bin .gt (.bin .add (.bin .mul (.bin .add (.var "a") (.lit 1)) (.lit 2)) (.var "b")) (.lit 10)) (.bin .add (.bin .add (.bin .mul (.bin .add (.var "a") (.lit 1)) (.lit 2)) (.var "b")) (.bin .sub (.var "a") (.lit 1))) (.call "payout" [(.bin .add (.bin .mul (.bin .add (.var "a") (.lit 1)) (.lit 2)) (.var "b")), (.bin .sub (.var "a") (.lit 1)), (.var "b")]),
      isOpaque := false },
    { name := "current",
      params := [("k", (.uint 256))],
      ret := (.uint 256),
      body := .bin .add (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.var "k"),
      isOpaque := false }],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "C.congruent",
      selector := 0xbdd283e9,
      params := [(.uint 256), (.uint 256), (.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.call "payout" [(.arg 0), (.arg 1), (.arg 2)]) (.call "payout" [(.arg 0), (.arg 1), (.arg 2)]))],
      succeedsIf := [] },
    { name := "C.viaSteps",
      selector := 0x16709cff,
      params := [(.uint 256), (.uint 256)],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.call "steps" [(.arg 0), (.arg 1)]))],
      succeedsIf := [] },
    { name := "C.bump",
      selector := 0xb20eb4c4,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.call "current" [(.arg 0)])))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.lean_straight_line
