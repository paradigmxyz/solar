"""Import a checked EVM block window with symbolic words at its declared entry height.

Static label pushes followed by JUMP/JUMPI expose an outgoing edge and live
stack. STOP, INVALID and empty RETURN/REVERT expose a terminal outcome. Other
blocks are unchanged stop sentinels, never interpreted as arbitrary code.
"""

import re
from collections.abc import Callable

from . import gas as pricing
from . import memory as mem
from . import operations as vocabulary
from .common import Program, Unsupported, lines, literal

CONTEXT_READS = {"caller", "callvalue", "calldataload"}


def translate(
    text: str,
    *,
    memory: bool = False,
    gas: str | None = None,
    evm_version: str = "cancun",
    entry: str = "bb0",
    following: str | None = None,
    scoped: bool = False,
    resolve_label_offset: Callable[[str], tuple[int, int | None]] | None = None,
) -> Program:
    memory |= gas is not None
    blocks: dict[str, list[str]] = {}
    heights = {}
    for line in lines(text):
        if header := re.fullmatch(
            r"(bb\d+)(?: \[([^]]+)\])?(?: !metadata\([^)]*\))?:", line
        ):
            label = header[1]
            if label in blocks:
                raise Unsupported("duplicate EVM block")
            height = 0
            for attribute in header[2].split(", ") if header[2] else []:
                if attribute.startswith("stack=") and attribute[6:].isdigit():
                    height = int(attribute[6:])
                elif attribute != "cold":
                    raise Unsupported(f"unmodeled EVM block attribute {attribute}")
            if height > 1024:
                raise Unsupported("illegal EVM entry stack height")
            heights[label] = height
            blocks[label] = []
        elif blocks:
            blocks[label].append(line)
        else:
            raise Unsupported("expected an EVM block")
    if not blocks or next(iter(blocks)) != entry or not blocks[entry]:
        raise Unsupported("expected a nonempty EVM entry block")
    if any(body != ["stop"] for label, body in blocks.items() if label != entry):
        raise Unsupported("EVM successor blocks must be stop sentinels")

    body = list(blocks[entry])
    boundaries = set(re.findall(r"\bbb\d+\b", " ".join(body))) if scoped else set()
    terminal = body.pop()
    transfer_label = None
    estimate = 0
    words = 0
    memory |= any(
        line in {"mload", "mstore", "mstore8", "msize", "mcopy", "keccak256"}
        for line in body
    )
    output = terminal in {"return", "revert"}
    structured = re.fullmatch(r"jump (bb\d+)|jumpi (bb\d+), (bb\d+)", terminal)
    if structured:
        if not scoped:
            raise Unsupported("structured transfers require a scoped window")
        if gas is not None:
            raise Unsupported("gas replay requires explicit opcode transfers")
        targets = [target for target in structured.groups() if target]
        if any(target == entry or target not in blocks for target in targets):
            raise Unsupported("unmodeled window successor")
        terminal = (
            f"(.jump {targets[0][2:]})"
            if len(targets) == 1
            else f"(.branch {targets[0][2:]} {targets[1][2:]})"
        )
    elif terminal == "stop" and body and body[-1] == "jumpi":
        body.pop()
        target = body.pop() if body else ""
        jump = re.fullmatch(r"push (bb\d+)", target)
        if not jump or jump[1] == entry or jump[1] not in blocks:
            raise Unsupported("expected a valid static JUMPI destination")
        # An untaken JUMPI continues to the following STOP, in both scoped and
        # standalone windows; it does not invent an edge to a label.
        terminal = f"(.branchStop {jump[1][2:]})"
        transfer_label = jump[1]
        estimate += 13
    elif terminal == "jump":
        target = body.pop() if body else ""
        jump = re.fullmatch(r"push (bb\d+)", target)
        if not jump or jump[1] == entry or jump[1] not in blocks:
            raise Unsupported("expected a valid static JUMP destination")
        terminal = f"(.jump {jump[1][2:]})"
        transfer_label = jump[1]
        estimate += 11
    elif terminal in {"return", "revert"}:
        # The top word is offset, the second is size. These exact forms prove
        # size zero without introducing assumptions about symbolic memory.
        empty = not (
            len(body) < 2
            or body[-2] != "push 0"
            or not (
                re.fullmatch(r"push (?:0x[0-9a-fA-F]+|[0-9]+)", body[-1])
                or body[-1] in {"dup 1", "calldatasize", "returndatasize"}
            )
        )
        memory |= not empty
        if memory:
            terminal = f"(.output {'true' if terminal == 'revert' else 'false'})"
        else:
            terminal = ".returnEmpty" if terminal == "return" else ".revertEmpty"
    elif terminal in {"stop", "invalid"}:
        terminal = f".{terminal}"
    else:
        raise Unsupported("unmodeled EVM terminal or dynamic transfer")

    ops = []
    constants: list[int | None] = [None] * heights[entry]
    for line in body:
        if gas is not None:
            estimate += pricing.estimate(line)
        if line == "gas":
            if gas is None:
                raise Unsupported("GAS requires --gas=exact or --gas=refine")
            ops.append(".gas")
            constants.insert(0, None)
            continue
        if line in vocabulary.UNARY | vocabulary.BINARY | vocabulary.TERNARY | {
            "calldatasize",
            "returndatasize",
            "pop",
        }:
            operation = f".{line}"
            if line in {"calldatasize", "returndatasize"}:
                constants.insert(0, None)
            elif line in vocabulary.UNARY | {"pop"}:
                constants = constants[1:]
                if line != "pop":
                    constants.insert(0, None)
            else:
                constants = [None, *constants[3 if line in vocabulary.TERNARY else 2 :]]
        elif stack_op := re.fullmatch(r"(dup|swap) (\d+)", line):
            depth = int(stack_op[2])
            if not 1 <= depth <= 235:
                raise Unsupported("stack depth is outside the schema's range")
            operation = f".{stack_op[1]} {depth - 1}"
            if stack_op[1] == "dup":
                constants.insert(0, constants[depth - 1])
            else:
                constants[0], constants[depth] = constants[depth], constants[0]
        elif exchange := re.fullmatch(r"exchange (\d+), (\d+)", line):
            first, second = map(int, exchange.groups())
            if not 1 <= first < second or first + second > 30:
                raise Unsupported("invalid exchange operands")
            operation = f".exchange {first} {second}"
            constants[first], constants[second] = constants[second], constants[first]
        elif line.startswith("push "):
            value = literal(line[5:])
            operation = f".push {value}"
            constants.insert(0, int(value.split("#", 1)[0]))
        elif line == "mcopy":
            if len(constants) < 3:
                raise Unsupported("missing MCOPY operands")
            destination, source, count = constants[:3]
            words = max(
                words,
                mem.active_words(destination, count),
                mem.active_words(source, count),
            )
            constants = constants[3:]
            operation = ".copy"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        elif line == "keccak256":
            if len(constants) < 2:
                raise Unsupported("missing KECCAK256 operands")
            offset, count = constants[:2]
            words = max(words, mem.active_words(offset, count))
            constants = [None, *constants[2:]]
            operation = ".hash"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        elif line in {"mload", "mstore", "mstore8", "msize"}:
            if line == "msize":
                constants.insert(0, None)
                operation = ".size"
            else:
                words = max(
                    words,
                    mem.active_words(constants[0], 1 if line == "mstore8" else 32),
                )
                if line == "mload":
                    constants[0] = None
                    operation = ".load"
                else:
                    constants = constants[2:]
                    operation = ".storeByte" if line == "mstore8" else ".store"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        else:
            raise Unsupported(f"unmodeled EVM IR instruction: {line}")
        operation = f".stack ({operation})" if memory else operation
        ops.append(f".instruction ({operation})" if gas is not None else operation)

    if structured and structured[1] == following and len(constants) >= 1024:
        raise Unsupported(
            "full-stack layout fallthrough needs distinct transfer semantics"
        )
    if memory and output:
        words = max(words, mem.active_words(constants[0], constants[1]))
    if memory and not output:
        terminal = f"(.control {terminal})"

    height = heights[entry]
    stack = [f"stack{i}" for i in range(height)]
    inputs = ["calldatasize", "returndatasize", *stack]
    if memory:
        inputs.extend(mem.INPUTS)
    label_offset = None
    label_width = None
    if gas is not None:
        inputs.append("gas")
        if transfer_label is not None:
            if resolve_label_offset is None:
                raise Unsupported(
                    f"unknown assembled label offset for {transfer_label}"
                )
            label_offset, label_width = resolve_label_offset(transfer_label)
            if label_width is None:
                # The assembler omits this transfer's push and jump only for an
                # unconditional layout fallthrough; a branch must push its target.
                if terminal.startswith("(.branch"):
                    raise Unsupported(
                        f"unknown assembled label offset class for {transfer_label}"
                    )
                estimate -= 11
            elif label_width == 0:
                # The assembled class is PUSH0; the budget above paid PUSH1.
                estimate -= 1
    label = "none" if label_width is None else f"(some {label_width})"
    function = (
        "EVM.Gas.execute"
        if gas is not None
        else "EVM.Memory.execute"
        if memory
        else "EVM.execute"
    )
    return Program(
        (
            "evm-window",
            str(height),
            *blocks.keys(),
            *(f"boundary:{label}" for label in sorted(boundaries)),
            *(("memory",) if memory else ()),
            *((gas, evm_version) if gas is not None else ()),
        ),
        inputs,
        "EVM.Gas.Result"
        if gas is not None
        else "EVM.Memory.Execution"
        if memory
        else "EVM.Execution",
        function
        + " ⟨calldatasize, returndatasize, 0, [], 0⟩ ["
        + ", ".join(ops)
        + "] "
        + terminal
        + " ["
        + ", ".join(stack)
        + "]"
        + (f" ({mem.INITIAL})" if memory else "")
        + (f" gas.toNat {label} .{evm_version}" if gas is not None else ""),
        (*((256,) * (2 + height)), *mem.WIDTHS, *((256,) if gas is not None else ()))
        if memory
        else (),
        memory=memory,
        gas=gas,
        gas_cost=estimate + 3 * words + words * words // 512,
        label_offset=label_offset,
        label_width=label_width,
        evm_version=evm_version if gas is not None else None,
    )


def instructions(body, constants, *, memory, gas=None, context=False):
    """Render instructions and optionally track/check abstract memory addresses.

    A source-graph certificate renders the independent operation identity with
    constants=None; its separate tree import retains the existing bounds checks.
    Context reads require an explicitly universal context. Fixed scalar-window
    inputs do not encode caller or calldata and must continue rejecting them.
    """
    estimate = 0
    words = 0
    ops = []
    for line in body:
        if gas is not None:
            estimate += pricing.estimate(line)
        if line == "gas":
            if gas is None:
                raise Unsupported("GAS requires --gas=exact or --gas=refine")
            ops.append(".gas")
            if constants is not None:
                constants.insert(0, None)
            continue
        if context and line in CONTEXT_READS:
            operation = f".{line}"
            if constants is not None:
                if line == "calldataload":
                    if not constants:
                        raise Unsupported("region CALLDATALOAD lacks its offset")
                    constants = constants[1:]
                constants.insert(0, None)
        elif line in vocabulary.UNARY | vocabulary.BINARY | vocabulary.TERNARY | {
            "calldatasize",
            "returndatasize",
            "pop",
        }:
            operation = f".{line}"
            if constants is None:
                pass
            elif line in {"calldatasize", "returndatasize"}:
                constants.insert(0, None)
            elif line in vocabulary.UNARY | {"pop"}:
                constants = constants[1:]
                if line != "pop":
                    constants.insert(0, None)
            else:
                constants = [None, *constants[3 if line in vocabulary.TERNARY else 2 :]]
        elif stack_op := re.fullmatch(r"(dup|swap) (\d+)", line):
            depth = int(stack_op[2])
            if not 1 <= depth <= 235:
                raise Unsupported("stack depth is outside the schema's range")
            operation = f".{stack_op[1]} {depth - 1}"
            if constants is None:
                pass
            elif stack_op[1] == "dup":
                constants.insert(0, constants[depth - 1])
            else:
                constants[0], constants[depth] = constants[depth], constants[0]
        elif exchange := re.fullmatch(r"exchange (\d+), (\d+)", line):
            first, second = map(int, exchange.groups())
            if not 1 <= first < second or first + second > 30:
                raise Unsupported("invalid exchange operands")
            operation = f".exchange {first} {second}"
            if constants is not None:
                constants[first], constants[second] = (
                    constants[second],
                    constants[first],
                )
        elif line.startswith("push "):
            value = literal(line[5:])
            operation = f".push {value}"
            if constants is not None:
                constants.insert(0, int(value.split("#", 1)[0]))
        elif line == "mcopy":
            if constants is not None:
                if len(constants) < 3:
                    raise Unsupported("missing MCOPY operands")
                destination, source, count = constants[:3]
                words = max(
                    words,
                    mem.active_words(destination, count),
                    mem.active_words(source, count),
                )
                constants = constants[3:]
            operation = ".copy"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        elif line == "keccak256":
            if constants is not None:
                if len(constants) < 2:
                    raise Unsupported("missing KECCAK256 operands")
                offset, count = constants[:2]
                words = max(words, mem.active_words(offset, count))
                constants = [None, *constants[2:]]
            operation = ".hash"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        elif line in {"mload", "mstore", "mstore8", "msize"}:
            if line == "msize":
                if constants is not None:
                    constants.insert(0, None)
                operation = ".size"
            else:
                if constants is not None:
                    words = max(
                        words,
                        mem.active_words(constants[0], 1 if line == "mstore8" else 32),
                    )
                if line == "mload":
                    if constants is not None:
                        constants[0] = None
                    operation = ".load"
                else:
                    if constants is not None:
                        constants = constants[2:]
                    operation = ".storeByte" if line == "mstore8" else ".store"
            ops.append(f".instruction ({operation})" if gas is not None else operation)
            continue
        else:
            raise Unsupported(f"unmodeled EVM IR instruction: {line}")
        operation = f".stack ({operation})" if memory else operation
        ops.append(f".instruction ({operation})" if gas is not None else operation)

    return ops, constants, words, estimate
