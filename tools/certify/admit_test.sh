#!/usr/bin/env bash
# Tests of tools/certify/admit.sh's checks (admit_lib.sh) on fixture cgroup and /proc trees: the lake
# builds' admission refuses a driver outside a capped cgroup (one job included), and the replay's step
# admission refuses without a delegated CERTIFY_CGROUP_PARENT; a valid tree is admitted. The fixture
# trees reach the checks only through this test's own entry (fx: admit_lib.sh with the fixture
# roots), never through admit.sh or scripts/certify, which refuse while a fixture root variable is set.
#   bash tools/certify/admit_test.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tool="$here/admit.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fails=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*" >&2; fails=$((fails + 1)); }
# The test entry: admit_lib.sh's admit_main with the fixture trees as its roots.
cat > "$tmp/fixture_admit.sh" <<EOF
set -euo pipefail
cgroot='$tmp/cg'
proc='$tmp/proc'
source '$here/admit_lib.sh'
admit_main "\$@"
EOF
fx=(bash "$tmp/fixture_admit.sh")
gib=1073741824

# The driver in /run/drv (a leaf of the delegated /run), with memory.max MAX and swap SWAP.
fixture() {
    rm -rf "$tmp/cg" "$tmp/proc"
    mkdir -p "$tmp/cg/run/drv" "$tmp/proc/self"
    printf '0::/run/drv\n' > "$tmp/proc/self/cgroup"
    echo "${1:-$((8 * gib))}" > "$tmp/cg/run/drv/memory.max"
    echo "${2:-0}" > "$tmp/cg/run/drv/memory.swap.max"
    echo "memory pids" > "$tmp/cg/run/cgroup.subtree_control"
}
expect_ok() {
    local name=$1
    shift
    if "$@" > "$tmp/out" 2>&1; then ok "$name"; else cat "$tmp/out" >&2; bad "$name is refused"; fi
}
expect_refused() {
    local name=$1 pat=$2
    shift 2
    if "$@" > "$tmp/out" 2>&1; then
        bad "$name is admitted"
    elif grep -Eq -- "^certify: error: .*($pat)" "$tmp/out"; then
        ok "$name is refused: $(grep -m1 '^certify: error' "$tmp/out")"
    else
        cat "$tmp/out" >&2
        bad "$name is refused without '$pat'"
    fi
}

fixture
expect_ok "one job in a capped cgroup" "${fx[@]}" 1 3000
expect_ok "two jobs that fit" "${fx[@]}" 2 3000
expect_refused "three jobs that do not fit" "need 9000 MB, more than the 8192 MB" "${fx[@]}" 3 3000
fixture max
expect_refused "one job with memory.max max" "is max \(no limit\)" "${fx[@]}" 1 3000
fixture; rm "$tmp/cg/run/drv/memory.max"
expect_refused "one job with no memory.max" "cannot read .*memory.max" "${fx[@]}" 1 3000
fixture 8G
expect_refused "a memory.max that is not a byte count" "holds no byte count: 8G" "${fx[@]}" 1 3000
fixture "" max
expect_refused "one job that may swap" "memory.swap.max is max, not 0" "${fx[@]}" 1 3000
fixture "" 1048576
expect_refused "one job with some swap" "memory.swap.max is 1048576, not 0" "${fx[@]}" 1 3000
fixture; rm "$tmp/cg/run/drv/memory.swap.max"
expect_refused "one job with no memory.swap.max" "cannot read .*memory.swap.max" "${fx[@]}" 1 3000
fixture; printf '1:name=systemd:/run/drv\n' > "$tmp/proc/self/cgroup"
expect_refused "a driver outside cgroup v2" "no cgroup v2 entry" "${fx[@]}" 1 3000
fixture; printf '0::/\n' > "$tmp/proc/self/cgroup"
expect_refused "a driver in the root cgroup" "runs in the root cgroup" "${fx[@]}" 1 3000
expect_refused "a malformed job count" "CERTIFY_LAKE_JOBS must be a positive integer" "${fx[@]}" 0 3000

# The replay's step: refused without delegation, and never runs its command then.
fixture
expect_refused "a replay without CERTIFY_CGROUP_PARENT" "CERTIFY_CGROUP_PARENT is not set" \
    env -u CERTIFY_CGROUP_PARENT "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
expect_refused "a replay under a relative parent" "is not an absolute cgroup path" \
    env CERTIFY_CGROUP_PARENT=run "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
expect_refused "a replay under a missing parent" "no cgroup" \
    env CERTIFY_CGROUP_PARENT=/nope "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
echo "pids" > "$tmp/cg/run/cgroup.subtree_control"
expect_refused "a replay under a parent that does not delegate memory" "does not enable memory" \
    env CERTIFY_CGROUP_PARENT=/run "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
fixture; mkdir -p "$tmp/cg/other"; echo memory > "$tmp/cg/other/cgroup.subtree_control"
expect_refused "a replay under a parent the driver is not inside" "is not inside CERTIFY_CGROUP_PARENT /other" \
    env CERTIFY_CGROUP_PARENT=/other "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
fixture
# In the fixture the step's files are plain files and the move cannot be read back: the process is
# never in its step, so the command does not run.
expect_refused "a replay whose move into its step does not read back" "cannot read the cgroup of the replay|is not in .*certify-replay" \
    env CERTIFY_CGROUP_PARENT=/run "${fx[@]}" replay 2 3000 -- touch "$tmp/ran"
if [[ -e "$tmp/ran" ]]; then bad "a refused replay ran its command"; else ok "no refused replay ran its command"; fi
step="$(ls -d "$tmp"/cg/run/certify-replay-* 2> /dev/null | head -1)"
if [[ -n "$step" && "$(cat "$step/memory.max")" == $(((2 * 3000 + 1024) * 1048576)) && "$(cat "$step/memory.swap.max")" == 0 ]]; then
    ok "the step was capped at 2 x 3000 MB + 1024 MB without swap before the move"
else
    bad "the step was not capped as required"
fi
expect_refused "a malformed replay command line" "usage: admit.sh replay" env CERTIFY_CGROUP_PARENT=/run "${fx[@]}" replay 2 3000 touch x

# The production entries read only the system's cgroups: with any fixture root variable set, on a
# fixture tree that would admit the run, admit.sh and the replay's step refuse, and the replay's
# command never runs; so does scripts/certify, before anything else.
fixture
for var in CERTIFY_CGROUP_ROOT CERTIFY_PROC_ROOT CERTIFY_TEST_CGROUP_ROOT CERTIFY_TEST_PROC_ROOT; do
    case $var in *PROC*) val="$tmp/proc" ;; *) val="$tmp/cg" ;; esac
    expect_refused "admit.sh with $var set" "$var is set" env "$var=$val" bash "$tool" 1 3000
    expect_refused "admit.sh replay with $var set" "$var is set"         env "$var=$val" CERTIFY_CGROUP_PARENT=/run bash "$tool" replay 2 3000 -- touch "$tmp/ran-prod"
    expect_refused "scripts/certify with $var set" "$var is set" env "$var=$val" bash "$here/../../scripts/certify"
done
if [[ -e "$tmp/ran-prod" ]]; then bad "a production replay ran its command on a fixture"; else ok "no production replay ran its command on a fixture"; fi

# On the system's cgroups, given a delegated CERTIFY_CGROUP_PARENT this test runs inside: a replay
# ended by TERM, INT or HUP while its command and a worker (in a cgroup of its own below the step)
# run kills both, removes its step and ends with that signal. The replay starts with INT at its
# default disposition, as from a terminal, rather than ignored as a background job's.
if [[ -n "${CERTIFY_CGROUP_PARENT:-}" ]]; then
    for sig in TERM INT HUP; do
        rm -f "$tmp/ready" "$tmp/worker"
        env --default-signal=INT bash "$tool" replay 1 64 -- bash -c '
            d=/sys/fs/cgroup$(sed -n "s/^0:://p" /proc/self/cgroup)
            mkdir "$d/worker"
            sleep 600 &
            echo $! > "$d/worker/cgroup.procs"
            echo $! > "$1/worker"
            touch "$1/ready"
            wait' _ "$tmp" > "$tmp/out" 2>&1 &
        wrapper=$!
        for _ in $(seq 500); do
            [[ -e "$tmp/ready" ]] && break
            sleep 0.01
        done
        step="/sys/fs/cgroup${CERTIFY_CGROUP_PARENT%/}/certify-replay-$wrapper"
        [[ -d "$step/worker" ]] || bad "$sig: the replay did not start its worker in $step/worker"
        kill -s "$sig" "$wrapper" 2> /dev/null || true
        status=0
        wait "$wrapper" || status=$?
        worker="$(cat "$tmp/worker" 2> /dev/null || true)"
        if [[ $status -ne $((128 + $(kill -l "$sig"))) ]]; then
            cat "$tmp/out" >&2
            bad "$sig: the replay ended with status $status, not $((128 + $(kill -l "$sig")))"
        elif [[ -n "$worker" ]] && kill -0 "$worker" 2> /dev/null; then
            bad "$sig: the replay's worker $worker is still running"
            kill -s KILL "$worker" 2> /dev/null || true
        elif [[ -d "$step" ]]; then
            bad "$sig: the step $step is still there"
        else
            ok "a replay ended by $sig left no process and no step, status $status"
        fi
    done
    # A replay cancelled between making its step and recording it: this test's own entry (admit_lib.sh
    # on the system's cgroups, with a replay_made_hook that holds the replay in that window) gets
    # TERM, INT or HUP there. It ends with that signal, never runs its command, and leaves no step.
    cat > "$tmp/window_admit.sh" <<EOF
set -euo pipefail
cgroot=/sys/fs/cgroup
proc=/proc
source '$here/admit_lib.sh'
replay_made_hook() { touch '$tmp/made'; sleep 1; }
admit_main "\$@"
EOF
    for sig in TERM INT HUP; do
        rm -f "$tmp/made" "$tmp/ran-window"
        env --default-signal=INT bash "$tmp/window_admit.sh" replay 1 64 -- touch "$tmp/ran-window" > "$tmp/out" 2>&1 &
        wrapper=$!
        for _ in $(seq 500); do
            [[ -e "$tmp/made" ]] && break
            sleep 0.01
        done
        step="/sys/fs/cgroup${CERTIFY_CGROUP_PARENT%/}/certify-replay-$wrapper"
        [[ -e "$tmp/made" && -d "$step" ]] || bad "$sig: the replay did not reach the window after making $step"
        kill -s "$sig" "$wrapper" 2> /dev/null || true
        status=0
        wait "$wrapper" || status=$?
        if [[ $status -ne $((128 + $(kill -l "$sig"))) ]]; then
            cat "$tmp/out" >&2
            bad "$sig in the window: the replay ended with status $status, not $((128 + $(kill -l "$sig")))"
        elif [[ -e "$tmp/ran-window" ]]; then
            bad "$sig in the window: the cancelled replay ran its command"
        elif [[ -d "$step" ]]; then
            bad "$sig in the window: the step $step is still there"
            rmdir "$step" 2> /dev/null || true
        else
            ok "a replay cancelled by $sig between making its step and recording it left no step, status $status"
        fi
    done
    # admit.sh never runs a replay_made_hook from its environment: admit_lib.sh's own no-op wins.
    rm -f "$tmp/hooked"
    if env "BASH_FUNC_replay_made_hook%%=() { touch '$tmp/hooked'; }" bash "$tool" replay 1 64 -- true > "$tmp/out" 2>&1 &&
        [[ ! -e "$tmp/hooked" ]]; then
        ok "admit.sh ignores a replay_made_hook from its environment"
    else
        cat "$tmp/out" >&2
        bad "admit.sh ran a replay_made_hook from its environment, or its replay failed"
    fi
else
    echo "skip: the replay signal cases need a delegated CERTIFY_CGROUP_PARENT this test runs inside"
fi

if [[ $fails -ne 0 ]]; then
    echo "admit tests: $fails failed" >&2
    exit 1
fi
echo "admit tests: all passed"
