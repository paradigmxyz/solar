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

The stage document is parsed once into the dataclasses below (Envelope, Stage, Program, Block,
Instr, MemoryOp, Op, Effect), which mirror solar's crates/certify-schema stage types: every
object is closed (an unknown key is refused), every field has its type, and an optional field is
None when absent. The rest of the module reads their attributes.
"""

import argparse
import dataclasses
import json
import pathlib
import re
import sys
from typing import NamedTuple


@dataclasses.dataclass(frozen=True)
class Price:
    """One opcode's static price at Fusaka: its mnemonic, its byte, the gas EthLib's step charges
    for it (memory expansion apart), the words it pops and how it computes (None: a word gas_path
    does not track). PRICES is checked against EthLib's own step (price_check writes the Lean
    module, solidity-lean Verify/Gas/Path/PriceCheck.lean, that runs each one)."""

    name: str
    byte: int
    gas: int
    pops: int
    kind: str = "stack"


PRICES = (
    Price("stop", 0x00, 0, 0, "end"),
    Price("add", 0x01, 3, 2),
    Price("mul", 0x02, 5, 2),
    Price("sub", 0x03, 3, 2),
    Price("div", 0x04, 5, 2),
    Price("sdiv", 0x05, 5, 2),
    Price("mod", 0x06, 5, 2),
    Price("smod", 0x07, 5, 2),
    Price("addmod", 0x08, 8, 3),
    Price("mulmod", 0x09, 8, 3),
    Price("signextend", 0x0B, 5, 2),
    Price("lt", 0x10, 3, 2),
    Price("gt", 0x11, 3, 2),
    Price("slt", 0x12, 3, 2),
    Price("sgt", 0x13, 3, 2),
    Price("eq", 0x14, 3, 2),
    Price("iszero", 0x15, 3, 1),
    Price("and", 0x16, 3, 2),
    Price("or", 0x17, 3, 2),
    Price("xor", 0x18, 3, 2),
    Price("not", 0x19, 3, 1),
    Price("byte", 0x1A, 3, 2),
    Price("shl", 0x1B, 3, 2),
    Price("shr", 0x1C, 3, 2),
    Price("sar", 0x1D, 3, 2),
    Price("clz", 0x1E, 5, 1),
    Price("address", 0x30, 2, 0, "env"),
    Price("origin", 0x32, 2, 0, "env"),
    Price("caller", 0x33, 2, 0, "env"),
    Price("callvalue", 0x34, 2, 0, "env"),
    Price("calldataload", 0x35, 3, 1, "env"),
    Price("calldatasize", 0x36, 2, 0, "env"),
    Price("codesize", 0x38, 2, 0, "env"),
    Price("gasprice", 0x3A, 2, 0, "env"),
    Price("returndatasize", 0x3D, 2, 0, "env"),
    Price("blockhash", 0x40, 20, 1, "env"),
    Price("coinbase", 0x41, 2, 0, "env"),
    Price("timestamp", 0x42, 2, 0, "env"),
    Price("number", 0x43, 2, 0, "env"),
    Price("prevrandao", 0x44, 2, 0, "env"),
    Price("gaslimit", 0x45, 2, 0, "env"),
    Price("chainid", 0x46, 2, 0, "env"),
    Price("selfbalance", 0x47, 5, 0, "env"),
    Price("basefee", 0x48, 2, 0, "env"),
    Price("blobhash", 0x49, 3, 1, "env"),
    Price("blobbasefee", 0x4A, 2, 0, "env"),
    Price("pop", 0x50, 2, 1),
    Price("mload", 0x51, 3, 1, "memory"),
    Price("mstore", 0x52, 3, 2, "memory"),
    Price("jump", 0x56, 8, 1, "control"),
    Price("jumpi", 0x57, 10, 2, "control"),
    Price("pc", 0x58, 2, 0, "env"),
    Price("msize", 0x59, 2, 0, "env"),
    Price("jumpdest", 0x5B, 1, 0, "control"),
    Price("push0", 0x5F, 2, 0),
    Price("push", 0x60, 3, 0),
    Price("dup", 0x80, 3, 1),
    Price("swap", 0x90, 3, 2),
    Price("return", 0xF3, 0, 2, "end"),
    Price("revert", 0xFD, 0, 2, "end"),
)
PRICE = {p.name: p for p in PRICES}


def price(name):
    """The static price of the opcode NAME (a KeyError for one PRICES does not list)."""
    return PRICE[name].gas


@dataclasses.dataclass(frozen=True)
class StoragePrices:
    """SLOAD's and SSTORE's prices at Fusaka (EIP-2929, EIP-2200): a cold slot's first access, a
    warm access, setting a zero slot, resetting a nonzero one (the cold surcharge apart) and the
    sentry, the gas at or below which SSTORE fails whatever its price."""

    cold: int = 2100
    warm: int = 100
    set: int = 20000
    reset: int = 2900
    sentry: int = 2300


STORAGE = StoragePrices()
# Words gas_path tracks through stack operations, by mnemonic: the ones the dispatcher's checks fold.
FOLDED = {"add", "sub", "mul", "lt", "gt", "eq", "and", "or", "xor", "shl", "shr"}
REFUSED = {
    "gas",
    "call",
    "callcode",
    "delegatecall",
    "staticcall",
    "create",
    "create2",
    "selfdestruct",
    "exp",
    "balance",
    "extcodesize",
    "extcodehash",
    "extcodecopy",
    "keccak256",
    "log",
    "tload",
    "tstore",
    "calldatacopy",
    "codecopy",
    "mcopy",
    "returndatacopy",
    "immutable",
    "mstore8",
}
MASK = (1 << 256) - 1
CASES = ("noop", "fresh", "reset")

SCHEMA_ID = "solar-certify"
# The versions whose stage documents solar's certify-schema decodes as stage::Stage.
STAGE_VERSIONS = ("2.0", "2.1", "2.2", "2.3", "2.4", "2.5", "2.6")


class PathError(Exception):
    """The inference cannot give this program's paths (its message is the CLI's error line)."""


class SchemaError(PathError):
    """A document is not of its schema: its message names the key (as a dotted path)."""


# Strict readers: each takes the JSON value and where it sits (a dotted path naming its key), and
# returns the typed value or raises SchemaError naming that key.


def _kind(v):
    return {
        dict: "an object",
        list: "a list",
        str: "a string",
        bool: "a boolean",
        int: "an integer",
        float: "a number",
        type(None): "null",
    }.get(type(v), type(v).__name__)


def read_str(v, where):
    if not isinstance(v, str):
        raise SchemaError(f"error: {where}: expected a string, got {_kind(v)}")
    return v


def read_bool(v, where):
    if not isinstance(v, bool):
        raise SchemaError(f"error: {where}: expected a boolean, got {_kind(v)}")
    return v


def read_int(lo=0, hi=None):
    """A reader of integers in [lo, hi] (a JSON boolean is no integer)."""

    def read(v, where):
        if not isinstance(v, int) or isinstance(v, bool):
            raise SchemaError(f"error: {where}: expected an integer, got {_kind(v)}")
        if v < lo or (hi is not None and v > hi):
            raise SchemaError(f"error: {where}: {v} is outside [{lo}, {hi}]")
        return v

    return read


read_u8 = read_int(0, 0xFF)
read_u32 = read_int(0, 0xFFFFFFFF)
read_u64 = read_int(0, 0xFFFFFFFFFFFFFFFF)
read_fin32 = read_int(0, 31)
read_nat = read_int(0)

_WORD = re.compile(r"0x(0|[1-9a-f][0-9a-f]*)")


def read_word(v, where):
    """certify-schema's Word: 0x and lowercase hex without leading zeros, below 2^256."""
    s = read_str(v, where)
    if not _WORD.fullmatch(s) or int(s, 16) > MASK:
        raise SchemaError(
            f"error: {where}: {s!r} is not a 256-bit word (0x, lowercase hex, no leading zeros)"
        )
    return int(s, 16)


def read_list(item):
    def read(v, where):
        if not isinstance(v, list):
            raise SchemaError(f"error: {where}: expected a list, got {_kind(v)}")
        return tuple(item(x, f"{where}[{i}]") for i, x in enumerate(v))

    return read


def read_optional(item):
    """A field that may be null; an absent optional field is handled by read_record."""

    def read(v, where):
        return None if v is None else item(v, where)

    return read


def read_const(value):
    def read(v, where):
        if v != value or type(v) is not type(value):
            raise SchemaError(f"error: {where}: expected {value!r}, got {v!r}")
        return v

    return read


def read_record(v, where, fields, optional=None, rename=None):
    """A closed JSON object: every key of fields present, keys of optional allowed (None when
    absent), no other key. Returns the values by attribute name (rename maps a key to one)."""
    optional = optional or {}
    rename = rename or {}
    if not isinstance(v, dict):
        raise SchemaError(f"error: {where}: expected an object, got {_kind(v)}")
    for key in v:
        if key not in fields and key not in optional:
            raise SchemaError(f"error: {where}: unknown key {key!r}")
    out = {}
    for key, read in fields.items():
        if key not in v:
            raise SchemaError(f"error: {where}: missing key {key!r}")
        out[rename.get(key, key)] = read(v[key], f"{where}.{key}")
    for key, read in optional.items():
        out[rename.get(key, key)] = read(v[key], f"{where}.{key}") if key in v else None
    return out


def read_variant(v, where, units, structs):
    """An externally tagged enum (serde's default): a unit variant is its name as a string, a
    struct variant a one-key object from its name to its fields. Returns (name, fields or None)."""
    if isinstance(v, str):
        if v not in units:
            raise SchemaError(f"error: {where}: unknown variant {v!r}")
        return v, None
    if not isinstance(v, dict) or len(v) != 1:
        raise SchemaError(
            f"error: {where}: expected a variant name or a one-key object, got {_kind(v)}"
        )
    ((tag, body),) = v.items()
    if tag not in structs:
        raise SchemaError(f"error: {where}: unknown variant {tag!r}")
    return tag, structs[tag](body, f"{where}.{tag}")


def _struct(fields):
    return lambda v, where: read_record(v, where, fields)


# The EVM IR of a stage document (certify-schema stage::evm, stage::machine::Effect).

OP_UNITS = {
    "eq",
    "sub",
    "add",
    "mul",
    "and",
    "or",
    "xor",
    "iszero",
    "not",
    "div",
    "sdiv",
    "mod",
    "smod",
    "exp",
    "addmod",
    "mulmod",
    "signextend",
    "lt",
    "gt",
    "slt",
    "sgt",
    "byte",
    "shl",
    "shr",
    "sar",
    "clz",
    "calldatasize",
    "returndatasize",
    "pop",
}
EFFECT_UNITS = {
    "mload",
    "mstore",
    "mstore8",
    "msize",
    "sload",
    "sstore",
    "tload",
    "tstore",
    "calldataload",
    "calldatasize",
    "callvalue",
    "caller",
    "address",
    "returndatasize",
    "keccak256",
    "calldatacopy",
    "mcopy",
    "returndatacopy",
    "gas",
    "codecopy",
    "create",
    "create2",
}
CALL_KINDS = {"call", "callcode", "delegatecall", "staticcall"}
MEMORY_UNITS = {"load", "store", "storeByte", "size", "copy", "hash"}
INSTR_UNITS = {"jumpDyn", "jumpiDyn", "stop", "ret", "revert", "invalid"}


@dataclasses.dataclass(frozen=True)
class Op:
    """EVM.Op: a stack operation; value for push, index for dup and swap, first and second for
    exchange, None otherwise."""

    name: str
    value: int | None = None
    index: int | None = None
    first: int | None = None
    second: int | None = None

    @classmethod
    def parse(cls, v, where):
        name, f = read_variant(
            v,
            where,
            OP_UNITS,
            {
                "push": _struct({"value": read_word}),
                "dup": _struct({"index": read_u8}),
                "swap": _struct({"index": read_u8}),
                "exchange": _struct({"first": read_fin32, "second": read_fin32}),
            },
        )
        return cls(name, **(f or {}))


@dataclasses.dataclass(frozen=True)
class MemoryOp:
    """EVM.Memory.Op: a stack operation (name stack, op set) or a memory one."""

    name: str
    op: Op | None = None

    @classmethod
    def parse(cls, v, where):
        name, f = read_variant(
            v, where, MEMORY_UNITS, {"stack": _struct({"op": Op.parse})}
        )
        return cls(name, **(f or {}))


@dataclasses.dataclass(frozen=True)
class ImmutableRead:
    """SolarTV.ImmutableRead: word, signExtend (byte) or shiftLeft (bits)."""

    name: str
    byte: int | None = None
    bits: int | None = None

    @classmethod
    def parse(cls, v, where):
        name, f = read_variant(
            v,
            where,
            {"word"},
            {
                "signExtend": _struct({"byte": read_word}),
                "shiftLeft": _struct({"bits": read_word}),
            },
        )
        return cls(name, **(f or {}))


def _call_kind(v, where):
    name, _ = read_variant(v, where, CALL_KINDS, {})
    return name


@dataclasses.dataclass(frozen=True)
class Effect:
    """SolarTV.Effect: its name, and the fields of log, env, call and immutable."""

    name: str
    topics: int | None = None
    env: str | None = None
    call: str | None = None
    id: int | None = None
    bytes: int | None = None
    read: ImmutableRead | None = None

    @classmethod
    def parse(cls, v, where):
        name, f = read_variant(
            v,
            where,
            EFFECT_UNITS,
            {
                "log": _struct({"topics": read_u32}),
                "env": lambda b, w: read_record(
                    b, w, {"name": read_str}, rename={"name": "env"}
                ),
                "call": lambda b, w: read_record(
                    b, w, {"kind": _call_kind}, rename={"kind": "call"}
                ),
                "immutable": _struct(
                    {"id": read_u32, "bytes": read_u32, "read": ImmutableRead.parse}
                ),
            },
        )
        return cls(name, **(f or {}))

    @property
    def label(self):
        """The name the gas rules use: a call by its kind (staticcall, ...), an environment read
        by its mnemonic (selfbalance, chainid, ...), else the name."""
        if self.call is not None:
            return self.call
        if self.env is not None:
            return self.env
        return self.name


@dataclasses.dataclass(frozen=True)
class Instr:
    """EVM.Program.Instr: op (op set), effect (effect and arity set), jump, jumpi and pushLabel
    (target set), jumpTable (targets set), or a unit terminator."""

    name: str
    op: MemoryOp | None = None
    effect: Effect | None = None
    arity: int | None = None
    target: int | None = None
    targets: tuple[int, ...] | None = None

    @classmethod
    def parse(cls, v, where):
        name, f = read_variant(
            v,
            where,
            INSTR_UNITS,
            {
                "op": _struct({"op": MemoryOp.parse}),
                "effect": _struct({"effect": Effect.parse, "arity": read_u32}),
                "jump": _struct({"target": read_u32}),
                "jumpi": _struct({"target": read_u32}),
                "pushLabel": _struct({"target": read_u32}),
                "jumpTable": _struct({"targets": read_list(read_u32)}),
            },
        )
        return cls(name, **(f or {}))


@dataclasses.dataclass(frozen=True)
class Block:
    """One block in program order: its label, for people, and its instructions."""

    label: int
    instrs: tuple[Instr, ...]

    @classmethod
    def parse(cls, v, where):
        return cls(
            **read_record(
                v, where, {"label": read_u32, "instrs": read_list(Instr.parse)}
            )
        )


@dataclasses.dataclass(frozen=True)
class Program:
    """EVM.Program.Program: the blocks in program order."""

    blocks: tuple[Block, ...]

    @classmethod
    def parse(cls, v, where):
        return cls(**read_record(v, where, {"blocks": read_list(Block.parse)}))


def _mir(v, where):
    raise PathError(
        f"error: {where}: a lowered MIR stage; gas_path reads EVM IR (evm or sched)"
    )


@dataclasses.dataclass(frozen=True)
class Stage:
    """stage::Stage: the contract, the stage's index, its pass and its EVM IR program (kind evm
    or sched)."""

    contract: str
    index: int
    pass_: str
    kind: str
    program: Program

    @classmethod
    def parse(cls, v, where):
        r = read_record(
            v,
            where,
            {
                "contract": read_str,
                "index": read_u32,
                "pass": read_str,
                "program": lambda p, w: read_variant(
                    p,
                    w,
                    set(),
                    {"mir": _mir, "sched": Program.parse, "evm": Program.parse},
                ),
            },
            rename={"pass": "pass_"},
        )
        kind, program = r.pop("program")
        return cls(kind=kind, program=program, **r)


@dataclasses.dataclass(frozen=True)
class Envelope:
    """A solar-certify document of kind stage at a version whose stage decoder is stage::Stage."""

    schema: str
    version: str
    kind: str
    body: Stage

    @classmethod
    def parse(cls, v, where="stage"):
        def version(x, w):
            s = read_str(x, w)
            if s not in STAGE_VERSIONS:
                raise SchemaError(
                    f"error: {w}: no stage decoder at version {s!r} (reads {', '.join(STAGE_VERSIONS)})"
                )
            return s

        return cls(
            **read_record(
                v,
                where,
                {
                    "schema": read_const(SCHEMA_ID),
                    "version": version,
                    "kind": read_const("stage"),
                    "body": Stage.parse,
                },
            )
        )


# The paths.


class Write(NamedTuple):
    """The first SSTORE of a slot on a path, and the case of the slot's word before the call."""

    slot: int
    case: str


@dataclasses.dataclass(frozen=True)
class GasPath:
    """One straight-line path: the blocks it enters, its branches (block, instruction, taken or
    not taken), its writes, how it ends, its debits (minimum, cost) and their required and
    charged gas."""

    blocks: list
    branches: list
    cases: list
    end: str
    debits: list
    required: int
    charged: int

    def to_json(self):
        return {
            "blocks": self.blocks,
            "branches": self.branches,
            "cases": self.cases,
            "end": self.end,
            "debits": self.debits,
            "required": self.required,
            "charged": self.charged,
        }


def mem_cost(words):
    return 3 * words + words * words // 512


def fold(op, a, b):
    if a is None or b is None:
        return None
    return {
        "add": (a + b) & MASK,
        "sub": (a - b) & MASK,
        "mul": (a * b) & MASK,
        "lt": int(a < b),
        "gt": int(a > b),
        "eq": int(a == b),
        "and": a & b,
        "or": a | b,
        "xor": a ^ b,
        "shl": (b << a) & MASK if a < 256 else 0,
        "shr": b >> a if a < 256 else 0,
    }.get(op)


def load(gen, final):
    """The EVM IR program of GEN/<Final>.json, parsed (SchemaError when it is not a stage)."""
    path = pathlib.Path(gen) / f"{final[0].upper()}{final[1:]}.json"
    return Envelope.parse(json.loads(path.read_text()), path.name).body.program


def targets(program):
    """Blocks some JUMP or JUMPI enters: they start with JUMPDEST in the bytes."""
    return {
        i.target
        for b in program.blocks
        for i in b.instrs
        if i.name in ("jump", "jumpi")
    }


def debit_list(path):
    return [list(d) for d in path]


def required(ds):
    r = 0
    for m, c in reversed(ds):
        r = max(m, c + r)
    return r


def charged(ds):
    return sum(c for _, c in ds)


def paths(program, sentry=True):
    """Every path of a parsed Program from block 0, as GasPaths."""
    blocks = program.blocks
    entered = targets(program)
    out = []

    def go(b, idx, stack, debits, seen, branches, slots, mem, cases):
        if idx == 0:
            if b >= len(blocks):
                raise PathError(f"error: block {b} past the program")
            if b in seen:
                raise PathError(f"error: block {b} entered twice on a path: a loop")
            seen = seen + [b]
            if b in entered:
                jd = price("jumpdest")
                debits = debits + [(jd, jd)]
        instrs = blocks[b].instrs

        # The helpers read the walk's current instruction j and stack when called, which is
        # always within the iteration that calls them.
        def step(c, pops=0, push=None):
            nonlocal stack, debits
            if len(stack) < pops:
                raise PathError(f"error: block {b} instruction {j} pops an empty stack")
            stack = stack[: len(stack) - pops] + ([push] if push is not False else [])
            debits = debits + [(c, c)]

        def memory(d):
            nonlocal mem
            off = stack[-1] if stack else None
            if off is None:
                raise PathError(
                    f"error: block {b} instruction {j}: {d} at an offset no push fixes"
                )
            words = max(mem, (off + 32 + 31) // 32)
            c = price(d) + mem_cost(words) - mem_cost(mem)
            mem = words
            if d == "mstore":
                step(c, 2, False)
            else:
                step(c, 1, None)

        for j in range(idx, len(instrs)):
            i = instrs[j]

            if i.name == "op" and i.op.name == "stack":
                o = i.op.op
                pr = PRICE.get(o.name)
                if o.name == "push":
                    step(price("push0" if o.value == 0 else "push"), 0, o.value)
                elif o.name == "dup":
                    step(price("dup"), 0, stack[-1 - o.index])
                elif o.name == "swap":
                    n = o.index + 1
                    stack = stack[:]
                    stack[-1], stack[-1 - n] = stack[-1 - n], stack[-1]
                    c = price("swap")
                    debits = debits + [(c, c)]
                elif o.name == "pop":
                    step(price("pop"), 1, False)
                elif pr is not None and pr.kind == "stack":
                    a = stack[-1] if stack else None
                    bb = stack[-2] if len(stack) > 1 else None
                    if o.name == "iszero":
                        v = None if a is None else int(a == 0)
                    elif o.name == "not":
                        v = None if a is None else (~a) & MASK
                    elif o.name in FOLDED:
                        v = fold(o.name, a, bb)
                    else:
                        v = None
                    step(pr.gas, pr.pops, v)
                elif pr is not None and pr.kind == "env":
                    step(pr.gas, pr.pops, None)
                elif o.name in REFUSED:
                    raise PathError(
                        f"error: block {b} instruction {j}: {o.name} is outside the straight-line fragment"
                    )
                else:
                    raise PathError(
                        f"error: block {b} instruction {j}: no gas rule for stack {o.name}"
                    )
            elif i.name == "op":
                # memory: store is MSTORE, load is MLOAD
                if i.op.name == "store":
                    memory("mstore")
                elif i.op.name == "load":
                    memory("mload")
                else:
                    raise PathError(
                        f"error: block {b} instruction {j}: no gas rule for memory {i.op.name}"
                    )
            elif i.name == "effect":
                d = i.effect.label
                pr = PRICE.get(d)
                if pr is not None and pr.kind == "env":
                    step(pr.gas, pr.pops, None)
                elif d in ("sload", "sstore"):
                    key = stack[-1] if stack else None
                    if key is None:
                        raise PathError(
                            f"error: block {b} instruction {j}: {d} at a slot no push fixes"
                        )
                    st = slots.get(key)
                    if d == "sload":
                        step(STORAGE.cold if st is None else STORAGE.warm, 1, None)
                        slots = {**slots, key: st or "read"}
                        continue
                    if st == "written":
                        raise PathError(
                            f"error: block {b} instruction {j}: slot {key} written twice on a path"
                        )
                    cold = 0 if st == "read" else STORAGE.cold
                    rest = (stack[:-2], slots | {key: "written"})
                    prices = (
                        cold + STORAGE.warm,
                        cold + STORAGE.set,
                        cold + STORAGE.reset,
                    )
                    for case, cost in zip(CASES, prices):
                        m = max(STORAGE.sentry + 1, cost) if sentry else cost
                        go(
                            b,
                            j + 1,
                            rest[0],
                            debits + [(m, cost)],
                            seen,
                            branches,
                            rest[1],
                            mem,
                            cases + [Write(key, case)],
                        )
                    return
                elif d in ("mstore", "mload"):
                    memory(d)
                elif d in REFUSED:
                    raise PathError(
                        f"error: block {b} instruction {j}: {d} is outside the straight-line fragment"
                    )
                else:
                    raise PathError(
                        f"error: block {b} instruction {j}: no gas rule for effect {d}"
                    )
            elif i.name == "jumpi":
                # The IR's JUMPI names its target; the bytes push it (PUSH, 3) and JUMPI (10)
                # pops it and the condition, the top of the IR's stack.
                if not stack:
                    raise PathError(
                        f"error: block {b} instruction {j}: JUMPI on an empty stack"
                    )
                cond = stack[-1]
                ps, ji = price("push"), price("jumpi")
                taken_debits = debits + [(ps, ps), (ji, ji)]
                rest = stack[:-1]
                if cond != 0:
                    go(
                        i.target,
                        0,
                        rest,
                        taken_debits,
                        seen,
                        branches + [(b, j, "taken")],
                        slots,
                        mem,
                        cases,
                    )
                if cond is None or cond == 0:
                    stack, debits = rest, taken_debits
                    branches = branches + [(b, j, "not taken")]
                    continue
                return
            elif i.name == "jump":
                ps, jp = price("push"), price("jump")
                go(
                    i.target,
                    0,
                    stack,
                    debits + [(ps, ps), (jp, jp)],
                    seen,
                    branches,
                    slots,
                    mem,
                    cases,
                )
                return
            elif i.name in ("stop", "revert", "ret"):
                if i.name != "stop":
                    off = stack[-1] if stack else None
                    size = stack[-2] if len(stack) > 1 else None
                    if off is None or size is None:
                        raise PathError(
                            f"error: block {b}: {i.name} with an offset or size no push fixes"
                        )
                    words = max(mem, (off + size + 31) // 32) if size else mem
                    c = (
                        price("return" if i.name == "ret" else i.name)
                        + mem_cost(words)
                        - mem_cost(mem)
                    )
                    debits = debits + [(c, c)]
                else:
                    c = price("stop")
                    debits = debits + [(c, c)]
                out.append(
                    GasPath(
                        blocks=seen,
                        branches=branches,
                        cases=cases,
                        end="return" if i.name == "ret" else i.name,
                        debits=debit_list(debits),
                        required=required(debits),
                        charged=charged(debits),
                    )
                )
                return
            else:
                raise PathError(
                    f"error: block {b} instruction {j}: no gas rule for {i.name}"
                )
        go(b + 1, 0, stack, debits, seen, branches, slots, mem, cases)

    go(0, 0, [], [], [], [], {}, 0, [])
    check_unique(out)
    return out


def path_key(p):
    """What tells one path from another: its branch decisions and its SSTORE cases."""
    return (tuple(tuple(b) for b in p.branches), tuple(p.cases))


def check_unique(ps):
    """Refuse two paths with the same key. The enumeration branches once per JUMPI (taken, not
    taken) and once per first SSTORE of a slot (noop, fresh, reset), so each path's key is its own;
    a repeated key means the enumeration went wrong, and its numbers would be ambiguous."""
    seen = {}
    for p in ps:
        k = path_key(p)
        if k in seen:
            raise PathError(
                f"error: two paths share branches {list(k[0])} and cases {list(k[1])}: "
                f"blocks {seen[k].blocks} and {p.blocks}"
            )
        seen[k] = p


# Each SSTORE case: the theorem's arguments, the slot's word and the argument, and the closing simp.
HYPOTHESES = (
    ("noop", "(o : U256)", "o o", "simp"),
    ("fresh", "(v : U256) (hv : 0#256 ≠ v)", "0#256 v", "simp [hv]"),
    ("reset", "(o v : U256) (hov : o ≠ v) (ho : o ≠ 0#256)", "o v", "simp [hov, ho]"),
)


def lean_check(ps, module):
    """The Lean module checking the write path's three SSTORE cases against MODULE."""
    check_unique(ps)
    writes = [p for p in ps if p.end == "stop" and len(p.cases) == 1]
    by = {}
    for p in writes:
        case = p.cases[0].case
        if case in by:
            raise PathError(
                f"error: two write paths have case {case}: blocks {by[case].blocks} "
                f"and {p.blocks}; the module states one path per case"
            )
        by[case] = p
    if set(by) != set(CASES):
        raise PathError("error: no single write path ending in STOP with one SSTORE")
    if any(p.cases[0].slot != 0 for p in by.values()):
        raise PathError("error: the write path's SSTORE is not at slot 0")
    out = [
        f"import {module}",
        "",
        "-- Generated by solar's tools/certify/gas_path.py from the final EVM IR; do not edit.",
        "-- Untrusted numbers: the kernel checks each against the instance module.",
        "",
        f"namespace {module}.Paths",
        f"open {module}",
        "open EthLib.Base",
        "",
    ]
    for case, args, ov, close in HYPOTHESES:
        p = by[case]
        ds = p.debits
        out += [
            f"/-- The {case} case: debits, required {p.required}, charged {p.charged}. -/",
            f"theorem {case} {args} :",
            f"    (debits {ov}).map (fun d => (d.minimum, d.cost)) =",
            f"      [{', '.join(f'({m}, {c})' for m, c in ds)}] ∧",
            f"      required {ov} = {p.required} ∧ charged {ov} = {p.charged} := by",
            "  refine ⟨?_, ?_, ?_⟩",
            f"  · simp only [debits, cost_cold, List.map]; {close}",
            f"  · rw [required_eq]; {close}",
            f"  · rw [charged_eq]; {close}",
            "",
            f"#print axioms {case}",
            "",
        ]
    out.append(f"end {module}.Paths")
    return "\n".join(out) + "\n"


def _stack(n):
    """A probe's stack: n words of 1 (top first)."""
    words = ", ".join("1" for _ in range(n))
    return f"[{words}]"


def price_check():
    """The Lean module that checks PRICES and STORAGE against EthLib's own step: one theorem per
    entry, PriceProbe.probe on a frame at that opcode equal to the price the table states (plus
    memory expansion by mem_cost, at two offsets), each decided by the kernel's evaluation of
    EthLib's step. A table entry EthLib does not charge fails its theorem."""
    rows = []
    for p in PRICES:
        if p.kind == "memory":
            for off in (0, 1024):
                words = (off + 32 + 31) // 32
                stack = f"[{off}" + (", 1]" if p.pops == 2 else "]")
                rows.append(
                    (
                        f"{p.name}_{off}",
                        f"[0x{p.byte:02x}]",
                        stack,
                        p.gas + mem_cost(words),
                    )
                )
            continue
        if p.kind == "end" and p.pops == 2:
            # offset 0, size 64: two words of memory.
            rows.append(
                (f"{p.name}_64", f"[0x{p.byte:02x}]", "[0, 64]", p.gas + mem_cost(2))
            )
            rows.append((f"{p.name}_0", f"[0x{p.byte:02x}]", "[0, 0]", p.gas))
            continue
        code = {
            "push": "[0x60, 0x01]",
            "jump": "[0x56, 0x5b]",
            "jumpi": "[0x57, 0x5b]",
        }.get(p.name, f"[0x{p.byte:02x}]")
        rows.append((p.name, code, _stack(p.pops), p.gas))
    st = STORAGE
    out = [
        "import Verify.Gas.Path.PriceProbe",
        "",
        "-- Generated by solar's tools/certify/gas_path.py (--price-check) from its price table; do not edit.",
        "-- Each number is the table's; the kernel evaluates EthLib's step at Fusaka and checks it.",
        "",
        "namespace Verify.Gas.Path.PriceCheck",
        "open Verify.Gas.Path.PriceProbe",
        "",
    ]
    for name, code, stack, gas in rows:
        out.append(
            f"theorem price_{name} : probe {code} {stack} = some {gas} := by decide +kernel"
        )
    sto = [
        ("sload_cold", "probe [0x54] [0]", f"some {st.cold}"),
        ("sload_warm", "probeAt [0x54] [0] 0 true gasStart", f"some {st.warm}"),
        (
            "sstore_noop_warm",
            "probeAt [0x55] [0, 5] 5 true gasStart",
            f"some {st.warm}",
        ),
        (
            "sstore_noop_cold",
            "probeAt [0x55] [0, 5] 5 false gasStart",
            f"some {st.cold + st.warm}",
        ),
        ("sstore_fresh_cold", "probe [0x55] [0, 1]", f"some {st.cold + st.set}"),
        (
            "sstore_reset_cold",
            "probeAt [0x55] [0, 6] 5 false gasStart",
            f"some {st.cold + st.reset}",
        ),
        ("sstore_at_sentry", f"probeAt [0x55] [0, 5] 5 true {st.sentry}", "none"),
        (
            "sstore_past_sentry",
            f"probeAt [0x55] [0, 5] 5 true {st.sentry + 1}",
            f"some {st.warm}",
        ),
    ]
    for name, lhs, rhs in sto:
        out.append(f"theorem price_{name} : {lhs} = {rhs} := by decide +kernel")
    out.append("")
    out.extend(f"#print axioms price_{name}" for name, *_ in rows + sto)
    out.extend(("", "end Verify.Gas.Path.PriceCheck"))
    return "\n".join(out) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("gen", nargs="?")
    ap.add_argument("--final")
    ap.add_argument(
        "--price-check",
        metavar="OUT.lean",
        help="write the Lean module checking the price table against EthLib and stop",
    )
    ap.add_argument("--json")
    ap.add_argument("--lean-check")
    ap.add_argument("--out")
    ap.add_argument("--no-sentry", action="store_true", help=argparse.SUPPRESS)
    a = ap.parse_args(argv)
    if a.price_check:
        pathlib.Path(a.price_check).write_text(price_check())
        return
    if a.gen is None or a.final is None:
        ap.error("GEN and --final are required without --price-check")
    try:
        ps = paths(load(a.gen, a.final), sentry=not a.no_sentry)
        text = json.dumps(
            {
                "paths": [p.to_json() for p in ps],
                "max_required": max(p.required for p in ps),
            },
            indent=1,
        )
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
