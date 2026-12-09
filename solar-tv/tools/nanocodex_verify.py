"""Check a NanoCodex layout proposal against the archived mint obligation."""

import argparse
import json
import os
import shutil
import subprocess
import time
from pathlib import Path

from tools.nanocodex_proposal import LAYOUT, ROOT, git, run_logged
from validator import audit, erc20_layout, heap_entry, world
from validator.common import Inconclusive, Unsupported

from tools import mint_failure_bundle as mint


def read(path):
    return json.loads(path.read_text())


def check_pins(bundle, proposal, checkout, archive, old, replay, timeout):
    prior = mint.read_bundle(bundle)
    receipt = read(proposal / "receipt.json")
    patch = proposal / "proposal.patch"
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
        or receipt["bundle_sha256"] != mint.fingerprint(bundle / "bundle.json")
        or receipt["patch_sha256"] != mint.fingerprint(patch)
        or receipt["compiler_path"] != LAYOUT
    ):
        raise ValueError("proposal does not bind the archived obligation and patch")
    hidden = [
        line[2:]
        for line in git(checkout, "ls-files", "-v").decode().splitlines()
        if line[:1] == "S" or line[:1].islower()
    ]
    if (
        git(checkout, "rev-parse", "HEAD").decode().strip() != mint.REVISION
        or git(checkout, "status", "--porcelain", "--untracked-files=all")
        .decode()
        .splitlines()
        != [f" M {LAYOUT}"]
        or hidden
        or git(checkout, "diff", "HEAD", "--no-ext-diff", "--no-textconv")
        != patch.read_bytes()
    ):
        raise ValueError(
            "isolated checkout must contain exactly the proposed layout change"
        )
    mint.pinned_checkout(archive, timeout)
    if mint.tools(archive, old, replay, timeout) != prior["tools"]:
        raise ValueError(
            "archive compiler, checker, Rust toolchain, or replay pin changed"
        )
    return prior, receipt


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
        raise ValueError(f"{entry} did not establish the pinned gas-refinement proof")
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
    fixture = read(mint_fixture)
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


def check_broken_patch(directory, bundle, archive, prior, replay, timeout, remaining):
    directory.mkdir()
    checkout = directory / "checkout"
    git(ROOT, "clone", "--shared", "--no-checkout", ROOT, checkout)
    git(checkout, "checkout", "--detach", mint.REVISION)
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
    capture = mint.capture(directory, compiler, min(timeout, remaining()))
    images = assemble(directory, compiler, min(timeout, remaining()))
    shutil.copyfile(bundle / "world.json", directory / "world.json")
    if capture != prior["capture"] or any(
        mint.fingerprint(directory / name) != prior["files"][name]
        for name in (*mint.PAIR, *mint.IMAGES)
    ):
        raise ValueError(
            "the still-broken compiler did not recapture the archived layout"
        )
    native = mint.replay_images(
        directory, images, compiler, replay, min(timeout, remaining())
    )
    if native != read(bundle / "rust-replay.json"):
        raise ValueError(
            "the still-broken compiler did not reproduce the archived Rust replay"
        )
    denied = mint.checker(
        archive, directory, compiler, replay, timeout, "symbolic", budget=remaining()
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


def check_mint_replay(captured, bundle, images, compiler, replay, timeout, remaining):
    boundaries = mint.replay_images(
        captured, images, compiler, replay, min(timeout, remaining())
    )
    archived = read(bundle / "rust-replay.json")["observations"]
    for gas, observations in boundaries["observations"].items():
        before, after = archived[gas][0], observations[1]
        if before[0] != "out-of-gas" and (
            before[:2] != after[:2] or before[3:] != after[3:] or before[2] > after[2]
        ):
            raise ValueError(
                f"mint candidate differs from the archived pre-pass replay at {gas} gas"
            )
    return mint.fingerprint(captured / "rust-replay.json")


def check_controls(
    directory, captured, bundle, archive, prior, compiler, replay, timeout, remaining
):
    print("Rebuilding the still-broken compiler control", flush=True)
    controls = {
        "still_broken": check_broken_patch(
            directory / "still-broken",
            bundle,
            archive,
            prior,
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
    fixture = world.read(captured / "world.json", str(compiler), "exact")
    mismatch = [
        heap_entry.observe(
            path.read_bytes(), fixture, mint.FORK, replay, min(timeout, remaining())
        )
        for path in (captured / "before.bin", bundle / "after.bin")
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
    checkout = proposal / "checkout"
    archive = args.archive.resolve()
    old, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    timeout = args.timeout
    prior, receipt = check_pins(
        bundle, proposal, checkout, archive, old, replay, timeout
    )
    verdict.update(
        source_revision=mint.REVISION,
        bundle_sha256=receipt["bundle_sha256"],
        proposal_sha256=receipt["patch_sha256"],
        tools=prior["tools"],
        obligation=prior["obligation"],
    )
    verdict["stage"] = "build"
    compiler = build_compiler(
        checkout, args.build_dir.resolve(), directory / "build.log", remaining
    )
    verdict["candidate_compiler"] = mint.tools(archive, compiler, replay, timeout)[
        "compiler"
    ]
    private_compiler = directory / "candidate-solar"
    shutil.copyfile(compiler, private_compiler)
    compiler = private_compiler

    verdict["stage"] = "capture"
    captured = directory / "mint"
    captured.mkdir()
    verdict["capture"] = mint.capture(captured, compiler, min(timeout, remaining()))
    for key in ("module", "pass", "region", "input_sha256", "manifest_sha256"):
        if verdict["capture"][key] != prior["capture"][key]:
            raise ValueError(f"recapture changed the pinned {key}")
    if (
        "before.evmir" in prior["files"]
        and mint.fingerprint(captured / "before.evmir")
        != prior["files"]["before.evmir"]
    ):
        raise ValueError("candidate capture changed the archived before.evmir")
    # Assemble with the pinned base-revision compiler: the candidate only
    # supplies the captured EVM IR, never the bytecode that is checked.
    images = assemble(captured, old, min(timeout, remaining()))
    shutil.copyfile(bundle / "world.json", captured / "world.json")
    check_mint_fixture(captured / "world.json", prior["files"]["world.json"])
    verdict["artifacts"] = {
        name: mint.fingerprint(captured / name)
        for name in (*mint.PAIR, *mint.IMAGES, "world.json")
    }
    verdict["stage"] = "archived-mint-replay"
    verdict["mint_boundary_replay_sha256"] = check_mint_replay(
        captured, bundle, images, old, replay, timeout, remaining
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
            audit.write(case / "world.json", burn_fixture(bundle / "world.json"))
        cache_key = proof_key(case, entry, prior["tools"])
        cached = proof_cache.get(cache_key) if proof_cache is not None else None
        if cached is None:
            report = mint.checker(
                archive,
                case,
                compiler,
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
        fixture = world.read(case / "world.json", str(compiler), "exact")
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
            **({"proof_reused_from": str(cached)} if cached is not None else {}),
        }
    check_pins(bundle, proposal, checkout, archive, old, replay, timeout)
    return compiler


def verify(args, directory, verdict, remaining):
    compiler = verify_candidate(args, directory, verdict, remaining)
    bundle = args.bundle.resolve()
    archive = args.archive.resolve()
    proposal = args.proposal.resolve()
    old, replay = (
        args.bin_dir.resolve() / name for name in ("solar", "solar-tv-replay")
    )
    timeout = args.timeout
    prior = mint.read_bundle(bundle)
    verdict["stage"] = "rejection-controls"
    verdict["controls"] = check_controls(
        directory,
        directory / "mint",
        bundle,
        archive,
        prior,
        compiler,
        replay,
        timeout,
        remaining,
    )
    check_pins(bundle, proposal, proposal / "checkout", archive, old, replay, timeout)


def main():
    if not os.environ.get("NANOCODEX_SANDBOX"):
        raise SystemExit(
            "run NanoCodex under a sandbox and set NANOCODEX_SANDBOX to its command prefix"
        )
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
