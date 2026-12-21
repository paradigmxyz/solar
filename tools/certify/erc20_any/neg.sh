#!/usr/bin/env bash
# Mutation negatives for erc20_any, bound to the run check-final accepted and judged fail-closed.
#
#   RUN_SHA256=... tools/certify/erc20_any/neg.sh RUN_JSON OUT
#
# RUN_JSON is run.sh's run manifest (OUT/session/run.json) and RUN_SHA256 (required) its SHA-256.
# The negatives run in confine.py's private session over the manifest's sealed snapshot, toolchain
# and certify executable (session.sh neg), published to OUT/neg only when the judge accepts every
# case and the session's copies held (else OUT/neg.failed); OUT/neg must
# not exist yet. In the session the checkout must be the run's (plan.py verify: the session's
# outputs, the checkout's inputs and the sealed snapshot) before the cases and again after them;
# the fresh emit is the run's (beside the manifest). The Lean cases import from the sealed
# snapshot alone, and so run the code of the modules they import; they are not part of the claim. Each case runs under GNU time with its log and time file and one JSON line
# (name, kind, exit, log, time, src with its SHA-256 and stamp just before the run) in
# results.jsonl; neg_check.py then judges them all against its table and the session exits with
# its status. The Lean cases' sources are neg_check.py's, written read-only; a Lean case counts
# only when its source is still that generated case, unchanged since it was recorded. A case
# counts only when it fails with exit 1 and exactly one error, the mutation's intended diagnostic
# at the intended position (the proof term of the case's one example, or its decide tactic), and
# no sign of a resource limit, a signal or a setup error; a control counts only when it passes
# cleanly; a missing or repeated case fails the run.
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
run=$(realpath "$1"); out=$(realpath -m "$2")
: "${RUN_SHA256:?give the SHA-256 of the run manifest that run.sh printed}"
d=$out/neg
[[ -e $d || -e $d.failed ]] && { echo "refused: $d exists (negatives are never written over others)" >&2; exit 1; }
{ mkdir -p "$out" 2> /dev/null && [[ -w $out ]]; } || { echo "refused: $out is not writable" >&2; exit 1; }
field() { python3 -I "$here/plan.py" field "$run" "$RUN_SHA256" "$1"; }
certify_bin=$(field tools.certify.path) && certify_sha=$(field tools.certify.sha256) && tc=$(field toolchain) \
  && seal=$(field seal.path) && seal_sha=$(field seal.sha256) || exit 1
# shellcheck disable=SC2016 # RUNNER is the session's, expanded there.
ERC20_ANY_RUN=$run python3 -I "$here/confine.py" --seal "$seal" --seal-sha "$seal_sha" --toolchain "$tc" \
  --certify "$certify_bin" --certify-sha "$certify_sha" --out "$d" -- bash -c '"$RUNNER/erc20_any/session.sh" neg'
rc=$?
[[ -s $d/results ]] && cat "$d/results"
[[ -s $d.failed/results ]] && cat "$d.failed/results"
exit "$rc"
