#!/usr/bin/env bash
# Kernel replay of the whole closure of erc20_any.Final (toolchain and upstream packages
# included) with solidity-lean's certify replay, as scripts/certify replays a published statement,
# bound to the run check-final accepted.
#
#   RUN_SHA256=... tools/certify/erc20_any/replay.sh RUN_JSON OUT [SHARDS] [MB]
#
# RUN_JSON is run.sh's run manifest and RUN_SHA256 (required) its SHA-256, as run.sh printed it.
# The replay refuses unless the manifest has that digest and every file it records (the inputs,
# the generated modules, the certify executable and the oleans of the final theorem's closure,
# with each .olean.private and .olean.server) still has its digest and no absent olean variant
# has appeared (plan.py verify), before the replay and again after it. It takes the checkout, the
# certify executable, the toolchain, the sealed import snapshot and the replayed module, theorem
# and statement from the manifest, not from its arguments: the toolchain must be the one
# tools/certify/toolchain.sha256 records, the snapshot must be exactly the sealed files (plan.py
# verify), the listing and the replay import from it alone (sealed.sh, no lake env), and the modules
# the replay will import (certify check-final --closure) must be exactly the manifest's, at the
# same snapshot oleans check-final read.
# SHARDS (default 1) worker processes are each capped at MB MiB (default 12000) with no swap:
# tools/certify/admit.sh replay runs the replay in a step cgroup of the delegated
# CERTIFY_CGROUP_PARENT and refuses without one, so the replay never runs uncapped. The replay
# accounts for every constant of the closure from an empty environment, refuses an axiom beyond
# propext, Classical.choice and Quot.sound, and writes OUT/replay/receipt.json, which must be a
# replay of the manifest's theorem and statement by its certify executable and toolchain
# (plan.py receipt). OUT/replay must not exist yet.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); certify=$(cd "$here/.." && pwd)
[[ $# -ge 2 && $# -le 4 ]] || { echo "usage: RUN_SHA256=... replay.sh RUN_JSON OUT [SHARDS] [MB]" >&2; exit 2; }
run=$(realpath "$1"); out=$(realpath -m "$2"); shards=${3:-1}; mb=${4:-12000}
: "${RUN_SHA256:?give the SHA-256 of the run manifest that run.sh printed}"
[[ $shards =~ ^[1-9][0-9]*$ && $mb =~ ^[1-9][0-9]*$ ]] || { echo "refused: SHARDS and MB must be positive numbers" >&2; exit 1; }
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each step's peak RSS" >&2; exit 1; }
# shellcheck source=sealed.sh
source "$here/sealed.sh"
plan() { python3 "$here/plan.py" "$@"; }
field() { plan field "$run" "$RUN_SHA256" "$1"; }
rd=$out/replay
[[ -e $rd ]] && { echo "refused: $rd exists (a replay is never written over another)" >&2; exit 1; }
mkdir -p "$rd" || exit 1
plan verify "$run" "$RUN_SHA256" > "$rd/verify.before" || { echo "refused: the checkout is not the run's" >&2; exit 1; }
certify_bin=$(field tools.certify.path) && tc=$(field toolchain) && lib=$(field seal.lib) && sys=$(field seal.sys) \
  && mod=$(field replay.module) && thm=$(field replay.theorem) && stmt=$(field replay.statement) || exit 1
bash "$certify/toolchain_digest.sh" "$tc" "$certify/toolchain.sha256" "$rd/toolchain.files" || exit 1
sealed_env "$lib" "$sys"
"${SEALED[@]}" "$certify_bin" check-final --closure "$mod" > "$rd/closure.modules.json" 2> "$rd/closure.modules.err" || {
  cat "$rd/closure.modules.err" >&2; echo "refused: cannot list the closure of $mod" >&2; exit 1; }
plan closure "$run" "$RUN_SHA256" "$rd/closure.modules.json" || exit 1
prefix=$rd/closure
echo "kernel replay of the closure of $thm (run manifest $RUN_SHA256): $shards shard(s) of $mb MiB" | tee "$rd/summary"
/usr/bin/time -v -o "$rd/replay.time" bash "$certify/admit.sh" replay "$shards" "$mb" -- \
  "${SEALED[@]}" "$certify_bin" replay "$mod" "$thm" "$stmt" "$prefix" \
  --receipt "$rd/receipt.json" --toolchain "$tc" --shards "$shards" --memory "$mb" \
  > "$prefix.json" 2> "$prefix.err"
rc=$?
grep -h -E '^(ADMITTED|CLOSURE|AXIOMS|SHARD|REPLAYED|replay:)' "$prefix".*-of-"$shards".out 2>/dev/null | tee -a "$rd/summary"
python3 -c 'import json, sys; r = json.load(open(sys.argv[1])); print(r.get("message") or "certify replay: " + r.get("error", ""))' \
  "$prefix.json" 2>/dev/null | tee -a "$rd/summary" || cat "$prefix.json" "$prefix.err" >&2
echo "replay exit=$rc peak_rss_kb=$(awk '/Maximum resident/{print $NF}' "$rd/replay.time")" | tee -a "$rd/summary"
plan verify "$run" "$RUN_SHA256" > "$rd/verify.after" || { echo "refused: the run's files changed during the replay" | tee -a "$rd/summary"; exit 1; }
[[ $rc == 0 && -s $rd/receipt.json ]] || { echo "refused: the closure of $mod is not accounted for" | tee -a "$rd/summary"; exit 1; }
plan receipt "$run" "$RUN_SHA256" "$rd/receipt.json" | tee -a "$rd/summary"; [[ ${PIPESTATUS[0]} == 0 ]] || exit 1
echo "replay done: $thm, run manifest $RUN_SHA256" | tee -a "$rd/summary"
