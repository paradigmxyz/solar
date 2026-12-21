#!/usr/bin/env python3
"""Rebuild and replay the pinned Counter certificate natively on macOS."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent


def sha(data):
    return hashlib.sha256(data).hexdigest()


def sha_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def command(argv, cwd, env, *, capture=False):
    return subprocess.run(
        argv,
        cwd=cwd,
        env=env,
        check=True,
        timeout=1800,
        stdout=subprocess.PIPE if capture else None,
    ).stdout


def pinned_checkout(lean_dir, pin, env):
    """Authenticate the checkout as the pinned commit, without replacement objects,
    grafts, or index flags that can hide edits from `git diff`."""
    env = {k: v for k, v in env.items() if not k.startswith("GIT_")}
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    env["GIT_OPTIONAL_LOCKS"] = "0"

    def git(*argv):
        return subprocess.run(
            ["git", "-C", str(lean_dir), *argv],
            env=env,
            check=True,
            timeout=1800,
            stdout=subprocess.PIPE,
        ).stdout

    if git("rev-parse", "HEAD").decode().strip() != pin:
        raise ValueError("solidity-lean HEAD differs from the certification pin")
    if git("for-each-ref", "refs/replace/").strip():
        raise ValueError("solidity-lean has Git replacement refs")
    common = git("rev-parse", "--git-common-dir").decode().strip()
    common = Path(common) if Path(common).is_absolute() else lean_dir / common
    if (common / "info" / "grafts").exists():
        raise ValueError("solidity-lean has a Git grafts file")
    hidden = [
        line[2:]
        for line in git("ls-files", "-v").decode().splitlines()
        if line[:1].islower() or line[:1] == "S"
    ]
    if hidden:
        raise ValueError(
            "solidity-lean has index-hidden edits: " + ", ".join(hidden[:5])
        )
    git("diff", "--quiet", "HEAD", "--")


def copy_build_cache(cache, checkout, out, env):
    """Seed a fresh checkout from `cache`, then drop the checker's cached artifacts so
    Lake rebuilds them from the pinned source instead of importing an unauthenticated
    cache."""
    command(["cp", "-cR", str(cache / ".lake"), str(checkout / ".lake")], out, env)
    for package in ("vendor/evmyul", "vendor/evm-interaction"):
        build = cache / package / ".lake"
        if build.is_dir():
            command(
                ["cp", "-cR", str(build), str(checkout / package / ".lake")], out, env
            )
    build = checkout / ".lake/build"
    for stale in (
        *(build / "lib/lean").glob("Certify*"),
        *(build / "lib").glob("libCertify*"),
        *(build / "ir").glob("Certify*"),
        build / "bin/certify",
    ):
        if stale.is_symlink() or stale.is_file():
            stale.unlink()
        elif stale.is_dir():
            shutil.rmtree(stale)
    return {
        "cache": str(cache),
        "cache_checker": "Certify rebuilt from the pinned source",
        "build_caveats": [
            (
                "The native run reused Lake package dependencies and build artifacts "
                "from the supplied cache."
            )
        ],
    }


def replay(args):
    if sys.platform != "darwin":
        raise ValueError("native Counter replay requires macOS Seatbelt")
    lean_dir = args.lean_dir.resolve(strict=True)
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("CERTIFY_", "DYLD_", "LEAN_", "GIT_"))
    }
    env["LEAN_NUM_THREADS"] = "1"
    env["CERTIFY_LAKE_JOBS"] = "1"
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    head = (HERE / "solidity-lean.rev").read_text().strip()
    pinned_checkout(lean_dir, head, env)

    def git(*argv):
        return command(["git", *argv], lean_dir, env, capture=True)

    # Read the Solidity and audited theorem recipe from the pinned tree.
    source = git("show", f"{head}:Certified/counter/counter.sol")
    shape = json.loads(git("show", f"{head}:Certified/counter/shape.json"))
    spec = shape.pop("spec_export")
    shape["spec_modules"].append("Verify.ShapeBundle")
    shape.update(
        pinned_module="counter.gen.Counter.Bytecode",
        pinned_bytes="SolarTV.Export.Counter.bytecode",
        post=(
            "SolidCore.Refinement.Shapes.bundlePost "
            f"SolidCore.Refinement.Solar.Counter.Headline.spec ({spec['ctx']}) ({spec['step']})"
        ),
    )

    out = args.out.resolve()
    out.mkdir(parents=True)
    name = f"counter_native_{uuid.uuid4().hex}"
    src = out / "counter.sol"
    src.write_bytes(source)
    shape_path = out / "shape.json"
    shape_path.write_text(json.dumps(shape) + "\n")
    command(
        [
            args.driver.resolve(strict=True),
            "run",
            src,
            "--name",
            name,
            "--prepare-only",
        ],
        HERE,
        env
        | {
            "SOLIDITY_LEAN_DIR": str(lean_dir),
            "SOLAR": str(args.solar.resolve(strict=True)),
        },
    )
    run = lean_dir / "Certified" / name
    request_path = run / "certify_request.json"
    document = json.loads(request_path.read_bytes())["body"]
    if document["contract"] != "Counter" or document["source"]["sha256"] != sha(source):
        raise ValueError("the prepared request is for different Solidity")
    [stage] = [d for d in document["documents"] if d["kind"] == "stage_manifest"]
    stage_path = run / stage["path"]
    if sha_file(stage_path) != stage["sha256"]:
        raise ValueError("the stage manifest differs from the request")
    manifest = json.loads(stage_path.read_bytes())["body"]
    runtime = manifest["bytecode"]["hex"]
    if (
        not re.fullmatch(r"(?:[0-9a-f]{2})+", runtime)
        or manifest["bytecode"]["sha256"] != sha(bytes.fromhex(runtime))
        or runtime != (run / "bytecode.hex").read_text().strip()
    ):
        raise ValueError("the runtime differs from the prepared manifest")

    source_root = out / "proof"
    (source_root / name).mkdir(parents=True)
    statement = source_root / name / "Statement.lean"
    final = source_root / name / "Final.lean"
    dirs = [out / kind for kind in ("statement", "final")]
    for path in dirs:
        (path / name).mkdir(parents=True)
    command(
        [
            sys.executable,
            HERE / "final.py",
            shape_path,
            "--name",
            name,
            "--contract",
            "Counter",
            "--hex",
            runtime,
            "--statement-out",
            statement,
            "--out",
            final,
        ],
        out,
        env,
    )

    # Lake resolves imports in the pinned checkout. The proof workers use the
    # absolute native Lean executable and explicit package search paths.
    command(
        [
            args.lake,
            f"-KleanMemory={args.memory_mb}",
            "build",
            "+Certify.Audit:olean",
            f"+{shape['proof_module']}:olean",
        ],
        lean_dir,
        env,
    )
    lake = [args.lake, "env"]
    lean = Path(
        command([*lake, "which", "lean"], lean_dir, env, capture=True).decode().strip()
    )
    lean = lean.resolve(strict=True)
    # The sandboxed audit resolves imports without spawning a second Lean.
    env["LEAN_SYSROOT"] = str(lean.parent.parent)
    paths = (
        command([*lake, "printenv", "LEAN_PATH"], lean_dir, env, capture=True)
        .decode()
        .strip()
    )
    env["LEAN_PATH"] = os.pathsep.join([str(dirs[0]), paths])
    launcher = "/usr/bin/sandbox-exec"
    policy = "(version 1) (allow default) (deny network*) (deny process-fork) (deny file-write*)"

    def worker(argv, writable=None, *, expected_exit=0):
        profile = policy
        if writable is not None:
            profile += f" (allow file-write* (subpath {json.dumps(str(writable))}))"
        result = subprocess.run(
            [launcher, "-p", profile, lean, f"-M{args.memory_mb}", *argv],
            cwd=lean_dir,
            env=env,
            timeout=1800,
            check=False,
            stdout=subprocess.PIPE if writable is None else None,
        )
        if result.returncode != expected_exit:
            output = (result.stdout or b"").decode(errors="replace")
            raise ValueError(f"native Lean exited {result.returncode}. {output}")
        return result.stdout

    for path, module in zip(dirs, (statement, final), strict=True):
        olean = path / name / module.with_suffix(".olean").name
        worker(["-R", source_root, "-o", olean, module], path)
    # Lean selects a search root by the first component of the module name.
    # Merge the compiled modules after both isolated build steps have stopped.
    shutil.copy2(dirs[0] / name / "Statement.olean", dirs[1] / name)
    env["LEAN_PATH"] = os.pathsep.join([str(dirs[1]), paths])
    audit = [
        "-R",
        HERE,
        "--run",
        HERE / "native_replay.lean",
        name,
        shape["proof_module"],
    ]
    changed = f"{int(runtime[:2], 16) ^ 1:02x}" + runtime[2:]
    control = json.loads(worker([*audit, changed], expected_exit=1))
    if not control.get("error", "").startswith("fresh-byte gate:"):
        raise ValueError(f"wrong runtime was refused for a different reason: {control}")
    print(
        "Lean refused the changed runtime. Replaying the original closure.", flush=True
    )
    payload = json.loads(worker([*audit, runtime]))
    if payload["audit"]["ok"] is not True or not payload["audit"]["fresh"]:
        raise ValueError("the worker did not audit the freshly emitted bytes")

    report = {
        "mode": "macos-native-kernel-replay",
        "worker_isolation": "Seatbelt read-only replay",
        "library_builds": "pinned Lake checkout with cached artifacts",
        "solidity_lean": head,
        "source_sha256": sha(source),
        "stage_manifest_sha256": stage["sha256"],
        "request": str(request_path),
        "request_sha256": sha_file(request_path),
        "statement_source_sha256": sha_file(statement),
        "proof_source_sha256": sha_file(final),
        "runtime_sha256": manifest["bytecode"]["sha256"],
        "solar": manifest["compiler"],
        "lean_sha256": sha_file(lean),
        "audit_source_sha256": sha_file(HERE / "native_replay.lean"),
        "memory_mb": args.memory_mb,
        "runtime_negative_control": control["error"],
        "replay": payload,
    }
    receipt = out / "native-replay.json"
    receipt.write_text(json.dumps(report, indent=2) + "\n")
    print(
        f"NATIVE-REPLAYED Counter: {payload['constants']} constants, "
        f"{payload['theorem_proofs']} theorem proofs. {receipt}"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("lean-dir", "driver", "solar", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--lake", default="lake")
    parser.add_argument("--memory-mb", type=int, default=8000)
    args = parser.parse_args()
    if args.memory_mb <= 0:
        parser.error("--memory-mb must be positive")
    try:
        replay(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"native Counter replay: {error}\n")


if __name__ == "__main__":
    main()
