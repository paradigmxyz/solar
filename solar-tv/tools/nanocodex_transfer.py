"""Run two domains through the NanoCodex proposal and evidence interface."""

import argparse
import json
import os
import secrets
import shutil
import subprocess
import time
from pathlib import Path

from validator import audit, evaluate, native, world
from validator.check import run
from validator.common import Inconclusive, Program, Unsupported

from tools import candidate_process
from tools import mint_failure_bundle as mint
from tools import nanocodex_proposal as proposal
from tools import nanocodex_verify as verifier

EXAMPLES = proposal.ROOT / "solar-tv/examples/nanocodex-transfer"
REVISION = "958994d70e2986a424679b677a8fb09f4bb11efb"
PASS = "lower-mapping-slots"
SOURCES = {
    "compiler": "crates/codegen/src/mir/transform/lower_mapping_slots.rs",
    "search": "lower_bound.rs",
}
COMPILER_FILES = (
    "zero-stride.mir",
    "symbolic-stride.mir",
    "nonzero-stride.mir",
    "broken.mir",
    "world.json",
    "initial.json",
)
FAILURES = (
    OSError,
    ValueError,
    KeyError,
    TypeError,
    subprocess.SubprocessError,
    Inconclusive,
    Unsupported,
)


def fingerprints(directory, names):
    return {
        name: proposal.digest(candidate_process.read_regular(directory / name))
        for name in names
    }


def checker_pins(args):
    return {
        "semantics": audit.semantics(),
        "launcher_sha256": mint.fingerprint(evaluate.TV / "solar-tv"),
        "compiler_sha256": mint.fingerprint(args.checker_compiler),
        "replay_sha256": mint.fingerprint(args.replay),
    }


def lower(directory, compiler, fixture, stem, timeout, *, candidate=False):
    after = directory / f"{stem}.mir"
    output = mint.output(
        [
            compiler,
            fixture,
            "-Ogas",
            f"-Zmir-pipeline={PASS}",
            "-Zvalidate-ir=true",
            f"--evm-version={mint.FORK}",
        ],
        timeout,
        candidate=candidate,
    )
    module = output.find("@module")
    if module < 0:
        raise ValueError("lowering did not print a MIR module")
    after.write_text(output[module:] + "\n")
    return after


def check_mir(args, directory, world_path, before, after, stem):
    report = directory / f"{stem}.json"
    result = run(
        [
            evaluate.TV / "solar-tv",
            "mir",
            before,
            after,
            "--solar",
            args.checker_compiler,
            "--replay",
            args.replay,
            "--function=f",
            "--world",
            world_path,
            f"--evm-version={mint.FORK}",
            "--report",
            report,
            "--timeout",
            str(args.timeout),
            "--verbose",
        ],
        evaluate.TV,
        args.timeout * 2,
    )
    (directory / f"{stem}.log").write_text(result.stdout + result.stderr)
    record = verifier.read(report)
    evaluate.checked_status(result, record)
    if (
        record["semantics"] != audit.semantics()
        or record["gas_policy"] != "semantic-effects"
        or record["target"] != mint.FORK
        or record["region"]["name"] != "f"
        or not record["world"]["fixture"]["direct_mir"]
        or [item["capture_sha256"] for item in record["inputs"]]
        != [mint.fingerprint(before), mint.fingerprint(after)]
    ):
        raise ValueError("Lean report does not bind the requested direct MIR check")
    return record


def search_binary(directory, checkout, timeout):
    build = directory / "build"
    build.mkdir()
    binaries = []
    for role, source in (
        ("supervisor", EXAMPLES / "search_harness.rs"),
        ("worker", checkout / "search_worker.rs"),
    ):
        binary = build / role
        status = proposal.run_logged(
            [
                "rustup",
                "run",
                mint.TOOLCHAIN,
                "rustc",
                "--edition=2024",
                "-F",
                "unsafe-code",
                "-O",
                source,
                "-o",
                binary,
            ],
            checkout,
            directory / f"build-{role}.log",
            timeout,
        )
        if status:
            raise ValueError(f"standalone {role} build exited with {status}")
        binaries.append(candidate_process.snapshot_executable(binary, directory / role))
    return tuple(binaries)


def search_check(directory, binaries, mode, timeout, *, seed=None, repeat=False):
    supervisor, worker = binaries
    args = [supervisor, mode, str(seed or 0), *candidate_process.prefix(), worker]
    suffix = "-repeat" if repeat else ""
    with (directory / f"{mode}{suffix}.log").open("xb") as log:
        # The host runs only the pinned supervisor. It launches the worker
        # through the sandbox and owns the probe counts and the verdict.
        result = candidate_process.run(args, timeout, confined=False)
        log.write(result.stdout + result.stderr)
    if result.returncode not in ({0, 1} if mode == "replay" else {0}):
        raise ValueError(f"standalone {mode} exited with {result.returncode}")
    return result.returncode, json.loads(result.stdout)


def prepare_compiler(args, case, checkout):
    proposal.clone_checkout(checkout, REVISION)
    version = mint.output([args.lowering_compiler, "--version"], args.timeout)
    if f"Commit SHA: {REVISION}" not in version.splitlines():
        raise ValueError(
            "expected the archived compiler immediately before the stride fix"
        )
    for name in ("zero-stride.mir", "symbolic-stride.mir", "nonzero-stride.mir"):
        shutil.copyfile(EXAMPLES / name, case / name)
    world_path = case / "world.json"
    audit.write(world_path, {"version": 1})
    before = case / "zero-stride.mir"
    after = lower(case, args.lowering_compiler, before, "broken", args.timeout)
    record = check_mir(args, case, world_path, before, after, "initial")
    witness = record["witness"]
    observations = witness.get("observations")
    if (
        record["status"] != "counterexample"
        or record["evidence"] != "kernel-and-rust-replay"
        or not observations
        or observations != witness.get("native_observations")
        or int(observations[1]["values"][0]) - int(observations[0]["values"][0]) != 7
    ):
        raise ValueError(
            "the archived pass did not reproduce the pinned stride mismatch"
        )
    return {
        "source_revision": REVISION,
        "pass": PASS,
        "check": "direct MIR semantic-effects refinement",
        "invariant": "Zero stride adds zero to the array data slot and preserves the scratch-memory write.",
        "tools": checker_pins(args),
        "archived_lowering_compiler": {
            "version": version,
            "sha256": mint.fingerprint(args.lowering_compiler),
        },
        "failure": {
            "status": "counterexample",
            "evidence": record["evidence"],
            "observations": [item["values"] for item in observations],
        },
        "files": fingerprints(case, COMPILER_FILES),
    }


def search_checkout(checkout):
    checkout.mkdir()
    for name in ("lower_bound.rs", "search_worker.rs"):
        shutil.copyfile(EXAMPLES / name, checkout / name)
    proposal.git(checkout, "init", "-q")
    proposal.git(checkout, "add", "--", "lower_bound.rs", "search_worker.rs")
    proposal.git(
        checkout,
        "-c",
        "user.name=NanoCodex fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        f"core.hooksPath={os.devnull}",
        "commit",
        "-qm",
        "Seed search fixture",
    )


def prepare_search(args, case, checkout):
    search_checkout(checkout)
    binaries = search_binary(case, checkout, args.timeout)
    code, observed = search_check(case, binaries, "replay", args.timeout)
    if code != 1 or observed != {
        "input": [1, 4],
        "needle": 4,
        "reference": 1,
        "candidate": 2,
        "invariant": False,
    }:
        raise ValueError("the seeded last-element omission did not reproduce")
    return {
        "check": "exhaustive bounded cases against a linear reference and partition invariant",
        "invariant": "On sorted bytes, return an index in [0,len]. Every byte before it is below the needle; every byte at or after it is at least the needle.",
        "metric": "input_probes",
        "harness_sha256": mint.fingerprint(EXAMPLES / "search_harness.rs"),
        "worker_sha256": mint.fingerprint(EXAMPLES / "search_worker.rs"),
        "failure": {
            "status": "counterexample",
            "evidence": "deterministic-rust",
            "observations": observed,
        },
        "files": fingerprints(case, ("replay.log",)),
    }


def prepare(args):
    args.output.mkdir(mode=0o700, parents=True)
    for name, setup in (("compiler", prepare_compiler), ("search", prepare_search)):
        case = args.output / name
        case.mkdir()
        checkout = case / "checkout"
        record = setup(args, case, checkout)
        audit.write(
            case / "case.json",
            {
                **record,
                "version": 1,
                "domain": name,
                "source_path": SOURCES[name],
                "source_sha256": mint.fingerprint(checkout / SOURCES[name]),
                "checkout_head": proposal.git(checkout, "rev-parse", "HEAD")
                .decode()
                .strip(),
            },
        )
        print(f"{name} replay-confirmed failure", flush=True)


def read_case(case, name):
    record = json.loads(candidate_process.read_regular(case / "case.json"))
    allowed = set(COMPILER_FILES) if name == "compiler" else {"replay.log"}
    required = allowed - {"nonzero-stride.mir"}
    if (
        record["version"] != 1
        or record["domain"] != name
        or record["source_path"] != SOURCES[name]
        or record["failure"]["status"] != "counterexample"
        or not required <= record["files"].keys() <= allowed
        or record["files"] != fingerprints(case, record["files"])
    ):
        raise ValueError(f"{name} case no longer matches its pins")
    return record


def saved_patch(previous, case, name, receipt, source, source_path):
    record = read_case(previous, name)
    old_path = previous / "receipt.json"
    old = json.loads(candidate_process.read_regular(old_path))
    if (
        old["status"] != "proposal"
        or old["case_sha256"] != mint.fingerprint(previous / "case.json")
        or old["model"] != receipt["model"]
        or old["prompt_sha256"] != receipt["prompt_sha256"]
        or old["prompt_sha256"] != mint.fingerprint(previous / "prompt.txt")
        or record["source_sha256"] != proposal.digest(source.encode())
    ):
        raise ValueError(
            "the saved response did not use the exact same prompt and source"
        )
    for artifact in ("response.txt", "nanocodex.log"):
        path = previous / artifact
        (case / artifact).write_bytes(candidate_process.read_regular(path))
    staged = proposal.stage_patch(case, source, source_path)
    if staged["patch_sha256"] != old["patch_sha256"]:
        raise ValueError("the saved response did not reproduce its recorded patch")
    return {
        **staged,
        "adapter_sha256": old["adapter_sha256"],
        "request_seconds": old["request_seconds"],
        "timeout_seconds": old["timeout_seconds"],
        "reused_from_receipt_sha256": mint.fingerprint(old_path),
    }


def propose(args):
    adapter = (
        candidate_process.snapshot_executable(
            args.adapter, args.output / "solar-tv-propose"
        )
        if args.adapter
        else None
    )
    adapter_hash = mint.fingerprint(adapter) if adapter else None
    all_proposed = True
    for name, source_path in SOURCES.items():
        case = args.output / name
        record = read_case(case, name)
        checkout = case / "checkout"
        source = candidate_process.read_regular(checkout / source_path).decode()
        if (
            proposal.git(checkout, "status", "--porcelain")
            or proposal.digest(source.encode()) != record["source_sha256"]
        ):
            raise ValueError(f"{name} proposal requires a clean pinned source")
        if (case / "receipt.json").exists():
            raise ValueError(f"{name} already has an attempt receipt")
        instructions = (
            "Repair this archived compiler pass. Preserve nonzero strides and scratch effects."
            if name == "compiler"
            else "Repair this standalone Rust sorted-byte lower_bound. Use binary search to reduce Probe::at calls."
            " Probe has len() and at(index) methods. Avoid unsafe code and preserve the function signature."
        )
        evidence = record["failure"]["observations"]
        if name == "compiler":
            evidence = {
                "before": checked_case_bytes(case, record, "zero-stride.mir").decode(),
                "after": checked_case_bytes(case, record, "broken.mir").decode(),
                "returned_words_decimal": evidence,
            }
        prompt = (
            f"{instructions}\nInvariant: {record['invariant']}\n"
            "Return a JSON object with an explanation and an edits array. Each edit has an old string "
            "that matches exactly once and a new string. Only the following source file can be edited.\n"
            f"Counterexample: {json.dumps(evidence)}\n\nSource:\n{source}"
        )
        (case / "prompt.txt").write_text(prompt)
        receipt = {
            "version": 1,
            "status": "inconclusive",
            "case_sha256": mint.fingerprint(case / "case.json"),
            "adapter_sha256": adapter_hash,
            "prompt_sha256": proposal.digest(prompt.encode()),
            "model": args.model,
            "attempts": 1,
            "timeout_seconds": args.timeout,
        }
        try:
            if args.responses_from:
                receipt.update(
                    saved_patch(
                        args.responses_from / name,
                        case,
                        name,
                        receipt,
                        source,
                        source_path,
                    )
                )
                receipt["attempts"] = 0
            else:
                receipt.update(
                    proposal.request_patch(
                        adapter,
                        args.model,
                        args.auth_file,
                        case,
                        source,
                        args.timeout,
                        source_path=source_path,
                    )
                )
        except FAILURES as error:
            receipt["diagnostic"] = str(error)
        audit.write(case / "receipt.json", receipt)
        print(f"{name} {receipt['status']}", flush=True)
        all_proposed &= receipt["status"] == "proposal"
    return 0 if all_proposed else 1


def checked_case_bytes(case, record, name):
    data = candidate_process.read_regular(case / name)
    if proposal.digest(data) != record["files"][name]:
        raise ValueError(f"{name} differs from its case receipt")
    return data


def verify_compiler(args, case, checkout, output, record):
    if record["tools"] != checker_pins(args) or record["source_revision"] != REVISION:
        raise ValueError("the pinned MIR checker or Rust replay changed")
    compiler = verifier.build_compiler(
        checkout, output / "build", output / "build.log", lambda: args.budget
    )
    compiler = candidate_process.snapshot_executable(
        compiler, output / "candidate-solar"
    )
    if set(record["files"]) != set(COMPILER_FILES):
        raise ValueError("the compiler case must bind all three stride fixtures")
    world_path = case / "world.json"
    checks = {}
    for name, fixture in (
        ("concrete", "zero-stride.mir"),
        ("symbolic", "symbolic-stride.mir"),
        ("nonzero", "nonzero-stride.mir"),
    ):
        before = case / fixture
        after = lower(output, compiler, before, name, args.timeout, candidate=True)
        if "storage_array_element_slot" in after.read_text():
            raise ValueError(f"{name} lowering left the slot operation")
        proof = check_mir(args, output, world_path, before, after, f"{name}-proof")
        if proof["status"] != "verified" or proof["evidence"] != "kernel-proof":
            raise ValueError(
                f"{name} MIR proof was not verified: {proof.get('diagnostic')}"
            )
        checks[name] = {
            "status": "verified",
            "evidence": proof["evidence"],
            "assumptions": proof["assumptions"],
            "report_sha256": mint.fingerprint(output / f"{name}-proof.json"),
        }
    fixture = world.read(world_path, str(args.checker_compiler), None, kind="mir")
    replays = {}
    zero = int(record["failure"]["observations"][0][0])
    for name, source, expected in (
        ("observations", "zero-stride.mir", zero),
        ("nonzero_observations", "nonzero-stride.mir", (zero + 7 * 3) % 2**256),
    ):
        candidate = "concrete.mir" if name == "observations" else "nonzero.mir"
        pair = [
            Program(
                ("world-entry", "mir"),
                [],
                "",
                "",
                world=fixture,
                canonical_ir=file.read_text(),
                selector="f",
                evm_version=mint.FORK,
            )
            for file in (case / source, output / candidate)
        ]
        replay = native.replay(*pair, [], executable=args.replay, timeout=args.timeout)
        observations = list(map(json.loads, replay["observations"]))
        if observations[0] != observations[1] or observations[1]["values"] != [
            str(expected)
        ]:
            raise ValueError(f"independent Rust MIR replay differs for {source}")
        replays[name] = observations
    if record["tools"] != checker_pins(args):
        raise ValueError(
            "the pinned MIR checker or Rust replay changed during verification"
        )
    replay = {"status": "matched", **replays}
    audit.write(output / "replay.json", replay)
    return {
        "checker": {"status": "verified", "evidence": "kernel-proof", "checks": checks},
        "replay": replay,
        "compiler_sha256": mint.fingerprint(compiler),
    }


def verify_search(args, case, checkout, output, record):
    if record["harness_sha256"] != mint.fingerprint(
        EXAMPLES / "search_harness.rs"
    ) or record["worker_sha256"] != mint.fingerprint(EXAMPLES / "search_worker.rs"):
        raise ValueError("the standalone checker changed")
    binaries = search_binary(output, checkout, args.timeout)
    code, replay = search_check(output, binaries, "replay", args.timeout)
    if (
        code
        or not replay["invariant"]
        or replay["candidate"] != record["failure"]["observations"]["reference"]
    ):
        raise ValueError(
            "the original search witness still disagrees with the reference"
        )
    _, checked = search_check(output, binaries, "check", args.timeout)
    if (
        not checked["reference_equal"]
        or not checked["partition_valid"]
        or checked["cases"] != 236544
    ):
        raise ValueError("the bounded search checker did not pass all 236544 cases")
    seed = secrets.randbits(64)
    _, measured = search_check(output, binaries, "measure", args.timeout, seed=seed)
    _, repeated = search_check(
        output, binaries, "measure", args.timeout, seed=seed, repeat=True
    )
    if measured != repeated:
        raise ValueError("the input probe count changed on repeat")
    return {
        "checker": {"status": "verified", "evidence": "bounded-rust", **checked},
        "replay": {"status": "matched", "observations": replay},
        "benchmark": {
            "metric": record["metric"],
            "baseline": measured["linear_reference_probes"],
            "candidate": measured["candidate_probes"],
            "observations": measured,
        },
        "supervisor_sha256": mint.fingerprint(binaries[0]),
        "binary_sha256": mint.fingerprint(binaries[1]),
    }


def verify(args):
    results = {}
    for name, check in (("compiler", verify_compiler), ("search", verify_search)):
        case = args.output / name
        output = case / "verification"
        output.mkdir()
        started = time.monotonic()
        result = {"status": "rejected"}
        try:
            record = read_case(case, name)
            receipt = json.loads(candidate_process.read_regular(case / "receipt.json"))
            checkout = output / "source"
            source_path = SOURCES[name]
            patch = candidate_process.read_regular(case / "proposal.patch")
            if (
                receipt["status"] != "proposal"
                or receipt["case_sha256"] != mint.fingerprint(case / "case.json")
                or receipt["patch_sha256"] != proposal.digest(patch)
            ):
                raise ValueError(
                    "isolated checkout does not contain exactly the proposed source patch"
                )
            if name == "compiler":
                proposal.clone_checkout(checkout, REVISION)
            else:
                search_checkout(checkout)
            if mint.fingerprint(checkout / source_path) != record["source_sha256"]:
                raise ValueError("fresh source does not match the recorded base")
            proposal.apply_checked_patch(checkout, source_path, patch)
            result.update(
                case_sha256=receipt["case_sha256"], patch_sha256=receipt["patch_sha256"]
            )
            result.update(check(args, case, checkout, output, record))
            result["status"] = "accepted"
        except FAILURES as error:
            result["diagnostic"] = str(error)
        result["elapsed_seconds"] = round(time.monotonic() - started, 2)
        audit.write(output / "verdict.json", result)
        results[name] = result
        print(f"{name} {result['status']}", flush=True)
    audit.write(args.output / "results.json", {"version": 1, "cases": results})
    return 0 if all(row["status"] == "accepted" for row in results.values()) else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    stages = {
        name: commands.add_parser(name) for name in ("prepare", "propose", "verify")
    }
    for name, stage in stages.items():
        stage.add_argument(
            "--output", required=True, type=lambda value: Path(value).resolve()
        )
        stage.add_argument(
            "--timeout", type=int, default=180 if name == "propose" else 90
        )
    for name in ("prepare", "verify"):
        for binary in ("checker-compiler", "replay"):
            stages[name].add_argument(
                f"--{binary}", type=lambda value: Path(value).resolve(), required=True
            )
    stages["prepare"].add_argument(
        "--lowering-compiler", type=lambda value: Path(value).resolve(), required=True
    )
    provider = stages["propose"].add_mutually_exclusive_group(required=True)
    provider.add_argument("--adapter", type=lambda value: Path(value).resolve())
    provider.add_argument("--responses-from", type=lambda value: Path(value).resolve())
    stages["propose"].add_argument(
        "--auth-file",
        type=lambda value: Path(value).resolve(),
        default=Path.home() / ".nanocode/auth.json",
    )
    stages["propose"].add_argument("--model", default="gpt-6.2-sol")
    stages["verify"].add_argument(
        "--budget", type=int, default=900, help="Compiler build wall-clock budget"
    )
    args = parser.parse_args()
    try:
        candidate_process.prefix()
    except ValueError as error:
        parser.error(str(error))
    if args.timeout <= 0 or getattr(args, "budget", 1) <= 0:
        parser.error("timeouts must be positive")
    if (proposal.ROOT / "target").resolve() not in args.output.parents:
        parser.error("--output must be under target/")
    os.environ["LEAN_NUM_THREADS"] = "1"
    return {"prepare": prepare, "propose": propose, "verify": verify}[args.command](
        args
    )


if __name__ == "__main__":
    raise SystemExit(main())
