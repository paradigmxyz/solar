"""Render finalized compiler EVM IR for the checked assembly fragment."""

import re
from itertools import pairwise

from . import entry_proof, regions

MODULE = "SolarTV.EVMIR.State.ArtifactLayout"


def render(text, catalog, fork):
    blocks = regions.blocks(text)
    labels = re.findall(r"(?m)^(bb[0-9]+)(?: [^\n:]+)?:", text)
    entry_proof.require(
        labels == list(blocks) and labels and labels[0] == "bb0",
        "cannot isolate finalized EVM IR blocks",
    )
    following = dict(pairwise(labels))
    parts = []

    def address(label):
        entry_proof.require(label in blocks, f"unresolved EVM IR label {label}")
        parts.append(f".address {int(label[2:])}")

    for label, instructions in blocks.items():
        parts.append(f".label {int(label[2:])}")
        for index, instruction in enumerate(instructions):
            if match := re.fullmatch(r"(push|jump) (bb[0-9]+)", instruction):
                operation, target = match.groups()
                if operation == "jump":
                    entry_proof.require(
                        index + 1 == len(instructions),
                        "structured jump before block end",
                    )
                    if following.get(label) == target:
                        continue
                address(target)
                if operation == "jump":
                    parts.append(".opcode 0x56")
            elif match := re.fullmatch(r"push (0x[0-9a-fA-F]+|[0-9]+)", instruction):
                value = int(match[1], 16 if match[1].startswith("0x") else 10)
                entry_proof.require(value < 2**256, "EVM IR literal exceeds a word")
                parts.append(f".literal {value}")
            else:
                name = instruction.replace(" ", "")
                row = (
                    catalog.get(name)
                    if name == instruction
                    or re.fullmatch(r"(?:dup|swap) [0-9]+", instruction)
                    else None
                )
                entry_proof.require(
                    row
                    and row["forks"][fork]["available"]
                    and 0 <= row["opcode"] <= 255
                    and not name.startswith("push"),
                    f"unsupported physical operand {instruction}",
                )
                parts.append(f".opcode {row['opcode']}")
    return "[" + ",\n  ".join(parts) + "]"


def moved_reference(text):
    """Redirect one real label operand while keeping all source blocks."""
    references = list(re.finditer(r"(?m)^  push (bb[0-9]+)(?=\s|$)", text))
    entry_proof.require(references, "expected a physical label operand")
    first = references[0]
    target = next((match[1] for match in references if match[1] != first[1]), None)
    entry_proof.require(target is not None, "expected another physical target")
    return text[: first.start(1)] + target + text[first.end(1) :]
