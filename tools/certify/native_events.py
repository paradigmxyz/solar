#!/usr/bin/env python3
"""Certify the pinned Events Solidity example on macOS and cross-check its runtime."""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import generic
import loop_final
import shape_gen
import spec_connect
from native_counter import HERE, command, sha, sha_file
from native_while_sum import NativeAudit

NAME = "events_native"
CONTRACT = "Events"


def check_source(checkout, src, source_ast, solc, env):
    """Bind the reviewed lowering recipe to the AST from the current source bytes."""
    pinned_ast = checkout / source_ast["file"]
    fresh = command(
        [
            sys.executable,
            checkout / "scripts/solc_ast_to_lean_source.py",
            src,
            "--contract",
            CONTRACT,
            "--solc",
            solc,
            "--namespace",
            source_ast["namespace"],
            "--body-only",
        ],
        checkout,
        env,
        capture=True,
    ).decode()
    header, _, old = pinned_ast.read_text().partition("\n")
    if not header.startswith("-- Generated"):
        raise ValueError("the pinned Events AST has no generator header")

    def without_path(text):
        return [
            line
            for line in text.splitlines()
            if not line.startswith("def importedSourceName : ")
        ]

    generated = generic.source_lean(fresh).partition("\n")[2]
    if without_path(old) != without_path(generated):
        raise ValueError(
            "the pinned Events AST differs from the freshly imported source"
        )
    return sha_file(pinned_ast)


def export(src, solar):
    root = src.parent
    plain, error = generic.solar_runtime(solar, src.name, CONTRACT, cwd=root)
    if not plain:
        raise ValueError(f"Solar did not emit Events runtime: {error}")
    exported, error = generic.solar_runtime(
        solar,
        src.name,
        CONTRACT,
        ["-Zemit-lean-stages=gen", f"-Zlean-stages-namespace=SolarTV.Export.{NAME}"],
        cwd=root,
    )
    if exported != plain:
        raise ValueError(f"stage export did not reproduce Events runtime: {error}")
    runtime_sha = sha(bytes.fromhex(plain))
    (root / "bytecode.hex").write_text(plain + "\n")
    gen = root / "gen" / CONTRACT
    manifest_path = gen / "manifest.json"
    manifest = json.loads(manifest_path.read_text())
    if (
        manifest["bytecode"] != plain
        or manifest["bytecode_sha256"] != runtime_sha
        or manifest["sources"] != [{"path": src.name, "sha256": sha_file(src)}]
        or not manifest["stages"]
        or any(sha_file(gen / s["file"]) != s["sha256"] for s in manifest["stages"])
    ):
        raise ValueError("the Events stage manifest differs from the fresh artifacts")
    return gen, plain, runtime_sha, manifest


def build_proof(checkout, src, gen, plain, runtime_sha, verify, shape, env, memory):
    root = src.parent

    def script(file, *args):
        command([sys.executable, HERE / file, *args], checkout, env)

    lake = ["lake", "-R", f"-KleanMemory={memory}", "build"]

    def build(*modules):
        command([*lake, *[f"+{mod}:olean" for mod in modules]], checkout, env)

    script(
        "certify.py",
        gen,
        "--gen-module",
        f"{NAME}.gen.{CONTRACT}",
        "--proof-dir",
        root / "Proofs",
        "--proof-module",
        f"{NAME}.Proofs",
        "--namespace",
        "SolarTV.Milestone.EventsNative",
        "--label",
        NAME,
        "--loops",
        "0",
        "--heartbeats",
        "2000000",
    )
    stages = shape_gen.last_stage((root / "Proofs/Stages.lean").read_text())
    evm = gen / ("Evm" + stages["last"][3:] + ".lean")
    gas = generic.loop_checker_gas(
        evm.read_text(), bytes.fromhex(plain), stages["fuel"]
    )
    shape["gas"] = f"fun _ => {gas}"
    shape_path = root / "shape.json"
    shape_path.write_text(json.dumps(shape, indent=2) + "\n")

    spec = gen / "Spec.lean"
    spec_module = f"{NAME}.gen.{CONTRACT}.Spec"
    spec_ns = f"Certified.{spec_module}"
    command(
        [
            verify,
            "--emit-lean-spec",
            spec,
            "--lean-spec-module",
            spec_ns,
            "--lean-spec-bytecode-sha256",
            runtime_sha,
            src.name,
        ],
        root,
        env,
    )
    script(
        "export_check.py",
        "spec",
        spec,
        spec_ns,
        "--source",
        src,
        "--contract",
        CONTRACT,
        "--bytecode-sha256",
        runtime_sha,
    )
    core = shape["generic"]["lowering"]
    build(
        core,
        spec_module,
        "Verify.VC.Model",
        "Verify.Spec.Tree",
        "Verify.Spec.TreeMap",
        "Verify.Spec.TreeMapNested",
        "Verify.Spec.TreeIn",
        "Verify.Spec.TreeSucceeds",
        "Verify.Spec.TreeSucceedsTry",
        "Verify.VC.KernelIdx",
    )
    bridge = root / "SpecConnect.lean"
    script(
        "spec_connect.py",
        "--core-module",
        core,
        "--namespace",
        shape["generic"]["ns"],
        "--spec-module",
        spec_module,
        "--bundle",
        f"{spec_ns}.{CONTRACT}",
        "--module-name",
        f"{NAME}.SpecConnect",
        "--out",
        bridge,
        "--using",
        f"{shape['generic']['ns']}.digest_eq",
        "--lean",
        f"lake env lean -M {memory}",
        "--cwd",
        checkout,
    )
    script(
        "shape_gen.py",
        shape_path,
        "--name",
        NAME,
        "--certified",
        root.parent,
        "--out",
        root / "Shape.lean",
    )
    script(
        "final.py",
        shape_path,
        "--name",
        NAME,
        "--contract",
        CONTRACT,
        "--hex",
        plain,
        "--out",
        root / "Final.lean",
        "--statement-out",
        root / "Statement.lean",
        "--record",
        root / "final.json",
    )
    build(f"{NAME}.Statement", "Certify.Audit")
    build(f"{NAME}.Final")
    return {
        "gas_bound": gas,
        "spec_sha256": sha_file(spec),
        "bridge_sha256": sha_file(bridge),
    }


def cross_check(args, checkout, source, plain, solc, solc_sha, env):
    out = args.out / "evm2.json"
    command(
        [
            args.diff,
            "check",
            "--source",
            source,
            "--contract",
            CONTRACT,
            "--lean-dir",
            checkout,
            "--solc",
            solc,
            "--solc-sha256",
            solc_sha,
            "--solar",
            args.solar,
            "--solar-runtime",
            plain,
            "--work",
            args.out / "diff-work",
            "--out",
            out,
        ],
        checkout,
        env,
    )
    report = json.loads(out.read_text())
    if (
        report["engine"] != "evm2"
        or report["verdict"] != "agree"
        or report["contract"] != CONTRACT
        or report["source_sha256"] != sha_file(source)
        or report["solc_sha256"] != solc_sha
        or report["solar_runtime_sha256"] != sha(bytes.fromhex(plain))
        or report["solar_runtime_overridden"] is not True
        or report["solar_deployed_runtime_matches"] is not True
        or report["compared"] <= 0
        or report["divergences"]
        or report["deployment"]["divergences"]
    ):
        raise ValueError("EVM2 did not check these source and runtime bytes")
    return {
        "report": str(out),
        "report_sha256": sha_file(out),
        "compared": report["compared"],
    }


def certify(args):
    if sys.platform != "darwin":
        raise ValueError("native Events replay requires macOS Seatbelt")
    pin = (HERE / "solidity-lean.rev").read_text().strip()
    base = args.lean_dir
    if generic.git(base, "rev-parse", "HEAD") != pin:
        raise ValueError("solidity-lean HEAD differs from the certification pin")
    generic.git(base, "diff", "--quiet", "HEAD", "--")
    solc = spec_connect.pinned_solc(base, str(args.solc))
    if isinstance(solc, str):
        raise ValueError(solc)

    env = dict(
        os.environ,
        LEAN_NUM_THREADS="1",
        CERTIFY_LAKE_JOBS="1",
        SOLAR_VERIFY_Z3=str(args.z3),
        CONTEST_DISABLE_CACHE="1",
    )
    out = args.out
    out.mkdir(parents=True)
    checkout = out / "solidity-lean"
    generic.git(base, "clone", "--quiet", "--shared", str(base), str(checkout))
    generic.git(checkout, "checkout", "--quiet", "--detach", pin)
    cache = args.cache or base
    command(["cp", "-cR", cache / ".lake", checkout / ".lake"], out, env)
    for package in ("vendor/evmyul", "vendor/evm-interaction"):
        build_cache = cache / package / ".lake"
        if build_cache.is_dir():
            command(["cp", "-cR", build_cache, checkout / package / ".lake"], out, env)
    certified = checkout / "Certified"
    pinned = certified / "events"
    root = certified / NAME
    root.mkdir()
    source = root / "events.sol"
    shutil.copyfile(pinned / source.name, source)
    shape = json.loads((pinned / "shape.json").read_text())
    source_ast = check_source(checkout, source, shape["source_ast"], args.solc, env)
    # The pinned framework imports the historical Events proof. Keep its modules
    # intact and instantiate the lowering recipe against the fresh stage instead.
    old_core = shape["generic"]["lowering"]
    old_ns = shape["generic"]["ns"]
    fresh_core = f"{NAME}.Lowering"
    fresh_ns = f"Certified.{fresh_core}"
    shape = json.loads(
        json.dumps(shape)
        .replace(old_core, fresh_core)
        .replace(old_ns, fresh_ns)
        .replace("events.Shape", f"{NAME}.Shape")
        .replace("Certified.events.gen.", f"Certified.{NAME}.gen.")
    )
    shape["export_ns"] = f"SolarTV.Export.{NAME}.{CONTRACT}"
    lowerer = checkout.joinpath(*old_core.split(".")).with_suffix(".lean")
    (root / "Lowering.lean").write_text(
        lowerer.read_text()
        .replace("events.gen.Events.Stage0", f"{NAME}.gen.Events.Stage0")
        .replace("SolarTV.Export.Events", shape["export_ns"])
        .replace(old_ns, fresh_ns)
    )
    generic.declare_lean_lib(
        checkout / "lakefile.lean",
        NAME,
        f'\nlean_lib «{NAME}» where\n  srcDir := "Certified"\n  globs := #[.submodules `{NAME}]\n',
    )
    gen, plain, runtime_sha, manifest = export(source, args.solar)
    print(f"Events stage export agrees on {len(plain) // 2} runtime bytes.", flush=True)
    proof = build_proof(
        checkout,
        source,
        gen,
        plain,
        runtime_sha,
        args.solar_verify,
        shape,
        env,
        args.memory_mb,
    )
    audit = NativeAudit(checkout, env, args.memory_mb, out / "commands.log")
    print(
        f"Lean checked Certified.{NAME}.Final.final. Replaying its closure.", flush=True
    )
    replay = audit.replay(NAME, plain, None)
    print(
        f"Replayed {replay['closure']} constants. Running the EVM2 cross-check.",
        flush=True,
    )
    diff = cross_check(args, checkout, source, plain, args.solc, solc[2], env)
    record = {
        "contract": CONTRACT,
        "source": str(source),
        "source_sha256": sha_file(source),
        "source_ast_sha256": source_ast,
        "solidity_lean": pin,
        "solc_sha256": solc[2],
        "solar_sha256": sha_file(args.solar),
        "solar_verify_sha256": sha_file(args.solar_verify),
        "runtime": str(root / "bytecode.hex"),
        "runtime_bytes": len(plain) // 2,
        "runtime_sha256": runtime_sha,
        "manifest_sha256": sha_file(gen / "manifest.json"),
        "stages": manifest["stages"],
        "proof": proof,
        "replay": replay,
        "evm2": diff | {"tool_sha256": sha_file(args.diff)},
    }
    receipt = out / "record.json"
    receipt.write_text(json.dumps(record, indent=2) + "\n")
    print(f"NATIVE-CERTIFIED Events. {receipt}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("lean-dir", "solar", "solar-verify", "solc", "z3", "diff", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--memory-mb", type=int, default=12000)
    args = parser.parse_args()
    if args.memory_mb <= 0:
        parser.error("--memory-mb must be positive")
    try:
        for name, value in vars(args).items():
            if isinstance(value, Path):
                setattr(args, name, value.resolve(strict=name != "out"))
        certify(args)
    except (
        OSError,
        ValueError,
        subprocess.SubprocessError,
        generic.Failed,
        generic.Blocked,
        loop_final.Refused,
    ) as error:
        parser.exit(1, f"native Events certification: {error}\n")


if __name__ == "__main__":
    main()
