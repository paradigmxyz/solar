"""Loops of a closed trip count: the generic route's unrolled loops (solidity-lean
Verify/Generic/Unroll.lean, `Generic.checkL` over `Loop.eraseLoopCall`).

A `for` loop whose counter starts at a literal, steps by a literal, is compared with a literal (or
with a modifier parameter every invocation of the modifier passes a literal for) and is assigned
nowhere in the body runs the same number of iterations on every call. The kernel unrolls such a
loop in the source erasure (one iteration per `Stmt.evalFor` iteration, at most
`Loop.unrollBudget`) and the symbolic run of the lowered MIR unrolls it too (it folds the words
its branches read); the two trees must agree, so nothing here is trusted: `trip_count` only routes
a contract to the generic route instead of the loop cut-point route. A loop it admits that the
kernel does not unroll is refused there ("source tree undefined").

Refused here (the loop stays on the loop route): `while` and `do`-`while` loops, `break` and
`continue` anywhere in the body (the erasure has no leaf for either), a counter other than one
`uint256` local, a condition other than `counter CMP bound`, a step other than `++`, `--`,
`+= LIT` or `-= LIT`, a body that assigns the counter, more than `UNROLL_BUDGET` iterations, and a
counter that would leave the word range.
"""

UNROLL_BUDGET = 256  # Loop.unrollBudget (Verify/LoopSource/Proof/EraseLoopCall.lean)
WORD = 1 << 256
LOOPS = ("ForStatement", "WhileStatement", "DoWhileStatement")


def _walk(node):
    if isinstance(node, dict):
        yield node
        for v in node.values():
            yield from _walk(v)
    elif isinstance(node, list):
        for v in node:
            yield from _walk(v)


def _number(e):
    """The value of a plain number literal, or None."""
    if (
        not isinstance(e, dict)
        or e.get("nodeType") != "Literal"
        or e.get("kind") != "number"
    ):
        return None
    if e.get("subdenomination"):
        return None
    v = str(e.get("value", "")).replace("_", "")
    try:
        n = int(v, 0)
    except ValueError:
        return None
    return n if 0 <= n < WORD else None


def _word(e, env):
    """A literal word, or an identifier ENV binds to one (a modifier parameter's literal)."""
    n = _number(e)
    if n is not None:
        return n
    if isinstance(e, dict) and e.get("nodeType") == "Identifier":
        return env.get(e.get("referencedDeclaration"))
    return None


def _is_uint256_local(decl):
    return (
        isinstance(decl, dict)
        and decl.get("nodeType") == "VariableDeclaration"
        and decl.get("stateVariable") is False
        and decl.get("storageLocation") == "default"
        and (decl.get("typeDescriptions") or {}).get("typeString") == "uint256"
    )


def _ident(e):
    return (
        e.get("referencedDeclaration")
        if isinstance(e, dict) and e.get("nodeType") == "Identifier"
        else None
    )


_CMP = {
    "<": lambda a, b: a < b,
    "<=": lambda a, b: a <= b,
    ">": lambda a, b: a > b,
    ">=": lambda a, b: a >= b,
    "!=": lambda a, b: a != b,
}
_FLIP = {"<": ">", "<=": ">=", ">": "<", ">=": "<=", "!=": "!="}


def _counter_init(loop, holder):
    """(the counter's declaration id, its first word) of a `for` loop's initialization: a
    declaration of one uint256 local (a literal, or none: 0), or an assignment of a literal to a
    uint256 local the holder declares with no initial value or a literal."""
    init = loop.get("initializationExpression")
    if (
        isinstance(init, dict)
        and init.get("nodeType") == "VariableDeclarationStatement"
    ):
        ds = init.get("declarations") or []
        if len(ds) != 1 or not _is_uint256_local(ds[0]):
            return None
        v = init.get("initialValue")
        n = 0 if v is None else _number(v)
        return None if n is None else (ds[0]["id"], n)
    if isinstance(init, dict) and init.get("nodeType") == "ExpressionStatement":
        a = init.get("expression") or {}
        if a.get("nodeType") != "Assignment" or a.get("operator") != "=":
            return None
        cid = _ident(a.get("leftHandSide"))
        n = _number(a.get("rightHandSide"))
        decls = {
            d["id"]: d
            for d in _walk(holder)
            if isinstance(d, dict)
            and d.get("nodeType") == "VariableDeclaration"
            and "id" in d
        }
        if cid is None or n is None or not _is_uint256_local(decls.get(cid)):
            return None
        return cid, n
    return None


def _step(loop, cid):
    """The counter's step as a function of words, or None."""
    e = loop.get("loopExpression")
    e = (
        e.get("expression")
        if isinstance(e, dict) and e.get("nodeType") == "ExpressionStatement"
        else None
    )
    if not isinstance(e, dict):
        return None
    if e.get("nodeType") == "UnaryOperation" and _ident(e.get("subExpression")) == cid:
        if e.get("operator") == "++":
            return lambda v: v + 1
        if e.get("operator") == "--":
            return lambda v: v - 1
        return None
    if e.get("nodeType") == "Assignment" and _ident(e.get("leftHandSide")) == cid:
        n = _number(e.get("rightHandSide"))
        if n is None:
            return None
        if e.get("operator") == "+=":
            return lambda v: v + n
        if e.get("operator") == "-=":
            return lambda v: v - n
    return None


def _assigns(body, cid):
    for n in _walk(body):
        t = n.get("nodeType")
        if t == "Assignment" and _ident(n.get("leftHandSide")) == cid:
            return True
        if (
            t == "UnaryOperation"
            and n.get("operator") in ("++", "--", "delete")
            and _ident(n.get("subExpression")) == cid
        ):
            return True
    return False


def trip_count(loop, holder, env):
    """The iterations of LOOP on every call, or None when its count is not closed in the shape
    above. HOLDER is the function or modifier that holds it, ENV maps declaration ids to the
    literal words they hold (a modifier's parameters at one invocation)."""
    if loop.get("nodeType") != "ForStatement":
        return None
    body = loop.get("body")
    if any(n.get("nodeType") in ("Break", "Continue") for n in _walk(body)):
        return None
    ci = _counter_init(loop, holder)
    if ci is None:
        return None
    cid, v = ci
    cond = loop.get("condition")
    if (
        not isinstance(cond, dict)
        or cond.get("nodeType") != "BinaryOperation"
        or cond.get("operator") not in _CMP
    ):
        return None
    op = cond["operator"]
    if _ident(cond.get("leftExpression")) == cid:
        bound = _word(cond.get("rightExpression"), env)
    elif _ident(cond.get("rightExpression")) == cid:
        bound, op = _word(cond.get("leftExpression"), env), _FLIP[op]
    else:
        return None
    step = _step(loop, cid)
    if bound is None or step is None or _assigns(body, cid):
        return None
    n = 0
    while _CMP[op](v, bound):
        n += 1
        v = step(v)
        if n > UNROLL_BUDGET or not 0 <= v < WORD:
            return None
    return n


def _modifier_envs(mod, lin):
    """Each invocation of the modifier MOD in the linearization LIN as {parameter id: literal word};
    None when one passes a word that is not a literal."""
    params = [p["id"] for p in (mod.get("parameters") or {}).get("parameters", [])]
    envs = []
    for c in lin:
        for fn in c.get("nodes", []):
            if fn.get("nodeType") != "FunctionDefinition":
                continue
            for inv in fn.get("modifiers") or []:
                name = inv.get("modifierName") or {}
                if name.get("referencedDeclaration") != mod.get("id"):
                    continue
                args = inv.get("arguments") or []
                if len(args) != len(params):
                    return None
                ws = [_number(a) for a in args]
                if any(w is None for w in ws):
                    return None
                envs.append(dict(zip(params, ws)))
    return envs


def unrolled(lin):
    """{id(loop node): (holder name, iterations)} for every loop of the linearization LIN's own
    functions and modifiers whose trip count is closed on every invocation; loops not in it are
    not closed (or not the contract's own code)."""
    out = {}
    for c in lin:
        for holder in c.get("nodes", []):
            t = holder.get("nodeType")
            if t not in ("FunctionDefinition", "ModifierDefinition"):
                continue
            envs = _modifier_envs(holder, lin) if t == "ModifierDefinition" else [{}]
            if envs is None:
                continue
            for loop in (
                n for n in _walk(holder.get("body")) if n.get("nodeType") in LOOPS
            ):
                counts = [trip_count(loop, holder, env) for env in envs] or [None]
                if all(k is not None for k in counts):
                    out[id(loop)] = (
                        holder.get("name") or holder.get("kind") or "",
                        max(counts),
                    )
    return out
