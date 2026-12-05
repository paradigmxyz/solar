#!/usr/bin/env python3
"""The judge of the erc20_any negatives: neg_check.py RESULTS_JSONL

RESULTS_JSONL holds one JSON line per case neg.sh ran (name, kind, exit, log, time, and src, the
case's Lean file, for a Lean case). Every case of CASES must appear exactly once and no other; each
log and GNU time file must exist, the time file's exit status must be the recorded one and no
signal may have ended the case. A pass case counts only with exit 0 and no error. A fail case
counts only with exit 1, exactly one error, its intended diagnostic, and none of the signs of a
resource limit or a setup error (a failure for want of memory, time, stack or files, or a name
that does not resolve, is not the mutation's). A failing Lean case's error must also be at the
mutated proof site: in its own file (NAME.lean beside the log), on the line of its one example,
at or after the start of the proof term (after the last " := " of that line), with the intended
diagnostic as its message; a type mismatch must name that proof term, and a decide failure must
be the proof's decide. An error in the mutated statement, in another declaration or in an
imported module does not count.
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
ERROR = re.compile(r"(^|: )error(\[[^\]]*\]|\([^)]*\))?: ")
AT = re.compile(
    r"^(?P<file>.+?):(?P<line>\d+):(?P<col>\d+): error(\[[^\]]*\]|\([^)]*\))?: (?P<msg>.*)$"
)


def proof_site(row, log_lines, errors, diag):
    """Why a Lean case's one error is not the intended diagnostic at its proof site, or None."""
    src = pathlib.Path(row.get("src") or "")
    if (
        src.name != f"{row['name']}.lean"
        or src.parent != pathlib.Path(row["log"]).parent
    ):
        return f"its source {str(src)!r} is not {row['name']}.lean beside its log"
    try:
        lines = src.read_text().splitlines()
    except OSError as e:
        return f"its source is unreadable: {e}"
    ex = [i for i, ln in enumerate(lines, 1) if ln.startswith("example")]
    if len(ex) != 1 or " := " not in lines[ex[0] - 1]:
        return "its source has no single one-line example"
    line = lines[ex[0] - 1]
    start = line.rindex(" := ") + 4
    term = line[start:].strip()
    i, err = errors[0]
    m = AT.match(err)
    if not m:
        return f"its error has no source position: {err[:120]}"
    if m["file"] != str(src):
        return f"its error is in {m['file']}, not the case's file"
    if int(m["line"]) != ex[0]:
        return f"its error is on line {m['line']}, not the example's line {ex[0]}"
    if int(m["col"]) < start:
        return f"its error is at column {m['col']}, in the statement, not the proof (column {start})"
    if not m["msg"].startswith(diag):
        return f"not the intended diagnostic ({diag!r}): {m['msg'][:120]}"
    if diag == MISMATCH and (
        i + 1 >= len(log_lines) or log_lines[i + 1].strip() != term
    ):
        return f"the type mismatch is not of the proof term {term!r}"
    if diag == DECIDE and not term.startswith("by decide"):
        return f"the proof {term!r} is not a decide"
    return None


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
    log_lines = log.splitlines()
    errors = [(i, ln) for i, ln in enumerate(log_lines) if ERROR.search(ln)]
    if diag is None:
        if rc != 0 or errors:
            return f"the control does not pass (exit {rc}, {len(errors)} error(s))"
        return None
    if rc != 1:
        return f"exit {rc}, not 1"
    if len(errors) != 1:
        return f"{len(errors)} errors, not exactly one"
    if diag not in log:
        return f"not the intended diagnostic ({diag!r}): {errors[0][1][:120]}"
    if hit := NOT_THE_MUTATION.search(log):
        return f"not the mutation's failure ({hit.group(0)!r})"
    if kind == "lean":
        return proof_site(row, log_lines, errors, diag)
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
