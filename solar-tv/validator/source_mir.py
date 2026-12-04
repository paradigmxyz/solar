"""Decode canonical MIR text independently of the Rust model exporter.

Numeric SSA IDs in the export serve as an injective renaming witness. Types,
operation meanings, operands, block order, and named callees come from the
capture. A generated equality binds that decoding to the actual Lean table.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass, field

from .common import Unsupported
from .prune import NAME, unquoted

WORD = ("word", 256)
ADDRESS = ("word", 160)
BOOL = ("word", 1)
VOID = ("word", 0)
SPACES = {"memory": 0, "calldata": 1, "returndata": 2, "storage": 3, "transient": 4}

# Cancun opcode identities are independent of the replay helper's name catalog.
BINARY = {
    "add": 0x01,
    "mul": 0x02,
    "sub": 0x03,
    "div": 0x04,
    "sdiv": 0x05,
    "mod": 0x06,
    "smod": 0x07,
    "exp": 0x0A,
    "and": 0x16,
    "or": 0x17,
    "xor": 0x18,
}
COMPARE = {"lt": 0x10, "gt": 0x11, "slt": 0x12, "sgt": 0x13, "eq": 0x14}
SHIFT = {"shl": 0x1B, "shr": 0x1C, "sar": 0x1D}
MEMORY = {
    "keccak256": (0x20, 2, "hash", True),
    "calldataload": (0x35, 1, "calldataLoad", True),
    "calldatasize": (0x36, 0, "calldataSize", True),
    "calldatacopy": (0x37, 3, "calldataCopy", False),
    "returndatasize": (0x3D, 0, "returnDataSize", True),
    "returndatacopy": (0x3E, 3, "returnDataCopy", False),
    "mload": (0x51, 1, "load", True),
    "mstore": (0x52, 2, "store", False),
    "mstore8": (0x53, 2, "storeByte", False),
    "msize": (0x59, 0, "size", True),
    "mcopy": (0x5E, 3, "copy", False),
}
ENVIRONMENT = {
    "address": (0x30, 0),
    "balance": (0x31, 1),
    "origin": (0x32, 0),
    "caller": (0x33, 0),
    "callvalue": (0x34, 0),
    "codesize": (0x38, 0),
    "codecopy": (0x39, 3),
    "gasprice": (0x3A, 0),
    "extcodesize": (0x3B, 1),
    "extcodecopy": (0x3C, 4),
    "extcodehash": (0x3F, 1),
    "blockhash": (0x40, 1),
    "coinbase": (0x41, 0),
    "timestamp": (0x42, 0),
    "number": (0x43, 0),
    "prevrandao": (0x44, 0),
    "gaslimit": (0x45, 0),
    "chainid": (0x46, 0),
    "selfbalance": (0x47, 0),
    "basefee": (0x48, 0),
    "blobhash": (0x49, 1),
    "blobbasefee": (0x4A, 0),
}
STORAGE = {"sload": 0x54, "sstore": 0x55, "tload": 0x5C, "tstore": 0x5D}
MESSAGES = {
    "create": (0xF0, 3),
    "call": (0xF1, 7),
    "callcode": (0xF2, 7),
    "delegatecall": (0xF4, 6),
    "create2": (0xF5, 4),
    "staticcall": (0xFA, 6),
}
TERMINATORS = {
    "jump",
    "jumpi",
    "switch",
    "tail_call",
    "ret",
    "revert",
    "returndata",
    "stop",
    "invalid",
    "revert_returndata",
    "selfdestruct",
}


def require(condition, reason):
    if not condition:
        raise Unsupported(f"source MIR binding: {reason}")


def seq(items):
    return "[" + ",".join(items) + "]"


def lean_type(ty):
    kind, value = ty
    if kind == "product":
        return f".product {seq(lean_type(field) for field in value)}"
    return f".{kind} {value}"


def separated(text):
    if not text:
        return []
    return [part.strip() for part in text.split(",")]


def split_operands(text):
    # Phi, switch, aggregate, and return ABI syntax can nest commas.
    parts = []
    brackets = []
    start = 0
    for index, char in enumerate(text):
        if char in "[{(":
            brackets.append(char)
        elif char in "]})":
            require(
                brackets and brackets.pop() == {"]": "[", "}": "{", ")": "("}[char],
                "unbalanced operand syntax",
            )
        elif char == "," and not brackets:
            parts.append(text[start:index].strip())
            start = index + 1
    require(not brackets, "unterminated operand group")
    if text:
        parts.append(text[start:].strip())
    require(all(parts), "empty operand")
    return parts


def literal(text):
    if re.fullmatch(r"[0-9]+", text):
        return int(text)
    if re.fullmatch(r"0x[0-9a-fA-F]+", text):
        return int(text, 16)
    return None


@dataclass
class Statement:
    result: str | None
    ty: str | None
    opcode: str
    text: str


@dataclass
class Body:
    name: str
    params: list
    returns: list
    attributes: list[str]
    blocks: dict[str, list[Statement]] = field(default_factory=dict)


@dataclass
class Source:
    aliases: dict = field(default_factory=dict)
    bodies: list[Body] = field(default_factory=list)
    immutables: dict = field(default_factory=dict)

    def type(self, text):
        if text in self.aliases:
            return self.aliases[text]
        if match := re.fullmatch(r"i([1-9][0-9]*)", text):
            width = int(match[1])
            require(width <= 256, "word wider than 256 bits")
            return "word", width
        match = re.fullmatch(r"(ptr|slice)<([a-z]+)>", text)
        require(match and match[2] in SPACES, f"unsupported type {text}")
        return ("pointer" if match[1] == "ptr" else "slice"), SPACES[match[2]]

    def callee(self, text):
        require(text.startswith("@"), "expected named callee")
        matches = [(i, f) for i, f in enumerate(self.bodies) if f.name == text[1:]]
        require(len(matches) == 1, f"unknown or ambiguous callee {text}")
        return matches[0]


def parse(source):
    module = Source()
    body = statements = None
    section = None
    for raw in source.splitlines():
        line = unquoted(raw)
        if not line:
            continue
        if body is None:
            if re.fullmatch(rf"@module {NAME}|@phase (semantic|lowered)", line):
                section = None
            elif line in {"@types", "@immutables"}:
                section = line
            elif match := re.fullmatch(
                rf"fn @({NAME})\((.*?)\)(?: -> ([\w<>]+))?(?: \[(.*)\])? \{{", line
            ):
                parameters = []
                for index, param in enumerate(separated(match[2])):
                    arg = re.fullmatch(rf"arg{index}: (\S+)", param)
                    require(arg, f"invalid parameter {param}")
                    parameters.append(module.type(arg[1]))
                returns = [module.type(match[3])] if match[3] else []
                attributes = split_operands(match[4] or "")
                return_abis = [
                    attr for attr in attributes if attr.startswith("return_abi")
                ]
                if return_abis:
                    require(
                        len(return_abis) == 1 and not returns,
                        "conflicting return types",
                    )
                    result = re.fullmatch(r"return_abi=\[(.+)\]", return_abis[0])
                    require(result, "invalid return_abi declaration")
                    returns = [module.type(ty) for ty in split_operands(result[1])]
                body = Body(match[1], parameters, returns, attributes)
                require(
                    all(f.name != body.name for f in module.bodies),
                    "duplicate function name",
                )
                section = None
            elif section == "@types" and (
                match := re.fullmatch(r"(struct[0-9]+): \{(.*)\}", line)
            ):
                require(match[1] not in module.aliases, "duplicate type")
                module.aliases[match[1]] = (
                    "product",
                    tuple(map(module.type, separated(match[2]))),
                )
            elif section == "@immutables" and (
                match := re.fullmatch(rf"({NAME}): (\w+)", line)
            ):
                require(match[1] not in module.immutables, "duplicate immutable")
                module.immutables[match[1]] = (len(module.immutables), match[2])
            else:
                raise Unsupported(f"source MIR binding: unexpected declaration {line}")
            continue
        if line == "}":
            require(body.blocks, "empty body")
            module.bodies.append(body)
            body = statements = None
        elif match := re.fullmatch(
            r"(bb[0-9]+)(?: \[(?:cold|cold_hint)(?:, (?:cold|cold_hint))?\])?:", line
        ):
            require(match[1] not in body.blocks, "duplicate block")
            statements = []
            body.blocks[match[1]] = statements
        else:
            require(statements is not None, "instruction outside a block")
            line, marks, metadata = line.partition(" !metadata(")
            if marks:
                require(metadata.endswith(")"), "unterminated instruction metadata")
                for item in split_operands(metadata[:-1]):
                    require(
                        item in {"alloc_ptr", "disjoint"}
                        or re.fullmatch(
                            r"memory=[a-z_]+|storage=slot\([0-9]+\)|storage=offset\(v[0-9]+, [0-9]+\)|storage=symbolic\(v[0-9]+\)",
                            item,
                        ),
                        f"unsupported instruction metadata {item}",
                    )
            match = re.fullmatch(
                r"(?:(v[0-9]+)(?:: (\S+))? = )?([a-z][a-z0-9_]*)(?: (.*))?", line
            )
            require(match, f"invalid statement {line}")
            statements.append(Statement(match[1], match[2], match[3], match[4] or ""))
    require(body is None and module.bodies, "unterminated or empty module")
    return module


def fields(ty):
    if ty[0] == "slice":
        return ("pointer", ty[1]), WORD
    require(ty[0] == "product", "projected value must be a product or slice")
    return ty[1]


class DecodeBody:
    def __init__(self, module, body, witness):
        self.module = module
        self.body = body
        self.locals = {f"arg{i}": ty for i, ty in enumerate(body.params)}
        self.ids = {}
        self.blocks = {name: i for i, name in enumerate(body.blocks)}
        require(len(body.blocks) == len(witness["blocks"]), "block count differs")
        for stmts, block in zip(body.blocks.values(), witness["blocks"], strict=True):
            require(stmts and stmts[-1].opcode in TERMINATORS, "missing terminator")
            require(
                all(s.opcode not in TERMINATORS for s in stmts[:-1]), "early terminator"
            )
            phis = [s for s in stmts[:-1] if s.opcode == "phi"]
            require(stmts[: len(phis)] == phis, "phi outside block header")
            rows = block["phis"] + block["instructions"]
            require(
                len(block["phis"]) == len(phis) and len(rows) == len(stmts) - 1,
                "phi/instruction count differs",
            )
            for stmt, row in zip(stmts[:-1], rows, strict=True):
                index = row["result"]
                if stmt.result is None:
                    require(index is None, "unexpected result ID")
                else:
                    require(stmt.result not in self.ids, "duplicate source local")
                    require(
                        type(index) is int and 0 <= index < 2**32, "invalid local ID"
                    )
                    self.ids[stmt.result] = index
                if stmt.ty:
                    self.bind(stmt.result, module.type(stmt.ty))
        require(
            len(set(self.ids.values())) == len(self.ids),
            "local renaming is not injective",
        )

    def bind(self, name, ty):
        if re.fullmatch(r"(?:arg|v)[0-9]+", name or ""):
            require(name in self.locals or name in self.ids, f"unknown value {name}")
            actual = self.locals.setdefault(name, ty)
            require(actual == ty, f"incompatible type for {name}")
        else:
            actual = self.known(name) if name else None
            require(actual is None or actual == ty, f"bad typed operand {name}")

    def address_result(self, stmt):
        # The canonical printer annotates address results widened to a full word.
        ty = self.module.type(stmt.ty) if stmt.ty else ADDRESS
        require(ty in {ADDRESS, WORD}, f"invalid address result for {stmt.opcode}")
        return ty

    def known(self, text):
        if text in self.locals:
            return self.locals[text]
        if text in {"true", "false"}:
            return BOOL
        if text.startswith("undef "):
            return self.module.type(text[6:])
        name, gap, _ = text.partition(" ")
        return self.module.type(name) if gap else None

    def operand(self, text, ty):
        self.bind(text, ty)
        if text in self.ids:
            atom = f".local {self.ids[text]}"
        elif re.fullmatch(r"arg[0-9]+", text):
            atom = f".argument {int(text[3:])}"
        elif text.startswith("undef "):
            atom = ".undefined"
        else:
            bits = ty[1]
            type_name, gap, payload = text.partition(" ")
            value = {"true": 1, "false": 0}.get(
                text, literal(payload if gap else type_name)
            )
            require(
                ty[0] == "word" and value is not None and value < 1 << bits,
                f"invalid constant {text}",
            )
            atom = f".constant ⟨{bits},{value}#{bits}⟩"
        return f"⟨({atom}),({lean_type(ty)})⟩"

    def target(self, name):
        require(name in self.blocks, f"unknown block {name}")
        return self.blocks[name]

    def phi(self, stmt, render):
        arms = []
        for arm in split_operands(stmt.text):
            match = re.fullmatch(r"\[(bb[0-9]+): (.*)\]", arm)
            require(match, f"invalid phi arm {arm}")
            arms.append((self.target(match[1]), match[2]))
        require(
            arms and len({b for b, _ in arms}) == len(arms), "invalid phi predecessors"
        )
        ty = self.same([stmt.result, *(v for _, v in arms)], render)
        if render:
            return f"⟨{self.ids[stmt.result]},({lean_type(ty)}),{seq(f'({b},{self.operand(v, ty)})' for b, v in arms)}⟩"

    def same(self, values, fallback):
        known = [
            ty for value in values if value and (ty := self.known(value)) is not None
        ]
        if not known and not fallback:
            return None
        ty = known[0] if known else WORD
        for value in values:
            self.bind(value, ty)
        return ty

    def addresses(self, args, indices, render):
        result = [WORD] * len(args)
        for index in indices:
            ty = self.known(args[index])
            require(
                ty is None or ty in {WORD, ("pointer", 0)}, "expected memory address"
            )
            result[index] = ty or (WORD if render else None)
        return result

    def instruction(self, stmt, render):
        op, args = stmt.opcode, split_operands(stmt.text)
        byte = None
        if op in BINARY or op in COMPARE or op in SHIFT or op == "ne":
            require(len(args) == 2, f"{op} expects two operands")
            if op in COMPARE or op == "ne":
                ty = BOOL
                shared = self.same(args, render)
                if op in COMPARE and shared is not None:
                    byte, operation = COMPARE[op], f".comparison .{op} {shared[1]}"
                else:
                    operation = ".notEqual"
            else:
                shared = self.same(
                    [stmt.result, *(args[:1] if op in SHIFT else args)], render
                )
                ty = shared
                if shared is not None:
                    byte, operation = (
                        (SHIFT[op], f".shift .{op} {shared[1]}")
                        if op in SHIFT
                        else (BINARY[op], f".binary .{op} {shared[1]}")
                    )
            if shared is None:
                if ty is not None and stmt.result:
                    self.bind(stmt.result, ty)
                return None
            require(shared[0] == "word", f"{op} requires word operands")
            if op in SHIFT:
                # MIR writes the shifted value first. The interpreter consumes
                # the shift count first, in EVM operand order.
                args, types = args[::-1], [shared, shared]
            else:
                types = [shared, shared]
        elif op in MEMORY:
            byte, count, tag, produces = MEMORY[op]
            if op == "mcopy":
                byte = None
            operation, ty = f".memory .{tag}", WORD if produces else VOID
            memory_operands = {
                "keccak256": [0],
                "calldatacopy": [0],
                "returndatacopy": [0],
                "mload": [0],
                "mstore": [0],
                "mstore8": [0],
                "mcopy": [0, 1],
            }
            require(len(args) == count, f"arity mismatch at {op}")
            types = self.addresses(args, memory_operands.get(op, []), render)
        elif op in STORAGE:
            byte = STORAGE[op]
            write = op.endswith("store")
            operation = f".storage {'true' if op.startswith('t') else 'false'} {'true' if write else 'false'}"
            ty, types = (VOID, [WORD, WORD]) if write else (WORD, [WORD])
        elif op in ENVIRONMENT:
            byte, count = ENVIRONMENT[op]
            operation = f".context (.environment {byte})"
            if op in {"caller", "origin", "address", "coinbase"}:
                ty = self.address_result(stmt)
            else:
                ty = VOID if op.endswith("copy") else WORD
            require(len(args) == count, f"arity mismatch at {op}")
            offsets = [0] if op == "codecopy" else [1] if op == "extcodecopy" else []
            types = self.addresses(args, offsets, render)
        elif op in MESSAGES:
            byte, count = MESSAGES[op]
            operation = f".external (.raw {byte})"
            ty = self.address_result(stmt) if op.startswith("create") else BOOL
            require(len(args) == count, f"arity mismatch at {op}")
            offsets = {
                "call": [3, 5],
                "callcode": [3, 5],
                "delegatecall": [2, 4],
                "staticcall": [2, 4],
                "create": [1],
                "create2": [1],
            }[op]
            types = self.addresses(args, offsets, render)
        elif op == "gas":
            byte, operation, ty, types = 0x5A, ".context .gasSample", WORD, []
        elif op == "log":
            require(2 <= len(args) <= 6, "invalid log topic count")
            byte, operation, ty, types = (
                0xA0 + len(args) - 2,
                f".log {len(args) - 2}",
                VOID,
                [WORD] * len(args),
            )
        elif op in {"zext", "trunc", "sext", "ptrtoint", "inttoptr"}:
            match = re.fullmatch(r"(\S+) (.+) to (\S+)", stmt.text)
            require(match, "invalid cast")
            source, ty = self.module.type(match[1]), self.module.type(match[3])
            args, types = [match[2]], [source]
            operation = {
                "trunc": f".lowBits {ty[1]}",
                "ptrtoint": f".lowBits {ty[1]}",
                "sext": f".signExtend {source[1]} {ty[1]}",
            }.get(op, ".word")
        elif op == "alloc":
            match = re.fullmatch(r"(zeroed )?(checked )?(.+)", stmt.text)
            require(match, "invalid allocation policy")
            operation = f".allocate {'true' if match[1] else 'false'} {'true' if match[2] else 'false'}"
            ty, args, types = ("pointer", 0), [match[3]], [WORD]
        elif op == "fmp":
            operation, ty, types = ".freePointer", ("pointer", 0), []
        elif op == "memory_zero":
            operation, ty = ".memory .zero", VOID
            require(len(args) == 2, "invalid memory zero")
            types = self.addresses(args, [0], render)
        elif op in {"constructor_args_base", "constructor_args_end"}:
            operation = f".context (.constructorRange {'true' if op.endswith('end') else 'false'})"
            ty, types = WORD, []
        elif op == "heap_floor":
            operation = f".context (.heapFloor {json.dumps(self.body.name)})"
            ty, types = WORD, []
        elif op in {"loadimmutable", "storeimmutable"}:
            require(args and args[0] in self.module.immutables, "unknown immutable")
            index, layout = self.module.immutables[args[0]]
            if layout == "bool":
                bits, signed = 1, False
            elif layout == "address":
                bits, signed = 160, False
            elif match := re.fullmatch(r"(uint|int|bytes)([0-9]+)", layout):
                bits = int(match[2]) * (8 if match[1] == "bytes" else 1)
                signed = match[1] == "int"
            else:
                raise Unsupported(
                    f"source MIR binding: unsupported immutable layout {layout}"
                )
            require(1 <= bits <= 256, "invalid immutable width")
            args = args[1:]
            if op == "loadimmutable":
                ty, types = ("word", bits), []
                operation = f".context (.immutableRead {index} {bits} {'true' if signed else 'false'})"
            else:
                ty, types = VOID, [("word", bits)]
                operation = f".context (.immutableStore {index})"
        elif op == "icall":
            require(args, "missing callee")
            callee, body = self.module.callee(args[0])
            args, types, ty = args[1:], body.params, (body.returns or [VOID])[0]
            operation = f".call {callee}"
        elif op in {"extract_value", "insert_value"}:
            require(len(args) == (3 if op == "extract_value" else 4), f"bad {op}")
            aggregate = self.module.type(args[0])
            index = literal(args[2])
            components = fields(aggregate)
            require(
                index is not None and index < len(components),
                "aggregate index out of range",
            )
            element, args = components[index], [args[1], *args[3:]]
            if op == "extract_value":
                operation, ty, types = (
                    f".extractValue ({lean_type(aggregate)}) {index}",
                    element,
                    [aggregate],
                )
            else:
                operation, ty, types = (
                    f".insertValue ({lean_type(aggregate)}) {index}",
                    aggregate,
                    [aggregate, element],
                )
        elif op.startswith("make_") and op.endswith("_slice"):
            space = SPACES.get(op[5:-6])
            require(space is not None, "unsupported slice location")
            operation, ty, types = (
                f".makeSlice {space}",
                ("slice", space),
                [("pointer", space), WORD],
            )
        elif op == "ptradd":
            require(len(args) == 2, "ptradd expects two operands")
            ty = self.same([stmt.result, args[0]], render)
            if ty is None:
                return None
            require(ty[0] == "pointer", "ptradd requires a pointer")
            operation, types = ".pointerAdd", [ty, WORD]
        elif op == "select":
            require(len(args) == 3, "select expects three operands")
            ty = self.same([stmt.result, *args[1:]], render)
            if ty is None:
                return None
            operation, types = ".select", [BOOL, ty, ty]
        else:
            raise Unsupported(f"source MIR binding: unsupported instruction {op}")
        require(len(args) == len(types), f"arity mismatch at {op}")
        require((stmt.result is None) == (ty == VOID), f"result shape mismatch at {op}")
        if stmt.result:
            self.bind(stmt.result, ty)
        if not render:
            for value, expected in zip(args, types, strict=True):
                if expected is not None:
                    self.bind(value, expected)
            return None
        result = f"some {self.ids[stmt.result]}" if stmt.result is not None else "none"
        opcode = f"some {byte}" if byte is not None else "none"
        operands = seq(
            self.operand(value, expected)
            for value, expected in zip(args, types, strict=True)
        )
        return f"⟨({result}),({lean_type(ty)}),({opcode}),({operation}),{operands}⟩"

    def terminator(self, stmt):
        op, args = stmt.opcode, split_operands(stmt.text)
        require(stmt.result is None, "terminator defines a value")
        if op == "jump" and len(args) == 1:
            return f".jump {self.target(args[0])}"
        if op == "jumpi" and len(args) == 3:
            return f".branch {self.operand(args[0], BOOL)} {self.target(args[1])} {self.target(args[2])}"
        if op == "switch" and len(args) == 3:
            value, default, cases = args
            require(
                default.startswith("default ")
                and cases.startswith("[")
                and cases.endswith("]"),
                "invalid switch syntax",
            )
            ty = self.known(value) or WORD
            arms = []
            for arm in split_operands(cases[1:-1]):
                key, delimiter, target = arm.partition(" => ")
                require(delimiter, "invalid switch arm")
                arms.append(f"({self.operand(key, ty)},{self.target(target)})")
            return f".switch {self.operand(value, ty)} {self.target(default[8:])} {seq(arms)}"
        if op in {"ret", "tail_call"}:
            if op == "tail_call":
                require(args, "missing tail callee")
                callee, body = self.module.callee(args.pop(0))
                types = body.params
            else:
                types = self.body.returns
            require(len(args) == len(types), f"arity mismatch at {op}")
            values = seq(
                self.operand(value, ty) for value, ty in zip(args, types, strict=True)
            )
            return (
                f".tailCall {callee} {values}"
                if op == "tail_call"
                else f".returned {values}"
            )
        if op in {"returndata", "revert"} and len(args) == 2:
            return f".{'reverted' if op == 'revert' else op} " + " ".join(
                self.operand(arg, ty)
                for arg, ty in zip(args, self.addresses(args, [0], True), strict=True)
            )
        if op == "selfdestruct" and len(args) == 1:
            return f".selfdestruct {self.operand(args[0], WORD)}"
        if op in {"stop", "invalid", "revert_returndata"} and not args:
            return f".{'revertReturnData' if op == 'revert_returndata' else op}"
        raise Unsupported(f"source MIR binding: unsupported terminator {op}")

    def render(self, index):
        statements = [s for bb in self.body.blocks.values() for s in bb[:-1]]
        # Phi operands can come from a later block. Propagate known types to
        # a fixed point before defaulting unannotated immediate-only words.
        for _ in range(len(statements) + 1):
            before = len(self.locals)
            for stmt in statements:
                if stmt.opcode == "phi":
                    self.phi(stmt, False)
                else:
                    self.instruction(stmt, False)
            if len(self.locals) == before:
                break
        blocks = []
        for stmts in self.body.blocks.values():
            phis = seq(self.phi(s, True) for s in stmts[:-1] if s.opcode == "phi")
            instructions = seq(
                self.instruction(s, True) for s in stmts[:-1] if s.opcode != "phi"
            )
            blocks.append(f"⟨{phis},{instructions},({self.terminator(stmts[-1])})⟩")
        params = seq(f"({lean_type(ty)})" for ty in self.body.params)
        returns = seq(f"({lean_type(ty)})" for ty in self.body.returns)
        return f"({index},⟨{params},{returns},{seq(blocks)},some {json.dumps(self.body.name)}⟩)"


def route_functions(text, name):
    """Independently find the named internal-call closure and retain the dispatcher."""
    module = parse(text)
    pending = [module.callee(f"@{name}")[1]]
    selected = set()
    while pending:
        body = pending.pop()
        if body.name in selected:
            continue
        selected.add(body.name)
        for block in body.blocks.values():
            for stmt in block:
                if stmt.opcode in {"icall", "tail_call"}:
                    operands = split_operands(stmt.text)
                    require(operands, "missing callee in selected route")
                    pending.append(module.callee(operands[0])[1])
    return selected | {
        body.name for body in module.bodies if "entry" in body.attributes
    }


def table(text, model, *, selected=None):
    module = parse(text)
    bodies = model["functions"]
    expected = [
        (index, body)
        for index, body in enumerate(module.bodies)
        if selected is None or body.name in selected
    ]
    if selected is not None:
        require(
            {body.name for _, body in expected} == set(selected),
            "unknown selected functions",
        )
    require(len(expected) == len(bodies), "function count differs")
    rows = []
    for (index, body), witness in zip(expected, bodies, strict=True):
        require(
            type(witness["id"]) is int
            and witness["id"] == index
            and witness["return_buffer"] == body.name,
            f"function identity differs at @{body.name}",
        )
        rows.append(DecodeBody(module, body, witness).render(index))
    entries = [
        index for index, body in enumerate(module.bodies) if "entry" in body.attributes
    ]
    require(len(entries) <= 1, "multiple dispatch entries")
    require(
        model["dispatch_entry"] == (entries[0] if entries else None),
        "dispatch entry differs",
    )
    return seq(rows), entries[0] if entries else None


def binding(
    text, model, *, functions="functions", entry="entry", label="source", selected=None
):
    rows, root = table(text, model, selected=selected)
    proof = f"""
def {label}Functions : MIR.State.Functions := {rows}
theorem {label}Functions_bound : {functions} = {label}Functions := rfl
"""
    if root is not None and entry is not None:
        proof += f"theorem {label}Entry_bound : {entry} = {root} := rfl\n"
    return proof


def evidence(label="source", *, entry=True):
    return {
        "kind": "kernel-equality-with-independently-decoded-mir",
        "functions_theorem": f"{label}Functions_bound",
        "entry_theorem": f"{label}Entry_bound" if entry else None,
        "remaining_trusted": {
            "capture": "compiler text display, capture selection, and compiler artifact provenance",
            "source_decoder": "canonical MIR grammar, type inference, and textual-to-Lean operation rules",
            "opcode_catalog": "fork availability and gas rows outside the checked MIR opcode identities",
            "semantics": "Lean MIR and EVM operational models",
        },
    }
