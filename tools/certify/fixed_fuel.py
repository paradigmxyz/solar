#!/usr/bin/env python3
"""The fixed-fuel gas stage: a resource obligation for a contract with one loop.

  tools/certify/fixed_fuel.py SOURCE.sol [--contract C] [--solar BIN] [--solc BIN] [--out FILE]

The loop checker's bound is `gasBoundL c n = 22100 * (n * bmax) + memory` at a block fuel `n`
where the final EVM IR ends. For straight-line code `n` is a fixed stage fuel. For a loop it is
`E + k * B + X` after `k` iterations (Verify/Gas/FixedFuel/Run.lean), so the stage needs a bound
`M` on `k` over every call. This stage computes the obligation's numbers, never a proof:

* `M` from the source loop's shape (`source_loops`): a counted `for` loop whose counter starts
  at a literal, steps by one and is compared with a literal (`M` is the literal distance) or
  with a word of the call or the state (`M` is the word type's range: a call can make it that
  large). Anything else is outside the shape and unsupported.
* `B`, `E` and `X` from the final EVM IR's control flow (`cfg_loop`): the loop is the one
  strongly connected component, with one entry block, its header. `B` is the longest path from
  the header back to it, `X` the longest from the header to an end, and `E` the rest of the
  longest path from the entry, so the fuel is `F = E + M * B + X` (`fixedFuel`).
* `bmax` and the memory term from the loop checker's certificate (`asm_cert.infer`), as
  `generic.gas_need` computes them.

The obligation is `G = 22100 * (F * bmax) + memory = M * perIter + exit`, where
`perIter = 22100 * (B * bmax)` and `exit = 22100 * ((E + X) * bmax) + memory`
(`Verify.Gas.FixedFuel.gasBoundL_eq`). Its verdict is `verdictOf`'s:

  0  BOUNDED G: G is below 2^64; the obligation is Shapes.Resources at G, with the loop's bridge
  1  REJECTED: resource: out of gas: G is at least 2^64; no Resources holds at it
  3  BLOCKED: <reason>: the loop is outside the counted shape, or the control flow is not one
     single-entry loop; nothing is claimed

A revert is none of these: a run that reverts is a result, which the bound covers. Nothing here
selects by contract, file or hash.
"""

import argparse
import dataclasses
import json
import pathlib
import re
import sys
import tempfile
import typing

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import asm_cert
import generic
import loop_gas_schema as schema

GAS_LIMIT = 2**64
ITEM = 22100
STAGE_RE = re.compile(r"^-- solar-lean-stage: kind=(\w+) index=(\d+)", re.MULTILINE)


class Unsupported(Exception):
    """The loop or its control flow is outside what the fixed-fuel stage bounds."""


# --- the source loop's shape -----------------------------------------------------------------


# --- the solc AST: a validated view of its nodes ------------------------------------------------
#
# The solc AST is a tree of objects whose keys depend on their nodeType, not one closed schema. It is
# read through Node, built once for the whole tree: every key this stage consumes is validated when
# the view is built (a scalar's type, a child node's or a list of children's shape), and the code
# reads typed attributes only. Keys it does not consume stay opaque. A node whose consumed key has the
# wrong type is refused (schema.SchemaError, naming the key's path). The schema documents (the
# obligation this stage writes) are dataclasses.

_SCALARS = (
    # attribute, JSON key, type, the node types it is read on (None: every node)
    ("node_type", "nodeType", str, None),
    ("name", "name", str, None),
    ("kind", "kind", str, None),
    ("value", "value", str, ("Literal",)),
    ("subdenomination", "subdenomination", str, ("Literal",)),
    ("id", "id", int, None),
    ("referenced_declaration", "referencedDeclaration", int, None),
    ("operator", "operator", str, None),
    ("src", "src", str, None),
    ("contract_kind", "contractKind", str, None),
    ("abstract", "abstract", bool, None),
)
_CHILD = (
    ("initial_value", "initialValue"),
    ("expression", "expression"),
    ("left_hand_side", "leftHandSide"),
    ("right_hand_side", "rightHandSide"),
    ("sub_expression", "subExpression"),
    ("left_expression", "leftExpression"),
    ("right_expression", "rightExpression"),
    ("body", "body"),
    ("initialization_expression", "initializationExpression"),
    ("loop_expression", "loopExpression"),
    ("condition", "condition"),
)
_CHILDREN = (("declarations", "declarations"), ("nodes", "nodes"))


def _jtype(v):
    return {
        type(None): "null",
        bool: "a boolean",
        int: "an integer",
        float: "a number",
        str: "a string",
        list: "an array",
        dict: "an object",
    }.get(type(v), type(v).__name__)


def _want(tp):
    return {str: "a string", int: "an integer", bool: "a boolean"}[tp]


class Node:
    """A validated view of one solc AST node (or of an object a node holds in a consumed key), built
    with every node below it: the scalars of _SCALARS (None when absent), the child nodes of _CHILD
    (None when absent or null), the lists of _CHILDREN ([] when absent), the type string of its
    typeDescriptions, and its parameters (a ParameterList node, or a ParameterList's own list)."""

    __slots__ = (
        *(a for a, _, _, _ in _SCALARS),
        *(a for a, _ in _CHILD),
        *(a for a, _ in _CHILDREN),
        "type_string",
        "parameter_list",
        "parameters",
        "path",
        "_empty",
        "_children",
        "_below",
    )

    def __init__(self, raw, path="ast", _memo=None):
        if not isinstance(raw, dict):
            raise schema.SchemaError(f"{path}: expected an object, not {_jtype(raw)}")
        memo = {} if _memo is None else _memo
        memo[id(raw)] = self
        self.path = path
        nt = raw.get("nodeType")
        for attr, key, tp, only in _SCALARS:
            v = raw.get(key) if only is None or nt in only else None
            if v is not None and not (type(v) is tp):
                raise schema.SchemaError(
                    f"{path}.{key}: expected {_want(tp)} or null, not {_jtype(v)}"
                )
            setattr(self, attr, v)

        def node(v, p):
            if v is None:
                return None
            if not isinstance(v, dict):
                raise schema.SchemaError(
                    f"{p}: expected an object or null, not {_jtype(v)}"
                )
            return memo.get(id(v)) or Node(v, p, memo)

        def nodes(v, p):
            if v is None:
                return []
            if not isinstance(v, list):
                raise schema.SchemaError(
                    f"{p}: expected an array or null, not {_jtype(v)}"
                )
            return [node(x, f"{p}[{i}]") for i, x in enumerate(v)]

        for attr, key in _CHILD:
            setattr(self, attr, node(raw.get(key), f"{path}.{key}"))
        for attr, key in _CHILDREN:
            setattr(self, attr, nodes(raw.get(key), f"{path}.{key}"))
        td = raw.get("typeDescriptions")
        if td is not None and not isinstance(td, dict):
            raise schema.SchemaError(
                f"{path}.typeDescriptions: expected an object or null, not {_jtype(td)}"
            )
        ts = (td or {}).get("typeString")
        if ts is not None and not isinstance(ts, str):
            raise schema.SchemaError(
                f"{path}.typeDescriptions.typeString: expected a string or null, not {_jtype(ts)}"
            )
        self.type_string = ts
        ps = raw.get("parameters")
        if ps is None or isinstance(ps, dict):
            self.parameter_list, self.parameters = node(ps, f"{path}.parameters"), []
        elif isinstance(ps, list):
            self.parameter_list = None
            self.parameters = nodes(ps, f"{path}.parameters")
        else:
            raise schema.SchemaError(
                f"{path}.parameters: expected an object, an array or null, not {_jtype(ps)}"
            )
        self._empty = not raw
        # The nodes one key below (children) and every node below, through objects without a
        # nodeType (_below: generic.walk's order, restricted to nodes).
        self._children = []
        self._below = []

        def below(v, p, top):
            if isinstance(v, dict):
                if "nodeType" in v:
                    n = node(v, p)
                    self._below.append(n)
                    if top:
                        self._children.append(n)
                else:
                    for k, x in v.items():
                        below(x, f"{p}.{k}", False)
            elif isinstance(v, list):
                for i, x in enumerate(v):
                    if isinstance(x, dict) and "nodeType" in x:
                        n = node(x, f"{p}[{i}]")
                        self._below.append(n)
                        if top:
                            self._children.append(n)
                    else:
                        below(x, f"{p}[{i}]", False)

        for k, v in raw.items():
            below(v, f"{path}.{k}", True)

    def empty(self):
        return self._empty

    def children(self):
        """The child nodes, in key order: each object value with a nodeType, then each such element
        of a list value."""
        return iter(self._children)

    def walk(self):
        """This node and every node below it, depth first (generic.walk's order over the nodes)."""
        yield self
        for n in self._below:
            yield from n.walk()


EMPTY = Node({})


@dataclasses.dataclass
class SourceLoop:
    """A counted loop of the source: its function, its src range, its bound M and its limit's kind."""

    function: str | None
    src: str | None
    M: int
    limit: str


def uint_bits(type_string):
    m = re.fullmatch(r"uint(\d*)", (type_string or "").strip())
    return int(m.group(1) or 256) if m else None


def literal_value(node):
    if (
        node is None
        or node.node_type != "Literal"
        or node.kind != "number"
        or node.subdenomination
    ):
        return None
    value = node.value
    if not isinstance(value, str):
        return None
    try:
        return int(value.replace("_", ""), 0)
    except ValueError:
        return None


def type_of(node):
    return (node.type_string if node is not None else None) or ""


def decl_id(node):
    """NODE's declaration id, refused when missing: two missing ids never match."""
    if node.id is None:
        raise schema.SchemaError(f"{node.path}: missing key 'id'")
    return node.id


def ref_of(node):
    """The declaration an Identifier NODE refers to, refused when missing."""
    if node.referenced_declaration is None:
        raise schema.SchemaError(f"{node.path}: missing key 'referencedDeclaration'")
    return node.referenced_declaration


def is_var(node, vid):
    """Whether NODE is an Identifier of the declaration VID (an id, never None)."""
    if vid is None:
        raise schema.SchemaError("a counter with no declaration id is compared")
    return node is not None and node.node_type == "Identifier" and ref_of(node) == vid


def counter_of(init):
    """The counter's declaration id, its bits and its literal start."""
    if init is None:
        raise Unsupported("the loop has no initialization of its counter")
    ex = init.expression or EMPTY
    if init.node_type == "VariableDeclarationStatement":
        decls = init.declarations
        if len(decls) != 1 or decls[0] is None:
            raise Unsupported("the initialization declares other than one counter")
        d, v = decls[0], init.initial_value
        vid, bits = decl_id(d), uint_bits(type_of(d))
    elif (
        init.node_type == "ExpressionStatement"
        and ex.node_type == "Assignment"
        and ex.operator == "="
        and (ex.left_hand_side or EMPTY).node_type == "Identifier"
    ):
        lhs = ex.left_hand_side
        v, vid, bits = (
            ex.right_hand_side,
            ref_of(lhs),
            uint_bits(type_of(lhs)),
        )
    else:
        raise Unsupported("the initialization is not a counter set to a literal")
    start = literal_value(v) if v is not None else None
    if bits is None or start is None:
        raise Unsupported(
            "the counter is not an unsigned integer that starts at a literal"
        )
    return vid, bits, start


def steps_by_one(expr, vid):
    e = (expr or EMPTY).expression or EMPTY
    if (
        e.node_type == "UnaryOperation"
        and e.operator == "++"
        and is_var(e.sub_expression or EMPTY, vid)
    ):
        return True
    return (
        e.node_type == "Assignment"
        and e.operator == "+="
        and is_var(e.left_hand_side, vid)
        and literal_value(e.right_hand_side) == 1
    )


def bound_of(cond, vid, bits, start, checked):
    """The iteration bound M of the condition, and whether it is a literal distance."""
    if cond is None or cond.node_type != "BinaryOperation":
        raise Unsupported("the condition is not a comparison of the counter")
    op, lhs, rhs = cond.operator, cond.left_expression, cond.right_expression
    if is_var(rhs, vid) and op in (">", ">="):
        op, lhs, rhs = {">": "<", ">=": "<="}[op], rhs, lhs
    if not is_var(lhs, vid) or op not in ("<", "<=", "!="):
        raise Unsupported(
            "the condition is not the counter compared with a limit (<, <=, !=)"
        )
    if op != "<" and not checked:
        raise Unsupported(
            "an unchecked counter that the condition does not stop below its limit can wrap"
        )
    wrap = 2**bits - start  # checked: the increment past the type's range reverts
    k = literal_value(rhs)
    if k is not None:
        m = {
            "<": k - start,
            "<=": k - start + 1,
            "!=": k - start if k >= start else wrap,
        }[op]
        return max(0, min(m, wrap)), True
    rb = uint_bits(type_of(rhs))
    if rb is None:
        raise Unsupported("the limit is neither a literal nor an unsigned word")
    top = 2**rb - 1
    m = {"<": top - start, "<=": top - start + 1, "!=": wrap}[op]
    return max(0, min(m, wrap)), False


def body_ok(body, vid):
    for n in body.walk():
        t = n.node_type
        if t in ("ForStatement", "WhileStatement", "DoWhileStatement"):
            raise Unsupported("a nested loop")
        if t in ("Break", "Continue"):
            raise Unsupported("break or continue in the body")
        if t == "InlineAssembly":
            raise Unsupported("assembly in the body")
        if t == "Assignment" and is_var(n.left_hand_side, vid):
            raise Unsupported("the body writes the counter")
        if (
            t == "UnaryOperation"
            and n.operator in ("++", "--", "delete")
            and is_var(n.sub_expression or EMPTY, vid)
        ):
            raise Unsupported("the body writes the counter")


def source_loops(ast, contract):
    """Each loop of the contract (SourceLoop): its function, its bound M and whether that is a
    literal distance."""
    defs = [
        d
        for d in Node(ast).nodes
        if d is not None
        and d.node_type == "ContractDefinition"
        and (contract is None or d.name == contract)
    ]
    out = []
    for d in defs:
        for fn in d.walk():
            if (
                fn.node_type != "FunctionDefinition"
                or fn.body is None
                or fn.body.empty()
            ):
                continue
            stack = [(fn.body, True)]
            while stack:
                n, checked = stack.pop()
                t = n.node_type
                if t in ("WhileStatement", "DoWhileStatement"):
                    raise Unsupported(
                        f"{fn.name or fn.kind}: a while loop has no counted shape"
                    )
                if t == "ForStatement":
                    vid, bits, start = counter_of(n.initialization_expression)
                    if not steps_by_one(n.loop_expression, vid):
                        raise Unsupported(
                            f"{fn.name}: the update is not the counter stepped by one"
                        )
                    body_ok(n.body or EMPTY, vid)
                    m, literal = bound_of(n.condition, vid, bits, start, checked)
                    out.append(
                        SourceLoop(
                            function=fn.name or fn.kind,
                            src=n.src,
                            M=m,
                            limit="literal" if literal else "word",
                        )
                    )
                    continue
                for c in n.children():
                    stack.append((c, checked and t != "UncheckedBlock"))
    return out


# --- the final EVM IR's control flow ---------------------------------------------------------


def successors(blocks):
    """Each block's successors; the number past the last block is the one end node."""
    n = len(blocks)
    rets = sorted({i[1] for bl in blocks for i in bl if i[0] == "pushLabel"})
    succ = []
    for b, instrs in enumerate(blocks):
        out, falls = set(), True
        for i in instrs:
            k = i[0]
            if k == "jump":
                out.add(i[1])
                falls = False
                break
            if k == "jumpi":
                out.add(i[1])
            elif k == "jumpDyn":
                out.update(rets)
                falls = False
                break
            elif k in ("stop", "ret", "revert"):
                falls = False
                break
            elif k == "other":
                s = i[1]
                if s == ".invalid":
                    falls = False
                    break
                if s == ".jumpiDyn":
                    out.update(rets)
                elif s.startswith(".jumpTable"):
                    out.update(int(x, 0) for x in re.findall(r"0x[0-9a-fA-F]+|\d+", s))
                    falls = False
                    break
                else:
                    raise Unsupported(
                        f"bb{b}: an instruction the stage does not follow: {s[:60]}"
                    )
        if falls:
            out.add(b + 1)
        succ.append(sorted({min(t, n) for t in out}))
    succ.append([])
    return succ


def sccs(succ):
    index, low, on, stack, comps, counter = {}, {}, set(), [], [], [0]

    def visit(v):
        work = [(v, iter(succ[v]))]
        index[v] = low[v] = counter[0]
        counter[0] += 1
        stack.append(v)
        on.add(v)
        while work:
            u, it = work[-1]
            w = next(it, None)
            if w is None:
                work.pop()
                if work:
                    low[work[-1][0]] = min(low[work[-1][0]], low[u])
                if low[u] == index[u]:
                    comp = set()
                    while True:
                        x = stack.pop()
                        on.discard(x)
                        comp.add(x)
                        if x == u:
                            break
                    comps.append(comp)
            elif w not in index:
                index[w] = low[w] = counter[0]
                counter[0] += 1
                stack.append(w)
                on.add(w)
                work.append((w, iter(succ[w])))
            elif w in on:
                low[u] = min(low[u], index[w])

    for v in range(len(succ)):
        if v not in index:
            visit(v)
    return comps


def longest(succ, src, weight, nodes=None):
    """Longest path weights from src in an acyclic graph (None on a cycle), over nodes."""
    order, state = [], {}

    def dfs(v):
        stack = [(v, iter(succ[v]))]
        state[v] = 1
        while stack:
            u, it = stack[-1]
            w = next(it, None)
            if w is None:
                stack.pop()
                state[u] = 2
                order.append(u)
            elif nodes is not None and w not in nodes:
                continue
            elif state.get(w) == 1:
                raise Unsupported(
                    "a cycle besides the loop's back edges (a nested or irreducible loop)"
                )
            elif w not in state:
                state[w] = 1
                stack.append((w, iter(succ[w])))

    dfs(src)
    best = {}
    for v in reversed(order):
        base = best.get(v)
        if v == src:
            base = weight(v)
        if base is None:
            continue
        best[v] = base
        for w in succ[v]:
            if (nodes is None or w in nodes) and w in state:
                best[w] = max(best.get(w, 0), base + weight(w))
    return best


def cfg_loop(blocks):
    """The one loop of the reachable control flow: header, B, and the graph without back edges."""
    succ = successors(blocks)
    reach, todo = {0}, [0]
    while todo:
        for w in succ[todo.pop()]:
            if w not in reach:
                reach.add(w)
                todo.append(w)
    loops = [
        c
        for c in sccs(succ)
        if c & reach and (len(c) > 1 or any(v in succ[v] for v in c))
    ]
    if len(loops) != 1:
        raise Unsupported(
            f"the final EVM IR has {len(loops)} loops; the fixed-fuel stage takes exactly one"
        )
    comp = loops[0]
    heads = sorted(v for v in comp if v == 0 or any(v in succ[u] for u in reach - comp))
    if len(heads) != 1:
        raise Unsupported(
            f"the loop has {len(heads)} entry blocks; the stage takes one header"
        )
    h = heads[0]
    inner = [[w for w in ws if not (w == h and u in comp)] for u, ws in enumerate(succ)]
    latches = [u for u in comp if h in succ[u]]
    body = longest(inner, h, lambda v: 1, nodes=comp)
    B = max(body[u] for u in latches)
    return h, B, inner


@dataclasses.dataclass
class Fuel:
    """The block fuel F = E + M * B + X of a loop's control flow, and its parts."""

    header: int
    B: int
    X: int
    E: int
    F: int


def fuel(blocks, M):
    """F = E + M * B + X over the control flow, and its parts (Fuel)."""
    h, B, dag = cfg_loop(blocks)
    w = lambda v: 1 + (M * B if v == h else 0)
    total = max(longest(dag, 0, w).values())
    X = max(longest(dag, h, lambda v: 1).values())
    return Fuel(header=h, B=B, X=X, E=total - M * B - X, F=total)


# --- the obligation ----------------------------------------------------------------------------


@dataclasses.dataclass
class CertFacts:
    """The loop checker's certificate (asm_cert.infer, a document asm_cert owns), as far as the
    gas reads it: each block's cost and the memory top."""

    OPEN = True
    costs: list[int]
    top: int
    extra: dict = dataclasses.field(default_factory=dict)


@dataclasses.dataclass
class Obligation:
    """The fixed-fuel obligation (the stage's JSON record)."""

    kind: str
    loop: SourceLoop
    final_evm_ir: str
    header: int
    B: int
    X: int
    E: int
    F: int
    M: int
    bmax: int
    memory: int
    per_iteration_gas: int
    exit_gas: int
    G: int
    verdict: typing.Literal["bounded", "out-of-gas"]
    lean: str


@dataclasses.dataclass
class Blocked:
    """The record of a loop the stage does not bound."""

    kind: str
    verdict: typing.Literal["unsupported"]
    why: str


def last_evm(gen):
    best = None
    for f in sorted(gen.glob("*.lean")):
        m = STAGE_RE.search(f.read_text()[:400])
        if m and m.group(1) == "evm" and (best is None or int(m.group(2)) > best[0]):
            best = (int(m.group(2)), f)
    if best is None:
        raise Unsupported("the stage export has no EVM IR stage")
    return best[1]


def gas_parts(inferred):
    """bmax and the memory term of the certificate INFERRED (CertFacts)."""
    bmax = max(inferred.costs) if inferred.costs else 0
    words = inferred.top // 32
    return bmax, 3 * words + words * words // 512


def obligation(solar, src, contract, ast, tmp):
    """The obligation's JSON record, for generic.py (which records it): compute's Obligation,
    serialized here, at the boundary."""
    return schema.dump(compute(solar, src, contract, ast, tmp))


def compute(solar, src, contract, ast, tmp):
    """The resource obligation's numbers and verdict for SOURCE's contract (one loop): Obligation."""
    loops = source_loops(ast, contract)
    if len(loops) != 1:
        raise Unsupported(
            f"the source has {len(loops)} loops; the fixed-fuel stage takes exactly one"
        )
    M = loops[0].M
    gen = pathlib.Path(tmp) / "gen"
    plain, err = generic.export_stages(solar, src, contract, tmp)
    if plain is None:
        raise Unsupported(
            "the stage exporter rejects the contract: " + (err or "").strip()[:300]
        )
    final = last_evm(gen / contract)
    text = final.read_text()
    outside = asm_cert.outside(text)
    if outside:
        raise Unsupported(
            f"the final EVM IR is outside the loop checker's fragment: {outside}"
        )
    blocks = asm_cert.parse_program(text)
    f = fuel(blocks, M)
    bmax, mem = gas_parts(infer(text, bytes.fromhex(plain)))
    per_iter = ITEM * (f.B * bmax)
    exit_cost = ITEM * ((f.E + f.X) * bmax) + mem
    G = ITEM * (f.F * bmax) + mem
    assert G == M * per_iter + exit_cost
    return Obligation(
        kind="fixed-fuel",
        loop=loops[0],
        final_evm_ir=final.stem,
        header=f.header,
        B=f.B,
        X=f.X,
        E=f.E,
        F=f.F,
        M=M,
        bmax=bmax,
        memory=mem,
        per_iteration_gas=per_iter,
        exit_gas=exit_cost,
        G=G,
        verdict="bounded" if G < GAS_LIMIT else "out-of-gas",
        lean=f"Verify.Gas.FixedFuel.verdictOf (some {M}) {per_iter} {exit_cost}",
    )


def contract_of(ast, contract):
    if contract:
        return contract
    names = [
        d.name
        for d in Node(ast).nodes
        if d is not None
        and d.node_type == "ContractDefinition"
        and d.contract_kind == "contract"
        and not d.abstract
    ]
    if len(names) != 1:
        raise Unsupported(f"{len(names)} concrete contracts; name one with --contract")
    return names[0]


def verdict_line(ob):
    """The verdict's exit code and line of the obligation record OB, for generic.py, which holds the
    JSON: parsed here, at the boundary."""
    return verdict(schema.parse(Obligation, ob, "fixed-fuel obligation"))


def verdict(ob):
    """The verdict's exit code and line of the obligation OB (Obligation)."""
    if ob.verdict == "bounded":
        return (
            0,
            f"BOUNDED {ob.G}: {ob.M} iterations of at most {ob.B} blocks, fuel {ob.F}",
        )
    return 1, (
        f"REJECTED: resource: out of gas: the fixed bound {ob.G} is at least 2^64 "
        f"({ob.M} iterations, {ob.loop.limit} limit, of at most {ob.B} blocks)"
    )


def infer(text, code):
    """asm_cert.infer, with its stack-bound refusal (a SystemExit for the command line) as
    Unsupported, so the run that asked records it, read as CertFacts."""
    try:
        return schema.parse(CertFacts, asm_cert.infer(text, code), "certificate")
    except asm_cert.Unbounded as e:
        raise Unsupported(str(e.code).removeprefix("error: ")) from None


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("source")
    ap.add_argument("--contract")
    ap.add_argument("--solar", default=str(generic.ROOT / "target" / "debug" / "solar"))
    ap.add_argument(
        "--solc",
        default=str(
            pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"
        ),
    )
    ap.add_argument("--out")
    a = ap.parse_args()
    src = pathlib.Path(a.source).resolve()
    try:
        ast, _ = generic.solc_ast(a.solc, src)
        with tempfile.TemporaryDirectory() as tmp:
            ob = compute(a.solar, src, contract_of(ast, a.contract), ast, tmp)
        code, line = verdict(ob)
    except (Unsupported, schema.SchemaError) as e:
        ob, code, line = (
            Blocked(kind="fixed-fuel", verdict="unsupported", why=str(e)),
            3,
            f"BLOCKED: loop: {e}",
        )
    except (generic.Failed, generic.Blocked) as e:
        ob, code, line = (
            Blocked(kind="fixed-fuel", verdict="unsupported", why=str(e)),
            3,
            f"BLOCKED: {e}",
        )
    text = json.dumps(schema.dump(ob), indent=2)
    if a.out:
        pathlib.Path(a.out).write_text(text + "\n")
    print(text)
    print(line)
    sys.exit(code)


if __name__ == "__main__":
    main()
