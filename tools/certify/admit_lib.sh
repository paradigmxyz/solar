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
    local shards=$1 mb=$2 parent pdir ctl own step sdir want got status=0 d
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
    mkdir "$sdir" 2> /dev/null || refuse "cannot create the step cgroup $sdir"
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
    "$@" || status=$?
    # Leave the step (back to the driver's cgroup), kill whatever the replay left running in it (a
    # coordinator that died before its own cleanup leaves its workers), and remove it with what the
    # replay made in it.
    { echo "$BASHPID" > "$cgroot$own/cgroup.procs"; } 2> /dev/null || true
    if grep -qx 'populated 1' "$sdir/cgroup.events" 2> /dev/null; then
        { echo 1 > "$sdir/cgroup.kill"; } 2> /dev/null || true
        for _ in $(seq 100); do
            grep -qx 'populated 1' "$sdir/cgroup.events" 2> /dev/null || break
            sleep 0.02
        done
    fi
    for d in "$sdir"/*/; do
        [[ -d "$d" ]] && rmdir "$d" 2> /dev/null || true
    done
    rmdir "$sdir" 2> /dev/null || echo "certify: warning: cannot remove the step cgroup $sdir" >&2
    return "$status"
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
