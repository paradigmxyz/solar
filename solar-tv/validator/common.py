"""Strict import of the fragment printed by the compiler's IR parsers."""

import re
import subprocess
from dataclasses import dataclass, field


class Unsupported(ValueError):
    pass


class Inconclusive(Unsupported):
    pass


class ReplayTimeout(subprocess.TimeoutExpired):
    pass


@dataclass
class Program:
    interface: tuple[str, ...]
    inputs: list[str]
    result_type: str
    body: str
    input_widths: tuple[int, ...] = ()
    canonical_ir: str = ""
    memory: bool = False
    gas: str | None = None
    gas_cost: int = 0
    evm_version: str | None = None
    replay_ir: str = ""
    selector: str | None = None
    scope: str | None = None
    following: str | None = None
    world: dict | None = None
    label_offset: int | None = None
    label_width: int | None = None
    region_code: str = ""
    import_evidence: dict = field(default_factory=dict)
    symbolic_mir: dict | None = None
    import_certificate: str | None = None
    import_obligation: str | None = None
    stack_peak: int = 0
    stack_required: int = 0


def lines(text: str) -> list[str]:
    # Backend layout records use comments in MIR and can affect execution.
    if "backend-memory" in text or "backend-stack" in text:
        raise Unsupported("backend memory records")
    result = [line.split(";", 1)[0].strip() for line in text.splitlines()]
    result = [line for line in result if line]
    if not result or not re.fullmatch(r"@module [\w.]+", result.pop(0)):
        raise Unsupported("expected one IR module")
    if len(result) > 512:
        raise Unsupported("limit of 512 lines per region")
    return result


def literal(token: str, width: int = 256) -> str:
    if not re.fullmatch(r"(?:0x[0-9a-fA-F]{1,64}|[0-9]{1,78})", token):
        raise Unsupported(f"unsupported word operand {token!r}")
    value = int(token, 16 if token.startswith("0x") else 10)
    if value >= 2**width:
        raise Unsupported("word literal out of range")
    return f"{value}#{width}"
