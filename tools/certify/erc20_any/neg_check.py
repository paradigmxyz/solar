#!/usr/bin/env python3
"""The judge of the erc20_any negatives: neg_check.py RESULTS_JSONL

RESULTS_JSONL holds one JSON line per case neg.sh ran (name, kind, exit, log, time). Every case of
CASES must appear exactly once and no other; each log and GNU time file must exist, the time file's
exit status must be the recorded one and no signal may have ended the case. A pass case counts only
with exit 0 and no error. A fail case counts only with exit 1, exactly one error, its intended
diagnostic in the log, and none of the signs of a resource limit or a setup error (a failure for
want of memory, time, stack or files, or a name that does not resolve, is not the mutation's).
Prints one line per case and exits 0 only when every case counts.
"""

import json
import pathlib
import re
import sys

DECIDE = "Tactic " + chr(96) + "decide" + chr(96) + " proved that the proposition"
MISMATCH = "Type mismatch"
CASES = {
    "control": ("lean", None),
    "byte_first": ("lean", DECIDE),
    "byte_last": ("lean", DECIDE),
    "source_pins": ("lean", DECIDE),
    "source_contract": ("lean", MISMATCH),
    "prop_credit_plus_one": ("lean", MISMATCH),
    "prop_self_no_overflow": ("lean", MISMATCH),
    "prop_unchecked_overflow": ("lean", MISMATCH),
    "ctx_self_caller": ("lean", MISMATCH),
    "gas_minus_one": ("lean", MISMATCH),
    "footprint_dropped": ("lean", MISMATCH),
    "gen_control": ("gen", None),
    "gen_mutated_emit": ("gen", "is not the fresh emit"),
    "src_stage_safemath": (
        "gen",
        "libraries/SafeMath.sol does not have the manifest's digest",
    ),
    "src_stage_erc20": (
        "gen",
        "UniswapV2ERC20.sol does not have the manifest's digest",
    ),
    "src_flat_edit": ("gen", "is not the stage sources' flattening"),
    "src_ast_edit": ("gen", "is not solc's AST of the flattened port"),
}
# A failure that is not the mutation's: resources, signals, a missing file or name, bad syntax.
NOT_THE_MUTATION = re.compile(
    "|".join(
        re.escape(p)
        for p in [
            "out of memory",
            "memory exhausted",
            "bad_alloc",
            "maximum recursion",
            "deterministic timeout",
            "heartbeats",
            "Stack overflow",
            "Killed",
            "Segmentation fault",
            "cannot allocate",
            "No space left",
            "Permission denied",
            "Read-only file system",
            "Too many open files",
            "unknownIdentifier",
            "unknown identifier",
            "unknown constant",
            "unknown namespace",
            "unexpected token",
            "Traceback (most recent call last)",
            "No such file or directory",
        ]
    ),
    re.IGNORECASE,
)
ERROR = re.compile(r"(^|: )error(\[[^\]]*\])?: ")


def judge(row):
    """Why the case does not count, or None."""
    name = row["name"]
    kind, diag = CASES[name]
    if row.get("kind") != kind:
        return f"kind {row.get('kind')!r}, not {kind}"
    try:
        rc = int(row["exit"])
        log = pathlib.Path(row["log"]).read_text(errors="replace")
        tm = pathlib.Path(row["time"]).read_text(errors="replace")
    except (KeyError, ValueError, OSError) as e:
        return f"incomplete result: {e}"
    m = re.search(r"Exit status: (\d+)", tm)
    if not m or int(m.group(1)) != rc:
        return f"the time file does not record exit {rc}"
    if "Command terminated by signal" in tm:
        return "ended by a signal"
    errors = [ln for ln in log.splitlines() if ERROR.search(ln)]
    if diag is None:
        if rc != 0 or errors:
            return f"the control does not pass (exit {rc}, {len(errors)} error(s))"
        return None
    if rc != 1:
        return f"exit {rc}, not 1"
    if len(errors) != 1:
        return f"{len(errors)} errors, not exactly one"
    if diag not in log:
        return f"not the intended diagnostic ({diag!r}): {errors[0][:120]}"
    if hit := NOT_THE_MUTATION.search(log):
        return f"not the mutation's failure ({hit.group(0)!r})"
    return None


def main():
    if len(sys.argv) != 2:
        print("usage: neg_check.py RESULTS_JSONL", file=sys.stderr)
        return 2
    try:
        lines = pathlib.Path(sys.argv[1]).read_text().splitlines()
        rows = [json.loads(ln) for ln in lines if ln.strip()]
    except (OSError, ValueError) as e:
        print(f"neg_check: error: unreadable results: {e}", file=sys.stderr)
        return 1
    bad = []
    seen = {}
    for row in rows:
        n = row.get("name") if isinstance(row, dict) else None
        if n not in CASES:
            bad.append(f"unknown case {n!r}")
        elif n in seen:
            bad.append(f"{n}: repeated")
        else:
            seen[n] = row
    bad += [f"{n}: missing" for n in CASES if n not in seen]
    for n, row in seen.items():
        why = judge(row)
        want = "pass" if CASES[n][1] is None else "fail"
        print(
            f"{n} want={want} exit={row.get('exit')} {'FAIL ' + why if why else 'OK'}"
        )
        if why:
            bad.append(f"{n}: {why}")
    if bad:
        print(
            f"neg_check: error: {len(bad)} case(s) do not count: " + "; ".join(bad),
            file=sys.stderr,
        )
        return 1
    print(f"neg_check: all {len(CASES)} cases count")
    return 0


if __name__ == "__main__":
    sys.exit(main())
