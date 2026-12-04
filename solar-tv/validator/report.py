"""Human-readable witnesses, canonical IR changes, and replay commands."""

import difflib
import json
import re
import shlex
import subprocess
import sys
from pathlib import Path

from .common import Program, ReplayTimeout


def region(program: Program) -> str:
    if program.scope == "effectful-prefix":
        return f"EVM IR prefix {program.selector}, every incoming stack and live world"
    if program.scope == "universal-region":
        return f"EVM IR region {program.selector}, every incoming stack and projected memory"
    if program.symbolic_mir is not None:
        return f"MIR function @{program.selector}, arbitrary caller state"
    if program.world is not None:
        return f"{program.interface[1].upper()} world {f'function @{program.selector}' if program.world.get('direct_mir') else 'entry'} (fixture {program.world['fixture_sha256'][:12]})"
    if program.interface[0] in {"evm-window", "evm-region", "evm-cyclic-region"}:
        kind = (
            "region"
            if program.scope in {"region", "cyclic-region", "universal-region"}
            else "window"
        )
        region = f"EVM IR {kind} {program.selector or 'bb0'}, entry stack height {program.interface[1]}"
        if program.gas is not None:
            region += f" (gas={program.gas}, evm={program.evm_version})"
        return region
    return f"MIR function @{program.interface[0]}"


def difference(before: str, after: str) -> str:
    if before.startswith("{") and after.startswith("{"):
        try:
            a, b = json.loads(before), json.loads(after)
            for key, description in (
                ("outcome", "Execution outcome changed"),
                ("values", "Returned values changed"),
                ("data", "Returned or reverted byte payload changed"),
                ("memory", "Live memory contents or active size changed"),
                ("returndata", "Live return data changed"),
                ("warm_addresses", "Live account access warmth changed"),
                ("warm_slots", "Live storage access warmth changed"),
                ("boundary_budgets", "Boundary gas budget consumption changed"),
                ("message_gas", "Remaining caller gas at a message boundary changed"),
                ("logs", "Emitted logs changed"),
            ):
                if a.get(key) != b.get(key):
                    return description
            left, right = (
                {entry[0]: entry for entry in value["accounts"]} for value in (a, b)
            )
            for address in sorted(left.keys() | right.keys(), key=int):
                if address not in left or address not in right:
                    return f"Account existence changed at {address}"
                for index, label in ((4, "Storage"), (5, "Transient storage")):
                    old, new = dict(left[address][index]), dict(right[address][index])
                    for slot in sorted(old.keys() | new.keys(), key=int):
                        if old.get(slot, "0") != new.get(slot, "0"):
                            return f"{label} slot {slot} changed at account 0x{int(address):040x}"
            return "Account state changed"
        except ValueError, TypeError, KeyError, IndexError:
            pass
    if before.startswith('["') and after.startswith('["'):
        try:
            a, b = json.loads(before), json.loads(after)
            if (
                len(a) == len(b)
                and len(a) in {6, 7}
                and a[0]
                in {
                    "success",
                    "revert",
                    "exception",
                    "out-of-gas",
                }
            ):
                if a[0] != b[0]:
                    return f"Execution changed from {a[0]} to {b[0]}"
                if a[1] != b[1]:
                    return "Returned or reverted byte payload changed"
                left, right = (
                    {entry[0]: entry for entry in a[4]},
                    {entry[0]: entry for entry in b[4]},
                )
                for address in sorted(left.keys() | right.keys(), key=int):
                    if address not in left or address not in right:
                        return f"Account creation or existence changed at 0x{int(address):040x}"
                    old, new = left[address], right[address]
                    for index, name in (
                        (1, "Nonce"),
                        (2, "Balance"),
                        (3, "Deployed code"),
                    ):
                        if old[index] != new[index]:
                            return f"{name} changed at account 0x{int(address):040x}"
                    slots_a, slots_b = dict(old[4]), dict(new[4])
                    for slot in sorted(slots_a.keys() | slots_b.keys(), key=int):
                        if slots_a.get(slot, "0") != slots_b.get(slot, "0"):
                            return f"Storage slot {slot} changed at account 0x{int(address):040x}"
                if a[5] != b[5]:
                    return "Emitted logs changed"
                if a[2] != b[2]:
                    return f"Remaining gas changed from {a[2]} to {b[2]}"
                if a[3] != b[3]:
                    return f"Gas refund changed from {a[3]} to {b[3]}"
                if len(a) == 7 and a[6] != b[6]:
                    return f"Amsterdam meter changed from {a[6]} to {b[6]}"
        except (ValueError, TypeError, KeyError) as _:
            pass
    if before.startswith("out-of-gas") or after.startswith("out-of-gas"):
        return "Out-of-gas behavior changed"
    remaining = re.compile(r", gas=(\d+)$")
    left_gas, right_gas = remaining.search(before), remaining.search(after)
    if left_gas and right_gas:
        if before[: left_gas.start()] == after[: right_gas.start()]:
            return f"Remaining gas changed from {left_gas[1]} to {right_gas[1]}"
        before, after = before[: left_gas.start()], after[: right_gas.start()]
    if before.startswith("revert") and after.startswith("revert"):
        return "Revert payload changed"
    if before.startswith("revert"):
        return "Revert changed to " + ("a return" if after.isdecimal() else after)
    if after.startswith("revert"):
        return "Execution changed to a revert"
    if (
        before.startswith("exception")
        or after.startswith("exception")
        or "invalid" in {before, after}
    ):
        return "Exceptional halt behavior changed"
    size = re.compile(r"\bmsize=(\d+)")
    left_size, right_size = size.search(before), size.search(after)
    if left_size and right_size and left_size[1] != right_size[1]:
        return (
            f"Active memory size changed from {left_size[1]} to {right_size[1]} bytes"
        )
    returned = re.compile(r"return=(\d+),")
    left_value, right_value = returned.match(before), returned.match(after)
    if left_value and right_value and left_value[1] != right_value[1]:
        return "Returned value changed"
    contents = re.compile(r"memory=(\[.*\])")
    left_memory, right_memory = contents.search(before), contents.search(after)
    if left_memory and right_memory and left_memory[1] != right_memory[1]:
        a, b = json.loads(left_memory[1]), json.loads(right_memory[1])
        index = next(i for i, (x, y) in enumerate(zip(a, b, strict=True)) if x != y)
        return f"Memory contents changed in word at byte offset {index * 32}"
    if before.startswith("success(data=") or after.startswith("success(data="):
        return "Returned byte payload changed"
    edge = re.compile(r"(fallthrough|bb\d+), stack=(\[[^]]*\])")
    left, right = edge.match(before), edge.match(after)
    if left and right:
        if left[1] != right[1]:
            return "Outgoing edge changed"
        a, b = json.loads(left[2]), json.loads(right[2])
        if len(a) != len(b):
            return f"Outgoing stack height changed from {len(a)} to {len(b)}"
        index = next(
            (i for i, (x, y) in enumerate(zip(a, b, strict=True)) if x != y), None
        )
        if index is None:
            return "Execution outcomes differ"
        return f"Outgoing stack word {index} changed (word 0 is the top)"
    if left or right or before.startswith("success") or after.startswith("success"):
        return "Execution outcome changed"
    return "Returned value changed"


def ir_diff(before: str, after: str, *, verbose: bool) -> str:
    def canonical(text: str) -> list[str]:
        # Compiler dump banners contain paths, not IR. Predecessor comments are
        # derived from the code and otherwise obscure small instruction edits.
        return [
            line.split(";", 1)[0].rstrip()
            for line in text.splitlines()
            if line.strip() and not line.lstrip().startswith(";")
        ]

    diff = list(
        difflib.unified_diff(
            canonical(before),
            canonical(after),
            fromfile="before",
            tofile="after",
            n=2,
            lineterm="",
        )
    )
    if not verbose and len(diff) > 60:
        omitted = len(diff) - 60
        diff = [*diff[:60], f"... {omitted} more diff lines. Use --verbose to show all"]
    return "\n".join(diff)


def replay_command(
    ir: str,
    before: Path,
    after: Path,
    solar: str,
    timeout: int,
    *,
    gas: str | None = None,
    evm_version: str | None = None,
    replay: str | None = None,
    function: str | None = None,
    storage_loop: str | None = None,
    window: str | None = None,
    region: str | None = None,
    stack_height: int | None = None,
    world: Path | None = None,
    prefix: str | None = None,
    funded_call: str | None = None,
    stack_schedule: str | None = None,
    return_path: str | None = None,
    erc20_layout: str | None = None,
    prune: bool = False,
    debug_reverts: bool = False,
    interaction_trace: bool = False,
    entry_trace: bool = False,
    entry_stack: bool = False,
    valid_heap: bool = False,
) -> str:
    checker = Path(__file__).resolve().parents[1] / "solar-tv"
    argv = [
        str(checker),
        ir,
        str(before.resolve()),
        str(after.resolve()),
        "--solar",
        solar,
        "--timeout",
        str(timeout),
    ]
    if prefix is not None:
        argv.extend(["--prefix", prefix])
    if funded_call is not None:
        argv.extend(["--funded-call", funded_call])
    if stack_schedule is not None:
        argv.extend(["--stack-schedule", stack_schedule])
    if return_path is not None:
        argv.extend(["--return-path", return_path])
    if erc20_layout:
        argv.append(f"--{erc20_layout}-layout")
    if prune:
        argv.append("--prune")
    if debug_reverts:
        argv.append("--debug-reverts")
    if interaction_trace:
        argv.append("--interaction-trace")
    if entry_trace:
        argv.append("--entry-trace")
    if entry_stack:
        argv.append("--entry-stack")
    if valid_heap:
        argv.append("--valid-heap")
    if world is not None:
        argv.extend(["--world", str(world.resolve())])
    if gas is not None:
        argv.extend(["--gas", gas])
    if evm_version is not None:
        argv.extend(["--evm-version", evm_version])
    if replay is not None:
        argv.extend(["--replay", replay])
    if function is not None:
        argv.extend(["--function", function])
    if storage_loop is not None:
        argv.extend(["--storage-loop", storage_loop])
    if window is not None:
        argv.extend(["--window", window])
    if region is not None:
        argv.extend(["--region", region])
    if (window is not None or region is not None) and stack_height is not None:
        argv.extend(["--stack-height", str(stack_height)])
    if sys.platform == "win32":
        argv = [sys.executable, *argv]
        return "& " + " ".join("'" + arg.replace("'", "''") + "'" for arg in argv)
    return shlex.join(argv)


def counterexample(
    program: Program,
    candidate: Program,
    values: list[int],
    before: str,
    after: str,
    replay: str,
    *,
    verbose: bool,
    native_checked: bool = False,
) -> str:
    labels = {}
    if program.world is not None and program.world.get("direct_mir"):
        for leaf in program.world.get("boundary", {}).get("inputs", []):
            source = f"arg{leaf['parameter']}" + "".join(
                f"[{i}]" for i in leaf["fields"]
            )
            if source != leaf["input"]:
                labels[leaf["input"]] = f"{leaf['input']} (source {source})"
    lines = ["counterexample", f"  {region(program)}"]
    lines.extend(
        f"  {labels.get(name, name)} = {value}"
        for name, value in zip(program.inputs, values, strict=True)
    )
    lines.extend(
        [
            f"  before = {before}",
            f"  after  = {after}",
            "",
        ]
    )
    if native_checked:
        lines.extend(
            [
                "Replay checks",
                "  Lean kernel: confirmed",
                "  Rust interpreter: matched",
                "",
            ]
        )
    lines.extend(["Difference", f"  {difference(before, after)}"])
    changes = ir_diff(program.canonical_ir, candidate.canonical_ir, verbose=verbose)
    if changes:
        lines.extend(["", "Changed IR", changes])
    lines.extend(["", "Replay", f"  {replay}"])
    return "\n".join(lines) + "\n"


def inconclusive(error: Exception, replay: str, *, verbose: bool) -> str:
    details = str(error).strip()
    if isinstance(error, subprocess.TimeoutExpired):
        command = error.cmd if isinstance(error.cmd, list) else [error.cmd]
        stage = (
            "Rust interpreter replay"
            if isinstance(error, ReplayTimeout)
            else (
                "compiler validation"
                if "-Zvalidate-ir=true" in command
                else "Lean validation"
            )
        )
        reason = f"{stage} timed out after {error.timeout} seconds"
        hint = "Increase --timeout to allow more time"
    else:
        reason = details.splitlines()[0] if details else type(error).__name__
        hint = (
            "Use --verbose for full compiler and prover diagnostics"
            if "\n" in details
            else ""
        )
    lines = [f"inconclusive: {reason}"]
    if verbose and "\n" in details:
        lines.extend(["", "Diagnostics", details])
    elif hint:
        lines.append(f"  {hint}")
    lines.extend(["", "Replay", f"  {replay}"])
    return "\n".join(lines) + "\n"
