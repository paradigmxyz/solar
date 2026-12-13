"""Package the archived ERC20Mock layout regression for the NanoCodex pilot."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from validator import audit, evaluate, heap_entry, world
from validator.check import run as run_checker
from validator.common import Inconclusive, Unsupported

from tools import candidate_process

REVISION = "315627af25dc165f18d425baad6abddfc4281d06"
TOOLCHAIN = "1.100.0"
FORK = "cancun"
FIXTURE = (
    Path(__file__).resolve().parents[1]
    / "examples/evmir/mint-layout-regression/warm-mint.json"
)
PAIR = ("before.evmir", "after.evmir")
IMAGES = ("before.bin", "after.bin")
BOUNDARIES = {
    2916: ["out-of-gas", "out-of-gas"],
    2917: ["success", "out-of-gas"],
    2927: ["success", "out-of-gas"],
    2928: ["success", "success"],
}
BUNDLE_FILES = (
    *PAIR,
    *IMAGES,
    "world.json",
    "symbolic.json",
    "symbolic.log",
    "concrete.json",
    "concrete.log",
    "rust-replay.json",
)


def run(args, timeout, *, candidate=False):
    if candidate:
        result = candidate_process.run(args, timeout)
        return subprocess.CompletedProcess(
            args, result.returncode, result.stdout.decode(), result.stderr.decode()
        )
    return subprocess.run(
        args,
        text=True,
        capture_output=True,
        check=False,
        timeout=timeout,
    )


def output(args, timeout, *, candidate=False):
    process = run(args, timeout, candidate=candidate)
    if process.returncode:
        raise ValueError(process.stderr or process.stdout or f"failed: {args[0]}")
    return process.stdout.strip()


def fingerprint(path):
    with candidate_process.open_regular(path) as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def pinned_checkout(checkout, timeout):
    git = ["git", "-c", "core.fsmonitor=false", "-C", checkout]
    confined = "NANOCODEX_SANDBOX" in os.environ
    if output([*git, "rev-parse", "HEAD"], timeout, candidate=confined) != REVISION:
        raise ValueError(f"expected archived revision {REVISION}")
    if output([*git, "status", "--porcelain"], timeout, candidate=confined) or any(
        line[:1] == "S" or line[:1].islower()
        for line in output(
            [*git, "ls-files", "-v"], timeout, candidate=confined
        ).splitlines()
    ):
        raise ValueError("expected a clean archived checkout")
    if evaluate.TV != checkout / "solar-tv":
        raise ValueError("set PYTHONPATH to the archived checkout's solar-tv directory")


def tools(checkout, compiler, replay, timeout):
    launcher = checkout / "solar-tv/solar-tv"
    rust = output(["rustup", "run", TOOLCHAIN, "rustc", "--version"], timeout)
    version = output([compiler, "--version"], timeout)
    if f"Commit SHA: {REVISION}" not in version.splitlines():
        raise ValueError("expected a compiler built from the archived revision")
    return {
        "compiler": {
            "sha256": fingerprint(compiler),
            "version": version,
        },
        "checker": {**audit.semantics(), "launcher_sha256": fingerprint(launcher)},
        "replay": {"protocol": 1, "sha256": fingerprint(replay)},
        "rust": rust,
        "cargo_lock_sha256": fingerprint(checkout / "Cargo.lock"),
    }


def compile_input(compiler, inputs, directory, *, capture=False, timeout, candidate):
    if not candidate:
        return evaluate.compile_input(
            compiler, inputs, directory, capture=capture, timeout=timeout
        )[0]
    command = [compiler, "--standard-json", "-j1"]
    if capture:
        command.extend((f"-Zsolar-tv={directory}", "-Zsolar-tv-capture"))
    result = candidate_process.run(command, timeout, input=evaluate.stable(inputs))
    with (directory / ("capture.stderr" if capture else "baseline.stderr")).open(
        "xb"
    ) as log:
        log.write(result.stderr)
    if result.returncode:
        raise ValueError(f"candidate compiler exited with {result.returncode}")
    value = json.loads(result.stdout)
    contracts = value.get("contracts")
    if not contracts or any(
        error["severity"] == "error" for error in value.get("errors", [])
    ):
        raise ValueError("candidate compiler did not produce valid contract outputs")
    with (directory / ("capture.json" if capture else "baseline.json")).open(
        "xb"
    ) as receipt:
        receipt.write(result.stdout)
    return evaluate.digest(evaluate.stable(contracts))


def capture(directory, compiler, timeout, *, candidate=False):
    manifest = evaluate.TV / "evaluation.json"
    (case,) = [
        row
        for row in json.loads(manifest.read_text())["cases"]
        if row["name"] == "openzeppelin-erc20-mock"
    ]
    inputs = evaluate.inputs(case)
    with tempfile.TemporaryDirectory(dir=directory) as temporary:
        folder = Path(temporary)
        baseline = compile_input(
            compiler, inputs, folder, timeout=timeout, candidate=candidate
        )
        captured = compile_input(
            compiler, inputs, folder, capture=True, timeout=timeout, candidate=candidate
        )
        if baseline != captured:
            raise ValueError("capture changed the ABI or emitted bytes")
        if candidate:
            # A sandbox-writable directory supplies only ordinary capture files.
            captures = folder / "captures"
            if captures.is_symlink() or not captures.is_dir():
                raise ValueError("expected an ordinary capture directory")
            for path in captures.iterdir():
                if path.is_symlink() or not path.is_dir():
                    raise ValueError("expected ordinary capture directories")
                stream = path / "regions.jsonl"
                if not stream.exists() and not stream.is_symlink():
                    continue
                with candidate_process.open_regular(stream) as records:
                    layers = {json.loads(line)["layer"] for line in records}
                if not layers <= {"mir", "evmir"}:
                    raise ValueError("unexpected capture layer")
                for layer in layers:
                    for side in ("before", "after"):
                        with candidate_process.open_regular(path / f"{side}.{layer}"):
                            pass
        rows = [
            row
            for row in evaluate.captures(folder)
            if row["module"] == "ERC20Mock_runtime"
            and row["pass"] == "block-layout"
            and row["target"] == FORK
            and row["region"] == {"kind": "region", "name": "bb0", "stack_height": 0}
        ]
        if len(rows) != 1:
            raise ValueError(
                f"expected one ERC20Mock Cancun block-layout physical-entry capture, found {len(rows)}"
            )
        (row,) = rows
        for path, name in zip(row["paths"], PAIR, strict=True):
            shutil.copyfile(path, directory / name)
    return {
        "id": row["id"],
        "module": row["module"],
        "pass": row["pass"],
        "region": row["region"],
        "input_sha256": evaluate.digest(evaluate.stable(inputs)),
        "output_sha256": baseline,
        "manifest_sha256": fingerprint(manifest),
    }


def checker(
    checkout, directory, compiler, replay, timeout, mode, *, entry="mint", budget=None
):
    report = directory / f"{mode}.json"
    log = report.with_suffix(".log")
    command = [
        checkout / "solar-tv/solar-tv",
        "evmir",
        *(directory / name for name in PAIR),
        "--solar",
        compiler,
        "--replay",
        replay,
        "--evm-version",
        FORK,
        "--timeout",
        str(timeout),
        "--world",
        directory / "world.json",
        "--report",
        report,
        "--gas=refine",
        "--verbose",
    ]
    if mode == "symbolic":
        command.append(f"--{entry}-layout")
    try:
        # The symbolic entry proof checks a series of Lean modules.
        result = run_checker(
            command,
            checkout,
            min(25 * timeout, budget) if budget is not None else 25 * timeout,
        )
    except subprocess.TimeoutExpired as error:
        log.write_text(f"{mode} checker exceeded its wall-time budget\n")
        return {"status": "timeout", "diagnostic": str(error)}
    log.write_text(result.stdout + result.stderr)
    try:
        parsed = json.loads(report.read_text())
        evaluate.checked_status(result, parsed)
        if (
            parsed["semantics"] != audit.semantics()
            or parsed["target"] != FORK
            or parsed["gas_policy"] != "refine"
            or [item["capture_sha256"] for item in parsed["inputs"]]
            != [fingerprint(directory / name) for name in PAIR]
        ):
            raise ValueError(
                "checker report does not bind the pinned pair and semantics"
            )
        if parsed["status"] == "counterexample" and (
            parsed["world"]["fixture"]["gas"] != 2917
            or parsed["world"]["backend_images"]
            != [fingerprint(directory / name) for name in IMAGES]
        ):
            raise ValueError(
                "counterexample does not bind the expected runtime and gas"
            )
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        return {"status": "error", "diagnostic": str(error)}
    return parsed


def replay_images(directory, images, compiler, replay, timeout):
    fixture = world.read(directory / "world.json", str(compiler), "exact")
    observations = {
        gas: [
            heap_entry.observe(image, {**fixture, "gas": gas}, FORK, replay, timeout)
            for image in images
        ]
        for gas in BOUNDARIES
    }
    report = {
        "observations": {str(gas): values for gas, values in observations.items()},
        "halts": {
            str(gas): [value[0] for value in values]
            for gas, values in observations.items()
        },
    }
    audit.write(directory / "rust-replay.json", report)
    return report


def classify(symbolic, concrete, replay):
    for stage, report in (("concrete", concrete), ("symbolic", symbolic)):
        if report.get("status") in {"timeout", "error"}:
            return {"route": "triage", "stage": stage, "status": report["status"]}
    witness = concrete.get("witness") or {}
    observations = witness.get("observations")
    if (
        concrete["status"] == "counterexample"
        and concrete.get("evidence") == "kernel-and-rust-replay"
        and observations
        and observations == witness.get("native_observations")
        and observations == replay["observations"].get("2917")
        and [side[0] for side in observations] == BOUNDARIES[2917]
        and symbolic["status"] == "unsupported"
        and "ERC20SuccessBudget failed" in symbolic.get("diagnostic", "")
        and replay["halts"] == {str(gas): halts for gas, halts in BOUNDARIES.items()}
    ):
        return {"route": "repair", "status": "counterexample"}
    return {
        "route": "triage",
        "status": concrete["status"],
        "diagnostic": "expected Lean budget failure and matching replay were not established",
    }


def bundle_snapshot(directory):
    files = {"bundle.json": candidate_process.read_regular(directory / "bundle.json")}
    manifest = json.loads(files["bundle.json"])
    if (
        type(manifest.get("version")) is not int
        or manifest["version"] != 1
        or manifest.get("routing")
        != {
            "route": "repair",
            "status": "counterexample",
        }
    ):
        raise ValueError("expected a version 1 replay-confirmed repair bundle")
    files.update(
        {
            name: candidate_process.read_regular(directory / name)
            for name in BUNDLE_FILES
        }
    )
    if manifest.get("files") != {
        name: evaluate.digest(files[name]) for name in BUNDLE_FILES
    }:
        raise ValueError("saved bundle artifacts do not match their fingerprints")
    return manifest, files


def read_bundle(directory):
    return bundle_snapshot(directory)[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkout", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--from-bundle", type=Path)
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    checkout = args.checkout.resolve()
    directory = args.output.resolve()
    compiler, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    os.environ["LEAN_NUM_THREADS"] = "1"
    directory.mkdir(parents=True)
    manifest = {
        "version": 1,
        "kind": "mint-layout-regression",
        "source_revision": REVISION,
        "obligation": {
            "name": "erc20_layout_refines",
            "selector": "0x40c10f19",
            "target": FORK,
            "gas_policy": "refine",
            "counterexample_entry_gas": 2917,
        },
    }
    stage = "pins"
    try:
        prior = read_bundle(args.from_bundle) if args.from_bundle else None
        pinned_checkout(checkout, args.timeout)
        manifest["tools"] = tools(checkout, compiler, replay, args.timeout)
        stage = "capture"
        manifest["capture"] = capture(directory, compiler, args.timeout)
        shutil.copyfile(FIXTURE, directory / "world.json")
        images = [
            world.runtime(
                (directory / path).read_text(), "evmir", compiler, FORK, args.timeout
            )
            for path in PAIR
        ]
        for name, image in zip(IMAGES, images, strict=True):
            (directory / name).write_bytes(image)
        if prior:
            for key in ("kind", "source_revision", "obligation", "tools", "capture"):
                if manifest[key] != prior[key]:
                    raise ValueError(f"saved bundle differs in {key}")
            for name in (*PAIR, *IMAGES, "world.json"):
                if fingerprint(directory / name) != prior["files"][name]:
                    raise ValueError(f"recapture differs in {name}")
        stage = "checks"
        symbolic = checker(
            checkout, directory, compiler, replay, args.timeout, "symbolic"
        )
        concrete = checker(
            checkout, directory, compiler, replay, args.timeout, "concrete"
        )
        manifest["checks"] = {
            name: {key: result.get(key) for key in ("status", "diagnostic", "evidence")}
            for name, result in (("symbolic", symbolic), ("concrete", concrete))
        }
        stage = "replay"
        native = replay_images(directory, images, compiler, replay, args.timeout)
        manifest["routing"] = classify(symbolic, concrete, native)
        pinned_checkout(checkout, args.timeout)
        if prior and manifest["routing"]["route"] == "repair":
            expected = json.loads((args.from_bundle / "rust-replay.json").read_text())
            if native != expected:
                raise ValueError("Rust replay differs from the saved bundle")
    except subprocess.TimeoutExpired as error:
        manifest["routing"] = {
            "route": "triage",
            "stage": stage,
            "status": "timeout",
            "diagnostic": str(error),
        }
    except (Unsupported, Inconclusive) as error:
        manifest["routing"] = {
            "route": "triage",
            "stage": stage,
            "status": "inconclusive"
            if isinstance(error, Inconclusive)
            else "unsupported",
            "diagnostic": str(error),
        }
    except (OSError, ValueError, KeyError, TypeError) as error:
        manifest["routing"] = {
            "route": "triage",
            "stage": stage,
            "status": "error",
            "diagnostic": str(error),
        }
    manifest["files"] = {
        name: fingerprint(directory / name)
        for name in BUNDLE_FILES
        if (directory / name).is_file()
    }
    audit.write(directory / "bundle.json", manifest)
    print(json.dumps(manifest["routing"], indent=2))
    return int(manifest["routing"]["route"] != "repair")


if __name__ == "__main__":
    raise SystemExit(main())
