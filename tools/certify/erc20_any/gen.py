#!/usr/bin/env python3
"""Write the any-caller statement of the pinned UniswapV2ERC20.transfer chain into a solidity-lean
checkout, from the bytes solar emitted in this run.

gen.py LEAN_DIR FRESH_JSON NAME [--flat FILE] [--check [--statement-out FILE]]
gen.py --options

LEAN_DIR is a solidity-lean checkout at tools/certify/solidity-lean.rev after
scripts/verify/uniswap_v2_gen.sh, uniswap_v2_transfer_slice.sh and prep.sh ran;
FRESH_JSON is solar's --emit bin-runtime output for the flattened port with OPTIONS, which
Certified/uv2_erc20/options must hold exactly (gen.py --options prints them, one per line), run
on the flattened port alone, given on solar's standard input (solar ... -): every contract it
names must be of EMIT_FILE, <stdin>. FLAT_SHA256
(required) is the SHA-256 of the flattened port solar compiled for FRESH_JSON: the bytes of
--flat FILE, the frozen copy solar read, by default the checkout's
scripts/verify/uniswap-v2/UniswapV2ERC20.sol. The flattened port must hold no import directive,
so solar and solc read that one file and nothing else. Writes
Certified/NAME/{Statement,Proof,Final}.lean and adds the NAME library to the lakefile; with
--check, writes nothing in the checkout and refuses unless those files and the lakefile already are
what this run generates; --statement-out then writes the statement module it generated to FILE (a
new file), which the binding reads instead of the checkout's. Nothing here names a selector, slot or byte of the contract: the bytes, digests and
stage hashes are read from this run's files; the specification is the pinned chain's
(Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean and Slice/Post.lean).

The imported AST is bound to the bytes solar compiled: the flattened port must have FLAT_SHA256,
must be the importer's flattening of the stage sources (whose digests the stage manifest records),
and solidity-lean's importer (scripts/verify/uniswap_v2_sources.py, with the solc that
scripts/verify/uniswap_v2_gen.sh pins) run again on those bytes must reproduce
Contracts/UniswapV2/ERC20/Source.lean exactly. The flattened port is read once, from --flat:
the importer reads only the private copy of those bytes.

The importer runs from a private directory made in TMPDIR, laid out as the checkout: the whole
frontend chain (the importer, scripts/solc_ast_to_lean_source.py that it runs and
scripts/harness_cache.py that the frontend loads), each copied from the bytes gen.pins, beside this
script, records (their bytes at tools/certify/solidity-lean.rev); the stage sources, copied from
the bytes checked against the manifest, which the importer flattens; the flattened port, copied
from the bytes with FLAT_SHA256, which solc reads; and solc, copied from the bytes checked against
the digest the pinned recipe records. Any other file of the chain is refused before anything runs.
The frontend runs with no PYTHON variable but those that make it run as python3 -I would, and with
its solc AST cache off, so solc parses the copied port every time. The frontend's output names the
port it read by its absolute path: that one line, which must name the copy, is compared as naming
the checkout's file. run.sh's session runs gen.py --check with python3 -I from its read-only copy
of the runner, in a step of its own whose output directory holds nothing else (confine.py --gen);
neg.sh's gen cases run the same pinned importer, without that step.
"""

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import types

# The SHA-256 of each solidity-lean file gen.py runs or reads to run solc ("SHA256  PATH" lines,
# PATH relative to the checkout).
PINS = pathlib.Path(__file__).resolve().parent / "gen.pins"
# The importer's frontend chain, which runs from the private copy: the importer, the frontend it
# runs and the module the frontend loads from beside it.
IMPORTER = "scripts/verify/uniswap_v2_sources.py"
FRONTEND = ("scripts/solc_ast_to_lean_source.py", "scripts/harness_cache.py")
RECIPE = "scripts/verify/uniswap_v2_gen.sh"
FLAT = "scripts/verify/uniswap-v2/UniswapV2ERC20.sol"
# The options solar compiles the flattened port with, which Certified/uv2_erc20/options must hold
# and the stage export must have run with.
OPTIONS = ["-Ogas", "--evm-version", "osaka"]
# The file name solar gives the source it read on its standard input.
EMIT_FILE = "<stdin>"
# What the frontend's environment keeps of python3 -I: the user's site directory, PYTHON variables
# and the script's directory on the path are off, and so is its solc AST cache (on disk with
# CONTEST_CACHE_DIR).
FRONTEND_ENV = {
    "PYTHONNOUSERSITE": "1",
    "PYTHONSAFEPATH": "1",
    "PYTHONDONTWRITEBYTECODE": "1",
    "CONTEST_DISABLE_CACHE": "1",
}


def fail(msg):
    print(f"gen: error: {msg}", file=sys.stderr)
    sys.exit(1)


def lean_bytes(data, width=24):
    nums = [str(b) for b in data]
    rows = [", ".join(nums[i : i + width]) for i in range(0, len(nums), width)]
    return "[\n  " + ",\n  ".join(rows) + "]"


def lean_str(s):
    return json.dumps(s)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def pinned(root, rel):
    """The bytes of the checkout's REL, read once, refused unless gen.pins records their
    SHA-256."""
    pins = {}
    for line in PINS.read_text().splitlines():
        if line and not line.startswith("#"):
            d, path = line.split("  ", 1)
            pins[path] = d
    if rel not in pins:
        fail(f"gen.pins pins no {rel}")
    try:
        data = (root / rel).read_bytes()
    except OSError as e:
        fail(f"cannot read {rel}: {e}")
    if sha256(data) != pins[rel]:
        fail(f"{rel} is not the one gen.pins pins")
    return data


def importer(root):
    """solidity-lean's importer of the port: the pinned bytes of ROOT's copy, run from those
    bytes as ROOT's script."""
    code = compile(
        pinned(root, IMPORTER), str(root / IMPORTER), "exec", dont_inherit=True
    )
    mod = types.ModuleType("uniswap_v2_sources")
    mod.__file__ = str(root / IMPORTER)
    # The importer is the pinned bytes above, run as solidity-lean's script.
    exec(code, mod.__dict__)  # noqa: S102
    return mod


def solc_bytes(root):
    """The solc the pinned uniswap_v2_gen.sh pins (SOLC or its cached download): the bytes checked
    against its digest."""
    recipe = pinned(root, RECIPE).decode()
    pin = re.search(
        r"^solc_version=(\S+)\nsolc_sha256=([0-9a-f]{64})$", recipe, re.MULTILINE
    )
    if not pin:
        fail(f"{RECIPE} pins no solc")
    solc = pathlib.Path(os.environ.get("SOLC") or root / f".cache/solc-{pin.group(1)}")
    try:
        data = solc.read_bytes()
    except OSError:
        data = None
    if data is None or sha256(data) != pin.group(2):
        fail(f"{solc} is not the solc {pin.group(1)} {RECIPE} pins")
    return data


def put(path, data, mode=0o400):
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with open(path, "xb") as f:
        f.write(data)
    os.chmod(path, mode)


def private_copy(root, stage_src, flat):
    """A new directory in TMPDIR laid out as the checkout, holding only checked bytes: the
    frontend chain gen.pins pins, the stage sources under port/, the flattened port and solc."""
    chain = {rel: pinned(root, rel) for rel in (IMPORTER, *FRONTEND)}
    solc = solc_bytes(root)
    for rel, _, _ in stage_src:
        parts = pathlib.PurePosixPath(rel).parts
        if not parts or rel.startswith("/") or ".." in parts:
            fail(f"the stage manifest names a source outside the port: {rel}")
    priv = pathlib.Path(tempfile.mkdtemp(prefix="gen-")).resolve()
    for rel, data in chain.items():
        put(priv / rel, data)
    for rel, data, _ in stage_src:
        put(priv / "port" / rel, data)
    put(priv / FLAT, flat)
    put(priv / "solc", solc, 0o500)
    return priv


def bind_imported_ast(root, flat, stage_src):
    """Refuse unless Source.lean is the pinned importer's output on exactly the bytes in FLAT, run
    from the private copy."""
    priv = private_copy(root, stage_src, flat)
    saved = dict(os.environ)
    try:
        imp = importer(priv)
        rows = [c for c in imp.CONTRACTS if c[0] == "UniswapV2ERC20"]
        if len(rows) != 1:
            fail("the importer does not import UniswapV2ERC20 exactly once")
        contract, main_file, d, omit = rows[0]
        if imp.flatten(priv / "port", main_file).encode() != flat:
            fail(f"{FLAT} is not the stage sources' flattening")
        os.environ.clear()
        os.environ.update(
            {k: v for k, v in saved.items() if not k.startswith(("PYTHON", "CONTEST_"))}
        )
        os.environ.update(FRONTEND_ENV)
        try:
            ast = imp.lean_of(str(priv / "solc"), priv / FLAT, contract, omit)
        except subprocess.CalledProcessError as e:
            fail(f"the importer failed on {FLAT}: {e.stderr}")
    finally:
        os.environ.clear()
        os.environ.update(saved)
        for p in priv.rglob("*"):
            if p.is_dir():
                p.chmod(0o700)
        shutil.rmtree(priv)
    # The frontend names the file it imported by its absolute path, once: the copy's, which
    # stands for the checkout's.
    name = "def importedSourceName : String := "
    here, there = (f'"{r / FLAT}"' for r in (priv, root))
    if ast.count(str(priv)) != 1 or ast.count(f"\n{name}{here}\n") != 1:
        fail("the importer's output does not name the copied port once")
    ast = ast.replace(f"\n{name}{here}\n", f"\n{name}{there}\n")
    imported = root / "Contracts/UniswapV2" / d / "Source.lean"
    if not imported.is_file() or imported.read_text() != ast:
        fail(
            f"the imported AST ({imported.relative_to(root)}) is not solc's AST of the "
            "flattened port solar compiled"
        )


def main():
    if sys.argv[1:] == ["--options"]:
        print("\n".join(OPTIONS))
        return
    ap = argparse.ArgumentParser(prog="gen.py")
    ap.add_argument("lean_dir")
    ap.add_argument("fresh_json")
    ap.add_argument("name")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--statement-out")
    ap.add_argument("--flat")
    a = ap.parse_args()
    if a.statement_out and not a.check:
        fail("--statement-out needs --check")
    root = pathlib.Path(a.lean_dir).resolve()
    fresh = json.loads(pathlib.Path(a.fresh_json).read_text())
    name = a.name
    if not re.fullmatch(r"[a-z][a-z0-9_]*", name):
        fail(f"bad name {name!r}")
    flat_sha = os.environ.get("FLAT_SHA256", "")
    if not re.fullmatch(r"[0-9a-f]{64}", flat_sha):
        fail("FLAT_SHA256 must be the SHA-256 of the flattened port solar compiled")
    keys = list(fresh["contracts"])
    if not keys or any(not k.startswith(EMIT_FILE + ":") for k in keys):
        fail(f"the emit is not of {EMIT_FILE} alone: " + ", ".join(keys))
    hexs = [
        v["bin-runtime"]
        for k, v in fresh["contracts"].items()
        if k == f"{EMIT_FILE}:UniswapV2ERC20"
    ]
    if len(hexs) != 1:
        fail("expected exactly one UniswapV2ERC20 in the emit")
    runtime = bytes.fromhex(hexs[0])
    flat_path = pathlib.Path(a.flat) if a.flat else root / FLAT
    flat = flat_path.read_bytes()
    if sha256(flat) != flat_sha:
        fail(f"{flat_path} is not the flattened port solar compiled")
    if re.search(rb"\bimport\b", flat):
        fail(f"{flat_path} holds an import directive: solar would read another file")
    gen = root / "Certified/uv2_erc20/gen/UniswapV2ERC20"
    manifest = json.loads((gen / "manifest.json").read_text())
    if bytes.fromhex(manifest["bytecode"]) != runtime:
        fail("the stage export's bytecode is not the fresh emit")
    man_lean = (gen / "Manifest.lean").read_text()
    srcs = re.findall(r'\("([^"]+\.sol)", "([0-9a-f]{64})"\)', man_lean)
    if not srcs:
        fail("no sources in the stage manifest")
    port = root / ".cache/uniswap-v2/src"
    stage_src = []
    for rel, digest in srcs:
        data = (port / rel).read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            fail(f"{rel} does not have the manifest's digest")
        stage_src.append((rel, data, digest))
    stages = re.search(
        r"def stages : List \(String × String × String × String\) :=\n(.*?)\n\n",
        man_lean,
        re.DOTALL,
    )
    if not stages:
        fail("no stages in the stage manifest")
    stage_rows = re.findall(
        r'\("(\w+)", "(\w+)", "([\w-]+)", "([0-9a-f]{64})"\)', stages.group(1)
    )
    for f, _, _, digest in stage_rows:
        p = gen / f"{f}.lean"
        if hashlib.sha256(p.read_bytes()).hexdigest() != digest:
            fail(f"stage file {p} does not have the manifest's digest")
    compiler = re.search(r'def compiler : String := "([^"]+)"', man_lean)
    if not compiler:
        fail("no compiler in the stage manifest")
    compiler = compiler.group(1)
    opts = (root / "Certified/uv2_erc20/options").read_text().split()
    if opts != OPTIONS:
        fail(f"Certified/uv2_erc20/options is not {' '.join(OPTIONS)}")
    args = manifest["arguments"]
    if args[: len(opts)] != opts:
        fail("the stage export did not run with Certified/uv2_erc20/options")
    bind_imported_ast(root, flat, stage_src)

    # The lakefile is checked before anything is written.
    lake = root / "lakefile.lean"
    text = lake.read_text()
    tag = f"lean_lib «{name}» where"
    if tag not in text:
        expected = "§Contracts.UniswapV2.ERC20.Certified.TransferExpected".replace(
            "§", chr(96)
        )
        if expected not in text:
            # A checkout whose ContractsUniswapV2ERC20Certified library does not build the proof
            # yet: add it to that library's roots, which must be the pinned ones.
            old = (
                "roots := #[§Contracts.UniswapV2.ERC20.Certified.Transfer, "
                "§Contracts.UniswapV2.ERC20.Certified.TransferFrom]"
            ).replace("§", chr(96))
            if old not in text:
                fail(
                    "lakefile: ContractsUniswapV2ERC20Certified roots are not the pinned ones"
                )
            text = text.replace(old, old[:-1] + f",\n    {expected}]")
        text += (
            "\n-- UniswapV2ERC20.transfer from every caller over this run's bytes "
            "(solar tools/certify/erc20_any).\n"
            f'{tag}\n  srcDir := "Certified"\n'
            f"  roots := #[§{name}.Statement, §{name}.Proof, §{name}.Final]\n"
            f"  globs := #[.submodules §{name}]\n"
        ).replace("§", chr(96))
    out = root / "Certified" / name
    ns = f"Certified.{name}.Final"

    stage_tuples = ",\n   ".join(
        f"({lean_str(a)}, {lean_str(b)}, {lean_str(c)}, {lean_str(d)})"
        for a, b, c, d in stage_rows
    )
    opts_lean = "[" + ", ".join(lean_str(o) for o in opts) + "]"
    pinned_sources = (
        "["
        + ", ".join(f"({lean_str(r)}, {lean_str(d)})" for r, _, d in stage_src)
        + "]"
    )
    flat_digest = hashlib.sha256(flat).hexdigest()

    statement = f"""import Verify.Generic.Expected
import Verify.Spec.HashScope
import Contracts.UniswapV2.ERC20.Slice.Post
import Contracts.UniswapV2.ERC20.Source
import SolidCore.Solidity.Shared.PrecompileCrypto
import uv2_erc20.gen.UniswapV2ERC20.Manifest
import uv2_erc20.gen.UniswapV2ERC20.Bytecode
import uv2_erc20.gen.UniswapV2ERC20.Evm11

-- Generated by solar's tools/certify/erc20_any/gen.py from the files of this run; do not edit.
-- This module imports no proof: only definitions (the port's AST, the slice's call and storage
-- vocabulary, the stage export's files and manifest, SHA-256).

/-!
# UniswapV2ERC20.transfer from every caller over freshly emitted bytes

The claim of the pinned UniswapV2ERC20.transfer chain on the any-caller route, stated without its
proof. One proposition, §Statement§, binds:

* source: §src§ is solc's AST of the flattened port (the declared frontend TCB), and the stage
  export's manifest records each source with its SHA-256 (§pinnedSources§; gen.py checks the files'
  bytes against them, that the flattened port with §importedDigest§ is their flattening and the
  bytes solar compiled, and that the importer reproduces §src§'s AST from it; the kernel does not
  hash the sources);
* compiler, options, MIR and stages: the export's manifest (compiler, evm version, optimization,
  the options it ran with, and every stage file's SHA-256, the MIR stages included);
* bytes: §runtimeBytes§, the runtime bytes solar printed in this run, equal to the stage export's
  §bytecode§;
* the any-caller theorem: §Expected src specAny runtimeBytes§ and
  §Expected src specScoped runtimeBytes§, the caller a parameter of every context;
* satisfiable preconditions: for every real caller (below §2 ^ 160§, not the contract) a valid
  §transfer§ call, the transfer of 0 to itself;
* the finite hash footprint: the only Keccak qualification is §ScopedSep (transferFootprint 1 a to)§,
  the list of exactly two preimages, the caller's and the recipient's balance keys.

§SeqPostAt§ (in §specAny§, with no premise) is the source's sequenced debit-then-credit, so the
sequential self-transfer and the checked overflow are decided, not assumed. §TargetPostAt§ is the
target's property: §specAny§ gives it on the calls whose footprint is separated, §specScoped§ on
every valid call of a context whose own footprint is. Gas 8199112 bounds observable equality; it is
not a no-out-of-gas guarantee. Runtime tier: the constructor, lifecycle and reentrancy are out.
-/

namespace {ns}

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Generic SolidCore.Spec
open SolidCore.Spec.UniswapV2.ERC20.Slice (Valid transferCall balKey balanceSlot upd be32
  transferLog errorData addMsg subMsg)
open SolidCore.Verify.Generic (Source Spec Context Expected)
open SolidCore.Spec.TrustedBase (mappingPreimage)

/-- A lowercase hex digest as its bytes. -/
def hexDigest (s : String) : List Nat :=
  let d : Char → Nat := fun c => if c.isDigit then c.toNat - 48 else c.toNat - 87
  let rec go : List Char → List Nat
    | a :: b :: rest => (16 * d a + d b) :: go rest
    | _ => []
  go s.toList

/-- **The runtime bytes solar emitted in this run** ({len(runtime)} bytes). -/
def runtimeBytes : List Nat := {lean_bytes(runtime)}

/-- The SHA-256 of the flattened port ({len(flat)} bytes): the bytes solar compiled, the stage
sources' flattening, and the bytes whose solc AST gen.py regenerated and found equal to §src§'s
imported AST (outside the kernel). -/
def importedDigest : String := {lean_str(flat_digest)}

/-- The stage export's sources and their SHA-256 as its manifest records them (checked against the
files' bytes by gen.py and run.sh, outside the kernel). -/
def pinnedSources : List (String × String) := {pinned_sources}

/-- The compiler, options and stage files the export's manifest records in this run. -/
def pinnedCompiler : String := {lean_str(compiler)}
def pinnedOptions : List String := {opts_lean}
def pinnedStages : List (String × String × String × String) :=
  [{stage_tuples}]

/-- The source: solc's AST of the flattened port, the contract, SolidCore's fuel. -/
def src : Source := ⟨SolidCore.Verify.VC.Source.UniswapV2ERC20.importedSourceUnit, "UniswapV2ERC20", 4096⟩

/-- The storage the constructor writes: the domain separator at slot 3. -/
def deployed : List (Nat × Nat) :=
  [(3, 78390027508550153555773896992835392567232765649225488394068785439274740276969)]

/-- The declared entrypoint: calls whose selector is §transfer(address,uint256)§'s. -/
def entries : List (String × (Context → Call → Prop)) :=
  [("transfer(address,uint256)", fun _ call => EvmRules.Evm.shr 224 (calldataWord call 0) = 0xa9059cbb)]

/-- The statuses transfer may end with: success or one of SafeMath's reverts. -/
def Allowed (_call : Call) (obs : Observable) : Prop :=
  obs.success = true ∨ obs.output = errorData subMsg ∨ obs.output = errorData addMsg

def debitAt (a : Nat) (s : Nat → Nat) (v : Nat) : Nat → Nat := upd s (balKey a) (s (balKey a) - v)

def seqStoreAt (a : Nat) (s : Nat → Nat) (dst v : Nat) : Nat → Nat :=
  upd (debitAt a s v) (balKey dst) (debitAt a s v (balKey dst) + v)

/-- **What the source does** on §transfer(to, v)§ sent by §a§: the debit, then the credit reading
the debited storage (so §a = to§ is the sequential self-transfer), each checked for overflow. -/
def SeqPostAt (a : Nat) (call : Call) (obs : Observable) : Prop :=
  ∀ σ dst v, call = transferCall σ dst v → dst < 2 ^ 160 → v < 2 ^ 256 →
    (obs.success = true ↔
      (v ≤ slotValue σ (balKey a) ∧ debitAt a (slotValue σ) v (balKey dst) + v < 2 ^ 256)) ∧
    (obs.success = true → obs.storage = seqStoreAt a (slotValue σ) dst v ∧
      obs.logs = [transferLog a dst v] ∧ obs.output = be32 1) ∧
    (obs.success = false → obs.storage = slotValue σ ∧ obs.logs = [] ∧
      obs.output = errorData (if v ≤ slotValue σ (balKey a) then addMsg else subMsg))

/-- **The finite hash footprint premise of a call sent by §a§**: Keccak-256 separated on the two
preimages of §a§'s and the recipient's balance slots, and nothing else. -/
def ScopeAt (a : Nat) (call : Call) : Prop :=
  ∀ σ dst v, call = transferCall σ dst v → dst < 2 ^ 160 → v < 2 ^ 256 →
    ScopedSep (transferFootprint balanceSlot a dst)

/-- **The caller-aware transfer property.** -/
def TargetPostAt (a : Nat) (call : Call) (obs : Observable) : Prop :=
  ∀ σ dst v, call = transferCall σ dst v → dst < 2 ^ 160 → v < 2 ^ 256 →
    (a ≠ dst →
      (obs.success = true ↔
        v ≤ slotValue σ (balKey a) ∧ slotValue σ (balKey dst) + v < 2 ^ 256) ∧
      (obs.success = true → obs.storage (balKey a) = slotValue σ (balKey a) - v ∧
        obs.storage (balKey dst) = slotValue σ (balKey dst) + v)) ∧
    (a = dst →
      (obs.success = true ↔ v ≤ slotValue σ (balKey a)) ∧
      (obs.success = true → obs.storage = slotValue σ)) ∧
    (obs.success = true → obs.logs = [transferLog a dst v] ∧ obs.output = be32 1 ∧
      ∀ n, n % 2 ^ 256 ≠ balKey a → n % 2 ^ 256 ≠ balKey dst → obs.storage n = slotValue σ n) ∧
    (obs.success = false → obs.storage = slotValue σ ∧ obs.logs = [] ∧
      obs.output = errorData (if v ≤ slotValue σ (balKey a) then addMsg else subMsg))

def PostAt (a : Nat) (call : Call) (obs : Observable) : Prop :=
  SeqPostAt a call obs ∧ (ScopeAt a call → TargetPostAt a call obs)

/-- Every real caller, no hash premise in the contexts or the valid calls. -/
def specAny : Spec where
  Contexts ctx := ctx.Ok
  entries := entries
  Valid _ := Valid deployed
  Allowed _ := Allowed
  Post ctx := PostAt ctx.caller
  gas _ _ := 8199112
  assumptions := []

/-- Every real caller whose own footprint is separated; each valid call carries its footprint. -/
def specScoped : Spec where
  Contexts ctx := ctx.Ok ∧ ScopedSep (transferFootprint balanceSlot ctx.caller ctx.caller)
  entries := entries
  Valid ctx call := Valid deployed call ∧ ScopeAt ctx.caller call
  Allowed _ := Allowed
  Post ctx := TargetPostAt ctx.caller
  gas _ _ := 8199112
  assumptions := []

/-- **The published statement.** -/
def Statement : Prop :=
  -- source: the imported AST of the port (the declared frontend TCB) and the manifest's sources
  src.unit = SolidCore.Verify.VC.Source.UniswapV2ERC20.importedSourceUnit ∧
  SolarTV.Export.UniswapV2ERC20.Manifest.sources = pinnedSources ∧
  -- compiler, options, MIR and stages
  SolarTV.Export.UniswapV2ERC20.Manifest.compiler = pinnedCompiler ∧
  SolarTV.Export.UniswapV2ERC20.Manifest.arguments.take {len(opts)} = pinnedOptions ∧
  SolarTV.Export.UniswapV2ERC20.Manifest.evmVersion = "osaka" ∧
  SolarTV.Export.UniswapV2ERC20.Manifest.optimization = "Gas" ∧
  SolarTV.Export.UniswapV2ERC20.Manifest.stages = pinnedStages ∧
  -- bytes
  SolarTV.Export.UniswapV2ERC20.bytecode = runtimeBytes ∧
  -- the finite hash footprint
  (∀ a dst, transferFootprint balanceSlot a dst =
    [mappingPreimage a balanceSlot, mappingPreimage dst balanceSlot]) ∧
  -- satisfiable for every real caller
  (∀ a, a < 2 ^ 160 → a ≠ selfAddress → ∃ call, specAny.Valid ⟨a⟩ call) ∧
  -- the any-caller theorem
  Expected src specAny runtimeBytes ∧ Expected src specScoped runtimeBytes

end {ns}
"""

    proof = f"""import {name}.Statement
import Contracts.UniswapV2.ERC20.Certified.TransferExpected

-- Generated by solar's tools/certify/erc20_any/gen.py; untrusted: the kernel checks it.
-- The two §Expected§ conjuncts are solidity-lean's §CertifiedExpected.expected§ and
-- §expected_scoped§ (4332b47d), transported to this run's bytes and the restated specification.

namespace Certified.{name}.Proof

open SolarTV SolidCore.Refinement SolidCore.Spec SolidCore.Verify.Generic
open {ns} (runtimeBytes src specAny specScoped)

set_option maxRecDepth 100000 in
theorem bytes_eq : runtimeBytes = SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.bytes := by
  decide +kernel

theorem src_eq : src = SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.src := rfl
theorem specAny_eq : specAny = SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.spec := rfl
theorem specScoped_eq : specScoped = SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.specScoped := rfl

theorem any : Expected src specAny runtimeBytes := by
  rw [bytes_eq, src_eq, specAny_eq]; exact SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.expected

theorem scopedExpected : Expected src specScoped runtimeBytes := by
  rw [bytes_eq, src_eq, specScoped_eq]
  exact SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.expected_scoped

/-- The witness: the transfer of 0 from §a§ to itself, from the slice's storage §σ0§. -/
theorem satisfiable (a : Nat) (ha : a < 2 ^ 160) (_ : a ≠ selfAddress) :
    ∃ call, specAny.Valid ⟨a⟩ call := by
  rw [specAny_eq]
  exact ⟨_, SolidCore.Spec.UniswapV2.ERC20.CertifiedExpected.valid_self a ha⟩

set_option maxRecDepth 100000 in
theorem export_eq : SolarTV.Export.UniswapV2ERC20.bytecode = runtimeBytes := by
  decide +kernel

theorem statement : {ns}.Statement :=
  ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, export_eq,
    fun _ _ => rfl, satisfiable, any, scopedExpected⟩

end Certified.{name}.Proof
"""

    final = f"""import {name}.Statement
import {name}.Proof

namespace {ns}

theorem final : Statement := Certified.{name}.Proof.statement

end {ns}

#print axioms {ns}.final
"""
    files = {
        out / "Statement.lean": statement.replace("§", chr(96)),
        out / "Proof.lean": proof.replace("§", chr(96)),
        out / "Final.lean": final,
    }
    if a.check:
        for p, body in [*files.items(), (lake, text)]:
            if not p.is_file() or p.read_text() != body:
                fail(f"{p.relative_to(root)} is not this run's generation")
        if a.statement_out:
            with open(a.statement_out, "x") as f:
                f.write(files[out / "Statement.lean"])
        print(f"checked {out}: {len(runtime)} runtime bytes")
        return
    out.mkdir(parents=True, exist_ok=True)
    for p, body in files.items():
        p.write_text(body)
    if text != lake.read_text():
        lake.write_text(text)
    print(
        f"wrote {out}: {len(runtime)} runtime bytes, {len(stage_rows)} stages, {len(stage_src)} stage sources"
    )


if __name__ == "__main__":
    main()
