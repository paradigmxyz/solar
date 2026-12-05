# /// script
# requires-python = ">=3.14"
# dependencies = ["z3-solver>=4.13"]
# ///
"""Offline checks of the compiler's integer facts against the best facts Z3 finds.

The compiler logs each integer-fact query when `SOLAR_FACT_PROFILE=<dir>` is set
(`crates/codegen/src/mir/analysis/integers/profile.rs`): the consumer, the question
and its answer, and the SSA slice the analysis may explore, with the facts it
has at the slice's leaves. This script follows "A Fistful of Abstract Values"
(Kennedy et al., POPL 2027):

    aggregate   merge logs into unique queries with counts
    decide      ask Z3 the best answer to every logged decision
    report      count decisions the best answer flips, per consumer, and
                answers more precise than the best one, which are unsound
    shapes      rank the root patterns of the flipped decisions
    tables      build lookup tables from one corpus's flips and count the flips
                they cover in another, held-out corpus
    best        the best known bits and unsigned range of one slice's root
    complete    classify operations as forward or backward complete

Only `decide` and `best` need Z3. See README.md.
"""

import argparse
import collections
import hashlib
import importlib
import itertools
import json
import os
import pickle
import subprocess
import sys
import time
from pathlib import Path

KINDS = ("ule", "uge", "truth", "lt", "nowrap")
COMMUTATIVE = {"add", "mul", "and", "or", "xor", "eq", "ne"}


# === Aggregation ===


def aggregate(out, dirs):
    """Merge `*.jsonl` logs into unique queries; a `#hash` line repeats an earlier line."""
    counts = collections.Counter()
    queries = {}
    for directory in dirs:
        for path in sorted(Path(directory).glob("*.jsonl")):
            seen = {}
            with path.open() as fh:
                for line in fh:
                    if line.startswith("#"):
                        if (key := seen.get(line[1:].strip())) is not None:
                            counts[key] += 1
                        continue
                    try:
                        query = json.loads(line)
                    except json.JSONDecodeError:
                        continue
                    digest = query.pop("h")
                    query.pop("fn", None)
                    key = json.dumps(query, sort_keys=True)
                    seen[digest] = key
                    counts[key] += 1
                    queries.setdefault(key, query)
    with open(out, "wb") as fh:
        pickle.dump({"counts": counts, "queries": queries}, fh)
    total = sum(counts.values())
    print(
        f"{len(queries)} unique of {total} queries ({len(queries) / max(total, 1):.2%})"
    )


def load(path):
    with open(path, "rb") as fh:
        return pickle.load(fh)


# === Z3 encoding ===


def z3_module():
    # Only `decide` and `best` need Z3, which the inline script metadata installs.
    return importlib.import_module("z3")


def mask(width):
    return (1 << width) - 1


def fit(z3, term, width):
    size = term.size()
    if size == width:
        return term
    if size < width:
        return z3.ZeroExt(width - size, term)
    return z3.Extract(width - 1, 0, term)


class Encoder:
    """A slice as Z3 terms; `assumptions` hold leaf facts and checked-arithmetic guards."""

    def __init__(self, z3, nodes):
        self.z3 = z3
        self.nodes = nodes
        self.terms = {}
        self.assumptions = []

    def term(self, index):
        stack = [(index, False)]
        while stack:
            node, ready = stack.pop()
            if node in self.terms:
                continue
            operands = self.nodes[node].get("a", [])
            if ready:
                args = [self.terms[a] for a in operands]
                self.terms[node] = self.build(node, self.nodes[node], args)
            else:
                stack.append((node, True))
                stack.extend((a, False) for a in operands if a not in self.terms)
        return self.terms[index]

    def bound(self, term, node, width):
        if "lo" in node:
            lo, hi = (
                int(node["lo"], 16) & mask(width),
                int(node["hi"], 16) & mask(width),
            )
            if lo > 0:
                self.assumptions.append(self.z3.UGE(term, lo))
            if hi < mask(width):
                self.assumptions.append(self.z3.ULE(term, hi))

    def build(self, index, node, args):
        z3, width = self.z3, node["w"]
        match node["o"]:
            case "const":
                return z3.BitVecVal(int(node["c"], 16) & mask(width), width)
            case "leaf":
                term = z3.BitVec(f"v{index}", width)
            case op:
                term = fit(
                    z3, self.operation(index, op, width, node.get("x", []), args), width
                )
        self.bound(term, node, width)
        return term

    def operation(self, index, op, width, extra, args):
        z3 = self.z3
        zero = z3.BitVecVal(0, width)

        def flag(condition):
            return z3.If(condition, z3.BitVecVal(1, width), zero)

        def pair():
            size = max(args[0].size(), args[1].size())
            return fit(z3, args[0], size), fit(z3, args[1], size)

        match op:
            case "word":
                return fit(z3, args[0], width)
            case "low_bits":
                return fit(z3, args[0], extra[0])
            case "sext":
                low = fit(z3, args[0], extra[0])
                return (
                    z3.SignExt(extra[1] - extra[0], low) if extra[1] > extra[0] else low
                )
            case "checked_add" | "checked_sub" | "checked_mul":
                bits = extra[0]
                a, b = fit(z3, args[0], bits), fit(z3, args[1], bits)
                if op == "checked_add":
                    self.assumptions.append(
                        z3.ULE(z3.ZeroExt(1, a) + z3.ZeroExt(1, b), mask(bits))
                    )
                    return a + b
                if op == "checked_sub":
                    self.assumptions.append(z3.UGE(a, b))
                    return a - b
                self.assumptions.append(
                    z3.ULE(z3.ZeroExt(bits, a) * z3.ZeroExt(bits, b), mask(bits))
                )
                return a * b
            case "phi":
                value = z3.BitVec(f"phi{index}", width)
                self.assumptions.append(
                    z3.Or([value == fit(z3, a, width) for a in args])
                )
                return value
            case "select":
                return z3.If(
                    args[0] != 0, fit(z3, args[1], width), fit(z3, args[2], width)
                )
            case "lt" | "gt" | "slt" | "sgt" | "eq" | "ne":
                a, b = pair()
                return flag(
                    {
                        "lt": z3.ULT(a, b),
                        "gt": z3.UGT(a, b),
                        "slt": a < b,
                        "sgt": a > b,
                        "eq": a == b,
                        "ne": a != b,
                    }[op]
                )
            case "iszero":
                return flag(args[0] == 0)
            case "not":
                return ~fit(z3, args[0], width)
            case (
                "add"
                | "sub"
                | "mul"
                | "and"
                | "or"
                | "xor"
                | "div"
                | "mod"
                | "sdiv"
                | "smod"
            ):
                a, b = fit(z3, args[0], width), fit(z3, args[1], width)
                exact = {
                    "add": lambda: a + b,
                    "sub": lambda: a - b,
                    "mul": lambda: a * b,
                    "and": lambda: a & b,
                    "or": lambda: a | b,
                    "xor": lambda: a ^ b,
                    "div": lambda: z3.UDiv(a, b),
                    "mod": lambda: z3.URem(a, b),
                    "sdiv": lambda: a / b,
                    "smod": lambda: z3.SRem(a, b),
                }[op]()
                return (
                    z3.If(b == 0, zero, exact)
                    if op in ("div", "mod", "sdiv", "smod")
                    else exact
                )
            case "shl" | "shr" | "sar":
                shift, value = fit(z3, args[0], 256), fit(z3, args[1], width)
                amount = fit(z3, shift, width)
                if op == "shl":
                    return z3.If(z3.UGE(shift, width), zero, value << amount)
                if op == "shr":
                    return z3.If(z3.UGE(shift, width), zero, z3.LShR(value, amount))
                ones = z3.If(value < 0, z3.BitVecVal(mask(width), width), zero)
                return z3.If(z3.UGE(shift, width), ones, value >> amount)
            case "byte":
                index_, value = fit(z3, args[0], 256), fit(z3, args[1], 256)
                picked = z3.LShR(value, (31 - index_) * 8) & 0xFF
                return z3.If(z3.UGE(index_, 32), z3.BitVecVal(0, 256), picked)
            case "signextend":
                byte, value = fit(z3, args[0], 256), fit(z3, args[1], 256)
                result = value
                for k in range(30, -1, -1):
                    bits = 8 * (k + 1)
                    low = z3.Extract(bits - 1, 0, value)
                    result = z3.If(byte == k, z3.SignExt(256 - bits, low), result)
                return result
            case "clz":
                # A narrow `clz` counts within its own width, as integer lowering computes it.
                value = fit(z3, args[0], width)
                result = z3.BitVecVal(width, width)
                for k in range(width):
                    bit = z3.Extract(k, k, value) == 1
                    result = z3.If(bit, z3.BitVecVal(width - 1 - k, width), result)
                return result
            case "addmod" | "mulmod":
                a, b, n = (fit(z3, t, 512) for t in args)
                product = a + b if op == "addmod" else a * b
                return z3.If(n == 0, z3.BitVecVal(0, 512), z3.URem(product, n))
            case "exp":
                base, exponent = fit(z3, args[0], width), fit(z3, args[1], width)
                if z3.is_bv_value(exponent) and exponent.as_long() <= 256:
                    result = z3.BitVecVal(1, width)
                    for _ in range(exponent.as_long()):
                        result = result * base
                    return result
                return z3.BitVec(f"exp{index}", width)
        raise ValueError(f"unmodeled operation {op}")


# === Decisions ===

TIMEOUT_MS = 3000


def decide_one(item):
    """Z3's verdicts on one logged decision; `unsat` means the bad case is impossible."""
    z3 = z3_module()
    key, query = item
    try:
        encoder = Encoder(z3, query["n"])
        roots = [encoder.term(r) for r in query["r"]]
    except ValueError as error:
        return key, ("unsupported", str(error))
    solver = z3.Solver()
    solver.set("timeout", TIMEOUT_MS)
    solver.add(*encoder.assumptions)

    def possible(condition):
        solver.push()
        solver.add(condition)
        verdict = str(solver.check())
        solver.pop()
        return verdict

    root, kind = roots[0], query["p"][0]
    width = root.size()
    verdict = {"feasible": str(solver.check())}
    try:
        match kind:
            case "ule":
                bound = int(query["p"][1], 16)
                verdict["holds"] = (
                    "unsat" if bound >= mask(width) else possible(z3.UGT(root, bound))
                )
            case "uge":
                bound = int(query["p"][1], 16)
                verdict["holds"] = (
                    possible(z3.ULT(root, bound)) if bound <= mask(width) else "sat"
                )
            case "truth":
                verdict["can_false"] = possible(root == 0)
                verdict["can_true"] = possible(root != 0)
            case "lt":
                size = max(roots[0].size(), roots[1].size())
                a, b = fit(z3, roots[0], size), fit(z3, roots[1], size)
                verdict["can_lt"] = possible(z3.ULT(a, b))
                verdict["can_ge"] = possible(z3.UGE(a, b))
            case "nowrap":
                node = query["n"][query["r"][0]]
                raw = [encoder.term(i) for i in node["a"][:2]]
                a, b = (fit(z3, term, width) for term in raw)
                wraps = {
                    "add": lambda: z3.UGT(
                        z3.ZeroExt(1, a) + z3.ZeroExt(1, b), mask(width)
                    ),
                    "sub": lambda: z3.ULT(a, b),
                    "mul": lambda: z3.UGT(
                        z3.ZeroExt(width, a) * z3.ZeroExt(width, b), mask(width)
                    ),
                    "shl": lambda: z3.Or(
                        z3.UGE(fit(z3, raw[0], 256), width), z3.LShR(b << a, a) != b
                    ),
                }.get(node["o"])
                if wraps is None:
                    return key, ("unsupported", f"no-wrap of {node['o']}")
                verdict["holds"] = possible(wraps())
    except z3.Z3Exception as error:
        return key, ("error", str(error))
    return key, ("ok", verdict)


def classify(query, status, verdict):
    """`flip` when the best answer decides what the compiler left open, `unsound` when the
    compiler's answer is more precise than the best one, `vacuous` for an infeasible slice."""
    if status != "ok":
        return status
    if verdict.get("feasible") == "unsat":
        return "vacuous"
    answer, kind = query.get("ans"), query["p"][0]
    if kind in ("ule", "uge", "nowrap"):
        if answer is True and verdict["holds"] == "sat":
            return "unsound"
        if answer is False and verdict["holds"] == "unsat":
            return "flip"
    elif kind in ("truth", "lt"):
        yes, no = ("can_true", "can_false") if kind == "truth" else ("can_lt", "can_ge")
        if (
            answer is True
            and verdict[no] == "sat"
            or answer is False
            and verdict[yes] == "sat"
        ):
            return "unsound"
        if answer is None and (verdict[yes] == "unsat") != (verdict[no] == "unsat"):
            return "flip"
    return "timeout" if "unknown" in verdict.values() else "same"


def shard_of(key, shards):
    return int(hashlib.md5(key.encode()).hexdigest()[:8], 16) % shards


def run_shard(path, shard):
    """Decides one shard's queries in a fresh process; Z3 terms accumulate in a process, so
    it exits after a batch with status 3 and the driver restarts it."""
    done = Path(f"{path}.{shard}")
    items = load(f"{path}.in{shard}")
    results = load(done) if done.exists() else {}
    current = Path(f"{path}.{shard}.cur")
    # The query a crashed run was deciding is not retried.
    if current.exists() and (crashed := current.read_text()) and crashed not in results:
        results[crashed] = ("crash", None)
    todo = [item for item in items if item[0] not in results]
    for item in todo[:80]:
        current.write_text(item[0])
        key, result = decide_one(item)
        results[key] = result
    with open(f"{done}.tmp", "wb") as fh:
        pickle.dump(results, fh)
    os.replace(f"{done}.tmp", done)
    current.unlink(missing_ok=True)
    sys.exit(3 if len(todo) > 80 else 0)


def decide(profile, out, reuse, jobs, shards=32):
    """Decides every logged decision of `profile`, reusing the verdicts in `reuse` files for
    queries with the same slice and answer."""
    data = load(profile)
    known = {}
    for path in reuse:
        known.update(load(path))
    split = [[] for _ in range(shards)]
    for key, query in data["queries"].items():
        if query["p"][0] in KINDS and key not in known:
            split[shard_of(key, shards)].append((key, query))
    for shard, items in enumerate(split):
        if not Path(f"{out}.in{shard}").exists():
            items.sort(key=lambda item: len(item[1]["n"]))
            with open(f"{out}.in{shard}", "wb") as fh:
                pickle.dump(items, fh)
    pending, running = list(range(shards)), {}
    while pending or running:
        while pending and len(running) < jobs:
            shard = pending.pop(0)
            command = [sys.executable, __file__, "decide-shard", str(out), str(shard)]
            running[shard] = subprocess.Popen(command)
        for shard, process in list(running.items()):
            if (status := process.poll()) is not None:
                del running[shard]
                if status != 0:
                    pending.append(shard)
        time.sleep(1)
    results = {k: v for k, v in known.items() if k in data["queries"]}
    for shard in range(shards):
        results.update(load(f"{out}.{shard}"))
    with open(out, "wb") as fh:
        pickle.dump(results, fh)
    print(f"decided {len(results)} queries")


# === Reports ===


def report(profile, results, examples=None):
    data, verdicts = load(profile), load(results)
    rows = collections.defaultdict(collections.Counter)
    found = collections.defaultdict(list)
    for key, (status, verdict) in verdicts.items():
        query, count = data["queries"].get(key), data["counts"].get(key, 0)
        if query is None:
            continue
        row = rows[query["q"]]
        row["unique"] += 1
        row["total"] += count
        verdict_class = classify(query, status, verdict)
        row[verdict_class] += 1
        row[f"{verdict_class}_total"] += count
        if verdict_class in ("flip", "unsound"):
            found[f"{verdict_class}-{query['q']}"].append((count, key))
    columns = ("unique", "total", "flip", "flip_total", "unsound", "vacuous", "timeout")
    print(f"| consumer | {' | '.join(columns)} |")
    print(f"|---|{'---|' * len(columns)}")
    for name, row in sorted(rows.items(), key=lambda kv: -kv[1]["total"]):
        print(f"| {name} | {' | '.join(str(row[c]) for c in columns)} |")
    total = collections.Counter()
    for row in rows.values():
        total.update(row)
    print(f"| all | {' | '.join(str(total[c]) for c in columns)} |")
    if examples:
        Path(examples).mkdir(parents=True, exist_ok=True)
        for name, items in found.items():
            items.sort(reverse=True)
            safe = "".join(c if c.isalnum() or c in "-." else "_" for c in name)
            with open(Path(examples) / f"{safe}.txt", "w") as fh:
                fh.writelines(f"{count} {key}\n" for count, key in items[:200])


def shape(nodes, index, depth, names):
    """The canonical pattern of the slice at `index` to `depth` operations: commutative
    operands sorted, small constants kept, and leaves named in order of appearance."""
    node = nodes[index]
    match node["o"]:
        case "const":
            return node["c"] if int(node["c"], 16) < 1 << 64 else "C"
        case "word":
            if depth > 0:
                return shape(nodes, node["a"][0], depth, names)
    if node["o"] == "leaf" or depth == 0:
        return names.setdefault(index, f"v{len(names)}")
    args = [shape(nodes, a, depth - 1, names) for a in node["a"]]
    if node["o"] in COMMUTATIVE:
        args.sort()
    extra = node.get("x")
    return f"({node['o']}{extra if extra else ''} {' '.join(args)})"


def shapes(profile, results, depth, limit):
    data, verdicts = load(profile), load(results)
    counts, unique = collections.Counter(), collections.Counter()
    for key, (status, verdict) in verdicts.items():
        query = data["queries"].get(key)
        if query is None or classify(query, status, verdict) != "flip":
            continue
        names = {}
        pattern = " | ".join(shape(query["n"], r, depth, names) for r in query["r"])
        pattern = f"{query['p'][0]}: {pattern}"
        counts[pattern] += data["counts"][key]
        unique[pattern] += 1
    for pattern, count in counts.most_common(limit):
        print(f"{count:7} {unique[pattern]:5} {pattern}")


def table_key(query, depth):
    """A flip's table entry: the root pattern to `depth` operations with the facts of the
    slice leaves it reaches as the abstract inputs, and the question."""
    nodes = query["n"]

    def leaf_facts(index):
        node = nodes[index]
        return f"[{node['lo']},{node['hi']}]" if node["o"] == "leaf" else "T"

    names = {}
    pattern = " | ".join(shape(nodes, r, depth, names) for r in query["r"])
    inputs = " ".join(
        f"{name}={leaf_facts(index)}"
        for index, name in sorted(names.items(), key=lambda kv: kv[1])
    )
    return f"{query['p']}: {pattern} {inputs}"


def tables(train, train_results, test, test_results, depth):
    """The flips of `train` as table entries keyed by pattern and abstract inputs (an entry
    whose inputs equal another's is subsumed), and the share of `test`'s flips they cover."""

    def flips(profile, results):
        data, verdicts = load(profile), load(results)
        found = collections.Counter()
        for key, (status, verdict) in verdicts.items():
            query = data["queries"].get(key)
            if query is not None and classify(query, status, verdict) == "flip":
                found[table_key(query, depth)] += data["counts"][key]
        return found

    learned, held_out = flips(train, train_results), flips(test, test_results)
    covered = [key for key in held_out if key in learned]
    total = sum(held_out.values())
    hits = sum(held_out[key] for key in covered)
    print(f"table entries: {len(learned)} for {sum(learned.values())} training flips")
    print(f"held-out flips: {len(held_out)} unique, {total} total")
    print(
        f"covered: {len(covered)} unique ({len(covered) / max(len(held_out), 1):.1%}), {hits} total ({hits / max(total, 1):.1%})"
    )


# === Best abstract values ===


def best(query, timeout_ms=10000):
    """The best known bits and unsigned range of the first root: one query per bit, and a
    binary search on each bound, as in section 3 of the paper."""
    z3 = z3_module()
    encoder = Encoder(z3, query["n"])
    root = encoder.term(query["r"][0])
    width = root.size()
    solver = z3.Solver()
    solver.set("timeout", timeout_ms)
    solver.add(*encoder.assumptions)

    def impossible(condition):
        solver.push()
        solver.add(condition)
        verdict = solver.check()
        solver.pop()
        return verdict == z3.unsat

    zeros = ones = 0
    for bit in range(width):
        selected = z3.Extract(bit, bit, root)
        if impossible(selected == 1):
            zeros |= 1 << bit
        elif impossible(selected == 0):
            ones |= 1 << bit
    lo, hi = ones, mask(width) & ~zeros
    # The smallest value: the largest `lo` such that no value lies below it.
    low, high = lo, hi
    while low < high:
        middle = (low + high + 1) // 2
        low, high = (
            (middle, high) if impossible(z3.ULT(root, middle)) else (low, middle - 1)
        )
    lo = low
    low, high = lo, hi
    while low < high:
        middle = (low + high) // 2
        low, high = (
            (low, middle) if impossible(z3.UGT(root, middle)) else (middle + 1, high)
        )
    return {"zeros": hex(zeros), "ones": hex(ones), "lo": hex(lo), "hi": hex(low)}


# === Completeness ===


def complete(width):
    """Exhaustive forward and backward completeness of each operation at a small width, for
    known bits and unsigned ranges (Giacobazzi et al.). A use is worth a composite
    transformer only when its producer is not forward complete and its consumer is not
    backward complete in that operand."""
    top = mask(width)
    values = range(1 << width)

    def signed(x):
        return x - (1 << width) if x >> (width - 1) else x

    ops = {
        "add": lambda a, b: (a + b) & top,
        "sub": lambda a, b: (a - b) & top,
        "mul": lambda a, b: (a * b) & top,
        "div": lambda a, b: a // b if b else 0,
        "mod": lambda a, b: a % b if b else 0,
        "and": lambda a, b: a & b,
        "or": lambda a, b: a | b,
        "xor": lambda a, b: a ^ b,
        "shl": lambda s, v: (v << s) & top if s < width else 0,
        "shr": lambda s, v: v >> s if s < width else 0,
        "sar": lambda s, v: (signed(v) >> min(s, width)) & top,
        "lt": lambda a, b: int(a < b),
        "slt": lambda a, b: int(signed(a) < signed(b)),
        "eq": lambda a, b: int(a == b),
        "not": lambda a: ~a & top,
        "clz": lambda a: width - a.bit_length(),
    }

    def bits_alpha(values):
        zeros = ones = top
        for v in values:
            zeros &= ~v
            ones &= v
        return (zeros & top, ones)

    def bits_gamma(element):
        zeros, ones = element
        return frozenset(v for v in values if not v & zeros and v & ones == ones)

    bits_elements = [
        (
            sum(1 << i for i, t in enumerate(trits) if t == 0),
            sum(1 << i for i, t in enumerate(trits) if t == 1),
        )
        for trits in itertools.product((0, 1, 2), repeat=width)
    ]
    domains = {
        "known bits": (bits_alpha, bits_gamma, bits_elements),
        "unsigned range": (
            lambda vs: (min(vs), max(vs)),
            lambda e: frozenset(range(e[0], e[1] + 1)),
            [(lo, hi) for lo in values for hi in range(lo, top + 1)],
        ),
    }
    sets = [
        frozenset(v for v in values if bits >> v & 1)
        for bits in range(1, 1 << (1 << width))
    ]
    for name, (alpha, gamma, elements) in domains.items():
        print(f"## {name} (width {width})")
        for op, f in ops.items():
            arity = f.__code__.co_argcount

            def image(inputs, f=f):
                return frozenset(f(*args) for args in itertools.product(*inputs))

            forward = all(
                gamma(alpha(out)) == out
                for inputs in itertools.product(elements, repeat=arity)
                for out in [image([gamma(e) for e in inputs])]
            )
            backward = []
            for position in range(arity):
                ok = True
                for exact in sets:
                    closed = gamma(alpha(exact))
                    if closed == exact:
                        continue
                    for others in itertools.product(elements, repeat=arity - 1):
                        rest = [gamma(e) for e in others]
                        a = image(rest[:position] + [exact] + rest[position:])
                        b = image(rest[:position] + [closed] + rest[position:])
                        if alpha(a) != alpha(b):
                            ok = False
                            break
                    if not ok:
                        break
                backward.append("B" if ok else "-")
            print(
                f"{op:4} forward={'F' if forward else '-'} backward=[{' '.join(backward)}]"
            )


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("aggregate")
    command.add_argument("out", type=Path)
    command.add_argument("logs", nargs="+", type=Path)
    command = commands.add_parser("decide")
    command.add_argument("profile", type=Path)
    command.add_argument("out", type=Path)
    command.add_argument("--reuse", nargs="*", default=[], type=Path)
    command.add_argument(
        "-j", "--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2)
    )
    command = commands.add_parser("decide-shard")
    command.add_argument("out", type=Path)
    command.add_argument("shard", type=int)
    command = commands.add_parser("report")
    command.add_argument("profile", type=Path)
    command.add_argument("results", type=Path)
    command.add_argument("--examples", type=Path)
    command = commands.add_parser("shapes")
    command.add_argument("profile", type=Path)
    command.add_argument("results", type=Path)
    command.add_argument("--depth", type=int, default=3)
    command.add_argument("--limit", type=int, default=40)
    command = commands.add_parser("tables")
    command.add_argument("train", type=Path)
    command.add_argument("train_results", type=Path)
    command.add_argument("test", type=Path)
    command.add_argument("test_results", type=Path)
    command.add_argument("--depth", type=int, default=3)
    command = commands.add_parser("best")
    command.add_argument("query", help="one logged JSON line")
    command = commands.add_parser("complete")
    command.add_argument("--width", type=int, default=3)
    args = parser.parse_args()
    match args.command:
        case "aggregate":
            aggregate(args.out, args.logs)
        case "decide":
            decide(args.profile, args.out, args.reuse, args.jobs)
        case "decide-shard":
            run_shard(args.out, args.shard)
        case "report":
            report(args.profile, args.results, args.examples)
        case "shapes":
            shapes(args.profile, args.results, args.depth, args.limit)
        case "tables":
            tables(
                args.train, args.train_results, args.test, args.test_results, args.depth
            )
        case "best":
            print(json.dumps(best(json.loads(args.query))))
        case "complete":
            complete(args.width)


if __name__ == "__main__":
    main()
