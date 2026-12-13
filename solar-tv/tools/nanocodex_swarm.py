"""Compare independent NanoCodex proposals on the archived mint layout failure."""

import argparse
import os
import subprocess
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace

from validator import audit, caller_replay, evaluate
from validator.common import Inconclusive, Unsupported

from tools import candidate_process
from tools import mint_failure_bundle as mint
from tools import nanocodex_proposal as proposal
from tools import nanocodex_verify as verifier

ATTEMPTS = (2, 3)
ENTRIES = ("mint", "burn")
HELD_OUT = "morpho-blue"
METRIC = "deployed_runtime_bytes"
CONTROLS = {"still_broken", "weakened_proof", "weakened_input", "replay_mismatch"}
FAILURES = (
    OSError,
    ValueError,
    KeyError,
    TypeError,
    AttributeError,
    subprocess.SubprocessError,
)


def generate(folder, adapter, template, source, auth_file):
    started = time.monotonic()
    receipt = {**template, "status": "inconclusive", "attempt_limit": 1, "attempts": 1}
    try:
        receipt.update(
            proposal.request_patch(
                adapter,
                template["model"],
                auth_file,
                folder,
                source,
                template["timeout_seconds"],
            )
        )
    except FAILURES as error:
        receipt["diagnostic"] = str(error)
    receipt["elapsed_seconds"] = round(time.monotonic() - started, 2)
    audit.write(folder / "receipt.json", receipt)
    return receipt


def propose(args):
    run = args.output.resolve()
    bundle, baseline, adapter = (
        path.resolve() for path in (args.bundle, args.baseline, args.adapter)
    )
    manifest, files = mint.bundle_snapshot(bundle)
    single = verifier.read(baseline / "receipt.json")
    source = proposal.git(
        proposal.ROOT, "show", f"{mint.REVISION}:{proposal.LAYOUT}"
    ).decode()
    prompt = proposal.make_prompt(files, source)
    if (
        manifest["kind"] != "mint-layout-regression"
        or manifest["source_revision"] != mint.REVISION
        or single["status"] != "proposal"
        or single["base_revision"] != mint.REVISION
        or single["compiler_path"] != proposal.LAYOUT
        or single["bundle_sha256"] != proposal.digest(files["bundle.json"])
        or single["prompt_sha256"] != proposal.digest(prompt.encode())
    ):
        raise ValueError(
            "expected the same archived input, prompt and adapter as the single run"
        )

    run.mkdir(mode=0o700, parents=True)
    adapter = candidate_process.snapshot_executable(adapter, run / "solar-tv-propose")
    if single["adapter_sha256"] != mint.fingerprint(adapter):
        raise ValueError("the adapter snapshot differs from the single run")
    folders = []
    for number in range(1, args.attempts + 1):
        folder = run / f"proposal-{number}"
        folder.mkdir()
        checkout = folder / "checkout"
        proposal.clone_checkout(checkout, mint.REVISION)
        (folder / "prompt.txt").write_text(prompt)
        folders.append(folder)

    template = {
        key: single[key]
        for key in (
            "version",
            "base_revision",
            "model",
            "timeout_seconds",
            "compiler_path",
            "bundle_sha256",
            "nanocodex_revision",
            "prompt_sha256",
            "adapter_sha256",
            "adapter_lock_sha256",
        )
    }
    started = time.monotonic()
    with ThreadPoolExecutor(max_workers=args.attempts) as pool:
        jobs = [
            pool.submit(
                generate, folder, adapter, template, source, args.auth_file.resolve()
            )
            for folder in folders
        ]
        receipts = {
            folder.name: job.result() for folder, job in zip(folders, jobs, strict=True)
        }
    audit.write(
        run / "proposals.json",
        {
            "version": 1,
            "baseline_receipt_sha256": mint.fingerprint(baseline / "receipt.json"),
            "proposal_wall_seconds": round(time.monotonic() - started, 2),
            "proposals": receipts,
        },
    )
    print(run / "proposals.json")
    return 0 if any(row["status"] == "proposal" for row in receipts.values()) else 1


def held_out_input():
    manifest = evaluate.TV / "evaluation.json"
    (case,) = (
        row for row in verifier.read(manifest)["cases"] if row["name"] == HELD_OUT
    )
    return case, evaluate.inputs(case)


def benchmark(directory, compiler, case, inputs, remaining, *, candidate):
    started = time.monotonic()
    directory.mkdir()
    audit.write(directory / "input.json", inputs)
    outputs = []
    for attempt in ("first", "repeat"):
        run = directory / attempt
        run.mkdir()
        fingerprint = mint.compile_input(
            compiler, inputs, run, timeout=remaining(), candidate=candidate
        )
        artifact = verifier.read(run / "baseline.json")["contracts"][case["source"]][
            case["contract"]
        ]
        runtime = bytes.fromhex(artifact["evm"]["deployedBytecode"]["object"])
        if not runtime:
            raise ValueError("held-out compiler returned an empty runtime")
        (run / "runtime.bin").write_bytes(runtime)
        outputs.append(
            {
                METRIC: len(runtime),
                "runtime_sha256": proposal.digest(runtime),
                "output_sha256": fingerprint,
            }
        )
    first, repeat = outputs
    if first != repeat:
        raise ValueError("the held-out compilation differed on repeat")
    return {
        **first,
        "input_sha256": evaluate.digest(evaluate.stable(inputs)),
        "elapsed_seconds": round(time.monotonic() - started, 2),
    }


def held_out_observations(directory, runtime, receipts):
    observations = {}
    for name in receipts:
        rows = verifier.read(directory / f"{name}.json")
        observed = []
        for outcome, data, _, refund, accounts, logs in rows:
            compared = []
            for address, nonce, balance, code, storage in accounts:
                # The tested address starts with its own compiled runtime.
                if int(address) == caller_replay.MORPHO and bytes(code) == runtime:
                    code = "tested-runtime"
                compared.append([address, nonce, balance, code, storage])
            observed.append([outcome, data, refund, compared, logs])
        observations[name] = observed
    return observations


def held_out(
    directory,
    compiler,
    case,
    inputs,
    remaining,
    harness,
    replay,
    timeout,
    *,
    reference=None,
):
    """Measure size only after comparing the held-out runtime on the replay cases."""
    result = benchmark(
        directory, compiler, case, inputs, remaining, candidate=reference is not None
    )
    runtime = (directory / "first" / "runtime.bin").read_bytes()
    receipts = caller_replay.replay(
        runtime, directory / "abi", str(harness), str(replay), timeout
    )
    artifact = verifier.read(directory / "first/baseline.json")["contracts"][
        case["source"]
    ][case["contract"]]
    comparison = {
        "abi": artifact["abi"],
        "observations": held_out_observations(directory / "abi", runtime, receipts),
    }
    if reference is not None and comparison != reference:
        raise ValueError(
            "held-out ABI or runtime replay differs from the pinned baseline"
        )
    result["observations_sha256"] = evaluate.digest(evaluate.stable(comparison))
    return result, receipts, comparison


def baseline_proofs(args, bundle, archive, old, replay):
    baseline = args.baseline.resolve()
    prior, receipt, _, _ = verifier.check_pins(
        bundle, baseline, archive, old, replay, args.timeout
    )
    path = args.baseline_verdict.resolve()
    record = verifier.read(path)
    if (
        record.get("status") != "accepted"
        or record["bundle_sha256"] != receipt["bundle_sha256"]
        or record["proposal_sha256"] != receipt["patch_sha256"]
        or record["tools"] != prior["tools"]
        or record["obligation"] != prior["obligation"]
        or set(record["controls"]) != CONTROLS
        or any(row["status"] != "rejected" for row in record["controls"].values())
        or set(record["checks"]) != set(ENTRIES)
        or record["candidate_compiler"]["sha256"]
        != mint.fingerprint(args.baseline_compiler)
    ):
        raise ValueError(
            "expected the accepted M3 single-agent verdict and its compiler"
        )
    proofs = path.parent / record.get("proof_directory", ".")
    cache = {}
    for entry in ENTRIES:
        case = proofs / entry
        report = case / "symbolic.json"
        check = record["checks"][entry]
        if (
            check["report_sha256"] != mint.fingerprint(report)
            or check["fixture_sha256"] != mint.fingerprint(case / "world.json")
            or any(
                mint.fingerprint(case / name) != prior["files"][name]
                for name in ("before.evmir", "before.bin")
            )
            or check["replay"]
            != verifier.check_proof(verifier.read(report), case, entry)
        ):
            raise ValueError(f"baseline {entry} evidence differs from the M3 verdict")
        cache[verifier.proof_key(case, entry, prior["tools"])] = report
    return record, receipt, cache


def rank(rows):
    ordered = sorted(
        (
            (row["benchmark"][METRIC], name)
            for name, row in rows.items()
            if row["status"] == "accepted"
        ),
    )
    return [
        {
            "proposal": name,
            "rank": 1 + sum(other < cost for other, _ in ordered),
            METRIC: cost,
        }
        for cost, name in ordered
    ]


def check_candidate(args, folder, output, receipt, cache, case, inputs, reference):
    started = time.monotonic()
    output.mkdir()
    row = {
        "status": "no-proposal",
        "proposal_seconds": receipt["elapsed_seconds"],
        "patch_sha256": receipt.get("patch_sha256"),
    }

    def remaining():
        seconds = args.budget - (time.monotonic() - started)
        if seconds <= 0:
            raise TimeoutError("candidate wall-clock budget exhausted")
        return min(seconds, args.timeout) if row["stage"] == "benchmark" else seconds

    if receipt["status"] == "proposal":
        row.update(status="rejected", stage="pins", budget_seconds=args.budget)
        try:
            config = SimpleNamespace(
                bundle=args.bundle,
                archive=args.archive,
                bin_dir=args.bin_dir,
                timeout=args.timeout,
                build_dir=output / "build",
                proposal=folder,
            )
            compiler = verifier.verify_candidate(config, output, row, remaining, cache)
            row["stage"] = "benchmark"
            row["benchmark"], row["held_out"], _ = held_out(
                output / "held-out",
                compiler,
                case,
                inputs,
                remaining,
                args.bin_dir.resolve() / "solar",
                args.bin_dir.resolve() / "solar-tv-replay",
                args.timeout,
                reference=reference,
            )
            remaining()
            row.update(status="accepted", stage="complete")
        except (*FAILURES, Inconclusive, Unsupported) as error:
            row["diagnostic"] = str(error)
    else:
        row["diagnostic"] = receipt.get("diagnostic")
    row["verification_seconds"] = round(time.monotonic() - started, 2)
    audit.write(output / "verdict.json", row)
    return row


def compare(args):
    run = args.output.resolve()
    bundle, archive = args.bundle.resolve(), args.archive.resolve()
    old, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    batch = verifier.read(run / "proposals.json")
    baseline, single, cache = baseline_proofs(args, bundle, archive, old, replay)
    if batch["baseline_receipt_sha256"] != mint.fingerprint(
        args.baseline / "receipt.json"
    ):
        raise ValueError("proposal batch used a different single-agent baseline")
    receipts = batch["proposals"]
    if len(receipts) not in ATTEMPTS or list(receipts) != [
        f"proposal-{index}" for index in range(1, len(receipts) + 1)
    ]:
        raise ValueError("expected two or three proposals")
    for name, report in receipts.items():
        if report != verifier.read(run / name / "receipt.json") or any(
            report[key] != single[key]
            for key in (
                "model",
                "bundle_sha256",
                "prompt_sha256",
                "adapter_sha256",
                "timeout_seconds",
            )
        ):
            raise ValueError(f"{name} differs from its receipt or the baseline setup")
    os.environ["LEAN_NUM_THREADS"] = "1"
    output = (args.report_dir or run / "comparison").resolve()
    output.mkdir()
    case, inputs = held_out_input()
    reference_measure, _, reference = held_out(
        output / "pinned-baseline",
        old,
        case,
        inputs,
        lambda: args.timeout,
        old,
        replay,
        args.timeout,
    )
    baseline_compiler = candidate_process.snapshot_executable(
        args.baseline_compiler, output / "single-agent-solar"
    )
    if mint.fingerprint(baseline_compiler) != baseline["candidate_compiler"]["sha256"]:
        raise ValueError("the baseline compiler snapshot differs from its verdict")
    measure, baseline_held_out, _ = held_out(
        output / "single-agent",
        baseline_compiler,
        case,
        inputs,
        lambda: args.timeout,
        old,
        replay,
        args.timeout,
        reference=reference,
    )
    rows = {}
    for name, receipt in receipts.items():
        print(f"Checking {name}", flush=True)
        rows[name] = check_candidate(
            args, run / name, output / name, receipt, cache, case, inputs, reference
        )
    shortlist = rank(rows)
    baseline_cost = measure[METRIC]
    for row in shortlist:
        row["bytes_vs_single"] = row[METRIC] - baseline_cost
    record = {
        "version": 1,
        "status": "complete" if shortlist else "no-accepted-proposals",
        "metric": METRIC,
        "held_out_case": case,
        "pinned_baseline": reference_measure,
        "proposal_batch_sha256": mint.fingerprint(run / "proposals.json"),
        "proposal_wall_seconds": batch["proposal_wall_seconds"],
        "single_agent": {
            "benchmark": measure,
            "held_out_abi": baseline_held_out,
            "proposal_elapsed_seconds_including_setup": single["elapsed_seconds"],
            "verification_seconds_including_controls": baseline["elapsed_seconds"],
            "verdict_sha256": mint.fingerprint(args.baseline_verdict),
            "patch_sha256": single["patch_sha256"],
        },
        "swarm_statuses": dict(Counter(row["status"] for row in rows.values())),
        "candidates": {
            name: {
                "status": row["status"],
                "verdict_sha256": mint.fingerprint(output / name / "verdict.json"),
                "proposal_seconds": row["proposal_seconds"],
                "verification_seconds": row["verification_seconds"],
            }
            for name, row in rows.items()
        },
        "shortlist": shortlist,
    }
    audit.write(output / "results.json", record)
    print(output / "results.json")
    return 0 if shortlist else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    generate = commands.add_parser(
        "propose", help="Request independent text-only proposals"
    )
    for name in ("bundle", "baseline", "adapter", "output"):
        generate.add_argument(f"--{name}", type=Path, required=True)
    generate.add_argument("--attempts", type=int, choices=ATTEMPTS, default=3)
    generate.add_argument(
        "--auth-file", type=Path, default=Path.home() / ".nanocode/auth.json"
    )
    check = commands.add_parser(
        "compare", help="Verify and benchmark proposals serially"
    )
    for name in (
        "bundle",
        "baseline",
        "baseline-verdict",
        "baseline-compiler",
        "archive",
        "bin-dir",
        "output",
    ):
        check.add_argument(f"--{name}", type=Path, required=True)
    check.add_argument("--timeout", type=int, default=120)
    check.add_argument(
        "--report-dir", type=Path, help="New directory for a comparison rerun"
    )
    check.add_argument("--budget", type=int, default=1800, help="Seconds per candidate")
    args = parser.parse_args()
    try:
        candidate_process.prefix()
    except ValueError as error:
        parser.error(str(error))
    if (proposal.ROOT / "target").resolve() not in args.output.resolve().parents:
        parser.error("--output must be under target/")
    if args.command == "propose":
        return propose(args)
    if min(args.budget, args.timeout) <= 0:
        parser.error("timeouts must be positive")
    if (
        args.report_dir
        and (proposal.ROOT / "target").resolve()
        not in args.report_dir.resolve().parents
    ):
        parser.error("--report-dir must be under target/")
    return compare(args)


if __name__ == "__main__":
    raise SystemExit(main())
