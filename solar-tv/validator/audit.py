"""Versioned audit records and independent status totals."""

import argparse
import hashlib
import json
import os
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from . import SOURCES
from .common import Program

ROOT = Path(__file__).resolve().parents[1]
STATUSES = (
    "verified",
    "counterexample",
    "unsupported",
    "timeout",
    "inconclusive",
    "error",
)


@dataclass
class Result:
    status: str
    stdout: str = ""
    stderr: str = ""
    program: Program | None = None
    witness: dict = field(default_factory=dict)
    pair: tuple[Program, Program] | None = None
    native_samples: int = 0

    @property
    def exit_code(self) -> int:
        return (
            0
            if self.status == "verified"
            else 1
            if self.status == "counterexample"
            else 2
        )


def semantics(*, loaded: bool = False) -> dict:
    digest = hashlib.sha256()
    paths = [
        *ROOT.glob("SolarTV/**/*.lean"),
        ROOT / "SolarTV.lean",
        ROOT / "validator/__init__.py",
        *(
            SOURCES
            if loaded
            else (
                path
                for path in ROOT.glob("validator/*.py")
                if path.name != "__init__.py"
            )
        ),
        ROOT / "lean-toolchain",
    ]
    for path in sorted(paths):
        contents = SOURCES[path] if loaded and path in SOURCES else path.read_bytes()
        digest.update(
            path.relative_to(ROOT).as_posix().encode() + b"\0" + contents + b"\0"
        )
    dependency = ROOT.parent / "scripts/evm-rules/lean"
    for path in sorted(dependency.glob("EvmRules/**/*.lean")):
        digest.update(
            path.relative_to(dependency).as_posix().encode()
            + b"\0"
            + path.read_bytes()
            + b"\0"
        )
    return {
        "version": "solar-tv-v2",
        "sha256": digest.hexdigest(),
        "lean": (ROOT / "lean-toolchain").read_text().strip(),
    }


def record(
    result: Result,
    *,
    layer: str,
    target: str,
    policy: str | None,
    before: Path,
    after: Path,
    model: dict | None = None,
) -> dict:
    program = result.program
    assumptions = [
        "compiler-validated IR",
        "defined inputs",
        "trusted parser and importer",
    ]
    if program and program.world:
        fixture = program.world
        assumptions.extend(
            [
                f"explicit initial world sha256={fixture['fixture_sha256']}; omitted accounts absent and slots zero",
                "explicit block context; omitted history hashes zero; transaction admission/authorization processing excluded",
                f"model work limit {fixture['fuel']}; 64 KiB memory limit; unsupported paths prevent verification",
                "scenario proof; no arbitrary-world or whole-pass claim",
            ]
        )
        if fixture.get("direct_mir"):
            assumptions.extend(
                [
                    "direct typed MIR SSA execution; no backend lowering or implicit frame/FMP setup",
                    "listed symbolic storage cells and typed function arguments universally quantified",
                    "explicit initial byte memory; normal function returns expose memory and transient storage",
                    "semantic effects; sufficient gas; no physical EVM gas or stack-layout claim",
                    "direct typed internal calls and tail calls; model call depth limit 128",
                    "logical product/slice values; boundary leaves in declaration order; pointer-to-word erasure only at the boundary; distinct pointer spaces remain distinct",
                    "aggregate type limits: depth 32, nodes 256; exported type budget 65536; boundary limits: 32 input and 256 return leaves",
                    "explicit ordered FMP allocation; invalid infallible bumps unsupported",
                    "slot hashing preserves scratch traffic; storage bytes retain header checks, padding masks and tail clearing; storage work limit 2048 words",
                    "storage arrays preserve scalar encodings, enum checks and nested object order; work limit 2048 elements",
                    "frame slots require convention-defined addresses; internal placement unsupported; typed address calls require explicit gas",
                    "external account reads use live state; MIR root runtime code unknown; constant data ranges must be known and relocation-free; export budget 64 KiB",
                    "external CALL assumes sufficient caller gas to avoid EIP-150 clipping",
                    "CREATE child gas is supplied by explicit creation_gas boundary inputs",
                    "child bytecode executes with fork-specific gas; gas failure is not assumed away",
                    "returndata, account lifetime and access warmth remain live at internal returns",
                    "MIR root bytecode introspection/reentry, ABI helpers and backend layouts unsupported",
                ]
            )
        else:
            assumptions.extend(
                [
                    "compiled full entry; trusted compiler backend lowering",
                    "only listed symbolic storage cells and entry stack words are quantified",
                    f"entry gas budget {fixture['gas']}; root value zero; origin {fixture['origin']}; gas price {fixture['gas_price']}; fresh private memory",
                    "nested bytecode, constructors and active precompiles execute; fork-specific deferred SELFDESTRUCT",
                    "persistent effects only"
                    if policy is None
                    else "exact effects, remaining gas and refund"
                    if policy == "exact"
                    else "same effects/refund and no less remaining gas unless original runs out of gas",
                ]
            )
    else:
        if program and program.symbolic_mir is not None:
            assumptions.extend(
                [
                    "direct typed SSA source execution; supplied acyclic call graph; no backend lowering, implicit FMP or ABI entry setup",
                    "all typed argument leaves and arbitrary initial journal, memory contents, return data and caller environment",
                    "initial memory is aligned and at most 64 KiB; unproved accesses, model errors and work exhaustion cannot verify",
                    "all returned leaves, live memory, persistent/transient storage, access warmth and returndata remain observable",
                    "abstract MIR operations unpriced; no physical gas, backend placement or whole-contract claim",
                ]
            )
        elif program and program.scope == "mir-cfg-flow":
            assumptions.append(program.import_evidence["boundary"])
            if program.import_evidence["kind"] in {
                "kernel-checked-valid-heap-read-reuse",
                "kernel-checked-private-cursor-store",
            }:
                assumptions.append(
                    "initialized logical MIR entry with a valid heap cursor and bounded compiler heap floor"
                )
        elif layer == "mir":
            assumptions.append("acyclic scalar MIR; no implicit backend frame setup")
        else:
            assumptions.append(
                "one opcode window; explicit valid label transfers; no PC/CODESIZE"
            )
            if program:
                assumptions.append(f"entry stack height {program.interface[1]}")
        if program and program.scope:
            assumptions.append(
                "region-local proof; no whole-pass or interprocedural claim"
            )
        if (program and program.memory) or (
            result.pair and any(side.memory for side in result.pair)
        ):
            assumptions.append(
                "constant accesses inside 256-byte memory prefix; representable aligned MSIZE"
            )
        assumptions.append(
            "sufficient gas"
            if policy is None
            else "exact remaining gas and outcomes"
            if policy == "exact"
            else "resource refinement; original OOG unconstrained; gas-insensitive continuation"
        )
        if result.pair and any(side.label_offset is not None for side in result.pair):
            assumptions.append(
                "terminal label offsets and PUSH classes from separate compiler assembly of each module"
            )
    sources = []
    for i, path in enumerate((before, after)):
        sources.append(
            {
                "path": str(path.resolve()),
                "canonical_sha256": hashlib.sha256(
                    result.pair[i].canonical_ir.encode()
                ).hexdigest()
                if result.pair
                else None,
                "module_sha256": hashlib.sha256(
                    (result.pair[i].replay_ir or result.pair[i].canonical_ir).encode()
                ).hexdigest()
                if result.pair
                else None,
                **(
                    {"assembled_label_offset": result.pair[i].label_offset}
                    if result.pair and result.pair[i].label_offset is not None
                    else {}
                ),
                **(
                    {"assembled_label_width": result.pair[i].label_width}
                    if result.pair and result.pair[i].label_width is not None
                    else {}
                ),
            }
        )
    return {
        "version": 1,
        "status": result.status,
        "layer": layer,
        "semantics": model or semantics(loaded=True),
        "target": target,
        "gas_policy": policy
        or (
            "semantic-effects"
            if program
            and (
                (program.world and program.world.get("direct_mir"))
                or program.symbolic_mir is not None
            )
            else "unpriced-shared-interactions"
            if program
            and (
                program.scope == "interaction-flow"
                or program.scope == "layout-flow"
                and program.import_evidence.get("interactions")
            )
            else "unpriced-structural"
            if program
            and program.scope
            in {
                "source-identity",
                "cfg-flow",
                "continuation-flow",
                "layout-flow",
                "mir-cfg-flow",
            }
            else "fixture-effects"
            if program and program.world
            else "sufficient"
        ),
        "assumptions": assumptions,
        "inputs": sources,
        "evidence": "kernel-proof"
        if result.status == "verified"
        or (
            result.status == "counterexample"
            and program
            and program.world
            and result.native_samples == 0
        )
        else "kernel-and-rust-replay"
        if result.status == "counterexample"
        else None,
        **(
            {
                "world": {
                    "fixture_sha256": program.world["fixture_sha256"],
                    "fixture": {
                        key: value
                        for key, value in program.world.items()
                        if key
                        not in {
                            "configuration",
                            "image_sha256",
                            "compiler",
                            "path",
                            "fixture_sha256",
                        }
                    },
                    "backend_images": [
                        side.world["image_sha256"]
                        for side in result.pair
                        if side.world is not None and "image_sha256" in side.world
                    ]
                    if result.pair
                    else [],
                    "opcode_config_sha256": hashlib.sha256(
                        program.world["configuration"].encode()
                    ).hexdigest(),
                    "native_samples": result.native_samples,
                }
            }
            if program and program.world
            else {}
        ),
        **(
            {
                "whole_pass": False,
                "region": {
                    "kind": "function",
                    "name": program.selector,
                    "proof": "universal-caller-state",
                    "work_bounds": [side.symbolic_mir["fuel"] for side in result.pair],
                    "supplied_functions": len(
                        program.symbolic_mir["model"]["functions"]
                    ),
                },
            }
            if program and program.symbolic_mir is not None and result.pair
            else {}
        ),
        **(
            {
                "whole_pass": False,
                "region": {
                    "kind": "module" if program.selector is None else "function",
                    **(
                        {"name": program.selector}
                        if program.selector is not None
                        else {}
                    ),
                    "proof": program.import_evidence["kind"],
                    "functions": program.import_evidence["functions"],
                },
            }
            if program and program.scope == "mir-cfg-flow"
            else {}
        ),
        **(
            {
                "whole_pass": False,
                "region": {
                    "kind": "entry"
                    if program.import_evidence.get("physical_entry")
                    else "region",
                    "name": program.selector,
                    "proof": "kernel-checked-jump-chain-projection"
                    if program.scope == "cfg-flow"
                    else "kernel-checked-continuation-flow"
                    if program.scope == "continuation-flow"
                    else "kernel-checked-interaction-trace"
                    if program.scope == "interaction-flow"
                    else "universal-source-graph-identity"
                    if program.scope == "source-identity"
                    else program.import_evidence["kind"],
                    "stack_height": None,
                },
            }
            if program
            and program.scope
            in {
                "source-identity",
                "cfg-flow",
                "continuation-flow",
                "interaction-flow",
                "layout-flow",
            }
            else {}
        ),
        **(
            {"import_correspondence": [side.import_evidence for side in result.pair]}
            if result.pair and any(side.import_evidence for side in result.pair)
            else {}
        ),
        "witness": result.witness,
        "diagnostic": result.stderr,
    }


def context(record: dict) -> str:
    model = record["semantics"]
    return (
        f"semantics: {model['version']} sha256={model['sha256']} ({model['lean']})\n"
        f"target: {record['target']}; gas policy: {record['gas_policy']}\n"
        "assumptions: " + "; ".join(record["assumptions"]) + "\n"
    )


def write(path: Path, record: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w", encoding="utf-8", dir=path.parent, delete=False
        ) as file:
            temporary = Path(file.name)
            json.dump(record, file, indent=2)
            file.write("\n")
        os.replace(temporary, path)
    finally:
        if temporary:
            temporary.unlink(missing_ok=True)


def summarize(arguments: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Summarize solar-tv audit records")
    parser.add_argument("directory", type=Path)
    args = parser.parse_args(arguments)
    totals = dict.fromkeys(STATUSES, 0)
    if not (args.directory / "audits").is_dir():
        parser.exit(2, "no audit directory found\n")
    try:
        for path in sorted((args.directory / "audits").glob("*.json")):
            data = json.loads(path.read_text())
            if (
                not isinstance(data, dict)
                or data.get("version") != 1
                or not isinstance(data.get("status"), str)
                or data["status"] not in totals
            ):
                raise ValueError(f"invalid audit record: {path}")
            totals[data["status"]] += 1
    except (OSError, ValueError, AttributeError) as error:
        parser.exit(2, f"cannot summarize audit: {error}\n")
    print(json.dumps(totals, indent=2))
    return 0
