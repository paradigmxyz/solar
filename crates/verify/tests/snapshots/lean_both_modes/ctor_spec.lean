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
    sourceSha256 := "8aa7b05374468b527588464a62eab24dad70d9ff5b6d8fc78f1e76efba7a5dba",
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

/-- `Limit`'s constructor spec: the spec functions it calls and their fuel, its parameters'
ABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),
the deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a
pre-state (`old` is refused). -/
def Limit_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=
  ([], 0, [(.uint 256)], [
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

/-- `Doubled`'s constructor spec: the spec functions it calls and their fuel, its parameters'
ABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),
the deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a
pre-state (`old` is refused). -/
def Doubled_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=
  ([], 0, [(.uint 256)], [], [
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

/-- The specs of `Helped`. -/
def Helped : Bundle where
  fuel := 0
  spec :=
  { name := "Helped",
    fns := [
    ],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "Helped.keep",
      selector := 0xe4d06d82,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem Helped_wf : Helped.WF = true := by decide +kernel

/-- `Helped`'s constructor spec: the spec functions it calls and their fuel, its parameters'
ABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),
the deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a
pre-state (`old` is refused). -/
def Helped_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=
  ([{ name := "twice",
      params := [("a", (.uint 256))],
      ret := (.uint 256),
      body := .bin .mul (.lit 2) (.var "a"),
      isOpaque := false }], 1, [(.uint 256)], [], [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.call "twice" [(.arg 0)]))], [])

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ctor_spec
