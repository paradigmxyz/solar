#!/usr/bin/env bash
# Mutation negatives for erc20_any, bound to the run check-final accepted and judged fail-closed.
#
#   RUN_SHA256=... tools/certify/erc20_any/neg.sh RUN_JSON OUT
#
# RUN_JSON is run.sh's run manifest and RUN_SHA256 (required) its SHA-256. neg.sh refuses an OUT it
# cannot write and an OUT that already holds negatives (OUT/neg), and refuses unless the checkout
# is the run's (plan.py verify: the checkout's inputs and the sealed import snapshot) before the
# cases and again after them; it takes the checkout, the fresh emit, the toolchain and the snapshot
# from the manifest. The Lean cases import from the run's sealed snapshot alone (sealed.sh): the
# modules check-final read, whatever the caller's LEAN_PATH or the checkout's .lake holds. Each
# case runs under GNU time with its log and time file in OUT/neg and one JSON line (name, kind,
# exit, log, time, src) in OUT/neg/results.jsonl; neg_check.py then judges them all against its
# table and neg.sh exits with its status. A case counts only when it fails with exit 1 and exactly
# one error, the mutation's intended diagnostic at the mutated proof site (the proof term of the
# case's one example, in the case's own file), and no sign of a resource limit, a signal or a
# setup error; a control counts only when it passes cleanly; a missing or repeated case fails the
# run.
#
# Byte and source-digest cases are kernel refutations of the mutated binding. The property cases
# are harness cases: the proof does not certify the mutated specification (they do not show the
# mutated statement false). The gen cases run gen.py --check, which writes nothing: a mutated
# emit, a changed stage source, a flattened port that is not the stage sources' flattening and an
# imported AST that is not solc's must each be refused. Each mutated file is restored from its
# copy and checked against its digest, on exit too.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
[[ $# -eq 2 ]] || { echo "usage: RUN_SHA256=... neg.sh RUN_JSON OUT" >&2; exit 2; }
run=$(realpath "$1"); out=$(realpath -m "$2"); name=erc20_any
: "${RUN_SHA256:?give the SHA-256 of the run manifest that run.sh printed}"
probe=
{ mkdir -p "$out" 2> /dev/null && [[ -w $out ]] && probe=$(mktemp "$out/.neg.XXXXXX" 2> /dev/null) && rm -f "$probe"; } || {
  echo "refused: $out is not writable" >&2; exit 1; }
d=$out/neg
[[ -e $d ]] && { echo "refused: $d exists (negatives are never written over others)" >&2; exit 1; }
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each case's exit and peak RSS" >&2; exit 1; }
mkdir "$d" || exit 1
# shellcheck source=sealed.sh
source "$here/sealed.sh"
plan() { python3 "$here/plan.py" "$@"; }
plan verify "$run" "$RUN_SHA256" > "$d/verify.before" || { echo "refused: the checkout is not the run's" >&2; exit 1; }
field() { plan field "$run" "$RUN_SHA256" "$1"; }
lean=$(field lean_dir) && fresh=$(field fresh.path) && tc=$(field toolchain) && lib=$(field seal.lib) && sys=$(field seal.sys) || exit 1
sealed_env "$lib" "$sys"
flat=scripts/verify/uniswap-v2/UniswapV2ERC20.sol
flat_sha=$(plan digest "$run" "$RUN_SHA256" "$flat") || exit 1
cd "$lean" || exit 1
results=$d/results.jsonl; : > "$results"
sha() { sha256sum < "$1" | cut -c1-64; }
# timed NAME KIND SRC CMD...: CMD under GNU time, its output to OUT/neg/NAME.log, and its result
# line. SRC is the Lean case's source (where its error must be), empty for a gen case.
timed() { local n=$1 kind=$2 src=$3; shift 3
  /usr/bin/time -v -o "$d/$n.time" "$@" > "$d/$n.log" 2>&1; local rc=$?
  python3 -c 'import json, sys; print(json.dumps(dict(zip(["name", "kind", "exit", "log", "time", "src"], sys.argv[1:]))))' \
    "$n" "$kind" "$rc" "$d/$n.log" "$d/$n.time" "$src" >> "$results" || exit 1; }
F="Certified.$name.Final"; P="Certified.$name.Proof"
hdr="import $name.Final
open SolarTV SolidCore.Refinement SolidCore.Spec SolidCore.Verify.Generic $F
open SolidCore.Spec.UniswapV2.ERC20.Slice (Valid transferCall balKey balanceSlot)
set_option maxRecDepth 100000"
case_() { local n=$1 body=$2
  printf '%s\n\n%s\n' "$hdr" "$body" > "$d/$n.lean" || exit 1
  timed "$n" lean "$d/$n.lean" "${SEALED[@]}" "$tc/bin/lean" "$d/$n.lean"; }
case_ control "example : Statement := $P.statement"
case_ byte_first "example : SolarTV.Export.UniswapV2ERC20.bytecode = (runtimeBytes.head! + 1) :: runtimeBytes.tail := by decide +kernel"
case_ byte_last "example : SolidCore.Spec.UniswapV2.ERC20.Certified.code.data.toList.map (·.toNat) = runtimeBytes.dropLast ++ [runtimeBytes.getLast! ^^^ 1] := by decide +kernel"
case_ source_pins "example : SolarTV.Export.UniswapV2ERC20.Manifest.sources = pinnedSources.reverse := by decide"
case_ source_contract "example : Expected ⟨SolidCore.Verify.VC.Source.UniswapV2ERC20.importedSourceUnit, \"IUniswapV2ERC20\", 4096⟩ specAny runtimeBytes := $P.any"
case_ prop_credit_plus_one "def mutPost (a : Nat) (call : Call) (obs : Observable) : Prop := TargetPostAt a call obs ∧ ∀ σ dst v, call = transferCall σ dst v → a ≠ dst → obs.success = true → obs.storage (balKey dst) = slotValue σ (balKey dst) + v + 1
example : Expected src { specScoped with Post := fun ctx => mutPost ctx.caller } runtimeBytes := $P.scopedExpected"
case_ prop_self_no_overflow "def mutPost (a : Nat) (call : Call) (obs : Observable) : Prop := TargetPostAt a call obs ∧ ∀ σ dst v, call = transferCall σ dst v → a = dst → obs.success = true → slotValue σ (balKey dst) + v < 2 ^ 256
example : Expected src { specScoped with Post := fun ctx => mutPost ctx.caller } runtimeBytes := $P.scopedExpected"
case_ prop_unchecked_overflow "def mutPost (a : Nat) (call : Call) (obs : Observable) : Prop := TargetPostAt a call obs ∧ ∀ σ dst v, call = transferCall σ dst v → v ≤ slotValue σ (balKey a) → obs.success = true
example : Expected src { specScoped with Post := fun ctx => mutPost ctx.caller } runtimeBytes := $P.scopedExpected"
case_ ctx_self_caller "example : Expected src { specAny with Contexts := fun ctx => ctx.caller < 2 ^ 160 } runtimeBytes := $P.any"
case_ gas_minus_one "example : Expected src { specAny with gas := fun _ _ => 8199111 } runtimeBytes := $P.any"
case_ footprint_dropped "example : Expected src { specScoped with Valid := fun _ call => Valid deployed call } runtimeBytes := $P.scopedExpected"
# The gen cases: gen.py --check writes nothing. The control must accept the run's generation.
gen() { local n=$1 emit=$2 fs=$3
  FLAT_SHA256=$fs timed "$n" gen "" python3 "$here/gen.py" "$lean" "$emit" "$name" --check; }
gen gen_control "$fresh" "$flat_sha"
python3 - "$fresh" "$d/fresh-mut.json" <<'EOF' || exit 1
import json, sys
j = json.load(open(sys.argv[1]))
for k, v in j["contracts"].items():
    if k.endswith(":UniswapV2ERC20"):
        h = v["bin-runtime"]; v["bin-runtime"] = ("61" if h[:2] != "61" else "60") + h[2:]
json.dump(j, open(sys.argv[2], "w"))
EOF
gen gen_mutated_emit "$d/fresh-mut.json" "$flat_sha"
# The source cases: one byte of a file flipped in place, then restored from its copy and checked
# against its digest (on exit too, by the trap).
pending=; pending_sha=; pending_orig=
restore() { [[ -n $pending ]] || return 0
  cp "$pending_orig" "$pending" && [[ $(sha "$pending") == "$pending_sha" ]] || {
    echo "refused: $pending was not restored (its copy is $pending_orig)" >&2; return 1; }
  pending=; }
trap 'restore || exit 1' EXIT
mut() { local n=$1 f=$2 own_flat=${3:-}
  pending_sha=$(sha "$f") && pending_orig=$d/$n.orig && cp "$f" "$pending_orig" || exit 1
  pending=$f
  python3 -c 'import sys; p = sys.argv[1]; b = bytearray(open(p, "rb").read()); b[len(b) // 2] ^= 1; open(p, "wb").write(b)' "$f" || exit 1
  # A flattened port edited in place is compiled as such: FLAT_SHA256 is its new digest.
  local fs=$flat_sha; [[ -n $own_flat ]] && fs=$(sha "$f")
  gen "$n" "$fresh" "$fs"
  restore || exit 1; }
mut src_stage_safemath .cache/uniswap-v2/src/libraries/SafeMath.sol
mut src_stage_erc20 .cache/uniswap-v2/src/UniswapV2ERC20.sol
mut src_flat_edit "$flat" own
mut src_ast_edit Contracts/UniswapV2/ERC20/Source.lean
plan verify "$run" "$RUN_SHA256" > "$d/verify.after" || { echo "refused: the checkout is not the run's after the negatives" >&2; exit 1; }
python3 "$here/neg_check.py" "$results" | tee "$d/results"
exit "${PIPESTATUS[0]}"
