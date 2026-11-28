import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/ctor_spec.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.ctor_spec

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/ctor_spec.sol",
    sourceSha256 := "19d4ac75d3167ad0e6b27230ed5940674f50cee352f937a8bbc621005613ae2e",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `Limit`. -/
def Limit : Bundle where
  fuel := 0
  spec :=
  { name := "Limit",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Limit.bump",
      selector := 0x68110b2f,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 2) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 2) (.lit 0) 32 (.uint 256))) (.lit 1)))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Limit_wf : Limit.WF = true := by decide +kernel

/-- `Limit`'s constructor spec: its parameters' ABI types, then its requires, ensures and
succeeds-if, over the constructor's arguments (`.arg`), the deployment's environment (`.env`)
and the storage the constructor leaves; nothing reads a pre-state (`old` is refused). -/
def Limit_ctor : List Ty × List Term × List Term × List Term :=
  ([(.uint 256)], [
        (.bin .gt (.arg 0) (.lit 0))], [
        (.bin .and (.bin .and (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.arg 0)) (.bin .eq (.load (.slot 1) (.lit 0) 20 .address) (.env .sender))) (.bin .eq (.load (.slot 2) (.lit 0) 32 (.uint 256)) (.lit 0)))], [])

/-- The specs of `Doubled`. -/
def Doubled : Bundle where
  fuel := 0
  spec :=
  { name := "Doubled",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Doubled_wf : Doubled.WF = true := by decide +kernel

/-- `Doubled`'s constructor spec: its parameters' ABI types, then its requires, ensures and
succeeds-if, over the constructor's arguments (`.arg`), the deployment's environment (`.env`)
and the storage the constructor leaves; nothing reads a pre-state (`old` is refused). -/
def Doubled_ctor : List Ty × List Term × List Term × List Term :=
  ([(.uint 256)], [], [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .mul (.lit 2) (.arg 0)))], [])

/-- The specs of `Old`. -/
def Old : Bundle where
  fuel := 0
  spec :=
  { name := "Old",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Old_wf : Old.WF = true := by decide +kernel

/-- Why `Old`'s constructor spec is not exported. -/
def Old_ctorRefused : String := "`old` in a constructor's spec reads the state before deployment"

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ctor_spec
