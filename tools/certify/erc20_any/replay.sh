#!/usr/bin/env bash
# Kernel replay of the whole closure of erc20_any.Final (toolchain and upstream packages
# included) with solidity-lean's certify replay, as scripts/certify replays a published statement.
#
#   tools/certify/erc20_any/replay.sh LEAN_DIR OUT [SHARDS] [MB]
#
# Needs run.sh's build and its certify executable (LEAN_DIR/.lake/certify-tool/certify). The Lean
# toolchain must be the one tools/certify/toolchain.sha256 records; the replay runs its kernel.
# SHARDS (default 1) worker processes are each capped at MB MiB (default 12000) with no swap:
# tools/certify/admit.sh replay runs the replay in a step cgroup of the delegated
# CERTIFY_CGROUP_PARENT and refuses without one, so the replay never runs uncapped. The replay
# accounts for every constant of the closure from an empty environment, refuses an axiom beyond
# propext, Classical.choice and Quot.sound, and writes OUT/replay/receipt.json. The package's
# oleans must not change while it runs.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); certify=$(cd "$here/.." && pwd)
lean=$(realpath "$1"); out=$(realpath -m "$2"); shards=${3:-1}; mb=${4:-12000}; name=erc20_any
[[ $shards =~ ^[1-9][0-9]*$ && $mb =~ ^[1-9][0-9]*$ ]] || { echo "refused: SHARDS and MB must be positive numbers" >&2; exit 1; }
rd=$out/replay; mkdir -p "$rd"
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each step's peak RSS" >&2; exit 1; }
cd "$lean" || exit 1
certify_bin="$lean/.lake/certify-tool/certify"
[[ -x $certify_bin ]] || { echo "refused: $certify_bin is missing (run.sh builds it)" >&2; exit 1; }
tc=$(cd "$(dirname "$(readlink -f "$(lake env which lean)")")/.." && pwd) || { echo "refused: cannot find the toolchain" >&2; exit 1; }
bash "$certify/toolchain_digest.sh" "$tc" "$certify/toolchain.sha256" "$rd/toolchain.files" || exit 1
oleans() { find .lake -name '*.olean' -print0 | sort -z | xargs -0 sha256sum | sha256sum; }
oleans > "$rd/oleans.before"
prefix=$rd/closure
echo "kernel replay of the closure of Certified.$name.Final.final: $shards shard(s) of $mb MiB" | tee "$rd/summary"
/usr/bin/time -v -o "$rd/replay.time" bash "$certify/admit.sh" replay "$shards" "$mb" -- \
  lake env "$certify_bin" replay "$name.Final" "Certified.$name.Final.final" "Certified.$name.Final.Statement" "$prefix" \
  --receipt "$rd/receipt.json" --toolchain "$tc" --shards "$shards" --memory "$mb" \
  > "$prefix.json" 2> "$prefix.err"
rc=$?
oleans > "$rd/oleans.after"
grep -h -E '^(ADMITTED|CLOSURE|AXIOMS|SHARD|REPLAYED|replay:)' "$prefix".*-of-"$shards".out 2>/dev/null | tee -a "$rd/summary"
python3 -c 'import json, sys; r = json.load(open(sys.argv[1])); print(r.get("message") or "certify replay: " + r.get("error", ""))' \
  "$prefix.json" 2>/dev/null | tee -a "$rd/summary" || cat "$prefix.json" "$prefix.err" >&2
echo "replay exit=$rc peak_rss_kb=$(awk '/Maximum resident/{print $NF}' "$rd/replay.time")" | tee -a "$rd/summary"
cmp -s "$rd/oleans.before" "$rd/oleans.after" || { echo "refused: oleans changed during the replay" | tee -a "$rd/summary"; exit 1; }
[[ $rc == 0 && -s $rd/receipt.json ]] || { echo "refused: the closure of $name.Final is not accounted for" | tee -a "$rd/summary"; exit 1; }
