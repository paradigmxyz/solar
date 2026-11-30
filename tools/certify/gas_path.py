#!/usr/bin/env python3
"""Each straight-line path's gas from the final EVM IR: what a path needs (required) and what it
charges (charged), step by step (untrusted inference; the kernel checks what a module states).

gas_path.py GEN_DIR --final evmN [--json OUT] [--lean-check MODULE --out OUT.lean]

GEN_DIR is a contract's directory from solar -Zemit-lean-stages (EvmN.json and manifest.json).
A path starts at block 0 and follows each JUMPI both ways and each JUMP to its target, to STOP,
RETURN or REVERT. A block entered twice on one path is a loop: refused. Every step's debit is
(minimum, cost): the gas the step needs to proceed and the gas it charges, equal for every step
but SSTORE, whose minimum is max(2301, price) at Fusaka (it fails with 2300 gas left or less,
EIP-2200). The first SSTORE of a slot on a path splits the path by the slot's word before the call:
noop (the new word is the old one), fresh (the old word is 0), reset (any other); its price is a
cold access plus the write's, or the write's alone once the path read the slot. A path that
writes a slot twice, uses gas-dependent opcodes (GAS, calls, creations) or memory at an offset
not fixed by pushes is refused.

required(path) = fold of max(minimum, cost + rest), charged(path) = sum of costs (as
Verify.Gas.Path.required and charged in solidity-lean).

--lean-check MODULE writes a Lean module that states, for the instance module MODULE (one
function whose write path is the path ending in STOP with one SSTORE, like
Verify.Gas.Path.W4), each SSTORE case's debit list, required and charged as this inference finds
them; the kernel checks them against MODULE.debits, required_eq and charged_eq.
"""

import argparse
import json
import pathlib
import sys

STIPEND = 2300
COLD_SLOAD = 2100
WARM = 100
SET = 20000
RESET = 2900  # 5000 - COLD_SLOAD

STACK3 = {"add", "sub", "lt", "gt", "slt", "sgt", "eq", "iszero", "and", "or", "xor", "not",
          "shl", "shr", "sar", "byte"}
STACK5 = {"mul", "div", "sdiv", "mod", "smod", "signextend"}
STACK8 = {"addmod", "mulmod"}
ENV2 = {"calldatasize", "callvalue", "caller", "origin", "address", "codesize", "returndatasize",
        "chainid", "timestamp", "number", "coinbase", "gaslimit", "basefee", "prevrandao",
        "selfbalance", "pc", "msize"}
REFUSED = {"gas", "call", "callcode", "delegatecall", "staticcall", "create", "create2",
           "selfdestruct", "exp", "balance", "extcodesize", "extcodehash", "extcodecopy"}
MASK = (1 << 256) - 1


class PathError(Exception):
    """The inference cannot give this program's paths (its message is the CLI's error line)."""


def mem_cost(words):
    return 3 * words + words * words // 512


def fold(op, a, b):
    if a is None or b is None:
        return None
    return {
        "add": (a + b) & MASK, "sub": (a - b) & MASK, "mul": (a * b) & MASK,
        "lt": int(a < b), "gt": int(a > b), "eq": int(a == b),
        "and": a & b, "or": a | b, "xor": a ^ b,
        "shl": (b << a) & MASK if a < 256 else 0, "shr": b >> a if a < 256 else 0,
    }.get(op)


def instr_kind(i):
    """(kind, detail) of one JSON instruction."""
    if isinstance(i, str):
        return i, None
    (k, v), = i.items()
    if k == "op":
        inner = v["op"]
        if isinstance(inner, str):
            # memory: store is MSTORE, load is MLOAD
            return "effect", {"store": "mstore", "load": "mload"}.get(inner, inner)
        if "stack" in inner:
            s = inner["stack"]["op"]
            if isinstance(s, str):
                return "stack", s
            (sk, sv), = s.items()
            return sk, sv
        (ok, ov), = inner.items()
        return ok, ov
    if k == "effect":
        return "effect", v["effect"]
    return k, v


def load(gen, final):
    gen = pathlib.Path(gen)
    stage = json.loads((gen / f"{final[0].upper()}{final[1:]}.json").read_text())
    blocks = [b["instrs"] for b in stage["body"]["program"]["evm"]["blocks"]]
    return blocks


def targets(blocks):
    """Blocks some JUMP or JUMPI enters: they start with JUMPDEST in the bytes."""
    out = set()
    for b in blocks:
        for i in b:
            k, d = instr_kind(i)
            if k in ("jump", "jumpi"):
                out.add(d["target"])
    return out


def debit_list(path):
    return [list(d) for d in path]


def required(ds):
    r = 0
    for m, c in reversed(ds):
        r = max(m, c + r)
    return r


def charged(ds):
    return sum(c for _, c in ds)


def paths(blocks, sentry=True):
    """Every path from block 0: dicts with blocks, branches, cases, end and debits."""
    entered = targets(blocks)
    out = []

    def go(b, idx, stack, debits, seen, branches, slots, mem, cases):
        if idx == 0:
            if b >= len(blocks):
                raise PathError(f"error: block {b} past the program")
            if b in seen:
                raise PathError(f"error: block {b} entered twice on a path: a loop")
            seen = seen + [b]
            if b in entered:
                debits = debits + [(1, 1)]
        instrs = blocks[b]
        for j in range(idx, len(instrs)):
            k, d = instr_kind(instrs[j])

            def step(c, pops=0, push=None):
                nonlocal stack, debits
                if len(stack) < pops:
                    raise PathError(f"error: block {b} instruction {j} pops an empty stack")
                stack = stack[: len(stack) - pops] + ([push] if push is not False else [])
                debits = debits + [(c, c)]

            if k == "push":
                v = int(d["value"], 16)
                step(2 if v == 0 else 3, 0, v)
            elif k == "dup":
                step(3, 0, stack[-1 - d["index"]])
            elif k == "swap":
                n = d["index"] + 1
                stack = stack[:]
                stack[-1], stack[-1 - n] = stack[-1 - n], stack[-1]
                debits = debits + [(3, 3)]
            elif k == "stack" and d == "pop":
                step(2, 1, False)
            elif k == "stack" and d in STACK3:
                a = stack[-1] if stack else None
                bb = stack[-2] if len(stack) > 1 else None
                ar = 1 if d in ("iszero", "not") else 2
                v = (1 if a == 0 else 0) if d == "iszero" and a is not None else (
                    (~a) & MASK if d == "not" and a is not None else fold(d, a, bb))
                step(3, ar, v)
            elif k == "stack" and d in STACK5:
                step(5, 2, fold(d, stack[-1], stack[-2]))
            elif k == "stack" and d in STACK8:
                step(8, 3, None)
            elif k in ("stack", "effect") and d in ENV2:
                step(2, 0, None)
            elif k == "effect" and d == "calldataload":
                step(3, 1, None)
            elif k == "effect" and d in ("sload", "sstore"):
                key = stack[-1] if stack else None
                if key is None:
                    raise PathError(f"error: block {b} instruction {j}: {d} at a slot no push fixes")
                st = slots.get(key)
                if d == "sload":
                    step(COLD_SLOAD if st is None else WARM, 1, None)
                    slots = {**slots, key: st or "read"}
                    continue
                if st == "written":
                    raise PathError(f"error: block {b} instruction {j}: slot {key} written twice on a path")
                cold = 0 if st == "read" else COLD_SLOAD
                rest = (stack[:-2], slots | {key: "written"})
                for case, price in (("noop", cold + WARM), ("fresh", cold + SET), ("reset", cold + RESET)):
                    m = max(STIPEND + 1, price) if sentry else price
                    go(b, j + 1, rest[0], debits + [(m, price)], seen, branches, rest[1], mem,
                       cases + [(key, case)])
                return
            elif k == "effect" and d in ("mstore", "mload"):
                off = stack[-1] if stack else None
                if off is None:
                    raise PathError(f"error: block {b} instruction {j}: {d} at an offset no push fixes")
                words = max(mem, (off + 32 + 31) // 32)
                c = 3 + mem_cost(words) - mem_cost(mem)
                mem = words
                if d == "mstore":
                    step(c, 2, False)
                else:
                    step(c, 1, None)
            elif k in ("jumpi",):
                # The IR's JUMPI names its target; the bytes push it (PUSH, 3) and JUMPI (10)
                # pops it and the condition, the top of the IR's stack.
                if not stack:
                    raise PathError(f"error: block {b} instruction {j}: JUMPI on an empty stack")
                cond = stack[-1]
                taken_debits = debits + [(3, 3), (10, 10)]
                rest = stack[:-1]
                if cond != 0:
                    go(d["target"], 0, rest, taken_debits, seen, branches + [(b, j, "taken")], slots, mem, cases)
                if cond is None or cond == 0:
                    stack, debits = rest, taken_debits
                    branches = branches + [(b, j, "not taken")]
                    continue
                return
            elif k == "jump":
                go(d["target"], 0, stack, debits + [(3, 3), (8, 8)], seen, branches, slots, mem, cases)
                return
            elif k in ("stop", "revert", "ret", "return"):
                if k != "stop":
                    off = stack[-1] if stack else None
                    size = stack[-2] if len(stack) > 1 else None
                    if off is None or size is None:
                        raise PathError(f"error: block {b}: {k} with an offset or size no push fixes")
                    words = max(mem, (off + size + 31) // 32) if size else mem
                    debits = debits + [(mem_cost(words) - mem_cost(mem),) * 2]
                else:
                    debits = debits + [(0, 0)]
                out.append({"blocks": seen, "branches": branches, "cases": cases,
                            "end": "return" if k == "ret" else k, "debits": debit_list(debits),
                            "required": required(debits), "charged": charged(debits)})
                return
            elif k == "effect" and d in REFUSED or (k == "stack" and d in REFUSED):
                raise PathError(f"error: block {b} instruction {j}: {d} is outside the straight-line fragment")
            else:
                raise PathError(f"error: block {b} instruction {j}: no gas rule for {k} {d}")
        go(b + 1, 0, stack, debits, seen, branches, slots, mem, cases)

    go(0, 0, [], [], [], [], {}, 0, [])
    return out


def lean_check(ps, module):
    """The Lean module checking the write path's three SSTORE cases against MODULE."""
    writes = [p for p in ps if p["end"] == "stop" and len(p["cases"]) == 1]
    by = {p["cases"][0][1]: p for p in writes}
    if set(by) != {"noop", "fresh", "reset"}:
        raise PathError("error: no single write path ending in STOP with one SSTORE")
    if by["noop"]["cases"][0][0] != 0:
        raise PathError("error: the write path's SSTORE is not at slot 0")
    hyp = {"noop": ("(o : U256)", "o o", "simp"),
           "fresh": ("(v : U256) (hv : 0#256 ≠ v)", "0#256 v", "simp [hv]"),
           "reset": ("(o v : U256) (hov : o ≠ v) (ho : o ≠ 0#256)", "o v", "simp [hov, ho]")}
    out = [f"import {module}", "",
           "-- Generated by solar's tools/certify/gas_path.py from the final EVM IR; do not edit.",
           "-- Untrusted numbers: the kernel checks each against the instance module.", "",
           f"namespace {module}.Paths", f"open {module}", "open EthLib.Base", ""]
    for case in ("noop", "fresh", "reset"):
        p = by[case]
        ds = p["debits"]
        sstore = next(i for i, (m, c) in enumerate(ds) if m != c or c >= 2200)
        args, ov, close = hyp[case]
        lst = ", ".join(f"⟨{m}, {c}⟩" for m, c in ds)
        out += [f"/-- The {case} case: debits, required {p['required']}, charged {p['charged']}. -/",
                f"theorem {case} {args} :",
                f"    (debits {ov}).map (fun d => (d.minimum, d.cost)) =",
                f"      [{', '.join(f'({m}, {c})' for m, c in ds)}] ∧",
                f"      required {ov} = {p['required']} ∧ charged {ov} = {p['charged']} := by",
                f"  refine ⟨?_, ?_, ?_⟩",
                f"  · simp only [debits, cost_cold, List.map]; {close}",
                f"  · rw [required_eq]; {close}",
                f"  · rw [charged_eq]; {close}", "",
                f"#print axioms {case}", ""]
        del sstore, lst
    out.append(f"end {module}.Paths")
    return "\n".join(out) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("gen")
    ap.add_argument("--final", required=True)
    ap.add_argument("--json")
    ap.add_argument("--lean-check")
    ap.add_argument("--out")
    ap.add_argument("--no-sentry", action="store_true", help=argparse.SUPPRESS)
    a = ap.parse_args(argv)
    try:
        ps = paths(load(a.gen, a.final), sentry=not a.no_sentry)
        text = json.dumps({"paths": ps, "max_required": max(p["required"] for p in ps)}, indent=1)
        if a.json:
            pathlib.Path(a.json).write_text(text + "\n")
        else:
            print(text)
        if a.lean_check:
            lean = lean_check(ps, a.lean_check)
            pathlib.Path(a.out).write_text(lean) if a.out else print(lean)
    except PathError as e:
        sys.exit(str(e))


if __name__ == "__main__":
    main()
