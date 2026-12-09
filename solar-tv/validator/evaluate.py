"""Reproducible pass-pair sampling from the pinned real-contract corpus.

Capture is explicitly unchecked. Selection includes rejected and unsupported
regions, and verification totals count only the selected checks. Preserve source,
compiler, semantics and input fingerprints, output identity, timings and reports.
"""

import argparse
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from itertools import zip_longest
from pathlib import Path

from . import abi_group, audit, native
from .check import run
from .common import Unsupported

ROOT = Path(__file__).resolve().parents[2]
TV = ROOT / "solar-tv"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def stable(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def deployed_runtime(compiled, case):
    artifact = compiled["contracts"][case["source"]][case["contract"]]
    return bytes.fromhex(artifact["evm"]["deployedBytecode"]["object"])


def inputs(case, *, source_bytes=None):
    path = ROOT / case.get("archive", case["source"])
    data = path.read_bytes() if source_bytes is None else source_bytes
    if digest(data) != case["sha256"]:
        raise ValueError(f"source fingerprint changed: {path}")
    if "archive" in case:
        # Reuse the benchmark's import/remapping resolver for pinned archives.
        name = "solar_tv_runtime_inputs"
        spec = importlib.util.spec_from_file_location(
            name, ROOT / "benches/runtime/common.py"
        )
        module = importlib.util.module_from_spec(spec)
        sys.modules[name] = module
        spec.loader.exec_module(module)
        # load_project reopens its argument; stage the bytes already digested so
        # a file swapped after the pin check cannot be the one compiled.
        with tempfile.TemporaryDirectory(prefix="solar-tv-inputs-") as folder:
            staged = Path(folder) / path.name
            staged.write_bytes(data)
            project = module.load_project(staged)
            sources = module.project_slice(project, case["source"])
            remappings = project["settings"].get("remappings", [])
    else:
        sources = {case["source"]: {"content": data.decode()}}
        remappings = []
    return {
        "language": "Solidity",
        "sources": sources,
        "settings": {
            "optimizer": {"enabled": True, "runs": 200},
            "evmVersion": "cancun",
            "viaIR": True,
            "metadata": {"appendCBOR": False, "bytecodeHash": "none"},
            "remappings": remappings,
            "outputSelection": {
                case["source"]: {
                    case["contract"]: [
                        "abi",
                        "evm.bytecode.object",
                        "evm.deployedBytecode.object",
                    ]
                }
            },
        },
    }


def captures(folder):
    rows = []
    for stream in sorted((folder / "captures").glob("*/regions.jsonl")):
        pair = stream.parent
        for line in stream.read_text().splitlines():
            record = json.loads(line)
            if record.get("version") != 1 or record.get("status") != "captured":
                raise ValueError("invalid capture record")
            layer = record["layer"]
            paths = [pair / f"{side}.{layer}" for side in ("before", "after")]
            key = {**record, "sources": [digest(path.read_bytes()) for path in paths]}
            rows.append({**record, "id": digest(stable(key)), "paths": paths})
    return rows


def select(rows, limit, seed):
    groups = defaultdict(lambda: defaultdict(list))
    for row in rows:
        groups[row["layer"]][row["pass"]].append(row)
    queues = []
    for layer in sorted(groups):
        queues.append(
            [
                sorted(group, key=lambda row: digest(f"{seed}:{row['id']}".encode()))
                for _, group in sorted(
                    groups[layer].items(),
                    key=lambda item: digest(f"{seed}:{item[0]}".encode()),
                )
            ]
        )
    # Alternate layers and passes before taking a second item from any group.
    interleaved = [group for batch in zip_longest(*queues) for group in batch if group]
    ordered = [row for batch in zip_longest(*interleaved) for row in batch if row]
    return ordered[:limit]


def pass_coverage(rows, checks):
    passes = {}
    for row in rows:
        key = (row["layer"], row["pass"], row["target"])
        record = passes.setdefault(
            key,
            {
                "layer": key[0],
                "pass": key[1],
                "target": key[2],
                "captured": 0,
                "unselected": 0,
                "statuses": dict.fromkeys(audit.STATUSES, 0),
            },
        )
        record["captured"] += 1
        record["unselected"] += 1
    for check in checks:
        record = passes[check["layer"], check["pass"], check["target"]]
        record["unselected"] -= 1
        record["statuses"][check["status"]] += 1
    return [
        {
            **record,
            "unverified": record["captured"] - record["statuses"]["verified"],
        }
        for _, record in sorted(passes.items())
    ]


def compile_input(solar, source, directory, *, capture=False, timeout=120):
    from . import sandbox

    args = [solar, "--standard-json", "-j1"]
    if capture:
        args += [f"-Zsolar-tv={directory}", "-Zsolar-tv-capture"]
    args = sandbox.wrap(args)
    start = time.monotonic()
    result = subprocess.run(
        args,
        input=json.dumps(source),
        text=True,
        capture_output=True,
        timeout=timeout,
        check=False,
    )
    (directory / ("capture.stderr" if capture else "baseline.stderr")).write_text(
        result.stderr
    )
    value = json.loads(result.stdout)
    errors = [
        error for error in value.get("errors", []) if error.get("severity") == "error"
    ]
    if result.returncode or errors:
        raise ValueError(f"compiler failed: {errors or result.stderr}")
    contracts = value.get("contracts", {})
    if not contracts:
        raise ValueError("compiler produced no contract outputs")
    (directory / ("capture.json" if capture else "baseline.json")).write_text(
        json.dumps(value)
    )
    return digest(stable(contracts)), time.monotonic() - start


def final_call_case(case, row):
    region = row["region"]
    return (
        bool(case.get("final_call"))
        and row["module"] == case["contract"]
        and row["layer"] == "mir"
        and row["pass"] == "lower-builtins"
        and row["target"] == "cancun"
        and not row["rejection"]
        and region
        and region["kind"] == "function"
        and region["name"] == case["final_call"]
    )


def audit_command(solar, row, target, timeout):
    return [
        str(TV / "solar-tv"),
        row["layer"],
        *row["paths"],
        "--solar",
        solar,
        "--replay",
        native.default(solar),
        "--timeout",
        str(timeout),
        "--evm-version",
        row["target"],
        "--report",
        target,
    ]


def checked_status(process, record):
    status = record.get("status")
    if status not in audit.STATUSES:
        raise ValueError("checker returned an unknown status")
    expected = 0 if status == "verified" else 1 if status == "counterexample" else 2
    if record.get("version") != 1 or process.returncode != expected:
        raise ValueError("checker failed outside its status protocol")
    return status


def call_budget_record(process, bundle, baseline):
    report = bundle / "result.json"
    try:
        record = json.loads(report.read_text())
        if checked_status(process, record) != "verified":
            return record
        if record["compiler_output_sha256"] != baseline:
            raise ValueError("final CALL proof used a different compiler output")
        record = json.loads((bundle / "mir.json").read_text())
        checked_status(process, record)
        return record
    except (OSError, ValueError, KeyError, AttributeError) as error:
        return {
            "version": 1,
            "status": "error",
            "diagnostic": f"invalid call-budget result (exit {process.returncode}): {error}\n{process.stderr}",
        }


def check_entry(solar, row, target, timeout, mode="--entry-trace", *arguments):
    log = target.with_suffix(".log")
    try:
        process = run(
            [*audit_command(solar, row, target, timeout), mode, *arguments],
            ROOT,
            timeout * 16,
        )
    except subprocess.TimeoutExpired as error:
        log.write_text(str(error))
        record = {
            "version": 1,
            "status": "timeout",
            "diagnostic": (
                "module checker wall-time budget"
                if mode == "--prune"
                else "entry checker wall-time budget"
            ),
        }
        audit.write(target, record)
        return record
    log.write_text(process.stdout + process.stderr)
    record = json.loads(target.read_text())
    checked_status(process, record)
    return record


def cached_entry(reports, solar, row, target, timeout):
    key = (*row["paths"], row["target"])
    if key not in reports:
        reports[key] = (target, check_entry(solar, row, target, timeout))
    return reports[key]


def covers_region(record, region):
    if record["status"] == "counterexample":
        return True
    if (
        record["status"] != "verified"
        or record.get("region", {}).get("kind") != "entry"
    ):
        return False
    label = int(region["name"].removeprefix("bb"))
    sides = record.get("import_correspondence", [])
    return len(sides) == 2 and all(
        side.get("physical_entry") and label in side.get("block_labels", ())
        for side in sides
    )


def covers_outline(record, region):
    if (
        record["status"] != "verified"
        or record.get("region", {}).get("proof") != "kernel-checked-outlined-prefix"
        or region["kind"] != "region"
        or region["stack_height"] is not None
    ):
        return False
    sides = record.get("import_correspondence", [])
    return len(sides) == 2 and all(
        region["name"] in side.get("checked_labels", ()) for side in sides
    )


def evaluate_case(
    case,
    solar,
    folder,
    limit,
    seed,
    timeout,
    *,
    passes=(),
    capture_ids=(),
    valid_heap=False,
    funded_calls=False,
    source=None,
    expected_runtime_sha256=None,
):
    folder.mkdir()
    if source is None:
        source = inputs(case)
    (folder / "input.json").write_text(json.dumps(source))
    baseline, baseline_seconds = compile_input(solar, source, folder)
    captured, capture_seconds = compile_input(solar, source, folder, capture=True)
    if baseline != captured:
        raise ValueError("capture changed compiler output")
    if expected_runtime_sha256 is not None:
        compiled = json.loads((folder / "baseline.json").read_text())
        runtime = deployed_runtime(compiled, case)
        if digest(runtime) != expected_runtime_sha256:
            raise ValueError("pass capture runtime differs from replayed runtime")
    rows = captures(folder)
    if not rows:
        raise ValueError("no changed pass pairs captured")
    eligible = [
        row
        for row in rows
        if (not passes or row["pass"] in passes)
        and (not capture_ids or row["id"] in capture_ids)
    ]
    chosen = select(eligible, limit, seed)
    results = []
    prune_reports = {}
    entry_reports = {}
    inline_reports = {}
    outline_reports = {}
    removed = "function was removed or its identity changed"
    inline_pairs = {
        (*row["paths"], row["target"])
        for row in rows
        if row["layer"] == "mir"
        and row["pass"] == "inline"
        and row["rejection"] == removed
    }
    for index, row in enumerate(chosen):
        target = folder / f"check-{index:03}.json"
        start = time.monotonic()
        region = row["region"]
        prefix = (
            row["layer"] == "evmir"
            and region
            and region["kind"] == "window"
            and row["rejection"] == "incoming EVM stack height is unknown"
        )
        universal_region = (
            row["layer"] == "evmir"
            and region
            and region["kind"] == "region"
            and row["rejection"] == "incoming EVM stack height is unknown"
        )
        dispatch = row["layer"] == "mir" and row["pass"] == "lower-dispatch"
        debug_reverts = (
            row["layer"] == "mir"
            and row["pass"] in {"lower-dispatch", "lower-checks"}
            and row.get("debug_reverts", False)
        )
        prune_key = (*row["paths"], row["target"], debug_reverts)
        prune = row["layer"] == "mir" and (
            debug_reverts
            or dispatch
            or row["pass"] == "dead-arg-elim"
            or row["pass"] in {"lower-checks", "lower-alloc", "lower-builtins"}
            and row["rejection"]
            == "functions were added; interprocedural edits are not modeled"
            or row["rejection"]
            in {
                "function was removed or its identity changed",
                "shared MIR declarations or phase changed; no function-local claim",
            }
        )
        outline = row["layer"] == "evmir" and row["pass"] == "outline" and region
        outline_key = (*row["paths"], row["target"])
        entry = None
        if (
            outline
            and (candidate := outline_reports.get(outline_key))
            and covers_outline(candidate[1], region)
        ):
            entry = candidate
        if row["layer"] == "mir" and row["pass"] == "inline":
            inline_key = (*row["paths"], row["target"])
            if inline_key in inline_pairs:
                if inline_key not in inline_reports:
                    module_path = folder / f"inline-{index:03}.json"
                    inline_reports[inline_key] = (
                        module_path,
                        check_entry(solar, row, module_path, timeout, "--prune"),
                    )
                candidate = inline_reports[inline_key]
                if (
                    candidate[1]["status"] in {"verified", "counterexample"}
                    or row["rejection"] == removed
                ):
                    entry = candidate
        if (
            row["layer"] == "evmir"
            and row["pass"]
            in {
                "block-layout",
                "loop-layout",
                "compact-pushes",
                "cfg-simplify-early",
                "tail-merge",
            }
            and region
        ):
            candidate = cached_entry(
                entry_reports, solar, row, folder / f"entry-{index:03}.json", timeout
            )
            if covers_region(candidate[1], region):
                entry = candidate
        if entry is not None:
            target, record = entry
        elif prune and prune_key in prune_reports:
            target, record = prune_reports[prune_key]
        elif row["rejection"] and not (prefix or universal_region or prune):
            record = {
                "version": 1,
                "status": "unsupported",
                "diagnostic": row["rejection"],
            }
            audit.write(target, record)
        else:
            command = audit_command(solar, row, target, timeout)
            if prune:
                command.append("--prune")
                if debug_reverts:
                    command.append("--debug-reverts")
            elif region := row["region"]:
                command += [
                    "--prefix" if prefix else f"--{region['kind']}",
                    region["name"],
                ]
                if (
                    valid_heap
                    and row["layer"] == "mir"
                    and region["kind"] == "function"
                ):
                    command.append("--valid-heap")
                if region["stack_height"] is not None:
                    command += ["--stack-height", str(region["stack_height"])]
            exact_call = final_call_case(case, row)
            if exact_call:
                bundle = folder / f"check-{index:03}-call"
                command = [
                    str(TV / "solar-tv"),
                    "call-budget",
                    "--solar",
                    solar,
                    "--replay",
                    native.default(solar),
                    "--output",
                    bundle,
                    "--timeout",
                    str(timeout),
                    "--mir-pair",
                    *row["paths"],
                ]
            try:
                process = run(command, ROOT, timeout * 8)
                (folder / f"check-{index:03}.log").write_text(
                    process.stdout + process.stderr
                )
                if exact_call:
                    record = call_budget_record(process, bundle, baseline)
                    audit.write(target, record)
                record = json.loads(target.read_text())
                if not exact_call or record["status"] != "error":
                    checked_status(process, record)
            except subprocess.TimeoutExpired as error:
                (folder / f"check-{index:03}.log").write_text(str(error))
                record = {
                    "version": 1,
                    "status": "timeout",
                    "diagnostic": "checker wall-time budget",
                }
                audit.write(target, record)
        if (
            row["layer"] == "evmir"
            and row["pass"]
            in {
                "cfg-simplify",
                "terminal-dedup",
                "inline-returns",
                "peephole-early",
            }
            and region
            and record["status"] in {"unsupported", "timeout", "inconclusive"}
        ):
            candidate = cached_entry(
                entry_reports, solar, row, folder / f"entry-{index:03}.json", timeout
            )
            if covers_region(candidate[1], region):
                target, record = candidate
        if (
            row["layer"] == "evmir"
            and row["pass"] in {"block-layout", "loop-layout", "compact-pushes"}
            and region
            and record["status"] == "unsupported"
        ):
            scoped = folder / f"entry-stack-{index:03}.json"
            candidate = check_entry(
                solar, row, scoped, timeout, "--region", region["name"], "--entry-stack"
            )
            if candidate["status"] in {"verified", "counterexample"}:
                target, record = scoped, candidate
        if (
            row["layer"] == "evmir"
            and row["pass"] == "block-cse"
            and region
            and region["kind"] in {"region", "window"}
            and record["status"] == "unsupported"
        ):
            scoped = folder / f"entry-stack-{index:03}.json"
            candidate = check_entry(
                solar,
                row,
                scoped,
                timeout,
                "--region",
                region["name"],
                "--entry-stack",
                "--interaction-trace",
            )
            if candidate["status"] in {"verified", "counterexample"}:
                target, record = scoped, candidate
        if (
            row["layer"] == "evmir"
            and row["pass"] in {"reorder-pushes", "stack-normalize", "stack-reschedule"}
            and region
            and record["status"] in {"unsupported", "timeout", "inconclusive"}
        ):
            target = folder / f"schedule-{index:03}.json"
            flags = [f"--stack-schedule={region['name']}"]
            if region["stack_height"] is not None:
                flags += ["--stack-height", str(region["stack_height"])]
            record = check_entry(solar, row, target, timeout, *flags)
        if prune:
            # The module checker receives no region selector. All captures
            # of this exact pair and mode share its whole-module result.
            prune_reports[prune_key] = (target, record)
        if outline and covers_outline(record, region):
            outline_reports[outline_key] = (target, record)
        default_status = record["status"]
        if (
            funded_calls
            and row["layer"] == "evmir"
            and region
            and region["kind"] in {"window", "region"}
            and default_status == "unsupported"
            and row["rejection"]
            not in {
                "incoming EVM stack height is unknown",
                "incoming EVM stack height changed",
            }
        ):
            scoped = folder / f"funded-call-{index:03}.json"
            candidate = check_entry(
                solar, row, scoped, timeout, "--funded-call", region["name"]
            )
            if candidate["status"] == "verified":
                target, record = scoped, candidate
        results.append(
            {
                "id": row["id"],
                "layer": row["layer"],
                "pass": row["pass"],
                "target": row["target"],
                "status": record["status"],
                **({"default_status": default_status} if funded_calls else {}),
                "capture_rejection": row["rejection"],
                "proof_mode": record.get("region", {}).get("proof", "original"),
                "seconds": time.monotonic() - start,
                "report": str(target.relative_to(folder.parent)),
            }
        )
    for row, result in zip(chosen, results, strict=True):
        if (
            row["pass"] != "lower-abi"
            or row["region"] is not None
            or row["rejection"]
            != "functions were added; interprocedural edits are not modeled"
        ):
            continue
        entries = [
            folder.parent / check["report"]
            for candidate, check in zip(chosen, results, strict=True)
            if candidate["paths"] == row["paths"]
            and candidate["target"] == row["target"]
            and candidate["region"]
            and check["status"] == "verified"
        ]
        replay = native.default(solar)
        start = time.monotonic()
        try:
            record = abi_group.compose(
                row["paths"], entries, replay, row["target"], timeout
            )
        except Unsupported:
            continue
        audit.write(folder.parent / result["report"], record)
        result.update(
            status=record["status"],
            proof_mode=record["region"]["proof"],
            seconds=result["seconds"] + time.monotonic() - start,
        )
        if funded_calls:
            result["default_status"] = record["status"]
    return {
        "case": case["name"],
        ("archive_sha256" if "archive" in case else "source_sha256"): case["sha256"],
        "input_sha256": digest(stable(source)),
        "output_sha256": baseline,
        **(
            {"runtime_sha256": expected_runtime_sha256}
            if expected_runtime_sha256 is not None
            else {}
        ),
        "output_identical": True,
        "baseline_seconds": baseline_seconds,
        "capture_seconds": capture_seconds,
        "captured": len(rows),
        "eligible": len(eligible),
        "selected": len(chosen),
        "unselected": len(rows) - len(chosen),
        "checks": results,
        "pass_coverage": pass_coverage(rows, results),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--solar", type=Path, default=ROOT / "target/debug/solar")
    parser.add_argument("--manifest", type=Path, default=TV / "evaluation.json")
    parser.add_argument("--output", type=Path, required=True)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument(
        "--limit",
        type=int,
        default=24,
        help="checks per contract, including unsupported regions",
    )
    selection.add_argument(
        "--all",
        dest="limit",
        action="store_const",
        const=None,
        help="check every captured region for each selected contract",
    )
    selection.add_argument(
        "--capture-ids",
        type=Path,
        help="check just the capture IDs in a JSON array from a previous evaluation",
    )
    parser.add_argument(
        "--require-verified",
        action="store_true",
        help="with --all, fail if any eligible region remains unverified",
    )
    parser.add_argument("--seed", default="0")
    parser.add_argument(
        "--timeout", type=int, default=15, help="seconds per prover invocation"
    )
    parser.add_argument("--case", action="append", default=[])
    parser.add_argument(
        "--valid-heap",
        action="store_true",
        help="also admit initialized-heap MIR function certificates",
    )
    parser.add_argument(
        "--funded-calls",
        action="store_true",
        help="retain the default-status fields for compatibility with older reports",
    )
    parser.add_argument(
        "--pass",
        dest="passes",
        action="append",
        default=[],
        help="select a pass (repeatable)",
    )
    args = parser.parse_args()
    capture_ids = set()
    if args.capture_ids is not None:
        try:
            supplied = json.loads(args.capture_ids.read_text())
        except (OSError, ValueError) as error:
            parser.error(str(error))
        if (
            not isinstance(supplied, list)
            or not supplied
            or any(
                not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{64}", value)
                for value in supplied
            )
        ):
            parser.error("capture IDs must be a nonempty JSON array of SHA-256 strings")
        capture_ids.update(supplied)
        args.limit = None
    if os.environ.get("SOLAR_TV_GAS"):
        parser.error("unset SOLAR_TV_GAS for the pinned sufficient-gas evaluation")
    if (
        args.limit is not None and not 1 <= args.limit <= 128
    ) or not 1 <= args.timeout <= 120:
        parser.error("limit must be 1..128 and timeout 1..120")
    if args.require_verified and args.limit is not None:
        parser.error("--require-verified needs --all or --capture-ids")
    if args.output.exists():
        parser.error("output must be a fresh directory")
    args.output = args.output.resolve()
    manifest_bytes = args.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest.get("version") != 1:
        parser.error("unsupported evaluation manifest")
    cases = [
        case for case in manifest["cases"] if not args.case or case["name"] in args.case
    ]
    if not cases or set(args.case) - {case["name"] for case in cases}:
        parser.error("unknown or empty case selection")
    if len({case["name"] for case in cases}) != len(cases) or any(
        not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}", case["name"])
        for case in cases
    ):
        parser.error("case names must be unique path-safe identifiers")
    solar = str(args.solar.resolve())
    configured = native.default(solar)
    replay = Path(shutil.which(configured) or configured).resolve()
    os.environ["SOLAR_TV_REPLAY"] = str(replay)
    args.output.mkdir(parents=True)
    report = {
        "version": 1,
        "compiler_sha256": digest(Path(solar).read_bytes()),
        "replay_sha256": digest(replay.read_bytes()),
        "compiler_version": subprocess.check_output(
            [solar, "--version"], text=True
        ).strip(),
        "semantics": audit.semantics(),
        "manifest_sha256": digest(manifest_bytes),
        "seed": args.seed,
        "limit": args.limit,
        "timeout": args.timeout,
        "valid_heap": args.valid_heap,
        "funded_calls": args.funded_calls,
        "selected_passes": sorted(set(args.passes)),
        **({"selected_capture_ids": sorted(capture_ids)} if capture_ids else {}),
        "cases": [],
        "expected_cases": len(cases),
        "sampling": (
            "explicit capture IDs"
            if capture_ids
            else "all eligible captured regions, including rejected and unsupported regions"
            if args.limit is None
            else "round-robin across layers and passes, stable hash order within groups; includes rejected and unsupported regions"
        ),
        "errors": [],
    }
    for case in cases:
        try:
            report["cases"].append(
                evaluate_case(
                    case,
                    solar,
                    args.output / case["name"],
                    args.limit,
                    args.seed,
                    args.timeout,
                    passes=args.passes,
                    capture_ids=capture_ids,
                    valid_heap=args.valid_heap,
                    funded_calls=args.funded_calls,
                )
            )
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            report["errors"].append({"case": case["name"], "error": str(error)})
        audit.write(args.output / "results.json", report)
    missing = set(args.passes) - {
        row["pass"] for case in report["cases"] for row in case["pass_coverage"]
    }
    if missing:
        report["errors"].append(
            {"error": "no captures for passes: " + ", ".join(sorted(missing))}
        )
    missing_ids = capture_ids - {
        check["id"] for case in report["cases"] for check in case["checks"]
    }
    if missing_ids:
        report["errors"].append({"missing_capture_ids": sorted(missing_ids)})
    counts = {status: 0 for status in audit.STATUSES}
    default_counts = dict(counts)
    for case in report["cases"]:
        for check in case["checks"]:
            counts[check["status"]] += 1
            if args.funded_calls:
                default_counts[check["default_status"]] += 1
    report["totals"] = counts
    if args.funded_calls:
        report["default_totals"] = default_counts
    report["semantics_unchanged"] = report["semantics"] == audit.semantics()
    audit.write(args.output / "results.json", report)
    print(
        json.dumps(
            {
                "cases": len(report["cases"]),
                "totals": counts,
                **({"default_totals": default_counts} if args.funded_calls else {}),
                "errors": report["errors"],
            },
            indent=2,
        )
    )
    return int(
        bool(
            report["errors"]
            or counts["counterexample"]
            or counts["error"]
            or not report["semantics_unchanged"]
            or (
                args.require_verified
                and any(
                    case["eligible"]
                    != sum(c["status"] == "verified" for c in case["checks"])
                    for case in report["cases"]
                )
            )
        )
    )


if __name__ == "__main__":
    raise SystemExit(main())
