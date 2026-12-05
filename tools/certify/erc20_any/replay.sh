#!/usr/bin/env bash
# Kernel replay of the whole closure of erc20_any.Final (toolchain and upstream packages
# included) with solidity-lean's certify replay, as scripts/certify replays a published statement,
# bound to the run check-final accepted.
#
#   RUN_SHA256=... tools/certify/erc20_any/replay.sh RUN_JSON OUT [SHARDS] [MB]
#
# RUN_JSON is run.sh's run manifest (OUT/session/run.json) and RUN_SHA256 (required) its SHA-256,
# as run.sh printed it. The replay runs in confine.py's private session over the manifest's sealed
# snapshot, toolchain and certify executable (session.sh replay): the snapshot, toolchain, certify
# and this runner are read-only bind mounts nothing outside the session can rename, checked before
# and after. In the session the replay refuses unless the manifest has that digest and every file
# it records (the session's outputs, the inputs and the executables) and the sealed snapshot
# (bytes and stamps) still are the run's (plan.py verify), before the replay and again after it,
# and the modules the replay will import (certify check-final --closure) must be exactly the
# manifest's, at the same paths check-final read. SHARDS (default 1) worker processes are each
# capped at MB MiB (default 12000) with no swap: tools/certify/admit.sh replay runs the session in
# a step cgroup of the delegated CERTIFY_CGROUP_PARENT and refuses without one, so the replay never
# runs uncapped. The replay accounts for every constant of the closure from an empty environment,
# refuses an axiom beyond propext, Classical.choice and Quot.sound, and writes
# OUT/replay/receipt.json, which must be a replay of the manifest's theorem and statement by its
# certify executable and the session's toolchain (plan.py receipt). OUT/replay is published only
# when all of that passed (else OUT/replay.failed); it must not exist yet.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); certify=$(cd "$here/.." && pwd)
[[ $# -ge 2 && $# -le 4 ]] || { echo "usage: RUN_SHA256=... replay.sh RUN_JSON OUT [SHARDS] [MB]" >&2; exit 2; }
run=$(realpath "$1"); out=$(realpath -m "$2"); shards=${3:-1}; mb=${4:-12000}
: "${RUN_SHA256:?give the SHA-256 of the run manifest that run.sh printed}"
[[ $shards =~ ^[1-9][0-9]*$ && $mb =~ ^[1-9][0-9]*$ ]] || { echo "refused: SHARDS and MB must be positive numbers" >&2; exit 1; }
rd=$out/replay
[[ -e $rd || -e $rd.failed ]] && { echo "refused: $rd exists (a replay is never written over another)" >&2; exit 1; }
mkdir -p "$out" || exit 1
field() { python3 "$here/plan.py" field "$run" "$RUN_SHA256" "$1"; }
certify_bin=$(field tools.certify.path) && certify_sha=$(field tools.certify.sha256) && tc=$(field toolchain) \
  && seal=$(field seal.path) && seal_sha=$(field seal.sha256) || exit 1
# shellcheck disable=SC2016 # RUNNER is the session's, expanded there.
ERC20_ANY_RUN=$run ERC20_ANY_SHARDS=$shards ERC20_ANY_MB=$mb bash "$certify/admit.sh" replay "$shards" "$mb" -- \
  python3 "$here/confine.py" --seal "$seal" --seal-sha "$seal_sha" --toolchain "$tc" --certify "$certify_bin" \
  --certify-sha "$certify_sha" --out "$rd" -- bash -c '"$RUNNER/erc20_any/session.sh" replay'
rc=$?
[[ $rc == 0 && -s $rd/summary ]] || { echo "refused: the replay did not pass (its files are in $rd.failed)" >&2; exit 1; }
echo "replay done: $rd/summary"
