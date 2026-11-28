import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/ghost_ctor.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.ghost_ctor

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/ghost_ctor.sol",
    sourceSha256 := "0e053956ed285eb818327425a0fc27763d124add1096ca8422ace3c0572f32da",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `B1`. -/
def B1 : Bundle where
  fuel := 0
  spec :=
  { name := "B1",
    fns := [
    ],
    invariants := [
    ],
    ghosts := ["g"],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem B1_wf : B1.WF = true := by decide +kernel

/-- The complete ghost transition of each of `B1`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def B1_ghostSets : List (String × Nat × List (String × List Term × Term)) := []

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def B1_ghostRefused : List (String × String) := []

/-- The constructor's ghost transition, from `Ghost.zero`, as `B1_ghostSets`'s. -/
def B1_ctorGhostSets : List (String × List Term × Term) := [
    ("g", [], (.lit 2))]

/-- The specs of `C1`. -/
def C1 : Bundle where
  fuel := 0
  spec :=
  { name := "C1",
    fns := [
    ],
    invariants := [
    ],
    ghosts := ["g"],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C1_wf : C1.WF = true := by decide +kernel

/-- `C1`'s constructor spec: the spec functions it calls and their fuel, its parameters'
ABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),
the deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a
pre-state (`old` is refused). -/
def C1_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=
  ([], 0, [], [], [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 2))], [])

/-- The complete ghost transition of each of `C1`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def C1_ghostSets : List (String × Nat × List (String × List Term × Term)) := []

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def C1_ghostRefused : List (String × String) := [
    ("C1.constructor", "the constructor of base `B1` updates a ghost variable")]

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ghost_ctor
