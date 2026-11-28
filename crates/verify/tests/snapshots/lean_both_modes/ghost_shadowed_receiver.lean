import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/ghost_shadowed_receiver.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.ghost_shadowed_receiver

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/ghost_shadowed_receiver.sol",
    sourceSha256 := "e61bc3b5b4e3e19da24895bb7e19467648d350628b3d36e31d6d4b09609649e0",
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
    ghosts := ["g"],
    specs := [
    { name := "C.f",
      selector := 0xfc68521a,
      params := [.address],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 1) (.lit 0) 32 (.uint 256)) (.lit 1))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- The complete ghost transition of each of `C`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def C_ghostSets : List (String × Nat × List (String × List Term × Term)) := []

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def C_ghostRefused : List (String × String) := [
    ("C.f(address)", "`f` makes an external call (which may re-enter code that updates ghost variables)")]

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ghost_shadowed_receiver
