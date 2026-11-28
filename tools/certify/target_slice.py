#!/usr/bin/env python3
"""The target's slice of a source: the source with every top-level declaration the target contract
cannot name blanked out, for a source the compiler rejects only in declarations the target never
reaches (a sibling contract that reads `c.code`, a library with an out-of-bounds constant index).

    target_slice.py SOURCE --contract C [--solc SOLC] [--out FILE]

The slice is the source's bytes with some top-level declarations, and the NatSpec above them,
overwritten with spaces (line breaks kept), so every kept byte stays at its offset, line and
column: diagnostics, source maps and the NatSpec of what is kept read exactly as in the source.

Which declarations stay: the target contract, every pragma, import and file-level using
directive, and, to a fixed point, every top-level declaration whose name appears as an identifier
token anywhere in the text of what stays (code, NatSpec and comments alike). The rule is lexical
and over-approximates every reference, so no identifier in the kept text can lose the declaration
it resolves to: a name that resolves to a top-level declaration of the source keeps every
top-level declaration of that name (all overloads), and nothing else can bind that name at file
level (imports and builtins are untouched). Inheritance, new, type(X) and modifiers name their
targets, so those stay too.

Refused (exit 1, the reason on stderr), never a partial slice:
- the source does not parse (the slice needs its top-level ranges);
- a top-level item of a kind this file does not know;
- no top-level contract, interface or library has the target's name, or several do;
- nothing would be dropped (the source is its own slice).

The slice is never trusted for anything: whatever reads it next (the compiler, solar-verify, the
solc-AST frontend, the certificate's fresh compile) reads the slice's own text, and a slice the
compiler still rejects stays refused there. A certificate of a slice is a certificate of the
slice: the caller records the slice's SHA-256 beside the source's.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys

DECLS = {
    "ContractDefinition",
    "StructDefinition",
    "EnumDefinition",
    "FunctionDefinition",
    "VariableDeclaration",
    "UserDefinedValueTypeDefinition",
    "ErrorDefinition",
    "EventDefinition",
}
ALWAYS = {"PragmaDirective", "ImportDirective", "UsingForDirective"}
IDENT = re.compile(rb"[A-Za-z_$][A-Za-z0-9_$]*")


class Refused(Exception):
    pass


def parse_ast(solc, src):
    """The parse-only solc AST of SRC's own unit (no analysis, so it exists for a source that
    analysis rejects)."""
    p = subprocess.run(
        [str(solc), "--stop-after", "parsing", "--ast-compact-json", src.name],
        cwd=src.parent,
        capture_output=True,
        text=True,
        check=False,
    )
    marker = f"======= {src.name} ======="
    if p.returncode != 0 or marker not in p.stdout:
        raise Refused(f"the source does not parse: {p.stderr.strip()[:300]}")
    rest = p.stdout.split(marker, 1)[1]
    try:
        return json.JSONDecoder().raw_decode(rest[rest.index("{") :])[0]
    except ValueError as ex:
        raise Refused(f"solc's parse-only AST is not JSON: {ex}") from None


def span(node):
    """The byte range [start, end) a top-level node covers, its NatSpec included."""
    s, n, _ = (int(x) for x in node["src"].split(":"))
    start = s
    doc = node.get("documentation")
    if isinstance(doc, dict) and "src" in doc:
        start = min(start, int(doc["src"].split(":")[0]))
    return start, s + n


def through_semicolon(data, end):
    """END, or just past the semicolon that closes the item ending at END when its range leaves it
    out (solc's range of a file-level constant stops before its semicolon)."""
    if data[end - 1 : end] in (b";", b"}"):
        return end
    k = end
    while k < len(data) and data[k] in b" \t\r\n":
        k += 1
    return k + 1 if data[k : k + 1] == b";" else end


def slice_source(data, ast, contract):
    """(slice bytes, dropped items) for CONTRACT in DATA (the source's bytes), given its parse-only
    AST."""
    items = []
    for node in ast["nodes"]:
        t = node["nodeType"]
        if t not in DECLS and t not in ALWAYS:
            raise Refused(f"top-level {t} is not a kind of item the slice knows")
        s, e = span(node)
        items.append(
            (
                node,
                (s, through_semicolon(data, e)),
                node.get("name") if t in DECLS else None,
            )
        )
    targets = [
        i
        for i, (n, _, name) in enumerate(items)
        if n["nodeType"] == "ContractDefinition" and name == contract
    ]
    if len(targets) != 1:
        raise Refused(
            f"{len(targets)} top-level contracts, interfaces or libraries are named {contract}"
        )
    keep = {i for i, (n, _, _) in enumerate(items) if n["nodeType"] in ALWAYS} | set(
        targets
    )
    by_name = {}
    for i, (_, _, name) in enumerate(items):
        if name is not None:
            by_name.setdefault(name.encode(), set()).add(i)
    todo = list(keep)
    seen = set()
    while todo:
        s, e = items[todo.pop()][1]
        for tok in set(IDENT.findall(data[s:e])) - seen:
            seen.add(tok)
            for j in by_name.get(tok, ()):
                if j not in keep:
                    keep.add(j)
                    todo.append(j)
    dropped = [i for i in range(len(items)) if i not in keep]
    if not dropped:
        raise Refused(
            "every top-level declaration is reachable from the target: nothing to drop"
        )
    out = bytearray(data)
    for i in dropped:
        s, e = items[i][1]
        for k in range(s, e):
            if out[k] not in (0x0A, 0x0D):
                out[k] = 0x20
    return bytes(out), [f"{items[i][0]['nodeType']} {items[i][2]}" for i in dropped]


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("source")
    ap.add_argument("--contract", required=True)
    ap.add_argument(
        "--solc", default=str(pathlib.Path.home() / ".cache/solc/solc-0.8.35")
    )
    ap.add_argument("--out")
    a = ap.parse_args()
    src = pathlib.Path(a.source).resolve()
    try:
        out, dropped = slice_source(
            src.read_bytes(), parse_ast(a.solc, src), a.contract
        )
    except Refused as ex:
        print(f"target_slice: refused: {ex}", file=sys.stderr)
        sys.exit(1)
    if a.out:
        pathlib.Path(a.out).write_bytes(out)
    else:
        sys.stdout.buffer.write(out)
    for d in dropped:
        print(f"dropped: {d}", file=sys.stderr)


if __name__ == "__main__":
    main()
