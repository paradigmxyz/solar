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
    sourceSha256 := "79b2d48313067cee7dfa33eacec0ab144d3b3101492f5d7d89358730b8efe967",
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
      succeedsIf := [] },
    { name := "G.modifier_arg",
      selector := 0x25e1950c,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.indirect",
      selector := 0xfc3140cc,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.calls_out",
      selector := 0xf455fec1,
      params := [.address],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.halts",
      selector := 0xb08ae895,
      params := [.address, .bool],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.over",
      selector := 0x6ad4e251,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.over",
      selector := 0xe5bede5d,
      params := [(.uint 128)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.bin .add (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))) (.arg 0)))],
      succeedsIf := [] },
    { name := "G.dbl",
      selector := 0x5d2a6863,
      params := [(.uint 256)],
      rets := [(.uint 256)],
      payable := false,
      requires := [],
      ensures := [],
      succeedsIf := [] },
    { name := "G.helper_rhs",
      selector := 0x45b303bd,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] },
    { name := "G.iface_call",
      selector := 0xdb8f718e,
      params := [.address],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.load (.slot 0) (.lit 0) 32 (.uint 256)) (.old (.load (.slot 0) (.lit 0) 32 (.uint 256))))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem G_wf : G.WF = true := by decide +kernel

/-- The complete ghost transition of each of `G`'s exported functions, by name and
selector: its ghost updates in program order, `(g, keys, e)` setting ghost `g` at `keys` to `e`,
which reads the call's arguments (`.arg`), its environment (`.env`), literals and the ghost
state the previous sets left (`.ghost`; the pre-state's before the first), and no storage. A
function listed with none leaves the ghost state as it was. -/
def G_ghostSets : List (String × Nat × List (String × List Term × Term)) := [
    ("G.add", 0x1003e2d2, [("total", [], (.bin .add (.ghost "total" []) (.arg 0))),
        ("per", [(.env .sender)], (.bin .add (.ghost "per" [(.env .sender)]) (.arg 0)))]),
    ("G.none", 0xa877db9f, []),
    ("G.over", 0x6ad4e251, [("total", [], (.bin .add (.ghost "total" []) (.arg 0)))]),
    ("G.over", 0xe5bede5d, [("total", [], (.bin .add (.ghost "total" []) (.bin .mul (.lit 2) (.arg 0))))]),
    ("G.dbl", 0x5d2a6863, [])]

/-- The functions (by signature) whose ghost transition is not stated, with why. -/
def G_ghostRefused : List (String × String) := [
    ("G.nested(uint256)", "a ghost update of `nested` is inside a block, branch or loop"),
    ("G.rerun(uint256)", "modifier `twice` may run the body of `rerun` other than once"),
    ("G.reads_storage()", "a ghost update reads storage `other`"),
    ("G.reads_local()", "a ghost update reads local `l`"),
    ("G.reassigned(uint256)", "a ghost update reads parameter `a`, which the body or a modifier argument assigns"),
    ("G.via_call(uint256)", "`via_call` calls `bump`, which updates a ghost variable"),
    ("G.early(uint256)", "`early` may return before a ghost update"),
    ("G.modifier_arg(uint256)", "a ghost update reads parameter `a`, which the body or a modifier argument assigns"),
    ("G.indirect(uint256)", "`indirect` calls `outer`, which calls `inner`, which updates a ghost variable"),
    ("G.calls_out(address)", "`calls_out` makes an external call (which may re-enter code that updates ghost variables)"),
    ("G.halts(address,bool)", "`halts` may self-destruct (a successful halt that skips later ghost updates)"),
    ("G.helper_rhs(uint256)", "a ghost update calls spec function `dbl`"),
    ("G.iface_call(address)", "`iface_call` makes an external call (which may re-enter code that updates ghost variables)")]

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.ghost_sets
