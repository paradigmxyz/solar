"""Compare saved compiler builds with pinned runtime replay, then audit pass captures."""

import argparse
import json
import os
import shlex
import subprocess
import sys
from pathlib import Path

from validator import evaluate, heap_entry, native, world
from validator.common import Unsupported

ROOT = evaluate.ROOT
sys.path.insert(0, str(ROOT / "fuzz/fandango"))

from compiler_diff import cli, corpus
from evm_runtime import cast_calldata
from run_source_runtime import _cases

FORK = "cancun"
VERSION = "0.8.36"
GAS = 2_000_000
BUDGET = 8
MODES = {"gas": (True, 200), "none": (False, 200), "size": (True, 1)}


def save(path, value):
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_bytes(evaluate.stable(value) + b"\n")
    os.replace(temporary, path)


def load(path):
    return json.loads(path.read_text())


def mode_request(request, mode):
    enabled, runs = MODES[mode]
    return {
        **request,
        "settings": {
            **request["settings"],
            "optimizer": {"enabled": enabled, "runs": runs},
        },
    }


def mismatched_modes(row):
    modes = {
        mode.removeprefix("solar-")
        for sequence in row.get("sequences", [])
        for step in sequence["history"]
        for mode in step.get("differences", [])
    }
    return modes


def erc20_case():
    manifest = load(evaluate.TV / "evaluation.json")
    return next(
        case for case in manifest["cases"] if case["name"] == "openzeppelin-erc20-mock"
    )


def sources(args):
    for path in sorted(args.solsmith.glob("*.sol")):
        content = path.read_bytes()
        case = {
            "name": f"solsmith-{path.stem}",
            "lane": "solsmith",
            "source": path.name,
            "contract": "FandangoRuntime",
            "sha256": evaluate.digest(content),
        }
        request = evaluate.inputs(case, source_bytes=content)
        yield case, request, path
    for path in sorted(args.fandango.glob("*.sol")):
        case = {
            **erc20_case(),
            "name": f"fandango-{path.stem}",
            "lane": "fandango",
        }
        request = evaluate.inputs(case)
        request["sources"][case["source"]] = {"content": path.read_bytes().decode()}
        yield case, request, path


def compile_campaign(args, inputs):
    attempts = {}
    compiler_diff = [
        "uv",
        "run",
        "--project",
        "tools/compiler-diff",
        "compiler-diff",
        "--version",
        VERSION,
    ]
    for mode in MODES:
        directory = args.output / mode
        db = corpus.connect(directory / VERSION)
        ids = {}
        for case, request, path in inputs:
            target = f"{case['source']}:{case['contract']}"
            ids[case["name"]] = cli.import_input(
                db,
                path,
                target,
                VERSION,
                request=mode_request(request, mode),
                quiet=True,
            )
        db.close()
        compilers = {"solar": args.solar}
        if mode == "gas":
            compilers["solc"] = args.solc
        command = [
            *compiler_diff,
            "--dir",
            str(directory),
            "run",
            "--continue-on-failure",
            "--timeout",
            "30",
        ]
        for name, compiler in compilers.items():
            flags = ["-j1"] if name == "solar" else []
            command += [
                "--compiler",
                name + "=" + shlex.join([str(compiler), "--standard-json", *flags]),
            ]
        # compiler-diff owns and reaps each compiler's independent 30-second
        # job. Keep its process alive to enforce that deadline.
        result = subprocess.run(
            command, cwd=ROOT, capture_output=True, text=True, check=False
        )
        (directory / "compile.log").write_text(result.stdout + result.stderr)
        save(directory / "command.json", command)
        db = corpus.connect(directory / VERSION)
        for name, identifier in ids.items():
            for compiler in compilers:
                row = db.execute(
                    "SELECT status, directory FROM attempts WHERE compilation_id = ? "
                    "AND compiler = ? ORDER BY started DESC LIMIT 1",
                    [identifier, compiler],
                ).fetchone()
                if row is None:
                    raise RuntimeError(
                        f"compiler job missing for {name}, {compiler}, {mode}. "
                        f"See {directory / 'compile.log'}"
                    )
                label = f"solar-{mode}" if compiler == "solar" else "solc"
                attempts.setdefault(name, {})[label] = (row[0], Path(row[1]))
        db.close()
        print(f"{mode}: compiled {len(ids)} inputs", flush=True)
    return attempts


def sequences(cast):
    def encode(signature, *args):
        return cast_calldata(cast, signature, list(args))

    harness = [
        [
            encode("setup(uint256)", case["seed"]),
            encode("run(uint256,uint256,bytes)", case["a"], case["b"], case["data"]),
            encode("observe(uint256)", case["key"]),
        ]
        for case in _cases(8)
    ]
    owner, other = ("0x" + f"{address:040x}" for address in (131072, 196608))
    token = [
        [
            encode("mint(address,uint256)", owner, str(amount)),
            encode("transfer(address,uint256)", other, str(amount // 2)),
            encode("burn(address,uint256)", other, str(amount // 2)),
            encode("balanceOf(address)", owner),
            encode("balanceOf(address)", other),
            encode("totalSupply()"),
        ]
        for amount in (0, 1, 7, 512, 1023)
    ]
    return harness, token


def observable(row):
    # Compare completion, bytes, accounts and logs. Gas and refunds may vary.
    return [*row[:2], *row[4:]]


def observe_step(args, fixture_file, images):
    fixture = world.read(fixture_file, str(args.solar), "exact")
    observations = {
        mode: heap_entry.observe(image, fixture, FORK, args.replay, 30)
        for mode, image in images.items()
    }
    reference = observable(observations["solc"])
    return {
        "fixture": fixture_file.name,
        "observations": observations,
        "differences": [
            mode for mode, row in observations.items() if observable(row) != reference
        ],
    }


def replay_sequence(args, directory, images, sequence, index):
    accounts = [{"address": 65536}, {"address": 131072, "balance": 10**12}]
    history = []
    for step, calldata in enumerate(sequence):
        fixture_file = directory / f"world-{index}-{step}.json"
        save(
            fixture_file,
            {"version": 1, "gas": GAS, "accounts": accounts, "calldata": calldata},
        )
        try:
            result = observe_step(args, fixture_file, images)
        except (Unsupported, subprocess.TimeoutExpired, OSError) as error:
            status = (
                "unsupported"
                if isinstance(error, Unsupported)
                else "timeout"
                if isinstance(error, subprocess.TimeoutExpired)
                else "error"
            )
            history.append({"status": status, "error": str(error)})
            return {"status": status, "step": step, "history": history}
        history.append(result)
        if result["differences"]:
            return {"status": "mismatch", "step": step, "history": history}
        reference = result["observations"]["solc"]
        accounts = [
            {
                "address": address,
                "nonce": nonce,
                "balance": balance,
                "code": "0x" + bytes(code).hex(),
                "storage": dict(slots),
            }
            for address, nonce, balance, code, slots in reference[4]
        ]
    return {"status": "equal", "history": history}


def compare_runtime(args, inputs, attempts):
    harness, token = sequences(args.cast)
    reports = []
    for case, request, _ in inputs:
        directory = args.output / "cases" / case["name"]
        directory.mkdir(parents=True)
        content = request["sources"][case["source"]]["content"].encode()
        (directory / "source.sol").write_bytes(content)
        modes = attempts[case["name"]]
        report = {
            "name": case["name"],
            "lane": case.get("lane"),
            "source_sha256": evaluate.digest(content),
            "input_sha256": evaluate.digest(evaluate.stable(request)),
            "attempts": {mode: str(folder) for mode, (_, folder) in modes.items()},
            "compile": {mode: status for mode, (status, _) in modes.items()},
        }
        if any(status != "success" for status, _ in modes.values()):
            report["status"] = "compile-error"
        else:
            images = {}
            for mode, (_, folder) in modes.items():
                output = load(folder / "stdout.txt")
                image = evaluate.deployed_runtime(output, case)
                (directory / f"{mode}.hex").write_text(image.hex() + "\n")
                images[mode] = image
            report["runtime_sha256"] = {
                mode: evaluate.digest(image) for mode, image in images.items()
            }
            report["sequences"] = [
                replay_sequence(args, directory, images, sequence, index)
                for index, sequence in enumerate(
                    token if "archive" in case else harness
                )
            ]
            statuses = {row["status"] for row in report["sequences"]}
            report["status"] = next(
                (
                    status
                    for status in ("mismatch", "error", "timeout", "unsupported")
                    if status in statuses
                ),
                "equal",
            )
        save(directory / "report.json", report)
        print(case["name"], report["status"], flush=True)
        reports.append(report)
    return reports


def triage_case(args, case, row, mode):
    label = f"solar-{mode}"
    folder = args.output / "tv" / row["name"] / mode
    try:
        request = load(Path(row["attempts"][label]) / "input.json")
        folder.parent.mkdir(parents=True, exist_ok=True)
        checks = evaluate.evaluate_case(
            case,
            str(args.solar),
            folder,
            BUDGET,
            7,
            8,
            source=request,
            expected_runtime_sha256=row["runtime_sha256"][label],
        )
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        status = "timeout" if isinstance(error, subprocess.TimeoutExpired) else "error"
        checks = {"status": status, "diagnostic": str(error)}
    return {"case": row["name"], "mode": mode, **checks}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in (
        "solsmith",
        "fandango",
        "solc",
        "solar",
        "replay",
        "output",
        "replay-step",
    ):
        parser.add_argument(
            f"--{flag}",
            type=lambda path: Path(path).resolve(),
            required=flag in {"solar", "replay"},
        )
    parser.add_argument("--cast", default="cast")
    parser.add_argument("--runtime-only", action="store_true")
    args = parser.parse_args()
    if args.replay_step is not None:
        images = {
            mode: bytes.fromhex((args.replay_step.parent / f"{mode}.hex").read_text())
            for mode in ("solc", *(f"solar-{mode}" for mode in MODES))
        }
        result = observe_step(args, args.replay_step, images)
        print(json.dumps(result, indent=2))
        return int(bool(result["differences"]))
    if not all((args.solsmith, args.fandango, args.solc, args.output)):
        parser.error("a campaign needs --solsmith, --fandango, --solc and --output")
    if not args.runtime_only and os.environ.get("SOLAR_TV_GAS"):
        parser.error("unset SOLAR_TV_GAS for the pinned sufficient-gas evaluation")
    inputs = list(sources(args))
    if {case["lane"] for case, _, _ in inputs} != {"solsmith", "fandango"}:
        parser.error("both source lanes need at least one Solidity program")
    args.output.mkdir(parents=True)
    binaries = args.output / "tools"
    binaries.mkdir()
    fingerprints = {}
    for name in ("solar", "solc", "replay"):
        original = getattr(args, name)
        snapshot = binaries / f"{name}{'.exe' if os.name == 'nt' else ''}"
        fingerprints[name] = native.snapshot_executable(original, snapshot)
        setattr(args, name, snapshot)
    os.environ["LEAN_NUM_THREADS"] = "1"
    os.environ["SOLAR_TV_REPLAY"] = str(args.replay)
    runtime = compare_runtime(args, inputs, compile_campaign(args, inputs))
    report = {
        "fork": FORK,
        "gas_budget": GAS,
        "fingerprints": fingerprints,
        "runtime": runtime,
    }
    summary = args.output / "report.json"
    save(summary, report)
    failed = any(row["status"] != "equal" for row in runtime)
    if not args.runtime_only:
        by_name = {case["name"]: case for case, _, _ in inputs}
        selected = [row for row in runtime if row["status"] == "mismatch"]
        for lane in ("solsmith", "fandango"):
            passing = [
                row
                for row in runtime
                if row.get("lane") == lane and row["status"] == "equal"
            ]
            distinct = []
            seen = set()
            for row in sorted(passing, key=lambda item: item["source_sha256"]):
                if row["source_sha256"] in seen:
                    continue
                seen.add(row["source_sha256"])
                distinct.append(row)
            selected.extend(distinct[:2])
        report["solar_tv"] = []
        for row in selected:
            case = by_name[row["name"]]
            modes = mismatched_modes(row) if row["status"] == "mismatch" else {"gas"}
            for mode in sorted(modes):
                checks = triage_case(args, case, row, mode)
                report["solar_tv"].append(checks)
                save(summary, report)
                failed = (
                    failed
                    or checks.get("status") in {"timeout", "error"}
                    or any(
                        check["status"] in {"counterexample", "error"}
                        for check in checks.get("checks", [])
                    )
                )
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
