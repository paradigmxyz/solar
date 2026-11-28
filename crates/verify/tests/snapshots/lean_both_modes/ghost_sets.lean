import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/ghost_sets.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.ghost_sets

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/ghost_sets.sol",
    sourceSha256 := "2c734fdb75ad076b32b620519147f11f65a9454f8b7235600d49a593fe02a97b",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `G`. -/
def G : Bundle where
  fuel := 0
  spec :=
  { name := "G",
    fns := [
    ],
    invariants := [
    (.bin .eq (.ghost "total" []) (.load (.slot 0) (.lit 0) 32 (.uint 256)))],
    ghosts := ["total", "per"],
    specs := [
    { name := "G.add",
      selector := 0x1003e2d2,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.none",
      selector := 0xa877db9f,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.nested",
      selector := 0x10b80908,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.rerun",
      selector := 0xeb034fa7,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.reads_storage",
      selector := 0xb1c82370,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.reads_local",
      selector := 0xbd64125d,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.reassigned",
      selector := 0x17f41014,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.via_call",
      selector := 0xf33f5d56,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.early",
      selector := 0x14872516,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem G_wf : G.WF = true := by decide +kernel

/-- The ghost updates of `G`'s functions, in program order: `(g, keys, e)` sets ghost `g`
at `keys` to `e`, which reads the call's arguments (`.arg`), its environment (`.env`), literals
and the ghost state the previous sets left (`.ghost`; the pre-state's before the first), and no
storage. A function listed with none runs no ghost code. -/
def G_ghostSets : List (String × List (String × List Term × Term)) := [
    ("G.add", [("total", [], (.bin .add (.ghost "total" []) (.arg 0))),
        ("per", [(.env .sender)], (.bin .add (.ghost "per" [(.env .sender)]) (.arg 0)))]),
    ("G.none", [])]

/-- The functions whose ghost code is not exported, with why: their ghost step is not stated. -/
def G_ghostRefused : List (String × String) := [
    ("G.nested", "a ghost update of `nested` is inside a block, branch or loop"),
    ("G.rerun", "modifier `twice` may run the body of `rerun` other than once"),
    ("G.reads_storage", "a ghost update reads storage `other`"),
    ("G.reads_local", "a ghost update reads local `l`"),
    ("G.reassigned", "a ghost update reads parameter `a`, which the body assigns"),
    ("G.via_call", "`via_call` calls `bump`, which runs ghost code"),
    ("G.early", "`early` may return before a ghost update")]

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ghost_sets
