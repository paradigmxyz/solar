import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/const_folded.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.const_folded

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/const_folded.sol",
    sourceSha256 := "cf835bc1b18f6439e29d5588743714c6d67c8b7d29e3e4caed1bba2a0522aca2",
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
    { name := "C.tag",
      selector := 0x51f91066,
      params := [],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.lit 490453044386738957880298695192786811035363095881398742787336389841014034489))],
      succeedsIf := [] },
    { name := "C.tagEncode",
      selector := 0x01406614,
      params := [(.uint 256)],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.keccak [(.lit 490453044386738957880298695192786811035363095881398742787336389841014034489), (.arg 0)]))],
      succeedsIf := [] },
    { name := "C.tagBytes",
      selector := 0x76daa7ed,
      params := [],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.lit 490453044386738957880298695192786811035363095881398742787336389841014034489))],
      succeedsIf := [] },
    { name := "C.fileTag",
      selector := 0x3326086c,
      params := [],
      rets := [(.fixedBytes 32)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .and (.bin .eq (.ret 0) (.lit 58341573062748237266961654149481927794369108934648005464739930353226480099248)) (.bin .ne (.lit 110820269010099204967412420179835084831455944829280170056841077173011631279001) (.lit 58341573062748237266961654149481927794369108934648005464739930353226480099248)))],
      succeedsIf := [] },
    { name := "C.sum",
      selector := 0x853255cc,
      params := [],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.bin .add (.lit 1606938044258990275541962092341162602522202993782792835301377) (.lit 7)))],
      succeedsIf := [] },
    { name := "C.neg",
      selector := 0x78063b1f,
      params := [],
      rets := [(.int 256)],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ret 0) (.un .neg (.lit 15)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.const_folded
