"""Compare materialized MIR encoders with the ordered ABI operations."""

from copy import deepcopy

from . import abi_effects, abi_loop, abi_zero_copy, mir_cfg, mir_effects, native, prune
from .common import Unsupported

ENCODERS = {"abi_encode", "abi_encode_tree"}
ARRAY_WORD = [abi_loop.WORD_ARRAY, abi_loop.WORD_ARRAY["element"]]
ARRAY_WORD_RETURN = "abi_array_word_return"


def word(argument):
    value, bits = argument
    if bits != 256:
        raise Unsupported("ABI encoder requires a word carrier")
    return value


def cleanup(rule):
    match rule["kind"]:
        case "any":
            return ".word"
        case "uint" if 0 < rule["bits"] <= 256:
            return f"(.uint {rule['bits']})"
        case "boolean":
            return ".boolean"
        case _:
            raise Unsupported("ABI encoder cleanup has an unmodeled scalar rule")


def fields_for(shape, argument):
    value = word(argument)
    if shape["kind"] == "word":
        return [f".word {value}"]
    if shape["kind"] != "tuple" or any(
        field["kind"] != "word" for field in shape["fields"]
    ):
        raise Unsupported("ABI encoder needs static scalar tuple fields")
    result = []
    for index, field in enumerate(shape["fields"]):
        pointer = f"({value} + {32 * index}#256)"
        result.append(f".memory {pointer} {cleanup(field['rule'])}")
    return result


def encoder(op, args, bits, work):
    cursor = 0
    base, selector = "none", "none"
    if op["base"]:
        base = f"(some {word(args[cursor])})"
        cursor += 1
    selector_value = None
    if op["selector"]:
        selector_value = word(args[cursor])
        selector = f"(some {selector_value})"
        cursor += 1
    values = args[cursor:]
    mode = op["mode"]
    if (mode, bits) not in {(1, 256), (2, 512)} or mode == 1 and op["base"]:
        raise Unsupported("ABI encoder needs a scratch slice or an allocated object")
    if op["kind"] == "abi_encode":
        if any(op["functions"]) or len(op["functions"]) != len(values):
            raise Unsupported("ABI encoder needs scalar word leaves")
        fields = [f".word {word(value)}" for value in values]
    else:
        if len(op["shapes"]) != len(values) or any(op["memory_slices"]):
            raise Unsupported("ABI encoder has invalid layout operands")
        if (
            op["shapes"]
            == [
                {"kind": "word", "rule": {"bits": 0, "function": False, "kind": "any"}},
                {"kind": "bytes", "location": 1},
            ]
            and mode == 2
            and not op["base"]
            and selector_value is not None
        ):
            data, width = values[1]
            if width != 512 or op["args"][-1]["type"].get("location") != "calldata":
                raise Unsupported("ABI encoder needs a typed calldata byte range")
            return (
                (
                    f"MIR.LowerAbiEncode.bytesScratch {selector_value} {word(values[0])} "
                    f"({data}.extractLsb' 256 256) ({data}.extractLsb' 0 256) "
                    f"(fun encoded{work} length{work} =>"
                ),
                f"(encoded{work} ++ length{work})",
            )
        fields = [
            field
            for shape, value in zip(op["shapes"], values, strict=True)
            for field in fields_for(shape, value)
        ]
    plan = "[" + ",".join(fields) + "]"
    if mode == 1:
        return (
            f"MIR.LowerAbiEncode.object {selector} {plan} (fun encoded{work} =>",
            f"encoded{work}",
        )
    return (
        f"MIR.LowerAbiEncode.scratch {base} {selector} {plan} (fun encoded{work} length{work} =>",
        f"(encoded{work} ++ length{work})",
    )


def encodes(body):
    return any(
        inst["operation"]["kind"] in ENCODERS
        for block in body["blocks"]
        for inst in block["instructions"]
    )


def function_code(models, body, definitions, fork, cuts):
    params = [mir_effects.scalar_width(ty) for ty in body["params"]]
    binders = " ".join(f"(arg{i} : BitVec {bits})" for i, bits in enumerate(params))
    args = " ".join(f"arg{i}" for i in range(len(params)))
    trees = [
        mir_effects.render(
            abi_effects.product_projections(model),
            definitions,
            abi_fork=fork,
            call_cuts=cuts,
            abi_encoder=encoder if side == 0 else None,
        )
        for side, model in enumerate(models)
    ]
    if any(
        encodes(other) for other in models[1]["functions"] if other["id"] not in cuts
    ):
        raise Unsupported(
            "ABI encoder lowering left an encoder outside a checked callee"
        )
    return f"""
set_option maxRecDepth 16384
set_option maxHeartbeats 5000000
def before (environment : World.Environment) {binders} : MIR.Effects.Tree :=
{trees[0]}
def after (environment : World.Environment) {binders} : MIR.Effects.Tree :=
{trees[1]}
theorem same (environment : World.Environment) {binders} :
    before environment {args} = after environment {args} := by
  simp [before, after, MIR.LowerAbiEncode.scratch, MIR.LowerAbiEncode.object,
    MIR.LowerAbiEncode.bytesScratch, MIR.LowerAbiEncode.load, MIR.LowerAbiEncode.store,
    MIR.LowerAbiEncode.copyCalldata, MIR.LowerAbiEncode.reserve, MIR.LowerAbiEncode.writeStatic,
    MIR.LowerAbiEncode.writeFields, MIR.LowerAbiEncode.Cleanup.apply, MIR.LowerAbiEncode.selectorSize,
    MIR.Effects.abiRevertData, MIR.LowerAlloc.freePointerRequest, MIR.compare, MIR.eval,
    MIR.cast, MIR.shift, Word.shift, MIR.select, MIR.wordBinary, MIR.unary, Word.unary,
    Word.binary, MIR.ternary, BitVec.extractLsb'_append_eq_left, BitVec.extractLsb'_append_eq_right,
    BitVec.setWidth_append_eq_right, BitVec.add_assoc, Nat.mod_mod, BitVec.toNat_ofNat,
    MIR.LowerAbiEncode.cancelBase, MIR.LowerAbiEncode.sliceStart, MIR.LowerAbiEncode.sliceSize, MIR.Effects.highHalfWord, MIR.Effects.highHalfNat] <;>
    simp only [MIR.LowerAbiEncode.cancelBase, BitVec.sub_add_cancel, BitVec.reduceSub]
theorem preserved {{State Halt : Type}} (environment : World.Environment) {binders}
    (handle : MIR.Effects.Request → State → Except Halt (Word × State))
    (finish : MIR.Effects.Boundary → State → Halt) (state : State) :
    MIR.Effects.interpret handle finish (before environment {args}) state =
      MIR.Effects.interpret handle finish (after environment {args}) state :=
  MIR.Effects.contextual _ _ (same environment {args}) handle finish state
#print axioms same
#print axioms preserved
"""


def code(modules, function, definitions, fork, prelude):
    (old, body), (new, target) = [
        abi_effects.selected_body(module, function) for module in modules
    ]
    if not encodes(body):
        raise Unsupported("selected MIR source has no ABI encoder")
    for model in (old, new):
        graph = {
            body["id"]: {
                inst["operation"]["function"]
                for block in body["blocks"]
                for inst in block["instructions"]
                if inst["operation"]["kind"] == "call"
            }
            for body in model["functions"]
        }
        if mir_cfg.recursive(graph):
            raise Unsupported("ABI encoder proof requires acyclic changed calls")
    by_name = {callee["return_buffer"]: callee for callee in old["functions"]}
    remaining = [
        name for name, callee in by_name.items() if encodes(callee) and name != function
    ]
    # Emit each relevant body once. Every semantic encoder in the reachable
    # call graph has its own proof, with a checked body at both bindings.
    retained, tables = abi_effects.unchanged_callees(old, new)
    proof = abi_effects.retained_callee_code(tables, definitions) if retained else ""
    cuts = sorted({*retained, *(by_name[name]["id"] for name in remaining)})
    for name in [*remaining, function]:
        (left, source), (right, target) = [
            abi_effects.selected_body(module, name) for module in modules
        ]
        if (source["id"], source["params"], source["returns"]) != (
            target["id"],
            target["params"],
            target["returns"],
        ):
            raise Unsupported(
                "ABI encoder lowering changed the declared function binding"
            )
        local_cuts = [index for index in cuts if index != source["id"]]
        part = function_code((left, right), source, definitions, fork, local_cuts)
        proof += f"namespace Encoder{source['id']}\n{part}\nend Encoder{source['id']}\n"
    return prelude + proof, cuts


def array_word_tail(model):
    model = deepcopy(model)
    body = next(f for f in model["functions"] if f["id"] == model["entry_id"])
    returns = [
        block for block in body["blocks"] if block["terminator"]["kind"] == "returndata"
    ]
    if len(returns) != 1:
        raise Unsupported("array ABI scratch encoding needs one return block")
    (block,) = returns
    instructions = block["instructions"]
    starts = [
        i
        for i, inst in enumerate(instructions)
        if inst["operation"]["kind"] == "free_pointer"
    ]
    if len(starts) != 1:
        raise Unsupported("array ABI scratch encoding needs one cursor load")
    (start,) = starts
    suffix = deepcopy(block)
    suffix["phis"] = []
    suffix["instructions"] = suffix["instructions"][start:]
    definitions = {inst["result"] for inst in suffix["instructions"]}
    reads = [
        arg for inst in suffix["instructions"] for arg in inst["operation"]["args"]
    ] + suffix["terminator"]["args"]
    incoming = {}
    for arg in reads:
        if arg["kind"] == "local" and arg["index"] not in definitions:
            incoming[arg["index"]] = arg
        elif arg["kind"] not in {"local", "constant"}:
            raise Unsupported(
                "array ABI scratch encoding has an unmodeled tail operand"
            )
    if len(incoming) != 2:
        raise Unsupported("array ABI scratch encoding needs the object and one word")
    arguments = sorted(incoming.values(), key=lambda arg: arg["type"]["kind"])
    object_, scalar = [arg["type"] for arg in arguments]
    if (
        object_["kind"] != "pointer"
        or object_["location"] != "memory"
        or object_["bits"] != 256
        or scalar != mir_cfg.WORD
    ):
        raise Unsupported(
            "array ABI scratch encoding needs a typed memory object and i256"
        )
    parameters = {arg["index"]: index for index, arg in enumerate(arguments)}

    def bind(arg):
        if arg["kind"] == "local" and arg["index"] in parameters:
            return {**arg, "kind": "arg", "index": parameters[arg["index"]]}
        return arg

    for inst in suffix["instructions"]:
        op = inst["operation"]
        op["args"] = list(map(bind, op["args"]))
    suffix["terminator"]["args"] = list(map(bind, suffix["terminator"]["args"]))
    suffix_body = {**body, "params": [object_, scalar], "blocks": [suffix]}
    block["instructions"] = instructions[:start]
    block["terminator"] = {
        "kind": ARRAY_WORD_RETURN,
        "args": arguments,
    }
    return model, {"entry_id": body["id"], "functions": [suffix_body]}


def array_word_code(models, definitions, fork, prelude):
    if not definitions["mcopy"]["forks"][fork]["available"]:
        raise Unsupported("array ABI scratch encoding requires MCOPY")
    old, actual = models
    source = abi_effects.scratch_returns(old, ARRAY_WORD, ARRAY_WORD_RETURN)
    target, tail = array_word_tail(actual)
    candidates = [
        abi_zero_copy.known_slices(
            next(body for body in model["functions"] if body["id"] == model["entry_id"])
        )
        for model in (source, target)
    ]
    retained, tables = abi_effects.unchanged_callees(*models)
    if any(
        body["id"] != model["entry_id"] and body["id"] not in retained
        for model in models
        for body in model["functions"]
    ):
        raise Unsupported("array ABI scratch encoding needs unchanged closed callees")
    graphs = list(map(mir_cfg.import_graph, candidates))
    points, edges, live, limit, words, increments = mir_cfg.pairing(*graphs)
    if words or increments:
        raise Unsupported("array ABI scratch encoding changed a body action")
    witnesses = [
        mir_cfg.render_point(point, successors, locals_)
        for point, successors, locals_ in zip(points, edges, live, strict=True)
    ]
    actual_tail = mir_effects.render(tail, definitions, abi_fork=fork)
    proof = (
        prelude
        + (abi_effects.retained_callee_code(tables, definitions) if retained else "")
        + "\nopen MIR.CfgFlow\nset_option maxRecDepth 16384\n"
        + mir_cfg.certificate(0, *graphs, witnesses, limit)
        + f"""
def actualTail (environment : World.Environment) (arg0 arg1 : Word) : MIR.Effects.Tree :=
{actual_tail}
theorem sameTail (environment : World.Environment) (object scalar : Word) :
    actualTail environment object scalar = MIR.LowerAbiEncode.scratchArrayWord object scalar := by
  have offset (base amount : Word) : base + amount - base = amount := by bv_omega
  simp [actualTail, MIR.LowerAbiEncode.scratchArrayWord, MIR.LowerAlloc.freePointerRequest,
    MIR.LowerAbiEncode.load, MIR.LowerAbiEncode.store, MIR.eval, BitVec.add_assoc,
    offset, MIR.LowerAbiEncode.sliceStart, MIR.LowerAbiEncode.sliceSize]
#print axioms sameTail
#print axioms MIR.State.abiEncodeTree_scratch_array_word

def observe {{State Halt : Type}}
    (tail : Word → Word → MIR.Effects.Tree)
    (handle : MIR.Effects.Request → State → Except Halt (Word × State))
    (finish : MIR.Effects.Boundary → State → Halt)
    (result : Result (Halt ⊕ (Word × Word × State))) : Result Halt :=
  match result with
  | .invalid => .invalid
  | .exhausted => .exhausted
  | .halted (.inl halt) => .halted halt
  | .halted (.inr (object, scalar, state)) =>
      .halted (MIR.Effects.interpret handle finish (tail object scalar) state)

theorem composed {{V S State Halt : Type}} (environment : World.Environment)
    (handler : Handler V S (Halt ⊕ (Word × Word × State)))
    (handle : MIR.Effects.Request → State → Except Halt (Word × State))
    (finish : MIR.Effects.Boundary → State → Halt)
    (work : Nat) (locals : Locals V) (state : S) :
    observe MIR.LowerAbiEncode.scratchArrayWord handle finish
      (MIR.CfgFlow.run before0 {limit} handler work 0 locals state) =
    observe (actualTail environment) handle finish
      (MIR.CfgFlow.run after0 {limit} handler work 0 locals state) := by
  rw [preserved0 handler work locals locals state]
  have same : actualTail environment = MIR.LowerAbiEncode.scratchArrayWord := by
    funext object scalar
    exact sameTail environment object scalar
  rw [same]
#print axioms composed
"""
    )
    return proof, {"paired_points": len(points), "retained_callees": retained}


def check(paths, solar, replay, version, timeout, function):
    from .check import PRELUDE

    raw = [prune.declarations(path.read_text()) for path in paths]
    sections = [functions.get(function, {}).get("text", []) for _, functions in raw]
    counts = [
        sum(" = abi_encode [" in line for line in section) for section in sections
    ]
    if counts[0] <= counts[1]:
        raise Unsupported("selected ABI encoder lowering did not remove an encoder")

    texts, declarations, modules = abi_effects.typed_pair(
        paths, solar, replay, version, timeout
    )
    tables = [functions for _, functions in declarations]
    if tables[0][function]["text"][0] != tables[1][function]["text"][0]:
        raise Unsupported("ABI encode lowering changed the function header")
    pair = [abi_effects.selected_body(module, function)[0] for module in modules]
    definitions = {row["name"]: row for row in native.catalog(replay, timeout)["evmir"]}
    try:
        proof, evidence = abi_zero_copy.proof(pair, definitions, version, PRELUDE)
        kind = "kernel-checked-abi-encode-zero-copy"
    except Unsupported:
        try:
            proof, evidence = array_word_code(pair, definitions, version, PRELUDE)
            kind = "kernel-checked-abi-encode-array-word"
        except Unsupported:
            proof, cuts = code(modules, function, definitions, version, PRELUDE)
            evidence = {"checked_callees": cuts}
            kind = "kernel-checked-abi-encode-effects"
    return abi_effects.certificate(
        proof,
        texts,
        function,
        version,
        timeout,
        {"kind": kind, **evidence},
        scope="abi-encode",
    )
