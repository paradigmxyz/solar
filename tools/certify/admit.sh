#!/usr/bin/env bash
# The memory admission of a certify run (cgroup v2). Every subcommand fails closed: anything it
# cannot read, or that is not what it requires, refuses (exit 1) with a message naming it.
#
#   tools/certify/admit.sh JOBS MB
#       The lake builds of a run, JOBS Lean processes of MB megabytes at once: admitted only inside
#       a cgroup that caps them. The driver's own cgroup (its "0::PATH" line in /proc/self/cgroup)
#       must have a memory.max that is a byte count (never "max") of at least JOBS * MB MiB and a
#       memory.swap.max of 0. One job is checked like any other.
#   tools/certify/admit.sh replay SHARDS MB -- COMMAND...
#       The kernel replay (solidity-lean's certify replay, which COMMAND runs with --memory MB) in a
#       step cgroup of its own: CERTIFY_CGROUP_PARENT names a delegated cgroup (an absolute cgroup
#       path the driver's user owns, with memory in its cgroup.subtree_control, and the driver's
#       own cgroup inside it). The step CERTIFY_CGROUP_PARENT/certify-replay-PID gets memory.max
#       SHARDS * MB MiB plus 1024 MiB for the replay's coordinator and its launcher, and
#       memory.swap.max 0, both read back; this process moves into it and checks
#       that it is there, then runs COMMAND, whose replay checks its cgroup again, delegates in it
#       and caps each shard at MB MiB (Certify/README.md in solidity-lean). However it ends (COMMAND
#       exits, a refusal once the step exists, or TERM, INT or HUP, even one that comes while the step
#       is being made), whatever is left in the step is killed and the step and the cgroups made in it
#       are removed; COMMAND's status is kept, and a signal ends admit.sh with that signal. Without
#       CERTIFY_CGROUP_PARENT the replay is refused: it never runs uncapped.
#
# admit.sh reads only the system's cgroups (/sys/fs/cgroup and /proc). Its checks are admit_lib.sh's;
# only admit_test.sh runs them on fixture trees, through the library and never through this script,
# which refuses (exit 1) while a fixture root variable is set (CERTIFY_CGROUP_ROOT, CERTIFY_PROC_ROOT,
# CERTIFY_TEST_CGROUP_ROOT, CERTIFY_TEST_PROC_ROOT), as scripts/certify does before anything else.
set -euo pipefail
for var in CERTIFY_CGROUP_ROOT CERTIFY_PROC_ROOT CERTIFY_TEST_CGROUP_ROOT CERTIFY_TEST_PROC_ROOT; do
    [[ -z "${!var:-}" ]] || {
        echo "certify: error: $var is set: admit.sh reads only the system's cgroups, and fixture roots are for admit_test.sh" >&2
        exit 1
    }
done
cgroot=/sys/fs/cgroup
proc=/proc
# shellcheck source=tools/certify/admit_lib.sh
source "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/admit_lib.sh"
admit_main "$@"
