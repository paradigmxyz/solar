#!/usr/bin/env python3
"""Prepare and verify the pinned Solady WETH deposit, receive, and transfer paths on macOS."""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import gen_ctxgas
import generic
import loop_cuts
import spec_connect
from native_counter import (
    HERE,
    command,
    copy_build_cache,
    pinned_checkout,
    sha,
    sha_file,
)
from native_while_sum import NativeAudit

SYMBOLIC_NAME = "WETHSymbolic"
CONTRACT = "WETH"
UNIT = "src/tokens/WETH.sol"
ARCHIVE = "testdata/Solady.sol"
PIN = "4295800f0a12ce5d839daf29f3313f31f7d9e315a6b03c09d10003d853fd1111"
ERC20_SHA256 = "0b96ce470f2ab3facccaa56c7aa9dd244dffb967ac9331f0747b5ad1c68f203d"
WETH_SHA256 = "0877e6516286a9afd60eac6700f5c032a0df1f9228bffa8763cf093ec6652bf0"
FLAT_SHA256 = "512ba9ee19eb9cff0203e710db85d151f200d3f9ce70dac58a37688acc54dc20"
# The blocks of evm11 outside the loop checker's fragment: each is unreachable from
# the receive route, the deposit selector, and the transfer selector.
SKIP = ",".join(
    str(i) for i in range(36) if i not in {0, 1, 2, 4, 5, 7, 8, 12, 21, 22, 35}
)
MARKER = re.compile(r"^// (src/[^\n]+)\n", re.MULTILINE)


def _section(text, name):
    matches = list(MARKER.finditer(text))
    for i, match in enumerate(matches):
        if match.group(1) != name:
            continue
        end = matches[i + 1].start() if i + 1 < len(matches) else len(text)
        return text[match.end() : end].lstrip("\n").rstrip("\n") + "\n"
    raise ValueError(f"{name} is missing from the pinned Solady snapshot")


def extract(project):
    archive = HERE.parent.parent / ARCHIVE
    if sha_file(archive) != PIN:
        raise ValueError("the Solady snapshot differs from its pin")
    text = archive.read_text()
    header = "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.4;\n\n"
    erc20 = header + _section(text, "src/tokens/ERC20.sol")
    weth = (
        header
        + 'import {ERC20} from "./ERC20.sol";\n\n'
        + _section(text, "src/tokens/WETH.sol")
    )
    if sha(erc20.encode()) != ERC20_SHA256 or sha(weth.encode()) != WETH_SHA256:
        raise ValueError("the Solady WETH sources differ from their pins")
    files = []
    for name, content in (
        ("src/tokens/ERC20.sol", erc20),
        (UNIT, weth),
    ):
        path = project / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content.encode())
        files.append((name, sha_file(path)))
    return dict(sorted(files))


def setup(args, env, name, pin):
    base = args.lean_dir
    pinned_checkout(base, pin, env)
    args.out.mkdir(parents=True)
    checkout = args.out / "solidity-lean"
    generic.git(base, "clone", "--quiet", "--shared", str(base), str(checkout))
    generic.git(checkout, "checkout", "--quiet", "--detach", pin)
    cache = args.cache or base
    build_cache = copy_build_cache(cache, checkout, args.out, env)
    command(
        [
            "lake",
            "-R",
            f"-KleanMemory={args.memory_mb}",
            "build",
            "+Certify.Audit:olean",
        ],
        checkout,
        env,
    )
    root = checkout / "Certified" / name
    root.mkdir()
    generic.declare_lean_lib(
        checkout / "lakefile.lean",
        name,
        f'\nlean_lib «{name}» where\n  srcDir := "Certified"\n  globs := #[.submodules `{name}]\n',
    )
    return checkout, root, build_cache


def solc_runtime(solc, unit, cwd, env):
    """The deployed runtime solc emits for `unit` under the pin's Osaka settings."""
    output = command(
        [
            solc,
            "--combined-json",
            "bin-runtime",
            "--metadata-hash",
            "none",
            "--evm-version",
            "osaka",
            unit,
        ],
        cwd,
        env,
        capture=True,
    )
    contracts = json.loads(output)["contracts"]
    key = next(key for key in contracts if key.endswith(":" + CONTRACT))
    return contracts[key]["bin-runtime"]


def keccak(hex_data):
    return subprocess.check_output(
        ["cast", "keccak", "0x" + hex_data], text=True
    ).strip()


def selector_tables(project, solc, env):
    abi_doc = json.loads(
        command(
            [solc, "--combined-json", "abi,hashes", "--evm-version", "osaka", UNIT],
            project,
            env,
            capture=True,
        )
    )
    selectors = {}
    events = {}
    for artifact in abi_doc["contracts"].values():
        selectors.update({sig: f"0x{sel}" for sig, sel in artifact["hashes"].items()})
        for item in artifact["abi"]:
            if item["type"] not in ("error", "event"):
                continue
            signature = (
                f"{item['name']}({','.join(arg['type'] for arg in item['inputs'])})"
            )
            digest = keccak(signature.encode().hex())
            if item["type"] == "event":
                events[signature] = digest
            else:
                selectors[signature] = digest[:10]
    return generic.kernel_table(
        *generic.SELECTOR_TABLE, sorted(selectors.items())
    ) + generic.kernel_table(*generic.DIGEST_TABLE, sorted(events.items()))


def cross_check(args, checkout, solc_sha, env):
    project = args.out / "solady"
    files = extract(project)
    flat = args.out / "WETH.flattened.sol"
    flat.write_bytes(
        command(
            ["forge", "flatten", "--root", str(project), UNIT],
            project,
            env,
            capture=True,
        )
    )
    if sha_file(flat) != FLAT_SHA256:
        raise ValueError("forge flatten output differs from the pinned WETH source")
    project_runtime = solc_runtime(args.solc, UNIT, project, env)
    flat_runtime = solc_runtime(args.solc, flat.name, args.out, env)
    if project_runtime != flat_runtime:
        raise ValueError("forge flatten output is not the pinned WETH project")
    export = [
        f"-Zemit-lean-stages={args.out / 'stages'}",
        f"-Zlean-stages-namespace=SolarTV.Export.{SYMBOLIC_NAME}",
    ]
    runtime = command(
        [args.solar, UNIT, *generic.OPTIONS, "--emit=bin-runtime", *export],
        project,
        env,
        capture=True,
    )
    hex_code = json.loads(runtime)["contracts"][f"{UNIT}:{CONTRACT}"]["bin-runtime"]
    report_path = args.out / "evm2.json"
    command(
        [
            args.diff,
            "check",
            "--solady-weth-matrix",
            "--source",
            project / UNIT,
            "--project-root",
            project,
            "--lean-source",
            flat,
            "--contract",
            CONTRACT,
            "--lean-dir",
            checkout,
            "--solar",
            args.solar,
            "--solar-runtime",
            hex_code,
            "--solc",
            args.solc,
            "--solc-sha256",
            solc_sha,
            "--fuel",
            "4096",
            "--work",
            args.out / "diff-work",
            "--out",
            report_path,
        ],
        project,
        env,
    )
    report = json.loads(report_path.read_bytes())
    sequence = report["sequence"]
    checked = {(step["function"], step["expected"]["success"]) for step in sequence}
    required = {
        ("deposit()", True),
        ("deposit()", False),
        ("receive()", True),
        ("receive()", False),
        ("transfer(address,uint256)", True),
        ("transfer(address,uint256)", False),
    }
    if not required <= checked:
        raise ValueError(
            "the EVM2 matrix is missing a deposit, receive, or transfer outcome"
        )
    if (
        report["engine"] != "evm2"
        or report["contract"] != CONTRACT
        or report["verdict"] != "agree"
        or report["compared"] != len(sequence)
        or report["source_sha256"] != files[UNIT]
        or report["solc_sha256"] != solc_sha
        or report["solar_runtime_sha256"] != sha(bytes.fromhex(hex_code))
        or not report["solar_deployed_runtime_matches"]
        or not report["solar_runtime_overridden"]
        or report["divergences"]
        or report["deployment"]["divergences"]
    ):
        raise ValueError(
            "the EVM2 report does not attest the emitted runtime and observations"
        )
    (args.out / "runtime.hex").write_text(hex_code + "\n")
    return flat, hex_code, report, files


def import_source(root, flat, name, checkout, solc, env):
    ns = f"Certified.{name}"
    imported = command(
        [
            sys.executable,
            checkout / "scripts/solc_ast_to_lean_source.py",
            flat,
            "--contract",
            CONTRACT,
            "--namespace",
            f"{ns}.Src",
            "--body-only",
            "--solc",
            solc,
        ],
        root,
        env,
        capture=True,
    ).decode()
    (root / "Source.lean").write_text(generic.source_lean(imported))


def symbolic_backend(root, export, hex_code):
    """Bind the symbolic backend theorem to this compiler's final stage and runtime."""
    manifest = gen_ctxgas.Manifest.load(export)
    if manifest.bytecode.hex() != hex_code:
        raise ValueError("symbolic export differs from the emitted runtime")
    for mod in ("Bytecode", "Evm11"):
        shutil.copyfile(export / f"{mod}.lean", root / f"{mod}.lean")
    context, info = gen_ctxgas.generate(
        export, SYMBOLIC_NAME, CONTRACT, "evm11", skip=SKIP
    )
    if info.top != 64 or not info.env or info.reads:
        raise ValueError("the WETH context certificate changed shape")
    (root / "Context.lean").write_text(context)
    shutil.copyfile(HERE / "WETHBackendStatement.lean", root / "Statement.lean")
    shutil.copyfile(HERE / "WETHTokenProofs.lean", root / "TokenProofs.lean")
    shutil.copyfile(HERE / "WETHBackend.lean", root / "Final.lean")


def symbolic_source(root, flat, project, checkout, solc, env):
    """Import the source and install the proved rules at the pinned model revision."""
    sources = HERE / "weth-source"
    import_source(root, flat, SYMBOLIC_NAME, checkout, solc, env)
    for name in (
        "Trees",
        "TreeBehavior",
        "SourceChecks",
        "SourceStatement",
        "SourceFinal",
    ):
        shutil.copyfile(sources / f"{name}.lean", root / f"{name}.lean")
    model = (sources / "SourceModel.lean").read_text()
    model = model.replace(
        "-- GENERATED SELECTOR AND TOPIC TABLES", selector_tables(project, solc, env)
    )
    (root / "SourceModel.lean").write_text(model)


def certify(args):
    if sys.platform != "darwin":
        raise ValueError("native Solady WETH replay requires macOS Seatbelt")
    env = dict(
        os.environ,
        LEAN_NUM_THREADS="1",
        CERTIFY_LAKE_JOBS="1",
        CONTEST_DISABLE_CACHE="1",
        FOUNDRY_OFFLINE="true",
    )
    pin = (HERE / "solidity-lean.rev").read_text().strip()
    solc = spec_connect.pinned_solc(args.lean_dir, str(args.solc), revision=pin)
    if isinstance(solc, str):
        raise ValueError(solc)
    if args.symbolic_backend and args.symbolic_source:
        raise ValueError("choose one of --symbolic-backend and --symbolic-source")
    source = not args.symbolic_backend
    checkout, root, build_cache = setup(args, env, SYMBOLIC_NAME, pin)
    memory = str(args.memory_mb)
    lake = ["lake", "-R", f"-KleanMemory={memory}", "build"]
    command(
        ["git", "apply", HERE / "erc20-source" / "solidity-lean.patch"],
        checkout,
        env,
    )
    command(
        [
            *lake,
            "SolidCore.Refinement.Statement",
            "SolidCore.Refinement.Generic.StageFrom",
            "+Certify.Audit:olean",
        ],
        checkout,
        env,
    )
    flat, hex_code, report, files = cross_check(args, checkout, solc[2], env)
    print(f"WETH: {report['compared']} EVM2 comparisons agreed.", flush=True)
    symbolic_backend(root, args.out / "stages" / CONTRACT, hex_code)
    final = "Final"
    statement_name = "Statement"
    scope = "symbolic-mint-effects-to-runtime"
    replay_mode = "solady-weth-symbolic-backend"
    if source:
        symbolic_source(root, flat, args.out / "solady", checkout, args.solc, env)
        scope = "symbolic-solidity-to-runtime"
        replay_mode = "solady-weth-symbolic-source"
        final = "SourceFinal"
        statement_name = "SourceStatement"
    command(
        [*lake, f"+{SYMBOLIC_NAME}.{final}:olean", "+Certify.Audit:olean"],
        checkout,
        env,
    )
    audit = NativeAudit(checkout, env, args.memory_mb, args.out / "commands.log")
    changed = f"{int(hex_code[:2], 16) ^ 1:02x}" + hex_code[2:]
    script = HERE / "native_replay.lean"
    rc, stdout, stderr = audit.worker(script, replay_mode, changed)
    control = loop_cuts.certify_result(stdout).get("error", "")
    if rc != 1 or not control.startswith("fresh-byte gate:"):
        raise ValueError(f"wrong-byte replay control failed: {control or stderr}")
    rc, stdout, stderr = audit.worker(script, replay_mode, hex_code)
    replay = loop_cuts.certify_result(stdout)
    if rc != 0 or not replay.get("theorem_proofs"):
        raise ValueError(replay.get("error") or stderr or "WETH replay failed")
    replay.update(
        runtime_negative_control=control, lean_sha256=sha_file(Path(audit.lean))
    )
    receipt = {
        "contract": CONTRACT,
        "scope": scope,
        "solady_snapshot_sha256": PIN,
        "source_files": files,
        "solidcore_source_sha256": sha_file(flat),
        "flattened_source_matches_project": True,
        "solidity_lean": pin,
        **build_cache,
        "solar_sha256": sha_file(args.solar),
        "solc_sha256": solc[2],
        "runtime_sha256": sha(bytes.fromhex(hex_code)),
        "statement_sha256": sha_file(root / f"{statement_name}.lean"),
        "evm2_sha256": sha_file(args.out / "evm2.json"),
        "replay": replay,
        "solidity_lean_patch_sha256": sha_file(
            HERE / "erc20-source" / "solidity-lean.patch"
        ),
    }
    record = args.out / "record.json"
    record.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"WETH {receipt['scope']} certified and replayed. {record}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("lean-dir", "solar", "solc", "diff", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--cache", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument(
        "--symbolic-backend",
        action="store_true",
        help="prove the final EVM IR to emitted runtime for symbolic calls and run the EVM2 matrix",
    )
    modes.add_argument(
        "--symbolic-source",
        action="store_true",
        help="prove the symbolic Solidity to emitted runtime for deposit, receive, and transfer",
    )
    parser.add_argument("--memory-mb", type=int, default=10000)
    args = parser.parse_args()
    try:
        for name, value in vars(args).items():
            if isinstance(value, Path):
                setattr(args, name, value.resolve(strict=name != "out"))
        certify(args)
    except (
        ValueError,
        OSError,
        subprocess.SubprocessError,
        generic.Failed,
        gen_ctxgas.CtxGasError,
    ) as error:
        parser.exit(1, f"WETH certification: {error}\n")


if __name__ == "__main__":
    main()
