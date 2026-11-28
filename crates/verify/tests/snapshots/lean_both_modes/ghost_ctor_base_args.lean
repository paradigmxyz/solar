import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/ghost_ctor_base_args.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.ghost_ctor_base_args

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/ghost_ctor_base_args.sol",
    sourceSha256 := "62fe1099b5d54c8cb61dd0f6bff20f5a7ce6e9d3f410a962bd01a17eb0af48b8",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `B2`. -/
def B2 : Bundle where
  fuel := 0
  spec :=
  { name := "B2",
    fns := [
    ],
    invariants := [
    ],
    ghosts := ["h"],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem B2_wf : B2.WF = true := by decide +kernel

/-- The complete ghost transition of each of `B2`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def B2_ghostSets : List (String × Nat × List (String × List Term × Term)) := []

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def B2_ghostRefused : List (String × String) := []

/-- The constructor's ghost transition, from `Ghost.zero`, as `B2_ghostSets`'s. -/
def B2_ctorGhostSets : List (String × List Term × Term) := []

/-- The specs of `C2`. -/
def C2 : Bundle where
  fuel := 0
  spec :=
  { name := "C2",
    fns := [
    ],
    invariants := [
    ],
    ghosts := ["h"],
    specs := [
    ] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C2_wf : C2.WF = true := by decide +kernel

/-- `C2`'s constructor spec: the spec functions it calls and their fuel, its parameters'
ABI types, then its requires, ensures and succeeds-if, over the constructor's arguments (`.arg`),
the deployment's environment (`.env`) and the storage the constructor leaves; nothing reads a
pre-state (`old` is refused). -/
def C2_ctor : List SpecFn × Nat × List Ty × List Term × List Term × List Term :=
  ([], 0, [], [], [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.lit 1))], [])

/-- The complete ghost transition of each of `C2`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def C2_ghostSets : List (String × Nat × List (String × List Term × Term)) := []

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def C2_ghostRefused : List (String × String) := [
    ("C2.constructor", "`constructor` calls `init`, which updates a ghost variable")]

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ghost_ctor_base_args
