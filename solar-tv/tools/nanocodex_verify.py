"""Check a NanoCodex layout proposal against the archived mint obligation."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from tools.nanocodex_proposal import (
    LAYOUT,
    ROOT,
    apply_checked_patch,
    clone_checkout,
    git,
    run_logged,
)
from validator import audit, erc20_layout, heap_entry, world
from validator.common import Inconclusive, Unsupported

from tools import candidate_process
from tools import mint_failure_bundle as mint


def read(path):
    return json.loads(candidate_process.read_regular(path))


def check_pins(bundle, proposal, archive, old, replay, timeout):
    prior, files = mint.bundle_snapshot(bundle)
    receipt = json.loads(candidate_process.read_regular(proposal / "receipt.json"))
    patch = candidate_process.read_regular(proposal / "proposal.patch")
    if (
        prior["kind"] != "mint-layout-regression"
        or prior["source_revision"] != mint.REVISION
        or prior["obligation"]
        != {
            "name": "erc20_layout_refines",
            "selector": "0x40c10f19",
            "target": mint.FORK,
            "gas_policy": "refine",
            "counterexample_entry_gas": 2917,
        }
        or receipt["status"] != "proposal"
        or receipt["base_revision"] != mint.REVISION
        or receipt["bundle_sha256"] != mint.evaluate.digest(files["bundle.json"])
        or receipt["patch_sha256"] != mint.evaluate.digest(patch)
        or receipt["compiler_path"] != LAYOUT
    ):
        raise ValueError("proposal does not bind the archived obligation and patch")
    mint.pinned_checkout(archive, timeout)
    if mint.tools(archive, old, replay, timeout) != prior["tools"]:
        raise ValueError(
            "archive compiler, checker, Rust toolchain, or replay pin changed"
        )
    return prior, receipt, files, patch


def assemble(directory, compiler, timeout):
    images = [
        world.runtime(
            (directory / name).read_text(), "evmir", compiler, mint.FORK, timeout
        )
        for name in mint.PAIR
    ]
    for name, image in zip(mint.IMAGES, images, strict=True):
        (directory / name).write_bytes(image)
    return images


def check_proof(report, directory, entry):
    spec = erc20_layout.ENTRIES[entry]
    selector = f"{spec.selector:#010x}"
    if (
        report.get("status") != "verified"
        or report.get("evidence") != "kernel-proof"
        or report.get("semantics") != audit.semantics()
        or report.get("target") != mint.FORK
        or report.get("gas_policy") != "refine"
        or report.get("region")
        != {
            "kind": "abi-entry",
            "name": selector,
            "proof": f"kernel-checked-{entry}-gas-refinement",
        }
    ):
        message = f"{entry} did not establish the pinned gas-refinement proof"
        diagnostic = report.get("diagnostic")
        if diagnostic:
            message += f" ({diagnostic.splitlines()[0]})"
        raise ValueError(message)
    if [item["capture_sha256"] for item in report["inputs"]] != [
        mint.fingerprint(directory / name) for name in mint.PAIR
    ]:
        raise ValueError(f"{entry} proof did not bind the captured IR")
    imports = report["import_correspondence"]
    if len(imports) != 2 or any(
        row["kind"] != f"symbolic-{entry}-budget"
        or row["runtime_sha256"] != mint.fingerprint(directory / image)
        or set(row["path_steps"]) != set(spec.cases())
        for row, image in zip(imports, mint.IMAGES, strict=True)
    ):
        raise ValueError(f"{entry} proof did not bind both runtimes and all five paths")
    return report["witness"]


def check_replay(name, witness, observations, budget):
    samples = {sample["gas"]: sample["observations"] for sample in witness["samples"]}
    if samples.get(budget) != observations:
        raise ValueError(f"{name} Rust replay differs from Lean at {budget} gas")


def check_mint_fixture(path, expected):
    if mint.fingerprint(path) != expected:
        raise ValueError("mint replay world differs from the pinned proof input")


def proof_key(directory, entry, tools):
    return (
        entry,
        tools["checker"]["sha256"],
        tools["replay"]["sha256"],
        *(
            mint.fingerprint(directory / name)
            for name in (*mint.PAIR, *mint.IMAGES, "world.json")
        ),
    )


def burn_fixture(mint_fixture):
    fixture = json.loads(mint_fixture)
    fixture["calldata"] = "0x9dc29fac" + f"{0x2222:064x}{0:064x}"
    fixture["gas"] = 2994
    fixture["accounts"][0]["storage"][fixture["warm_slots"][1][1]] = "8"
    return fixture


def expect_rejection(action, message):
    try:
        action()
    except ValueError as error:
        if message in str(error):
            return {"status": "rejected", "diagnostic": str(error)}
        raise
    raise ValueError(f"negative control was accepted: {message}")


def build_compiler(checkout, target, log, remaining):
    status = run_logged(
        [
            "cargo",
            f"+{mint.TOOLCHAIN}",
            "build",
            "--locked",
            "--offline",
            "-j1",
            "--manifest-path",
            checkout / "Cargo.toml",
            "--target-dir",
            target,
            "-p",
            "solar-compiler",
        ],
        checkout,
        log,
        remaining(),
    )
    if status:
        raise ValueError(f"isolated compiler build exited with {status}")
    return target / "debug/solar"


def check_broken_patch(
    directory, files, archive, prior, old, replay, timeout, remaining
):
    directory.mkdir()
    checkout = directory / "checkout"
    clone_checkout(checkout, mint.REVISION)
    # A genuine source patch that leaves the faulty layout algorithm in place.
    source = checkout / LAYOUT
    source.write_text(
        source.read_text()
        .replace("fn build_layout_order(", "fn collect_layout_order(")
        .replace("= build_layout_order(", "= collect_layout_order(")
    )
    patch = directory / "still-broken.patch"
    patch.write_bytes(
        git(checkout, "diff", "--no-ext-diff", "--no-textconv", "--", LAYOUT)
    )
    if not patch.stat().st_size:
        raise ValueError("the negative control did not change the compiler source")
    compiler = build_compiler(
        checkout, directory / "build", directory / "build.log", remaining
    )
    capture = mint.capture(
        directory, compiler, min(timeout, remaining()), candidate=True
    )
    images = assemble(directory, old, min(timeout, remaining()))
    (directory / "world.json").write_bytes(files["world.json"])
    if capture != prior["capture"] or any(
        mint.fingerprint(directory / name) != prior["files"][name]
        for name in (*mint.PAIR, *mint.IMAGES)
    ):
        raise ValueError(
            "the still-broken compiler did not recapture the archived layout"
        )
    native = mint.replay_images(
        directory, images, old, replay, min(timeout, remaining())
    )
    if native != json.loads(files["rust-replay.json"]):
        raise ValueError(
            "the still-broken compiler did not reproduce the archived Rust replay"
        )
    denied = mint.checker(
        archive, directory, old, replay, timeout, "symbolic", budget=remaining()
    )
    if (
        denied["status"] != "unsupported"
        or "ERC20SuccessBudget failed" not in denied["diagnostic"]
    ):
        raise ValueError("the still-broken layout did not fail the original gas proof")
    control = expect_rejection(
        lambda: check_proof(denied, directory, "mint"), "pinned gas-refinement proof"
    )
    return {
        **control,
        "patch_sha256": mint.fingerprint(patch),
        "compiler_sha256": mint.fingerprint(compiler),
        "report_sha256": mint.fingerprint(directory / "symbolic.json"),
        "replay_sha256": mint.fingerprint(directory / "rust-replay.json"),
    }


def replay_refines(before, after):
    return before[0] == "out-of-gas" or (
        before[:2] == after[:2] and before[3:] == after[3:] and before[2] <= after[2]
    )


def check_zero_address_replay(case, entry, images, fixture, replay, timeout, remaining):
    # These are entry gas boundaries for the pinned pre-pass ERC20Mock image.
    boundary = {"mint": 161, "burn": 227}[entry]
    calldata = fixture["calldata"]
    zero = {**fixture, "calldata": [*calldata[:4], *([0] * 32), *calldata[36:]]}
    samples = []
    for budget, expected in ((boundary - 1, "out-of-gas"), (boundary, "revert")):
        before, after = (
            heap_entry.observe(
                image,
                {**zero, "gas": budget},
                mint.FORK,
                replay,
                min(timeout, remaining()),
            )
            for image in images
        )
        if before[0] != expected or not replay_refines(before, after):
            raise ValueError(f"{entry} zero-address replay differs at {budget} gas")
        samples.append({"gas": budget, "observations": [before, after]})
    path = case / "zero-address-replay.json"
    audit.write(
        path, {"calldata": "0x" + bytes(zero["calldata"]).hex(), "samples": samples}
    )
    return mint.fingerprint(path)


def check_mint_replay(captured, files, images, compiler, replay, timeout, remaining):
    boundaries = mint.replay_images(
        captured, images, compiler, replay, min(timeout, remaining())
    )
    archived = json.loads(files["rust-replay.json"])["observations"]
    for gas, observations in boundaries["observations"].items():
        before, after = archived[gas][0], observations[1]
        if not replay_refines(before, after):
            raise ValueError(
                f"mint candidate differs from the archived pre-pass replay at {gas} gas"
            )
    return mint.fingerprint(captured / "rust-replay.json")


def check_controls(
    directory, captured, files, archive, prior, old, replay, timeout, remaining
):
    print("Rebuilding the still-broken compiler control", flush=True)
    controls = {
        "still_broken": check_broken_patch(
            directory / "still-broken",
            files,
            archive,
            prior,
            old,
            replay,
            timeout,
            remaining,
        )
    }
    report = read(captured / "symbolic.json")
    weakened = {**report, "gas_policy": "unpriced-structural"}
    audit.write(directory / "weakened-proof.json", weakened)
    controls["weakened_proof"] = expect_rejection(
        lambda: check_proof(weakened, captured, "mint"), "pinned gas-refinement proof"
    )
    weak_world = directory / "weakened-world.json"
    audit.write(weak_world, {**read(captured / "world.json"), "gas": 2928})
    controls["weakened_input"] = expect_rejection(
        lambda: check_mint_fixture(weak_world, prior["files"]["world.json"]),
        "pinned proof input",
    )
    fixture = world.read(captured / "world.json", str(old), "exact")
    mismatch = [
        heap_entry.observe(image, fixture, mint.FORK, replay, min(timeout, remaining()))
        for image in ((captured / "before.bin").read_bytes(), files["after.bin"])
    ]
    audit.write(
        directory / "replay-mismatch.json", {"gas": 2917, "observations": mismatch}
    )
    if [side[0] for side in mismatch] != ["success", "out-of-gas"]:
        raise ValueError(
            "the mismatched replay did not reproduce the expected gas difference"
        )
    controls["replay_mismatch"] = expect_rejection(
        lambda: check_replay("mint", report["witness"], mismatch, 2917),
        "Rust replay differs",
    )
    return controls


def verify_candidate(args, directory, verdict, remaining, proof_cache=None):
    bundle = args.bundle.resolve()
    proposal = args.proposal.resolve()
    archive = args.archive.resolve()
    old, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    timeout = args.timeout
    prior, receipt, files, patch = check_pins(
        bundle, proposal, archive, old, replay, timeout
    )
    verdict.update(
        source_revision=mint.REVISION,
        bundle_sha256=receipt["bundle_sha256"],
        proposal_sha256=receipt["patch_sha256"],
        tools=prior["tools"],
        obligation=prior["obligation"],
    )
    verdict["stage"] = "build"
    checkout = directory / "source"
    clone_checkout(checkout, mint.REVISION)
    apply_checked_patch(checkout, LAYOUT, patch)
    args.build_dir.mkdir(parents=True, exist_ok=True)
    target = Path(tempfile.mkdtemp(prefix="candidate-", dir=args.build_dir))
    compiler = build_compiler(checkout, target, directory / "build.log", remaining)
    compiler = candidate_process.snapshot_executable(
        compiler, directory / "candidate-solar"
    )
    verdict["candidate_compiler"] = {
        "sha256": mint.fingerprint(compiler),
        "version": mint.output([compiler, "--version"], timeout, candidate=True),
    }

    verdict["stage"] = "capture"
    captured = directory / "mint"
    captured.mkdir()
    verdict["capture"] = mint.capture(
        captured, compiler, min(timeout, remaining()), candidate=True
    )
    for key in ("module", "pass", "region", "input_sha256", "manifest_sha256"):
        if verdict["capture"][key] != prior["capture"][key]:
            raise ValueError(f"recapture changed the pinned {key}")
    # Earlier layout rounds may change the recaptured pre-pass IR. Keep it
    # for inspection and prove against the exact archived baseline instead.
    recaptured = captured / "recaptured-before.evmir"
    (captured / "before.evmir").rename(recaptured)
    verdict["capture"]["recaptured_before_sha256"] = mint.fingerprint(recaptured)
    (captured / "before.evmir").write_bytes(files["before.evmir"])
    # The pinned assembler turns both proof inputs into the checked runtimes.
    images = assemble(captured, old, min(timeout, remaining()))
    if images[0] != files["before.bin"]:
        raise ValueError("pinned assembler did not reproduce the archived baseline")
    (captured / "world.json").write_bytes(files["world.json"])
    check_mint_fixture(captured / "world.json", prior["files"]["world.json"])
    verdict["artifacts"] = {
        name: mint.fingerprint(captured / name)
        for name in (*mint.PAIR, *mint.IMAGES, "world.json")
    }
    verdict["stage"] = "archived-mint-replay"
    verdict["mint_boundary_replay_sha256"] = check_mint_replay(
        captured, files, images, old, replay, timeout, remaining
    )

    verdict["stage"] = "lean-and-rust"
    verdict["checks"] = {}
    for entry in ("mint", "burn"):
        print(f"Checking {entry} with the archived Lean and Rust tools", flush=True)
        case = directory / entry
        if entry == "burn":
            case.mkdir()
            for name in (*mint.PAIR, *mint.IMAGES):
                shutil.copyfile(captured / name, case / name)
            audit.write(case / "world.json", burn_fixture(files["world.json"]))
        cache_key = proof_key(case, entry, prior["tools"])
        cached = proof_cache.get(cache_key) if proof_cache is not None else None
        if cached is None:
            report = mint.checker(
                archive,
                case,
                old,
                replay,
                timeout,
                "symbolic",
                entry=entry,
                budget=remaining(),
            )
        else:
            report = read(cached)
            shutil.copyfile(cached, case / "symbolic.json")
        witness = check_proof(report, case, entry)
        fixture = world.read(case / "world.json", str(old), "exact")
        reference = 2917 if entry == "mint" else 2994
        if (
            not 0
            < witness["minimum_gas_after"]
            <= witness["minimum_gas_before"]
            <= reference
        ):
            raise ValueError(f"{entry} no longer meets its saved success boundary")
        observations = [
            heap_entry.observe(
                image, fixture, mint.FORK, replay, min(timeout, remaining())
            )
            for image in images
        ]
        check_replay(entry, witness, observations, fixture["gas"])
        if [side[0] for side in observations] != ["success", "success"]:
            raise ValueError(f"{entry} did not succeed at the saved gas boundary")
        if cached is not None:
            # The cached kernel proof is for these exact bytes. Recheck every
            # concrete comparison with the pinned Rust engine in this run.
            for sample in witness["samples"]:
                gas = sample["gas"]
                if gas == fixture["gas"]:
                    continue
                actual = [
                    heap_entry.observe(
                        image,
                        {**fixture, "gas": gas},
                        mint.FORK,
                        replay,
                        min(timeout, remaining()),
                    )
                    for image in images
                ]
                check_replay(entry, witness, actual, gas)
        elif proof_cache is not None:
            proof_cache[cache_key] = case / "symbolic.json"
        verdict["checks"][entry] = {
            "status": "verified",
            "report_sha256": mint.fingerprint(case / "symbolic.json"),
            "fixture_sha256": mint.fingerprint(case / "world.json"),
            "assumptions": report["assumptions"],
            "replay": witness,
            "zero_address_replay_sha256": check_zero_address_replay(
                case, entry, images, fixture, replay, timeout, remaining
            ),
            **({"proof_reused_from": str(cached)} if cached is not None else {}),
        }
    check_pins(bundle, proposal, archive, old, replay, timeout)
    return compiler


def verify(args, directory, verdict, remaining):
    verify_candidate(args, directory, verdict, remaining)
    bundle = args.bundle.resolve()
    archive = args.archive.resolve()
    proposal = args.proposal.resolve()
    old, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    timeout = args.timeout
    prior, _, files, _ = check_pins(bundle, proposal, archive, old, replay, timeout)
    verdict["stage"] = "rejection-controls"
    verdict["controls"] = check_controls(
        directory,
        directory / "mint",
        files,
        archive,
        prior,
        old,
        replay,
        timeout,
        remaining,
    )
    check_pins(bundle, proposal, archive, old, replay, timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("bundle", "proposal", "archive", "bin-dir", "build-dir", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument(
        "--timeout", type=int, default=120, help="Per Lean module or Rust replay"
    )
    parser.add_argument(
        "--budget", type=int, default=2400, help="Wall-clock seconds for one candidate"
    )
    args = parser.parse_args()
    try:
        candidate_process.prefix()
    except ValueError as error:
        parser.error(str(error))
    if min(args.timeout, args.budget) <= 0:
        parser.error("timeouts must be positive")
    directory = args.output.resolve()
    target = args.build_dir.resolve()
    root = (ROOT / "target").resolve()
    if root not in directory.parents or root not in target.parents:
        parser.error("output and build directory must be under target/")
    # A reused build directory must never overwrite the pinned input binaries.
    if args.bin_dir.resolve() == target / "debug":
        parser.error("the candidate build must use a separate target directory")
    directory.mkdir(parents=True)
    started = time.monotonic()

    def remaining():
        seconds = args.budget - (time.monotonic() - started)
        if seconds <= 0:
            raise TimeoutError("candidate wall-clock budget exhausted")
        return seconds

    os.environ["LEAN_NUM_THREADS"] = "1"
    verdict = {
        "version": 1,
        "status": "rejected",
        "stage": "pins",
        "budget_seconds": args.budget,
    }
    try:
        verify(args, directory, verdict, remaining)
        remaining()
        verdict.update(status="accepted", stage="complete")
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        subprocess.SubprocessError,
        Unsupported,
        Inconclusive,
    ) as error:
        verdict["diagnostic"] = str(error)
    finally:
        verdict["elapsed_seconds"] = round(time.monotonic() - started, 2)
        audit.write(directory / "verdict.json", verdict)
    print(directory / "verdict.json")
    return 0 if verdict["status"] == "accepted" else 1


if __name__ == "__main__":
    raise SystemExit(main())
