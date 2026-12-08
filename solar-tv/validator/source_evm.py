"""Decode canonical scheduled EVM text into a reachable source graph."""

import json
import re
from itertools import pairwise

from . import regions
from .common import Unsupported

TERMINALS = {"stop", "return", "revert", "invalid", "selfdestruct", "jump"}


def source_graph(text, entry):
    blocks = regions.blocks(text)
    if entry not in blocks or not blocks[entry]:
        raise Unsupported("source EVM graph has no selected entry")
    order = {label: index for index, label in enumerate(blocks)}
    following = dict(pairwise(blocks))
    pending = [(entry, 0)]
    decoded = {}

    def edge(label, index=0):
        if label not in blocks or index >= len(blocks[label]):
            raise Unsupported("source EVM graph target missing")
        point = label, index
        pending.append(point)
        return point

    while pending:
        point = pending.pop()
        if point in decoded:
            continue
        label, index = point
        lines = blocks[label]
        line = lines[index]
        terminal = index + 1 == len(lines)
        if match := re.fullmatch(r"jump (bb\d+)", line):
            if not terminal:
                raise Unsupported("source EVM block continues after structured jump")
            growth = int(following.get(label) != match[1])
            node = "jump", growth, edge(match[1])
        elif match := re.fullmatch(r"jumpi (bb\d+), (bb\d+)", line):
            if not terminal:
                raise Unsupported("source EVM block continues after structured branch")
            node = "branch", edge(match[1]), edge(match[2])
        elif match := re.fullmatch(r"push (bb\d+)", line):
            if terminal:
                raise Unsupported("source EVM block ends in a label push")
            opcode = lines[index + 1]
            if opcode == "jump":
                node = "jump", 1, edge(match[1])
            elif opcode == "jumpi":
                node = "branch", edge(match[1]), edge(label, index + 2)
            else:
                raise Unsupported("source EVM graph requires a computed-label binding")
        elif terminal and line in TERMINALS:
            node = "terminal", line
        elif terminal or line in TERMINALS or line == "jumpi":
            raise Unsupported("source EVM graph has an unsupported transfer")
        else:
            if match := re.fullmatch(r"push (0x[0-9a-fA-F]+|[0-9]+)", line):
                word = int(match[1], 16 if match[1].startswith("0x") else 10)
                if word >= 1 << 256:
                    raise Unsupported("source EVM PUSH exceeds one word")
                line = f"push {word}"
            elif line == "push0":
                line = "push 0"
            elif match := re.fullmatch(r"(dup|swap) ?([0-9]+)", line):
                line = f"{match[1]} {int(match[2])}"
            elif not re.fullmatch(r"[a-z][a-z0-9_]*", line):
                raise Unsupported("source EVM graph has an unsupported operand")
            node = "operation", line, edge(label, index + 1)
        decoded[point] = node

    points = sorted(decoded, key=lambda point: (order[point[0]], point[1]))
    ids = {point: index for index, point in enumerate(points)}
    nodes = []
    for point in points:
        label = int(point[0][2:])
        kind, *args = decoded[point]
        if kind == "jump":
            growth, target = args
            node = f".jump {label} {growth} {ids[target]}"
        elif kind == "branch":
            yes, no = args
            node = f".branch {label} {ids[yes]} {ids[no]}"
        elif kind == "terminal":
            node = f".terminal {label} {json.dumps(args[0])}"
        else:
            operation, target = args
            node = f".operation {label} {json.dumps(operation)} {ids[target]}"
        nodes.append(node)
    return f"⟨{ids[(entry, 0)]},#[{','.join(nodes)}]⟩"
