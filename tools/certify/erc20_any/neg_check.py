#!/usr/bin/env python3
"""The Lean cases and the judge of the erc20_any negatives.

    neg_check.py write DIR
    neg_check.py stamp FILE
    neg_check.py RESULTS_JSONL

write writes each Lean case of LEAN_CASES to DIR/NAME.lean, a new file created exclusively and
read-only, and prints the case names, one per line. stamp prints a case source's SHA-256 and
stamp (inode, mode, links, size, mtime and ctime) as JSON, which neg.sh records just before the
case runs.

RESULTS_JSONL holds one JSON line per case neg.sh ran (name, kind, exit, log, time, and for a Lean
case src, its file, with src_sha256 and src_stamp). Every case of CASES must appear exactly once
and no other; each log and GNU time file must exist, the time file's exit status must be the
recorded one and no signal may have ended the case. A pass case counts only with exit 0 and no
error. A fail case counts only with exit 1, exactly one error, its intended diagnostic, and none
of the signs of a resource limit or a setup error (a failure for want of memory, time, stack or
files, or a name that does not resolve, is not the mutation's). A Lean case, the control
included, counts only when its source is the generated case byte for byte: NAME.lean beside the
log with the SHA-256 of case_source(NAME), recorded so just before the run, read-only and with the
same stamp after it, so a source replaced, or rewritten and restored, around the run does not
count. A failing Lean case's one error must be the intended diagnostic at the intended position
of that source: on the line of its one example, at the column of the proof term for a type
mismatch, whose next log line must be that term, and at the column of the proof's decide tactic
for a decide failure. An error in the mutated statement, in another declaration, in another
tactic or in an imported module does not count.
Prints one line per case and exits 0 only when every case counts.
"""

import hashlib
import json
import os
import pathlib
import re
import sys

NAME = "erc20_any"
F = f"Certified.{NAME}.Final"
P = f"Certified.{NAME}.Proof"
HEADER = (
    f"import {NAME}.Final\n"
    f"open SolarTV SolidCore.Refinement SolidCore.Spec SolidCore.Verify.Generic {F}\n"
    "open SolidCore.Spec.UniswapV2.ERC20.Slice (Valid transferCall balKey balanceSlot)\n"
    "set_option maxRecDepth 100000"
)
MUT_POST = (
    "def mutPost (a : Nat) (call : Call) (obs : Observable) : Prop := TargetPostAt a call obs "
    "∧ ∀ σ dst v, call = transferCall σ dst v → "
)
SCOPED_MUT = (
    "\nexample : Expected src { specScoped with Post := fun ctx => mutPost ctx.caller } "
    f"runtimeBytes := {P}.scopedExpected"
)
# Each Lean case's body, after HEADER and a blank line: one example, its proof after the last
# " := " of its line.
LEAN_CASES = {
    "control": f"example : Statement := {P}.statement",
    "byte_first": "example : SolarTV.Export.UniswapV2ERC20.bytecode = "
    "(runtimeBytes.head! + 1) :: runtimeBytes.tail := by decide +kernel",
    "byte_last": "example : SolidCore.Spec.UniswapV2.ERC20.Certified.code.data.toList.map "
    "(·.toNat) = runtimeBytes.dropLast ++ [runtimeBytes.getLast! ^^^ 1] := by decide +kernel",
    "source_pins": "example : SolarTV.Export.UniswapV2ERC20.Manifest.sources = "
    "pinnedSources.reverse := by decide",
    "source_contract": "example : Expected ⟨SolidCore.Verify.VC.Source.UniswapV2ERC20."
    'importedSourceUnit, "IUniswapV2ERC20", 4096⟩ specAny runtimeBytes := '
    f"{P}.any",
    "prop_credit_plus_one": MUT_POST + "a ≠ dst → obs.success = true → "
    "obs.storage (balKey dst) = slotValue σ (balKey dst) + v + 1" + SCOPED_MUT,
    "prop_self_no_overflow": MUT_POST + "a = dst → obs.success = true → "
    "slotValue σ (balKey dst) + v < 2 ^ 256" + SCOPED_MUT,
    "prop_unchecked_overflow": MUT_POST + "v ≤ slotValue σ (balKey a) → "
    "obs.success = true" + SCOPED_MUT,
    "ctx_self_caller": "example : Expected src { specAny with Contexts := fun ctx => "
    f"ctx.caller < 2 ^ 160 }} runtimeBytes := {P}.any",
    "gas_minus_one": "example : Expected src { specAny with gas := fun _ _ => 8199111 } "
    f"runtimeBytes := {P}.any",
    "footprint_dropped": "example : Expected src { specScoped with Valid := fun _ call => "
    f"Valid deployed call }} runtimeBytes := {P}.scopedExpected",
}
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


def case_source(name):
    """The bytes neg.sh runs for a Lean case."""
    return f"{HEADER}\n\n{LEAN_CASES[name]}\n"


def site(name):
    """Where a Lean case's intended diagnostic is: the example's line (from 1); the column (in
    characters from 0, as Lean counts) of the proof term, or of the proof's decide tactic for a
    decide case; the column where the proof term starts; and the term."""
    lines = case_source(name).splitlines()
    ex = [i for i, ln in enumerate(lines, 1) if ln.startswith("example")]
    if len(ex) != 1 or " := " not in lines[ex[0] - 1]:
        raise ValueError(f"{name} has no single one-line example")
    line = lines[ex[0] - 1]
    start = line.rindex(" := ") + 4
    term = line[start:]
    col = start + term.index("decide") if CASES[name][1] == DECIDE else start
    return ex[0], col, start, term


def stamp(path):
    """What any write to PATH changes, through whatever descriptor: inode, mode, links, size,
    mtime and ctime."""
    st = os.lstat(path)
    return [
        st.st_dev,
        st.st_ino,
        st.st_mode,
        st.st_nlink,
        st.st_size,
        st.st_mtime_ns,
        st.st_ctime_ns,
    ]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def source_problem(row):
    """Why a Lean case's source is not its generated case, unchanged since neg.sh recorded it
    just before the run, or None."""
    name = row["name"]
    src = pathlib.Path(row.get("src") or "")
    if src.name != f"{name}.lean" or src.parent != pathlib.Path(row["log"]).parent:
        return f"its source {str(src)!r} is not {name}.lean beside its log"
    want = sha256(case_source(name).encode())
    try:
        now, st = sha256(src.read_bytes()), stamp(src)
    except OSError as e:
        return f"its source is unreadable: {e}"
    if now != want or row.get("src_sha256") != want:
        return (
            f"its source is not the generated case (sha256 {now[:16]}, "
            f"recorded {str(row.get('src_sha256'))[:16]}, generated {want[:16]})"
        )
    if st[2] & 0o222:
        return "its source is writable"
    if row.get("src_stamp") != st:
        return "its source was replaced or rewritten after neg.sh recorded it"
    return None


def proof_site(row, log_lines, errors, diag):
    """Why a failing Lean case's one error is not the intended diagnostic at the intended
    position of its generated source, or None."""
    src = row["src"]
    ex, col, start, term = site(row["name"])
    i, err = errors[0]
    m = AT.match(err)
    if not m:
        return f"its error has no source position: {err[:120]}"
    if m["file"] != src:
        return f"its error is in {m['file']}, not the case's file"
    if int(m["line"]) != ex:
        return f"its error is on line {m['line']}, not the example's line {ex}"
    if int(m["col"]) < start:
        return f"its error is at column {m['col']}, in the statement, not the proof (column {start})"
    if int(m["col"]) != col:
        what = "decide tactic" if diag == DECIDE else "proof term"
        return f"its error is at column {m['col']}, not the {what} at column {col}"
    if not m["msg"].startswith(diag):
        return f"not the intended diagnostic ({diag!r}): {m['msg'][:120]}"
    if diag == MISMATCH and (
        i + 1 >= len(log_lines) or log_lines[i + 1].strip() != term
    ):
        return f"the type mismatch is not of the proof term {term!r}"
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
    if kind == "lean" and (why := source_problem(row)):
        return why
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


def write(d):
    """Writes each Lean case to D/NAME.lean, created exclusively and read-only."""
    for name in LEAN_CASES:
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
        with os.fdopen(
            os.open(os.path.join(d, f"{name}.lean"), flags, 0o444), "wb"
        ) as f:
            f.write(case_source(name).encode())
        print(name)
    return 0


def judge_all(path):
    try:
        lines = pathlib.Path(path).read_text().splitlines()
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


def main():
    a = sys.argv[1:]
    try:
        if len(a) == 2 and a[0] == "write":
            return write(a[1])
        if len(a) == 2 and a[0] == "stamp":
            data = pathlib.Path(a[1]).read_bytes()
            print(json.dumps({"src_sha256": sha256(data), "src_stamp": stamp(a[1])}))
            return 0
    except OSError as e:
        print(f"neg_check: error: {e}", file=sys.stderr)
        return 1
    if len(a) == 1:
        return judge_all(a[0])
    print("usage: neg_check.py write DIR | stamp FILE | RESULTS_JSONL", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
