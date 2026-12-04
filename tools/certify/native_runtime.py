#!/usr/bin/env python3
"""Certify a pinned Solidity example on macOS and cross-check its runtime."""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import generic
import loop_final
import shape_blocks
import shape_gen
import spec_connect
from native_counter import HERE, command, sha, sha_file
from native_while_sum import NativeAudit

HEARTBEATS = {"Events": 2_000_000, "Bank": 8_000_000}


def check_source(checkout, src, source_ast, solc, env):
    """Bind the reviewed lowering recipe to the AST from the current source bytes."""
    contract = source_ast["contract"]
    pinned_ast = checkout / source_ast["file"]
    fresh = command(
        [
            sys.executable,
            checkout / "scripts/solc_ast_to_lean_source.py",
            src,
            "--contract",
            contract,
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
        raise ValueError(f"the pinned {contract} AST has no generator header")

    def without_path(text):
        return [
            line
            for line in text.splitlines()
            if not line.startswith("def importedSourceName : ")
        ]

    generated = generic.source_lean(fresh).partition("\n")[2]
    if without_path(old) != without_path(generated):
        raise ValueError(
            f"the pinned {contract} AST differs from the freshly imported source"
        )
    return sha_file(pinned_ast)


def export(src, solar, contract):
    root = src.parent
    name = root.name
    plain, error = generic.solar_runtime(solar, src.name, contract, cwd=root)
    if not plain:
        raise ValueError(f"Solar did not emit {contract} runtime: {error}")
    exported, error = generic.solar_runtime(
        solar,
        src.name,
        contract,
        ["-Zemit-lean-stages=gen", f"-Zlean-stages-namespace=SolarTV.Export.{name}"],
        cwd=root,
    )
    if exported != plain:
        raise ValueError(f"stage export did not reproduce {contract} runtime: {error}")
    runtime_sha = sha(bytes.fromhex(plain))
    (root / "bytecode.hex").write_text(plain + "\n")
    gen = root / "gen" / contract
    manifest_path = gen / "manifest.json"
    manifest = json.loads(manifest_path.read_text())
    if (
        manifest["bytecode"] != plain
        or manifest["bytecode_sha256"] != runtime_sha
        or manifest["sources"] != [{"path": src.name, "sha256": sha_file(src)}]
        or not manifest["stages"]
        or any(sha_file(gen / s["file"]) != s["sha256"] for s in manifest["stages"])
    ):
        raise ValueError(
            f"the {contract} stage manifest differs from the fresh artifacts"
        )
    return gen, plain, runtime_sha, manifest


def build_proof(checkout, src, gen, plain, runtime_sha, verify, shape, env, memory):
    root = src.parent
    name = root.name
    contract = shape["source_ast"]["contract"]

    def script(file, *args):
        command([sys.executable, HERE / file, *args], checkout, env)

    lake = ["lake", "-R", f"-KleanMemory={memory}", "build"]

    def build(*modules):
        command([*lake, *[f"+{mod}:olean" for mod in modules]], checkout, env)

    script(
        "certify.py",
        gen,
        "--gen-module",
        f"{name}.gen.{contract}",
        "--proof-dir",
        root / "Proofs",
        "--proof-module",
        f"{name}.Proofs",
        "--namespace",
        f"SolarTV.Milestone.{contract}Native",
        "--label",
        name,
        "--loops",
        "0",
        "--heartbeats",
        str(HEARTBEATS[contract]),
    )
    stages = shape_gen.last_stage((root / "Proofs/Stages.lean").read_text())
    evm = gen / ("Evm" + stages["last"][3:] + ".lean")
    gas = generic.loop_checker_gas(
        evm.read_text(), bytes.fromhex(plain), stages["fuel"]
    )
    shape["gas"] = f"fun _ => {gas}"
    shape_path = root / "shape.json"
    shape_path.write_text(json.dumps(shape, indent=2) + "\n")

    proof = {"gas_bound": gas}
    if shape["kind"] == "certified":
        spec = gen / "Spec.lean"
        spec_module = f"{name}.gen.{contract}.Spec"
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
            contract,
            "--bytecode-sha256",
            runtime_sha,
        )
        connection = shape_blocks.SpecConnect.decode(shape["generic"])
        bridge_options = connection.args()[2:]
        bridge_imports = list(connection.imports)
        if contract == "Bank":
            shutil.copyfile(HERE / "BankSpecProof.lean", root / "BankSpecProof.lean")
            bank_proof = f"{name}.BankSpecProof"
            bridge_options += ["--bank-proof", "--import", bank_proof]
            bridge_imports.append(bank_proof)
        build(
            connection.core,
            spec_module,
            "Verify.VC.Model",
            "Verify.Spec.Tree",
            "Verify.Spec.TreeMap",
            "Verify.Spec.TreeMapNested",
            "Verify.Spec.TreeIn",
            "Verify.Spec.TreeSucceeds",
            "Verify.Spec.TreeSucceedsTry",
            "Verify.VC.KernelIdx",
            *bridge_imports,
        )
        bridge = root / "SpecConnect.lean"
        script(
            "spec_connect.py",
            "--core-module",
            connection.core,
            "--namespace",
            connection.ns,
            "--spec-module",
            spec_module,
            "--bundle",
            f"{spec_ns}.{contract}",
            "--module-name",
            f"{name}.SpecConnect",
            "--out",
            bridge,
            *bridge_options,
            "--lean",
            f"lake env lean -M {memory}",
            "--cwd",
            checkout,
        )
        proof.update(spec_sha256=sha_file(spec), bridge_sha256=sha_file(bridge))
    script(
        "shape_gen.py",
        shape_path,
        "--name",
        name,
        "--certified",
        root.parent,
        "--out",
        root / "Shape.lean",
    )
    script(
        "final.py",
        shape_path,
        "--name",
        name,
        "--contract",
        contract,
        "--hex",
        plain,
        "--out",
        root / "Final.lean",
        "--statement-out",
        root / "Statement.lean",
        "--record",
        root / "final.json",
    )
    build(f"{name}.Statement", "Certify.Audit")
    build(f"{name}.Final")
    return proof


def cross_check(args, checkout, source, plain, solc, solc_sha, env):
    contract = args.contract
    out = args.out / "evm2.json"
    command(
        [
            args.diff,
            "check",
            "--source",
            source,
            "--contract",
            contract,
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
        or report["contract"] != contract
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
    contract = args.contract
    slug = contract.lower()
    name = f"{slug}_native"
    if sys.platform != "darwin":
        raise ValueError("native runtime replay requires macOS Seatbelt")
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
    pinned = certified / slug
    root = certified / name
    root.mkdir()
    source = root / f"{slug}.sol"
    shutil.copyfile(pinned / source.name, source)
    shape = json.loads((pinned / "shape.json").read_text())
    if args.tier == "compiled":
        for key in ("allowed_export", "spec_export", "nonvacuous"):
            del shape[key]
        shape["generic"].pop("spec_connect")
        shape.update(kind="compiled", env=[], spec="Source-to-runtime refinement.")
        shape["spec_modules"] = [shape["generic"]["lowering"], "Verify.ShapeGeneric"]
        shape["excluded"] = [
            item
            for item in shape["excluded"]
            if not item.startswith(("spec:", "assumption "))
        ]
    source_ast = check_source(checkout, source, shape["source_ast"], args.solc, env)
    # The pinned framework imports the historical proof. Keep its modules
    # intact and instantiate the lowering recipe against the fresh stage instead.
    old_core = shape["generic"]["lowering"]
    old_ns = shape["generic"]["ns"]
    fresh_core = f"{name}.Lowering"
    fresh_ns = f"Certified.{fresh_core}"
    shape = json.loads(
        json.dumps(shape)
        .replace(old_core, fresh_core)
        .replace(old_ns, fresh_ns)
        .replace(f"{slug}.Shape", f"{name}.Shape")
        .replace(f"Certified.{slug}.gen.", f"Certified.{name}.gen.")
    )
    shape["export_ns"] = f"SolarTV.Export.{name}.{contract}"
    lowerer = checkout.joinpath(*old_core.split(".")).with_suffix(".lean")
    (root / "Lowering.lean").write_text(
        lowerer.read_text()
        .replace(f"{slug}.gen.{contract}.Stage0", f"{name}.gen.{contract}.Stage0")
        .replace(f"SolarTV.Export.{contract}", shape["export_ns"])
        .replace(old_ns, fresh_ns)
    )
    generic.declare_lean_lib(
        checkout / "lakefile.lean",
        name,
        f'\nlean_lib «{name}» where\n  srcDir := "Certified"\n  globs := #[.submodules `{name}]\n',
    )
    gen, plain, runtime_sha, manifest = export(source, args.solar, contract)
    print(
        f"{contract} stage export agrees on {len(plain) // 2} runtime bytes.",
        flush=True,
    )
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
        f"Lean checked Certified.{name}.Final.final. Replaying its closure.", flush=True
    )
    replay = audit.replay(
        name, plain, None, bank_mapping=contract == "Bank" and args.tier == "certified"
    )
    print(
        f"Replayed {replay['closure']} constants. Running the EVM2 cross-check.",
        flush=True,
    )
    diff = cross_check(args, checkout, source, plain, args.solc, solc[2], env)
    record = {
        "contract": contract,
        "tier": args.tier,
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
    print(f"NATIVE-{args.tier.upper()} {contract}. {receipt}", flush=True)


def main(default_contract=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--contract",
        choices=HEARTBEATS,
        default=default_contract,
        required=default_contract is None,
    )
    for option in ("lean-dir", "solar", "solar-verify", "solc", "z3", "diff", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument(
        "--tier", choices=("certified", "compiled"), default="certified"
    )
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
        parser.exit(1, f"native {args.contract} certification: {error}\n")


if __name__ == "__main__":
    main()
