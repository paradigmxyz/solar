# shellcheck shell=bash
# The checks of tools/certify/admit.sh, as functions on the cgroup v2 root $cgroot and the /proc root
# $proc, which the caller sets: admit.sh sets the system's (/sys/fs/cgroup, /proc) and is the only
# entry the driver runs; admit_test.sh alone sets fixture trees. Each check refuses (exit 1) with a
# message naming what it cannot read or what is not as required. admit_main ARGS... is admit.sh's
# command line.
mib=1048576

refuse() { echo "certify: error: $*" >&2; exit 1; }

# The cgroup v2 path of a pid (or self): its "0::PATH" line.
pid_cgroup() {
    local line
    [[ -r "$proc/$1/cgroup" ]] || return 1
    while IFS= read -r line; do
        if [[ "$line" == 0::/* ]]; then
            printf '%s\n' "${line#0::}"
            return 0
        fi
    done < "$proc/$1/cgroup"
    return 1
}

builds() {
    local jobs=$1 mb=$2 path file limit swap need
    [[ "$jobs" =~ ^[1-9][0-9]*$ ]] || refuse "CERTIFY_LAKE_JOBS must be a positive integer"
    [[ "$mb" =~ ^[1-9][0-9]*$ ]] || refuse "LEAN_MEMORY must be a positive integer"
    path="$(pid_cgroup self)" ||
        refuse "CERTIFY_LAKE_JOBS=$jobs: no cgroup v2 entry in $proc/self/cgroup, so no memory limit to admit against"
    [[ "$path" != / ]] || refuse "CERTIFY_LAKE_JOBS=$jobs: the driver runs in the root cgroup, which has no memory limit"
    file="$cgroot${path%/}/memory.max"
    limit="$(cat "$file" 2> /dev/null)" || refuse "CERTIFY_LAKE_JOBS=$jobs: cannot read $file, so no memory limit to admit against"
    [[ "$limit" != max ]] || refuse "CERTIFY_LAKE_JOBS=$jobs: $file is max (no limit), so nothing bounds $jobs Lean processes of $mb MB"
    [[ "$limit" =~ ^[0-9]+$ ]] || refuse "CERTIFY_LAKE_JOBS=$jobs: $file holds no byte count: $limit"
    need=$((jobs * mb * mib))
    [[ $need -le $limit ]] ||
        refuse "CERTIFY_LAKE_JOBS=$jobs: $jobs Lean processes of $mb MB (LEAN_MEMORY) need $((need / mib)) MB, more than the $((limit / mib)) MB of $file"
    swap="$(cat "$cgroot${path%/}/memory.swap.max" 2> /dev/null)" ||
        refuse "CERTIFY_LAKE_JOBS=$jobs: cannot read $cgroot${path%/}/memory.swap.max"
    [[ "$swap" == 0 ]] || refuse "CERTIFY_LAKE_JOBS=$jobs: $cgroot${path%/}/memory.swap.max is $swap, not 0: Lean may not swap"
}

replay() {
    [[ $# -ge 4 && "$3" == -- ]] || refuse "usage: admit.sh replay SHARDS MB -- COMMAND..."
    local shards=$1 mb=$2 parent pdir ctl own step sdir want got pid status=0
    shift 3
    [[ "$shards" =~ ^[1-9][0-9]*$ ]] || refuse "CERTIFY_REPLAY_SHARDS must be a positive integer"
    [[ "$mb" =~ ^[1-9][0-9]*$ ]] || refuse "CERTIFY_REPLAY_MEMORY must be a positive integer"
    parent="${CERTIFY_CGROUP_PARENT:-}"
    [[ -n "$parent" ]] ||
        refuse "CERTIFY_CGROUP_PARENT is not set: the kernel replay runs only in a step cgroup of a delegated cgroup, never uncapped"
    [[ "$parent" == /* && "$parent" != / && "/$parent/" != */../* ]] ||
        refuse "CERTIFY_CGROUP_PARENT '$parent' is not an absolute cgroup path below the root"
    parent="${parent%/}"
    pdir="$cgroot$parent"
    [[ -d "$pdir" ]] || refuse "CERTIFY_CGROUP_PARENT: no cgroup $pdir"
    ctl="$(cat "$pdir/cgroup.subtree_control" 2> /dev/null)" || refuse "cannot read $pdir/cgroup.subtree_control"
    [[ " $ctl " == *" memory "* ]] || refuse "$pdir/cgroup.subtree_control does not enable memory for its children: '$ctl'"
    own="$(pid_cgroup self)" || refuse "no cgroup v2 entry in $proc/self/cgroup"
    [[ "$own/" == "$parent/"* && "$own" != "$parent" ]] ||
        refuse "the driver's cgroup $own is not inside CERTIFY_CGROUP_PARENT $parent, so it cannot move the replay there"
    step="$parent/certify-replay-$$"
    sdir="$cgroot$step"
    # From here on every way out removes the step: a refusal or any other exit (EXIT), and TERM, INT
    # or HUP, which then end this process with that signal (status 128 + its number). The step is
    # made with those signals deferred, so that when their traps run it is either not made or
    # recorded in replay_step; a signal between the mkdir and the record would otherwise find no
    # step to remove and leave it behind, empty. A step that cannot be made is never recorded, so
    # the cleanup never removes a cgroup this process did not create.
    replay_home=$own
    replay_traps="$(trap -p EXIT TERM INT HUP)"
    replay_deferred=
    trap 'replay_deferred=${replay_deferred:-TERM}' TERM
    trap 'replay_deferred=${replay_deferred:-INT}' INT
    trap 'replay_deferred=${replay_deferred:-HUP}' HUP
    trap replay_cleanup EXIT
    if mkdir "$sdir" 2> /dev/null; then
        replay_made_hook "$sdir"
        replay_step=$sdir
    fi
    trap 'replay_signal TERM' TERM
    trap 'replay_signal INT' INT
    trap 'replay_signal HUP' HUP
    [[ -z "$replay_deferred" ]] || replay_signal "$replay_deferred"
    [[ -n "$replay_step" ]] || refuse "cannot create the step cgroup $sdir"
    want=$(((shards * mb + 1024) * mib))
    { echo "$want" > "$sdir/memory.max"; } 2> /dev/null || refuse "cannot write $sdir/memory.max"
    { echo 0 > "$sdir/memory.swap.max"; } 2> /dev/null || refuse "cannot write $sdir/memory.swap.max"
    got="$(cat "$sdir/memory.max" 2> /dev/null)" || refuse "cannot read $sdir/memory.max"
    [[ "$got" == "$want" ]] || refuse "$sdir/memory.max reads back '$got', not $want"
    got="$(cat "$sdir/memory.swap.max" 2> /dev/null)" || refuse "cannot read $sdir/memory.swap.max"
    [[ "$got" == 0 ]] || refuse "$sdir/memory.swap.max reads back '$got', not 0"
    { echo "$BASHPID" > "$sdir/cgroup.procs"; } 2> /dev/null || refuse "cannot move the replay into $step"
    got="$(pid_cgroup "$BASHPID")" || refuse "cannot read the cgroup of the replay's process $BASHPID"
    [[ "$got" == "$step" ]] || refuse "the replay's process is in $got, not its step cgroup $step"
    echo "replay admitted: $step, memory.max $want ($shards x $mb MB + 1024 MB), memory.swap.max 0" >&2
    # The command runs in the background so that a signal interrupts the wait and its trap runs at
    # once, rather than after the command returns; it keeps this process's standard input.
    "$@" <&0 &
    pid=$!
    wait "$pid" || status=$?
    replay_cleanup
    replay_step=
    trap - EXIT TERM INT HUP
    eval "$replay_traps"
    return "$status"
}

# The replay's step cgroup (empty until replay made it) and the driver's cgroup it moves back to,
# global for the traps, which run outside replay's scope; and the traps replay replaced.
replay_step=
replay_home=
replay_traps=
# The first of TERM, INT and HUP that came while replay made its step, which it acts on once the
# step is recorded.
replay_deferred=

# Runs between the step's mkdir and its record, with TERM, INT and HUP deferred: a no-op here and in
# admit.sh. Only admit_test.sh's own entry redefines it, to hold a replay in that window.
replay_made_hook() { :; }

# Leave the step (back to the driver's cgroup), kill whatever is left running in it (the command,
# and a coordinator's workers when it died before its own cleanup), and remove it with the cgroups
# made in it, deepest first. A no-op once the step is gone, so every trap and the normal exit can
# run it, and it removes a step that setup left half made.
replay_cleanup() {
    local sdir=$replay_step d
    [[ -n "$sdir" && -d "$sdir" ]] || return 0
    { echo "$BASHPID" > "$cgroot$replay_home/cgroup.procs"; } 2> /dev/null || true
    if grep -qx 'populated 1' "$sdir/cgroup.events" 2> /dev/null; then
        { echo 1 > "$sdir/cgroup.kill"; } 2> /dev/null || true
        for _ in $(seq 100); do
            grep -qx 'populated 1' "$sdir/cgroup.events" 2> /dev/null || break
            sleep 0.02
        done
    fi
    while IFS= read -r d; do
        rmdir "$d" 2> /dev/null || true
    done < <(find "$sdir" -mindepth 1 -depth -type d 2> /dev/null)
    rmdir "$sdir" 2> /dev/null || echo "certify: warning: cannot remove the step cgroup $sdir" >&2
}

# A signal SIG ends the replay: clean up, put the caller's traps back and end this process with SIG
# itself, so whoever waits for it sees the signal (a shell reports 128 + its number).
replay_signal() {
    replay_cleanup
    replay_step=
    trap - EXIT TERM INT HUP
    eval "$replay_traps"
    kill -s "$1" "$BASHPID"
    exit $((128 + $(kill -l "$1")))
}

admit_main() {
    [[ $# -ge 1 ]] || refuse "usage: admit.sh JOBS MB | admit.sh replay SHARDS MB -- COMMAND..."
    if [[ "$1" == replay ]]; then
        shift
        replay "$@"
    else
        [[ $# -eq 2 ]] || refuse "usage: admit.sh JOBS MB | admit.sh replay SHARDS MB -- COMMAND..."
        builds "$1" "$2"
    fi
}
