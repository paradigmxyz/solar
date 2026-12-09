"""Queue one NanoCodex patch proposal from the archived mint layout failure."""

import argparse
import hashlib
import json
import os
import shutil
import signal
import subprocess
import time
import tomllib
from pathlib import Path

from tools.mint_failure_bundle import BUNDLE_FILES, REVISION, TOOLCHAIN, read_bundle
from validator import sandbox

ROOT = Path(__file__).resolve().parents[2]
LAYOUT = "crates/codegen/src/backend/evm/ir/passes/block_layout.rs"
ADAPTER = Path(__file__).with_suffix(".rs")


def occurrences(text, needle):
    count = 0
    start = 0
    while (index := text.find(needle, start)) >= 0:
        count += 1
        start = index + 1
    return count


def digest(data):
    return hashlib.sha256(data).hexdigest()


def git(directory, *args):
    result = subprocess.run(
        ["git", "-C", directory, *args], capture_output=True, check=False
    )
    if result.returncode:
        diagnostic = (result.stderr + result.stdout).decode(errors="replace").strip()
        raise ValueError(f"git {args[0]} failed: {diagnostic}")
    return result.stdout


def run_logged(args, directory, log, timeout, *, env=None, stdin=None, stdout=None):
    args = sandbox.wrap(args)
    with (
        log.open("wb") as diagnostics,
        subprocess.Popen(
            args,
            cwd=directory,
            env=env,
            stdin=stdin if stdin is not None else subprocess.DEVNULL,
            stdout=stdout if stdout is not None else diagnostics,
            stderr=diagnostics,
            start_new_session=True,
        ) as job,
    ):
        try:
            return job.wait(timeout=timeout)
        finally:
            if job.poll() is None:
                try:
                    os.killpg(job.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                job.wait()


def build_adapter(sdk, run):
    # Keep the SDK checkout intact and use its dependency pins and local patches.
    cargo = tomllib.loads((sdk / "Cargo.toml").read_text())
    dependencies = cargo["workspace"]["dependencies"]
    patches = cargo["patch"]["crates-io"]
    manifest = run / "Cargo.toml"
    metadata = (
        '[workspace]\n\n[package]\nname = "solar-tv-propose"\nversion = "0.0.0"\n'
        'edition = "2024"\n\n[[bin]]\nname = "solar-tv-propose"\n'
        f"path = {json.dumps(str(ADAPTER))}\n\n[dependencies]\n"
    )
    metadata += "".join(
        f"{name} = {{ path = {json.dumps(str(sdk / dependencies[name]['path']))} }}\n"
        for name in ("nanocode-backend-codex", "nanocode-executor")
    )
    metadata += "\n[patch.crates-io]\n"
    metadata += "".join(
        f"{name} = {{ path = {json.dumps(str(sdk / patch['path']))} }}\n"
        for name, patch in patches.items()
    )
    manifest.write_text(metadata)
    (run / "Cargo.lock").write_bytes((sdk / "Cargo.lock").read_bytes())
    target = ROOT / "target/nanocodex-m2/build"
    status = run_logged(
        ["cargo", f"+{TOOLCHAIN}", "build", "-j1", "--target-dir", target],
        run,
        run / "build.log",
        900,
        env={**os.environ, "CARGO_PROFILE_DEV_DEBUG": "0"},
    )
    if status:
        raise ValueError(f"NanoCodex SDK adapter build exited with {status}")
    binary = target / "debug/solar-tv-propose"
    private = run / "solar-tv-propose"
    shutil.copyfile(binary, private)
    return private


def make_prompt(bundle, source):
    manifest = read_bundle(bundle)
    evidence = {}
    for name in ("bundle.json", *BUNDLE_FILES):
        path = bundle / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"{name} must be a regular bundle file")
        data = path.read_bytes()
        if name in manifest["files"] and digest(data) != manifest["files"][name]:
            raise ValueError(f"{name} changed after validation")
        evidence[name] = data.hex() if name.endswith(".bin") else data.decode()
    return f"""The attached data is a replay-confirmed Solar block layout regression.
Propose a small general repair to the archived {LAYOUT}.
Preserve the gas boundary checked by the proof, including the SSTORE stipend check.
Keep size mode's existing layout policy where possible. Avoid fixture-specific
conditions, new gas constants, and changes to proof assumptions.

Return a JSON object with a short "explanation" and an "edits" array of objects
with "old" and "new" strings. Each "old" must be nonempty, match exactly once
in the source after any earlier edits, and contain enough context to locate it.
Use JSON escaped newlines. The isolated checkout accepts edits to this file only.

Failure bundle:
{json.dumps(evidence)}

Archived source:
{source}
"""


def edit_source(source, response):
    response = response.strip()
    if response.startswith("```json\n") and response.endswith("\n```"):
        response = response[len("```json\n") : -len("\n```")]
    proposal = json.loads(response)
    explanation, edits = proposal["explanation"], proposal["edits"]
    if (
        not isinstance(explanation, str)
        or not explanation.strip()
        or not isinstance(edits, list)
    ):
        raise ValueError("expected an explanation and an edits array")
    candidate = source
    for edit in edits:
        old, new = edit["old"], edit["new"]
        if (
            not isinstance(old, str)
            or not isinstance(new, str)
            or not old
            or occurrences(candidate, old) != 1
        ):
            raise ValueError("each edit must match the candidate source exactly once")
        candidate = candidate.replace(old, new, 1)
    if candidate == source or "\0" in candidate:
        raise ValueError("expected a nonempty textual compiler change")
    return candidate, explanation.strip()


def request_patch(
    binary, model, auth_file, run, source, timeout, *, source_path=LAYOUT
):
    checkout = run / "checkout"
    response = run / "response.txt"
    started = time.monotonic()
    with (
        (run / "prompt.txt").open("rb") as input_file,
        response.open("wb") as output_file,
    ):
        status = run_logged(
            [binary, model, auth_file],
            checkout,
            run / "nanocodex.log",
            timeout,
            stdin=input_file,
            stdout=output_file,
        )
    if status:
        raise ValueError(f"NanoCodex proposal attempt exited with {status}")
    elapsed = round(time.monotonic() - started, 2)
    return {**stage_patch(run, source, source_path), "request_seconds": elapsed}


def stage_patch(run, source, source_path):
    checkout = run / "checkout"
    candidate, explanation = edit_source(source, (run / "response.txt").read_text())
    (checkout / source_path).write_text(candidate)
    git(checkout, "diff", "--check")
    patch = git(checkout, "diff", "--no-ext-diff", "--no-textconv", "--", source_path)
    (run / "proposal.patch").write_bytes(patch)
    git(checkout, "apply", "--reverse", "--check", run / "proposal.patch")
    (run / "explanation.txt").write_text(explanation + "\n")
    return {
        "status": "proposal",
        "patch_sha256": digest(patch),
    }


def main():
    if not os.environ.get("NANOCODEX_SANDBOX"):
        raise SystemExit(
            "run NanoCodex under a sandbox and set NANOCODEX_SANDBOX to its command prefix"
        )
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--nanocodex", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument(
        "--auth-file", type=Path, default=Path.home() / ".nanocode/auth.json"
    )
    parser.add_argument("--model", default="gpt-6.2-sol")
    parser.add_argument(
        "--timeout",
        type=int,
        default=180,
        help="Seconds for the single proposal attempt",
    )
    args = parser.parse_args()
    bundle, sdk, run = (
        path.resolve() for path in (args.bundle, args.nanocodex, args.output)
    )
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if (ROOT / "target").resolve() not in run.parents:
        parser.error("--output must be a new directory under target/")
    run.mkdir(mode=0o700, parents=True, exist_ok=False)
    checkout = run / "checkout"
    receipt = {
        "version": 1,
        "status": "inconclusive",
        "base_revision": REVISION,
        "model": args.model,
        "attempt_limit": 1,
        "attempts": 0,
        "timeout_seconds": args.timeout,
        "compiler_path": LAYOUT,
    }
    started = time.monotonic()
    try:
        manifest = read_bundle(bundle)
        if (
            manifest["kind"] != "mint-layout-regression"
            or manifest["source_revision"] != REVISION
        ):
            raise ValueError("expected the pinned mint layout failure")
        receipt["bundle_sha256"] = digest((bundle / "bundle.json").read_bytes())
        if git(sdk, "status", "--porcelain", "--untracked-files=no"):
            raise ValueError("expected an unmodified NanoCodex checkout")
        receipt["nanocodex_revision"] = git(sdk, "rev-parse", "HEAD").decode().strip()
        git(ROOT, "worktree", "add", "--detach", checkout, REVISION)
        source = (checkout / LAYOUT).read_text()
        prompt = run / "prompt.txt"
        prompt.write_text(make_prompt(bundle, source))
        receipt["prompt_sha256"] = digest(prompt.read_bytes())
        binary = build_adapter(sdk, run)
        receipt["adapter_sha256"] = digest(binary.read_bytes())
        receipt["adapter_lock_sha256"] = digest((run / "Cargo.lock").read_bytes())
        receipt["attempts"] = 1
        receipt.update(
            request_patch(
                binary, args.model, args.auth_file.resolve(), run, source, args.timeout
            )
        )
    except (
        OSError,
        ValueError,
        KeyError,
        AttributeError,
        TypeError,
        subprocess.SubprocessError,
    ) as error:
        receipt["diagnostic"] = str(error)
    finally:
        receipt["elapsed_seconds"] = round(time.monotonic() - started, 2)
        (run / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(run / "receipt.json")
    return 0 if receipt["status"] == "proposal" else 1


if __name__ == "__main__":
    raise SystemExit(main())
