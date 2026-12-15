#!/usr/bin/env python3
"""Prepare and verify the pinned OpenZeppelin ERC20Mock sequence on macOS."""

import argparse
import gzip
import json
import os
import posixpath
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

NAME = "erc20_mock_paths"
SYMBOLIC_NAME = "ERC20Symbolic"
CONTRACT = "ERC20Mock"
UNIT = "contracts/mocks/token/ERC20Mock.sol"
ARCHIVE = "testdata/projects/openzeppelin-5.6.1.json.gz"
PIN = "32e09e2f7476ae918a7a576c7f3c70e50dca5ba630e656846d00ace3666a8093"
SCENARIO = (
    ("mint(address,uint256)", 0x2000, True),
    ("transfer(address,uint256)", 0x2000, True),
    ("approve(address,uint256)", 0x2000, True),
    ("transferFrom(address,address,uint256)", 0x3000, True),
    ("transferFrom(address,address,uint256)", 0x3000, False),
    ("burn(address,uint256)", 0x2000, True),
    ("burn(address,uint256)", 0x2000, False),
)
IMPORT = re.compile(r'^import\s+[^;]*?["\']([^"\']+)["\']\s*;', re.MULTILINE)


def extract(project):
    archive = HERE.parent.parent / ARCHIVE
    if sha_file(archive) != PIN:
        raise ValueError("the OpenZeppelin archive differs from its pin")
    sources = json.loads(gzip.decompress(archive.read_bytes()))["sources"]
    pending = [UNIT]
    files = []
    while pending:
        name = pending.pop()
        path = project / name
        if path.exists():
            continue
        if not path.resolve().is_relative_to(project):
            raise ValueError("an ERC20Mock source is outside the project")
        content = sources[name]["content"]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content.encode())
        files.append((name, sha_file(path)))
        pending.extend(
            posixpath.normpath(posixpath.join(posixpath.dirname(name), dependency))
            for dependency in IMPORT.findall(content)
        )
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
    if name == NAME:
        shutil.copyfile(HERE / "ERC20MockPaths.lean", root / "Model.lean")
    return checkout, root, build_cache


def solc_runtime(solc, unit, cwd, env):
    """The deployed runtime solc emits for `unit` under the pin's Cancun settings."""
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


def cross_check(args, checkout, solc_sha, env):
    project = args.out / "openzeppelin"
    files = extract(project)
    flat = args.out / "ERC20Mock.flattened.sol"
    flat.write_bytes(command(["forge", "flatten", UNIT], project, env, capture=True))
    # The provenance checks cover the pinned project, but the proofs read forge's
    # flattened output. Compile both with the pinned solc and require the same runtime,
    # so a mis-flattened or substituted artifact cannot certify other source.
    project_runtime = solc_runtime(args.solc, UNIT, project, env)
    flat_runtime = solc_runtime(args.solc, flat.name, args.out, env)
    if project_runtime != flat_runtime:
        raise ValueError("forge flatten output is not the pinned ERC20Mock project")
    export = []
    mode = "--erc20-mock-paths"
    if args.symbolic_backend or args.symbolic_source:
        export = [
            f"-Zemit-lean-stages={args.out / 'stages'}",
            f"-Zlean-stages-namespace=SolarTV.Export.{SYMBOLIC_NAME}",
        ]
        mode = "--erc20-mock-matrix"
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
            mode,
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
    if args.symbolic_backend or args.symbolic_source:
        checked = {(step["function"], step["expected"]["success"]) for step in sequence}
        required = {(function, success) for function, _, success in SCENARIO} | {
            ("transfer(address,uint256)", False),
            ("approve(address,uint256)", False),
            ("mint(address,uint256)", False),
            ("burn(address,uint256)", False),
        }
        if not required <= checked:
            raise ValueError("the EVM2 matrix is missing a required success or revert")
    else:
        scenarios = tuple(
            (
                step["function"],
                int(step["call"]["caller"], 16),
                step["expected"]["success"],
            )
            for step in sequence
        )
        if scenarios != SCENARIO:
            raise ValueError(
                "the EVM2 report does not attest the five required observations"
            )
        storage = report["deployment"]["solidcore"]
        for step in sequence:
            if step["call"]["storage"] != storage:
                raise ValueError(
                    "the sequence step does not start from the previous storage"
                )
            storage = step["expected"]["storage"]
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


def words(items):
    return "[" + ", ".join(f"0x{item:x}" for item in items) + "]"


def bytes_term(hex_data):
    return words(bytes.fromhex(hex_data.removeprefix("0x")))


def storage_term(items):
    entries = [item.split(":") for item in items]
    return "[" + ", ".join(f"(0x{k}, 0x{v})" for k, v in entries) + "]"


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


def statement(root, flat, hex_code, report, checkout, solc, env):
    ns = f"Certified.{NAME}"
    import_source(root, flat, NAME, checkout, solc, env)
    steps = []
    for i, row in enumerate(report["sequence"]):
        call, observed = row["call"], row["expected"]
        logs = ", ".join(
            f"({words(int(topic, 16) for topic in topics)}, {bytes_term(data)})"
            for topics, data in observed["logs"]
        )
        steps.append(
            f"def step{i} : Step :=\n"
            f"  ⟨{call['caller']}, {bytes_term(call['calldata'])},\n"
            f"    ⟨{str(observed['success']).lower()}, {bytes_term(observed['output'])},"
            f" [{logs}], {storage_term(observed['storage'])}⟩⟩\n"
        )
    (root / "Statement.lean").write_text(
        f"""import {NAME}.Source
import {NAME}.Model

namespace {ns}

open SolarTV.ERC20MockPaths
open SolidCore.Solidity

def runtimeBytes : List Nat := {bytes_term(hex_code)}
def code : ByteArray := bytes runtimeBytes
def initial : SlotValues := {storage_term(report["deployment"]["solidcore"])}

{"".join(steps)}
def steps : List Step := [{", ".join(f"step{i}" for i in range(len(steps)))}]

def contract? := TypeCheck.CheckedInput.contract {ns}.Src.importedSourceUnit "ERC20Mock"

def sourceRun (initial : SlotValues) (step : Step) : Option Observation :=
  match contract? with
  | .ok contract => source contract initial step
  | .error _ => none

def Statement : Prop :=
  code.data.toList.map UInt8.toNat = runtimeBytes ∧
    agrees sourceRun initial steps ∧ agrees (target code) initial steps

end {ns}
"""
    )


def keccak(hex_data):
    return subprocess.check_output(
        ["cast", "keccak", "0x" + hex_data], text=True
    ).strip()


def word_hex(value):
    return f"{value:064x}"


def hash_inputs(hex_code):
    owner = SCENARIO[0][1]
    spender = SCENARIO[3][1]
    recipient = 0x4000
    outer = word_hex(owner) + word_hex(1)
    return [
        hex_code,
        "",
        word_hex(owner) + word_hex(0),
        word_hex(recipient) + word_hex(0),
        outer,
        word_hex(spender) + keccak(outer)[2:],
    ]


def hashes(root, checkout, hex_code, env, memory):
    keys = hash_inputs(hex_code)
    ns = f"Certified.{NAME}"
    # The trace merely proposes concrete states. Each block is rechecked below.
    defs = "".join(
        f"def key{i} : ByteArray := "
        + ("code\n" if i == 0 else f"bytes {bytes_term(key)}\n")
        for i, key in enumerate(keys)
    )
    header = f"""import {NAME}.Statement
import SolidCore.Refinement.KernelRfl

namespace {ns}

open SolarTV.ERC20MockPaths EthLib.Cryptography.Hash.Keccak
set_option Elab.async false
set_option maxRecDepth 100000

{defs}
"""
    trace = root / "HashTrace.lean"
    trace.write_text(
        header
        + f"""def laneWords (s : State) : List UInt64 :=
  [{", ".join(f"s.a{i}" for i in range(25))}]
#eval do
  for (key, index) in ([{", ".join(f"key{i}" for i in range(len(keys)))}] : List ByteArray).zipIdx do
    let mut state := State.zero
    for i in [:blockCount RATE (ByteArray.size key)] do
      state := keccakF (Internal.absorbBlock RATE state (pad RATE key) (i * RATE))
      IO.println (s!"{{index}}:{{i}}:" ++ String.intercalate "," ((laneWords state).map toString))

end {ns}
"""
    )
    states = [[] for _ in keys]
    raw_trace = command(
        ["lake", "env", "lean", "-M", memory, trace], checkout, env, capture=True
    ).decode()
    for line in raw_trace.splitlines():
        index, block, row = line.split(":")
        lanes = [int(word) for word in row.split(",")]
        if len(lanes) != 25 or int(block) != len(states[int(index)]):
            raise ValueError("malformed requested Keccak trace")
        states[int(index)].append(lanes)

    proof = [header, "set_option linter.unusedSimpArgs false\n"]
    outputs = [keccak(key) for key in keys]
    for i, (key, blocks, digest) in enumerate(zip(keys, states, outputs, strict=True)):
        if len(blocks) != len(bytes.fromhex(key)) // 136 + 1:
            raise ValueError("the proposed Keccak trace omits blocks")
        proof.append(f"def pad{i} := pad RATE key{i}\n")
        proof.append(
            f"def digest{i} : Vector UInt8 DIGEST_LEN := #v{bytes_term(digest)}\n"
        )
        last = "State.zero"
        equations = []
        for j, lanes in enumerate(blocks):
            name = f"block{i}_{j}"
            absorb = f"keccakF (Internal.absorbBlock 136 {last} pad{i} {136 * j})"
            proof.extend(
                [
                    f"def {name} : State := {absorb}\n",
                    f"def {name}Out : State := ⟨{', '.join(hex(lane) for lane in lanes)}⟩\n",
                    f"kernel_rfl {name}_eq {name} {name}Out\n",
                    f"theorem {name}_step : {absorb} = {name}Out := {name}_eq\n",
                ]
            )
            equations.append(f"{name}_step")
            last = f"{name}Out"
        proof.append(
            f"theorem digest{i}_eq : keccak256 key{i} = digest{i} := by\n"
            f"  change Internal.squeeze (Internal.absorbBlocks keccakF 136 pad{i}"
            f" {len(blocks)} 0 State.zero) = digest{i}\n"
            f"  simp only [Internal.absorbBlocks, Nat.reduceAdd, {', '.join(equations)}]\n"
            f"  all_goals rfl\n"
        )
    proof.append("def cachedHash (data : ByteArray) : Vector UInt8 DIGEST_LEN :=\n")
    proof.extend(f"  if data = key{i} then digest{i} else\n" for i in range(len(keys)))
    proof.append("  keccak256 data\n")
    proof.append(
        "theorem cachedHash_eq : keccak256 = cachedHash := by\n  funext data\n  unfold cachedHash\n"
    )
    proof.extend(
        f"  split\n  · rename_i h; rw [h]; exact digest{i}_eq\n"
        for i in range(len(keys))
    )
    proof.append(f"  · rfl\n\nend {ns}\n")
    (root / "Hashes.lean").write_text("".join(proof))
    return list(zip(keys[2:], outputs[2:], strict=True))


def jumps(root, hex_code):
    """Check the opcode scan in chunks before using the literal jump table."""
    raw = bytes.fromhex(hex_code)
    ns = f"Certified.{NAME}"
    positions = []
    destinations = set()
    pc = 0
    while pc < len(raw):
        positions.append(pc)
        byte = raw[pc]
        if byte == 0x5B:
            destinations.add(pc)
        pc += 1 + (byte - 0x5F if 0x60 <= byte <= 0x7F else 0)
    positions.append(pc)
    flags = ", ".join("true" if i in destinations else "false" for i in range(len(raw)))
    code_bytes = ", ".join(hex(byte) for byte in raw)
    output = [
        f"""import {NAME}.Statement
import Lean

namespace {ns}

open SolarTV.ERC20MockPaths EthLib.Execution.Evm
set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 0
set_option cbv.maxSteps 500000

def jumpCode : ByteArray := ⟨#[{code_bytes}]⟩
theorem jumpCode_eq : jumpCode = code := rfl
def jumpFlags : Array Bool := #[{flags}]
"""
    ]
    remaining = len(raw)
    rewrites = []
    for i, start in enumerate(range(0, len(positions) - 1, 16)):
        end = min(start + 16, len(positions) - 1)
        count = end - start
        updates = "flags"
        for pos in positions[start:end]:
            if pos in destinations:
                updates = f"({updates}).set {pos} true (by decide)"
        output.append(f"""theorem scan{i} : scanPc jumpCode {count} {positions[start]} =
    {positions[end]} := by cbv
theorem mark{i} (flags : Vector Bool jumpCode.size) :
    markJumpDestsFrom jumpCode {count} {positions[start]} flags = {updates} := by cbv
""")
        rewrites.append(
            f"  rw [show {remaining} = {count} + {remaining - count} from rfl,"
            f" mark_chunk, scan{i}, mark{i}]\n"
        )
        remaining -= count
    output.append(f"""theorem jumpFlags_eq : validJumpDestinations code = jumpFlags := by
  rw [← jumpCode_eq]
  change (markJumpDestsFrom jumpCode {len(raw)} 0 (Vector.replicate jumpCode.size false)).toArray =
    jumpFlags
{"".join(rewrites)}  rw [mark_done (code := jumpCode) (pc := {pc}) (by decide)]
  cbv

end {ns}
""")
    (root / "Jumps.lean").write_text("".join(output))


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


def generate_final(root, project, solc, source_hashes, env):
    """Compose the independent source run and the checked bytecode run per step."""
    tables = selector_tables(project, solc, env)
    ns = f"Certified.{NAME}"
    output = [
        (
            f"import {NAME}.Hashes\nimport {NAME}.Jumps\nimport SolidCore.Refinement.KernelTable\n"
            "import Verify.VC.KernelIdx\n\n"
            f"namespace {ns}\nopen SolarTV.ERC20MockPaths SolidCore.Refinement\n"
            "set_option Elab.async false\nset_option maxRecDepth 100000\n"
            "set_option maxHeartbeats 4000000\n\n"
        ),
        tables,
    ]
    word_hash = "SolidCore.Solidity.Source.keccakWord"
    for i, (key, digest) in enumerate(source_hashes):
        output.extend(
            [
                f"def wordKey{i} : List Nat := {bytes_term(key)}\n",
                f"def wordHash{i} := {word_hash} wordKey{i}\n",
                f"kernel_rfl wordHash{i}_eq wordHash{i} {digest}\n",
                f"theorem wordHash{i}_value : {word_hash} wordKey{i} = {digest} := wordHash{i}_eq\n",
            ]
        )
    output.append("def cachedWord (data : List Nat) : Nat :=\n")
    output.extend(
        f"  if data = wordKey{i} then {digest} else\n"
        for i, (_, digest) in enumerate(source_hashes)
    )
    output.extend(
        [
            f"  {word_hash} data\n",
            (
                f"theorem cachedWord_eq : {word_hash} = cachedWord := by\n"
                "  funext data\n  unfold cachedWord\n"
            ),
        ]
    )
    output.extend(
        f"  split\n  · rename_i h; rw [h]; exact wordHash{i}_value\n"
        for i in range(len(source_hashes))
    )
    output.append("  · rfl\n\n")
    initial = "initial"
    for i in range(len(SCENARIO)):
        output.append(
            f"def src{i} := sourceRun ({initial}) step{i}\n"
            f"kernel_rfl src{i}_eq src{i} (some step{i}.expected) using "
            "selector_eq digest_eq cachedWord_eq SolidCore.Verify.VC.mkIdx_eq\n"
            f"def dst{i} := boundedTargetWithFlags 1024 code jumpFlags ({initial}) step{i}\n"
            f"kernel_rfl dst{i}_eq dst{i} (some step{i}.expected) using cachedHash_eq\n"
            f"theorem step{i}_ok : target code ({initial}) step{i} = some step{i}.expected :=\n"
            f"  target_of_flags jumpFlags_eq dst{i}_eq\n\n"
        )
        initial = f"step{i}.expected.storage"
    src = ", ".join(f"src{i}_eq" for i in range(len(SCENARIO)))
    dst = ", ".join(f"step{i}_ok" for i in range(len(SCENARIO)))
    output.append(
        f"theorem final : Statement := ⟨rfl, ⟨{src}, trivial⟩, ⟨{dst}, trivial⟩⟩\n"
        f"#print axioms final\n\nend {ns}\n"
    )
    (root / "Final.lean").write_text("".join(output))


def symbolic_backend(root, export, hex_code):
    """Bind the symbolic backend theorem to this compiler's final stage and runtime."""
    manifest = gen_ctxgas.Manifest.load(export)
    if manifest.bytecode.hex() != hex_code:
        raise ValueError("symbolic export differs from the emitted runtime")
    for mod in ("Bytecode", "Evm13"):
        filename = f"{mod}.lean"
        shutil.copyfile(export / filename, root / filename)
    # These are the two dynamic string getter blocks. Lean proves no covered call reaches them.
    context, _ = gen_ctxgas.generate(
        export, SYMBOLIC_NAME, CONTRACT, "evm13", skip="7,14"
    )
    (root / "Context.lean").write_text(context)
    shutil.copyfile(HERE / "ERC20MockBackendStatement.lean", root / "Statement.lean")
    shutil.copyfile(HERE / "ERC20MockTokenProofs.lean", root / "TokenProofs.lean")
    shutil.copyfile(HERE / "ERC20MockBackend.lean", root / "Final.lean")


def symbolic_source(root, flat, checkout, solc, project, env):
    """Import the source and install the proved rules at the pinned model revision."""
    sources = HERE / "erc20-source"
    command(["git", "apply", sources / "solidity-lean.patch"], checkout, env)
    import_source(root, flat, SYMBOLIC_NAME, checkout, solc, env)
    for name in (
        "TokenTrees",
        "TokenTreeBehavior",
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
        raise ValueError("native ERC20Mock replay requires macOS Seatbelt")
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
    symbolic = args.symbolic_backend or args.symbolic_source
    name = SYMBOLIC_NAME if symbolic else NAME
    checkout, root, build_cache = setup(args, env, name, pin)
    flat, hex_code, report, files = cross_check(args, checkout, solc[2], env)
    print(f"ERC20Mock: {report['compared']} EVM2 comparisons agreed.", flush=True)
    memory = str(args.memory_mb)
    lake = ["lake", "-R", f"-KleanMemory={memory}", "build"]
    final = "Final"
    statement_name = "Statement"
    scope = "concrete-source-to-runtime"
    if symbolic:
        symbolic_backend(root, args.out / "stages" / CONTRACT, hex_code)
        replay_mode = "erc20-mock-symbolic-backend"
        scope = "symbolic-token-effects-to-runtime"
        if args.symbolic_source:
            symbolic_source(
                root, flat, checkout, args.solc, args.out / "openzeppelin", env
            )
            replay_mode = "erc20-mock-symbolic-source"
            scope = "symbolic-solidity-to-runtime"
            final = "SourceFinal"
            statement_name = "SourceStatement"
    else:
        statement(root, flat, hex_code, report, checkout, args.solc, env)
        command(
            [*lake, f"+{NAME}.Statement:olean", "+Certify.Audit:olean"], checkout, env
        )
        source_hashes = hashes(root, checkout, hex_code, env, memory)
        jumps(root, hex_code)
        generate_final(root, args.out / "openzeppelin", args.solc, source_hashes, env)
        replay_mode = "erc20-mock-paths"
    command([*lake, f"+{name}.{final}:olean", "+Certify.Audit:olean"], checkout, env)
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
        raise ValueError(replay.get("error") or stderr or "ERC20Mock replay failed")
    replay.update(
        runtime_negative_control=control, lean_sha256=sha_file(Path(audit.lean))
    )
    receipt = {
        "contract": CONTRACT,
        "scope": scope,
        "archive_sha256": PIN,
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
    }
    if args.symbolic_source:
        receipt["solidity_lean_patch_sha256"] = sha_file(
            HERE / "erc20-source/solidity-lean.patch"
        )
    record = args.out / "record.json"
    record.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"ERC20Mock {receipt['scope']} certified and replayed. {record}", flush=True)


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
        help="prove the symbolic Solidity to emitted runtime for the three token paths",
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
        parser.exit(1, f"ERC20Mock certification: {error}\n")


if __name__ == "__main__":
    main()
