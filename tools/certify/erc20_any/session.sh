#!/usr/bin/env bash
# The steps of an erc20_any run that read the sealed snapshot, run only inside confine.py's private
# session (ERC20_ANY_CONFINED): run.sh, replay.sh and neg.sh start it as
#
#   confine.py ... --out DIR -- bash -c '"$RUNNER/erc20_any/session.sh" run|replay|neg'
#
# and run.sh's confine.py --gen runs its gen mode first, as a step of its own.
#
# so this script, plan.py, gen.py and neg_check.py are read from the session's read-only copy of
# the runner (RUNNER), lean and certify from its copies (LEAN, CERTIFY) and every import from its
# copy of the sealed snapshot (LEAN_PATH, LEAN_SYSROOT). Each mode writes only to WORK, which
# confine.py publishes to DIR when this script exits 0 and the copies held.
#
# gen (confine.py --gen; ERC20_ANY_LEAN, ERC20_ANY_FLAT_SHA; SOLAR and SRC, the session's sealed
#   copies of solar and the flattened port): the emit, SOLAR run with an empty environment but
#   PATH on SRC/UniswapV2ERC20.sol alone, from SRC, with gen.py --options, to WORK/fresh.json; then
#   gen.py --check --flat on that same copy, which writes the statement module it generated to
#   WORK/Statement.lean; in a PID namespace of its own whose only writable place is a fresh tmpfs.
#   confine.py copies its outputs (fresh.json, Statement.lean, gen_check.log and .time, steps)
#   into run's WORK.
# run (run.sh; ERC20_ANY_LEAN, _SEAL_SHA, _PINS, _PINS_SHA, _CERTIFY_SHA, _SOLAR): on gen's
#   outputs, the sources of the binding (plan.py bind), the claim's environment
#   (plan.py claim-env) and the claim (plan.py claim) of that text; plan.py preflight; then the
#   steps that run Lean, in this order:
#   - check-final (certify, which reads the snapshot's modules as data);
#   - the binding and the listing of the claim's environment, each a lean process that imports
#     Lean alone and reads the modules it checks as data (loadExts := false), so no code of the
#     snapshot's modules runs;
#   - plan.py pinned: every module of that environment, each file Lean opens for it (.olean,
#     .olean.private, .olean.server, .ir, .ir.sig), is the base pins' or the recorded toolchain's;
#   - only then the claim, the one lean process that imports modules and so runs their code
#     (initializers, macros, elaborators): pinned modules and the toolchain alone;
#   and the run manifest (plan.py write, whose SHA-256 is the only output on stdout).
# replay (replay.sh; ERC20_ANY_RUN, RUN_SHA256, ERC20_ANY_SHARDS, _MB): the kernel replay of the
#   manifest's closure (certify replay) between two plan.py verify, checked by plan.py closure and
#   receipt; WORK/summary.
# neg (neg.sh; ERC20_ANY_RUN, RUN_SHA256): the negatives, judged by neg_check.py.
# shellcheck disable=SC2153 # RUNNER, LEAN, CERTIFY, TC, WORK, SEALED_ROOT, SOLAR and SRC are confine.py's.
set -uo pipefail
[[ ${ERC20_ANY_CONFINED:-} == 1 && -n ${WORK:-} && -n ${RUNNER:-} ]] || {
  echo "refused: session.sh runs only inside confine.py's session" >&2; exit 1; }
here=$RUNNER/erc20_any; w=$WORK; name=erc20_any
plan() { python3 "$here/plan.py" "$@"; }
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing" >&2; exit 1; }
# step NAME CMD...: CMD with its output to WORK/NAME.log. STDOUT=FILE sends its stdout to FILE alone.
step() { local n=$1; shift
  if [[ -n ${STDOUT:-} ]]; then /usr/bin/time -v -o "$w/$n.time" "$@" > "$STDOUT" 2> "$w/$n.log"
  else /usr/bin/time -v -o "$w/$n.time" "$@" > "$w/$n.log" 2>&1; fi
  local rc=$?
  echo "$n exit=$rc peak_rss_kb=$(awk '/Maximum resident/{print $NF}' "$w/$n.time") $(date -u +%FT%TZ)" >> "$w/steps"
  return $rc; }

gen() {
  local lean=$ERC20_ANY_LEAN src=$SRC/UniswapV2ERC20.sol opts
  [[ $(sha256sum < "$src" | cut -c1-64) == "$ERC20_ANY_FLAT_SHA" ]] || { echo "refused: the sealed flattened port is not the run's" >&2; exit 1; }
  mapfile -t opts < <(python3 -I "$here/gen.py" --options) && (( ${#opts[@]} )) || exit 1
  # The emit: the sealed solar on the sealed copy alone, from its directory, with no variable of
  # the caller's environment.
  (cd "$SRC" && env -i PATH=/usr/bin:/bin "$SOLAR" "${opts[@]}" --emit bin-runtime UniswapV2ERC20.sol) > "$w/fresh.json" || {
    echo "refused: solar did not compile the sealed flattened port" >&2; exit 1; }
  [[ $(sha256sum < "$src" | cut -c1-64) == "$ERC20_ANY_FLAT_SHA" ]] || { echo "refused: the sealed flattened port changed" >&2; exit 1; }
  cd "$lean" || exit 1
  step gen_check env "FLAT_SHA256=$ERC20_ANY_FLAT_SHA" python3 -I "$here/gen.py" "$lean" "$w/fresh.json" "$name" \
    --flat "$src" --check --statement-out "$w/Statement.lean" || {
    cat "$w/gen_check.log" >&2; echo "refused: the generated modules are not this run's" >&2; exit 1; }
}

run() {
  local lean=$ERC20_ANY_LEAN
  [[ -f $w/Statement.lean && -f $w/gen_check.log ]] || { echo "refused: no generation step ran (confine.py --gen)" >&2; exit 1; }
  cp "$ERC20_ANY_PINS" "$w/pins" || exit 1
  cd "$lean" || exit 1
  plan bind "$w/fresh.json" "$w/Statement.lean" > "$w/bind.lean" || exit 1
  plan claim-env "$w/fresh.json" "$w/Statement.lean" --pins "$w/pins" > "$w/claim_env.lean" || exit 1
  plan claim "$w/fresh.json" "$w/Statement.lean" --pins "$w/pins" > "$w/claim.lean" || exit 1
  step preflight python3 "$here/plan.py" preflight "$w/seal.json" "$ERC20_ANY_SEAL_SHA" "$w/toolchain.files" || {
    cat "$w/preflight.log" >&2; exit 1; }
  # check-final: the published theorem's type is exactly the statement module's Statement, that
  # module imports no proof module, and its axioms are propext, Classical.choice and Quot.sound.
  STDOUT=$w/check_final.json step check_final "$CERTIFY" check-final "$name" "$name.Proof" || {
    cat "$w/check_final.log" "$w/check_final.json" >&2; exit 1; }
  step bind "$LEAN" "$w/bind.lean" || {
    cat "$w/bind.log" >&2; echo "refused: the checked statement does not make the claim of this run's emit" >&2; exit 1; }
  step claim_env "$LEAN" "$w/claim_env.lean" || {
    cat "$w/claim_env.log" >&2; echo "refused: cannot list the claim's environment" >&2; exit 1; }
  step pinned python3 "$here/plan.py" pinned "$w/claim_env.log" --pins "$w/pins" --pins-sha "$ERC20_ANY_PINS_SHA" \
    --seal "$w/seal.json" --seal-sha "$ERC20_ANY_SEAL_SHA" --toolchain-files "$w/toolchain.files" || {
    cat "$w/pinned.log" >&2; echo "refused: the claim would import modules that are not pinned" >&2; exit 1; }
  step claim "$LEAN" "$w/claim.lean" || {
    cat "$w/claim.log" >&2; echo "refused: the claim does not elaborate from the pinned modules alone" >&2; exit 1; }
  plan write "$lean" "$w" --fresh "$w/fresh.json" --statement "$w/Statement.lean" \
    --check-final "$w/check_final.json" --bind "$w/bind.lean" --bind-log "$w/bind.log" --bind-time "$w/bind.time" \
    --claim "$w/claim.lean" --claim-log "$w/claim.log" --claim-time "$w/claim.time" \
    --claim-env "$w/claim_env.lean" --claim-env-log "$w/claim_env.log" --claim-env-time "$w/claim_env.time" \
    --gen-check "$w/gen_check.log" --gen-check-time "$w/gen_check.time" \
    --pins "$w/pins" --pins-sha "$ERC20_ANY_PINS_SHA" --toolchain-files "$w/toolchain.files" \
    --runner-files "$w/runner.files" --session "$w/confine.json" \
    --seal "$w/seal.json" --seal-sha "$ERC20_ANY_SEAL_SHA" --certify-sha "$ERC20_ANY_CERTIFY_SHA" \
    --solar "$ERC20_ANY_SOLAR"
}

replay() {
  local run=$ERC20_ANY_RUN shards=$ERC20_ANY_SHARDS mb=$ERC20_ANY_MB mod thm stmt rc
  field() { plan field "$run" "$RUN_SHA256" "$1"; }
  plan verify "$run" "$RUN_SHA256" --root "$SEALED_ROOT" > "$w/verify.before" || { echo "refused: the checkout is not the run's" >&2; exit 1; }
  mod=$(field replay.module) && thm=$(field replay.theorem) && stmt=$(field replay.statement) || exit 1
  "$CERTIFY" check-final --closure "$mod" > "$w/closure.modules.json" 2> "$w/closure.modules.err" || {
    cat "$w/closure.modules.err" >&2; echo "refused: cannot list the closure of $mod" >&2; exit 1; }
  plan closure "$run" "$RUN_SHA256" "$w/closure.modules.json" || exit 1
  local prefix=$w/closure
  echo "kernel replay of the closure of $thm (run manifest $RUN_SHA256): $shards shard(s) of $mb MiB" | tee "$w/summary"
  /usr/bin/time -v -o "$w/replay.time" "$CERTIFY" replay "$mod" "$thm" "$stmt" "$prefix" \
    --receipt "$w/receipt.json" --toolchain "$TC" --shards "$shards" --memory "$mb" \
    > "$prefix.json" 2> "$prefix.err"
  rc=$?
  grep -h -E '^(ADMITTED|CLOSURE|AXIOMS|SHARD|REPLAYED|replay:)' "$prefix".*-of-"$shards".out 2>/dev/null | tee -a "$w/summary"
  python3 -c 'import json, sys; r = json.load(open(sys.argv[1])); print(r.get("message") or "certify replay: " + r.get("error", ""))' \
    "$prefix.json" 2>/dev/null | tee -a "$w/summary" || cat "$prefix.json" "$prefix.err" >&2
  echo "replay exit=$rc peak_rss_kb=$(awk '/Maximum resident/{print $NF}' "$w/replay.time")" | tee -a "$w/summary"
  plan verify "$run" "$RUN_SHA256" --root "$SEALED_ROOT" > "$w/verify.after" || { echo "refused: the run's files changed during the replay" | tee -a "$w/summary"; exit 1; }
  [[ $rc == 0 && -s $w/receipt.json ]] || { echo "refused: the closure of $mod is not accounted for" | tee -a "$w/summary"; exit 1; }
  plan receipt "$run" "$RUN_SHA256" "$w/receipt.json" | tee -a "$w/summary"; [[ ${PIPESTATUS[0]} == 0 ]] || exit 1
  echo "replay done: $thm, run manifest $RUN_SHA256" | tee -a "$w/summary"
}

neg() {
  local run=$ERC20_ANY_RUN lean fresh flat flat_sha results cases n
  field() { plan field "$run" "$RUN_SHA256" "$1"; }
  plan verify "$run" "$RUN_SHA256" --root "$SEALED_ROOT" > "$w/verify.before" || { echo "refused: the checkout is not the run's" >&2; exit 1; }
  lean=$(field lean_dir) || exit 1
  fresh=$(dirname "$run")/fresh.json
  flat=scripts/verify/uniswap-v2/UniswapV2ERC20.sol
  flat_sha=$(plan digest "$run" "$RUN_SHA256" "$flat") || exit 1
  cd "$lean" || exit 1
  results=$w/results.jsonl; : > "$results"
  sha() { sha256sum < "$1" | cut -c1-64; }
  # timed NAME KIND SRC CMD...: CMD under GNU time, its output to WORK/NAME.log, and its result
  # line. SRC is the Lean case's source (where its error must be), empty for a gen case; its
  # SHA-256 and stamp are recorded just before CMD runs.
  timed() { local n=$1 kind=$2 src=$3 pre='{}'; shift 3
    if [[ -n $src ]]; then pre=$(python3 "$here/neg_check.py" stamp "$src") || exit 1; fi
    /usr/bin/time -v -o "$w/$n.time" "$@" > "$w/$n.log" 2>&1; local rc=$?
    python3 -c 'import json, sys; print(json.dumps(dict(zip(["name", "kind", "exit", "log", "time", "src"], sys.argv[2:]), **json.loads(sys.argv[1]))))' \
      "$pre" "$n" "$kind" "$rc" "$w/$n.log" "$w/$n.time" "$src" >> "$results" || exit 1; }
  # The Lean cases: neg_check.py writes each, read-only and created exclusively, from its table,
  # and judges each against those bytes and its intended position.
  python3 "$here/neg_check.py" write "$w" > "$w/cases" || exit 1
  mapfile -t cases < "$w/cases"
  for n in "${cases[@]}"; do
    timed "$n" lean "$w/$n.lean" "$LEAN" "$w/$n.lean"
  done
  # The gen cases: gen.py --check writes nothing. The control must accept the run's generation.
  gen() { local n=$1 emit=$2 fs=$3
    FLAT_SHA256=$fs timed "$n" gen "" python3 "$here/gen.py" "$lean" "$emit" "$name" --check; }
  gen gen_control "$fresh" "$flat_sha"
  python3 - "$fresh" "$w/fresh-mut.json" <<'EOF' || exit 1
import json, sys
j = json.load(open(sys.argv[1]))
for k, v in j["contracts"].items():
    if k.endswith(":UniswapV2ERC20"):
        h = v["bin-runtime"]; v["bin-runtime"] = ("61" if h[:2] != "61" else "60") + h[2:]
json.dump(j, open(sys.argv[2], "w"))
EOF
  gen gen_mutated_emit "$w/fresh-mut.json" "$flat_sha"
  # The source cases: one byte of a file flipped in place, then restored from its copy and
  # checked against its digest (on exit too, by the trap).
  pending=; pending_sha=; pending_orig=
  restore() { [[ -n $pending ]] || return 0
    cp "$pending_orig" "$pending" && [[ $(sha "$pending") == "$pending_sha" ]] || {
      echo "refused: $pending was not restored (its copy is $pending_orig)" >&2; return 1; }
    pending=; }
  trap 'restore || exit 1' EXIT
  mut() { local n=$1 f=$2 own_flat=${3:-}
    pending_sha=$(sha "$f") && pending_orig=$w/$n.orig && cp "$f" "$pending_orig" || exit 1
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
  plan verify "$run" "$RUN_SHA256" --root "$SEALED_ROOT" > "$w/verify.after" || { echo "refused: the checkout is not the run's after the negatives" >&2; exit 1; }
  python3 "$here/neg_check.py" "$results" | tee "$w/results"
  return "${PIPESTATUS[0]}"
}

case ${1:-} in
  gen | run | replay | neg) "$1" ;;
  *) echo "usage: session.sh gen|run|replay|neg (inside confine.py's session)" >&2; exit 2 ;;
esac
