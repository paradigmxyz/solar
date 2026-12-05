# shellcheck shell=bash
# Sourced by run.sh, replay.sh and neg.sh. sealed_env LIB SYS sets SEALED to the env prefix that
# confines Lean's module search to a sealed import snapshot (plan.py seal): LEAN_PATH is LIB, then
# SYS/lib/lean, and LEAN_SYSROOT is SYS, whatever the caller's environment holds, and LEAN_SRC_PATH
# and CERTIFY_TRUSTED_ROOTS are unset. certify searches LEAN_PATH, then LEAN_SYSROOT/lib/lean; lean
# searches LEAN_PATH, then its own toolchain's lib/lean, and takes the first match, so every module
# of the snapshot's closure resolves to the snapshot. No lake env: lake puts the checkout's .lake
# builds on the path, where a module of another build may be.
sealed_env() {
    # shellcheck disable=SC2034 # SEALED is the caller's.
    SEALED=(env -u LEAN_SRC_PATH -u CERTIFY_TRUSTED_ROOTS "LEAN_PATH=$1:$2/lib/lean" "LEAN_SYSROOT=$2")
}
