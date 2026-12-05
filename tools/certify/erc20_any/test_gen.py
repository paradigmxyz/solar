"""gen.py on a synthetic solidity-lean tree: it writes the statement, proof and final modules from
the run's files and refuses every input that does not match the stage export.

    python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'
"""

import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
OPTS = ["-Ogas", "--evm-version", "osaka"]
RUNTIME = bytes.fromhex("6080604052348015600e575f5ffd5b50")
TICK = chr(96)
ROOTS = (
    "roots := #[§Contracts.UniswapV2.ERC20.Certified.Transfer, §Contracts.UniswapV2.ERC20.Certified.TransferFrom]"
).replace("§", TICK)
ROOTS_WITH_PROOF = (
    "roots := #[§Contracts.UniswapV2.ERC20.Certified.Transfer, "
    "§Contracts.UniswapV2.ERC20.Certified.TransferFrom,\n"
    "    §Contracts.UniswapV2.ERC20.Certified.TransferExpected]"
).replace("§", TICK)
SOURCES = {
    "UniswapV2ERC20.sol": b"contract UniswapV2ERC20 {}\n",
    "libraries/SafeMath.sol": b"library SafeMath {}\n",
}
# The synthetic importer flattens the stage sources in sorted order and "imports" a file as its
# SHA-256, so Source.lean binds the exact bytes it read.
FLAT = b"".join(data for _, data in sorted(SOURCES.items()))
SOLC = b"solc 0.0.0\n"
# The synthetic importer runs the frontend as solidity-lean's does: a script beside it that loads
# harness_cache.py from its own directory and prints the imported file's absolute path once.
IMPORTER = """
import hashlib
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
FRONTEND = ROOT / "scripts/solc_ast_to_lean_source.py"
CONTRACTS = [("UniswapV2ERC20", "UniswapV2ERC20.sol", "ERC20", [])]


def flatten(port, main):
    return "".join(p.read_text() for p in sorted(pathlib.Path(port).rglob("*.sol")) if p.is_file()
                   and not p.name.startswith("."))


def lean_of(solc, sol, contract, omit):
    return subprocess.run([sys.executable, str(FRONTEND), "--solc", solc, str(sol)], cwd=ROOT,
                          check=True, capture_output=True, text=True).stdout
"""
FRONTEND = """
import hashlib
import importlib.util
import json
import os
import pathlib
import sys
import tempfile

spec = importlib.util.spec_from_file_location(
    "harness_cache", pathlib.Path(__file__).with_name("harness_cache.py"))
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)
assert not cache.enabled(), "cache on"
assert "PYTHONPATH" not in os.environ and "CONTEST_CACHE_DIR" not in os.environ, "environment"
solc, sol = pathlib.Path(sys.argv[2]).resolve(), pathlib.Path(sys.argv[3]).resolve()
tmp = pathlib.Path(tempfile.gettempdir()).resolve()
here = pathlib.Path(__file__).resolve()
assert tmp in here.parents and tmp in solc.parents and tmp in sol.parents, (here, solc, sol)
assert solc.read_bytes() == b"solc 0.0.0\\n"
print("-- ast of " + hashlib.sha256(sol.read_bytes()).hexdigest())
print("def importedSourceName : String := " + json.dumps(str(sol)))
"""
HARNESS_CACHE = """
import os


def enabled():
    return os.environ.get("CONTEST_DISABLE_CACHE") != "1"
"""
CHAIN = {
    "scripts/verify/uniswap_v2_sources.py": IMPORTER,
    "scripts/solc_ast_to_lean_source.py": FRONTEND,
    "scripts/harness_cache.py": HARNESS_CACHE,
}


RECIPE = "solc_version=0.0.0\nsolc_sha256={}\n"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def setUpModule():
    """gen.py copied beside a gen.pins of the synthetic frontend chain and recipe."""
    global GEN_DIR, GEN
    GEN_DIR = tempfile.mkdtemp()
    GEN = pathlib.Path(GEN_DIR) / "gen.py"
    shutil.copy(HERE / "gen.py", GEN)
    (GEN.parent / "gen.pins").write_text(
        "# synthetic\n"
        + "".join(f"{sha(text.encode())}  {rel}\n" for rel, text in CHAIN.items())
        + f"{sha(RECIPE.format(sha(SOLC)).encode())}  scripts/verify/uniswap_v2_gen.sh\n"
    )


def tearDownModule():
    shutil.rmtree(GEN_DIR)


def tree(root, roots=ROOTS):
    """A solidity-lean checkout as gen.py reads it, with one stage file."""
    (root / "scripts/verify/uniswap-v2").mkdir(parents=True)
    (root / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol").write_bytes(FLAT)
    port = root / ".cache/uniswap-v2/src"
    for rel, data in SOURCES.items():
        (port / rel).parent.mkdir(parents=True, exist_ok=True)
        (port / rel).write_bytes(data)
    for rel, text in CHAIN.items():
        (root / rel).write_text(text)
    (root / "scripts/verify/uniswap_v2_gen.sh").write_text(RECIPE.format(sha(SOLC)))
    (root / ".cache/solc-0.0.0").write_bytes(SOLC)
    (root / "Contracts/UniswapV2/ERC20").mkdir(parents=True)
    (root / "Contracts/UniswapV2/ERC20/Source.lean").write_text(source_lean(root, FLAT))
    od = root / "Certified/uv2_erc20"
    gen = od / "gen/UniswapV2ERC20"
    gen.mkdir(parents=True)
    (od / "options").write_text("\n".join(OPTS) + "\n")
    stage = b"-- stage 0\n"
    (gen / "Stage0.lean").write_bytes(stage)
    sources = ", ".join(f'("{rel}", "{sha(data)}")' for rel, data in SOURCES.items())
    (gen / "Manifest.lean").write_text(
        'def compiler : String := "solar 0.1.0 commit.0123abcd"\n'
        f"def sources : List (String × String) := [{sources}]\n"
        "def stages : List (String × String × String × String) :=\n"
        f'  [("Stage0", "mir", "stage-0", "{sha(stage)}")]\n\n'
    )
    manifest = {"bytecode": RUNTIME.hex(), "arguments": [*OPTS, "-Zemit-lean-stages"]}
    (gen / "manifest.json").write_text(json.dumps(manifest))
    (root / "lakefile.lean").write_text(
        f"lean_lib ContractsUniswapV2ERC20Certified where\n  {roots}\n"
    )


def source_lean(root, flat):
    """The synthetic frontend's output on FLAT, naming the checkout's flattened port."""
    path = root.resolve() / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol"
    return f"-- ast of {sha(flat)}\ndef importedSourceName : String := {json.dumps(str(path))}\n"


def fresh(path, runtime=RUNTIME, files=("UniswapV2ERC20.sol",)):
    contracts = {f"{f}:UniswapV2ERC20": {"bin-runtime": runtime.hex()} for f in files}
    path.write_text(json.dumps({"contracts": contracts}))
    return path


def gen(
    root, emit, name="erc20_any", *extra, flat_sha=None, tmpdir=None, env_extra=None
):
    """gen.py with FLAT_SHA256 the flattened port's current digest unless FLAT_SHA is given."""
    if flat_sha is None:
        flat_sha = sha(
            (root / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol").read_bytes()
        )
    env = {k: v for k, v in os.environ.items() if k not in ("SOLC", "FLAT_SHA256")}
    env["FLAT_SHA256"] = flat_sha
    if tmpdir:
        env["TMPDIR"] = str(tmpdir)
    env.update(env_extra or {})
    return subprocess.run(
        [sys.executable, str(GEN), str(root), str(emit), name, *extra],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


class GenTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name) / "lean"
        self.emit = pathlib.Path(self.tmp.name) / "fresh.json"

    def tearDown(self):
        self.tmp.cleanup()

    def refused(self, why, emit, name="erc20_any", flat_sha=None):
        r = gen(self.root, emit, name, flat_sha=flat_sha)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(why, r.stderr)
        self.assertFalse((self.root / "Certified" / name / "Statement.lean").exists())

    def test_writes_the_modules(self):
        tree(self.root)
        r = gen(self.root, fresh(self.emit))
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.root / "Certified/erc20_any"
        statement = (out / "Statement.lean").read_text()
        self.assertIn("namespace Certified.erc20_any.Final", statement)
        self.assertIn(
            f"def runtimeBytes : List Nat := [\n  {', '.join(map(str, RUNTIME))}]",
            statement,
        )
        self.assertIn(
            'def pinnedCompiler : String := "solar 0.1.0 commit.0123abcd"', statement
        )
        self.assertIn(
            'def pinnedOptions : List String := ["-Ogas", "--evm-version", "osaka"]',
            statement,
        )
        self.assertIn(
            f"def importedDigest : String := {json.dumps(sha(FLAT))}", statement
        )
        self.assertIn(f"Manifest.arguments.take {len(OPTS)} = pinnedOptions", statement)
        self.assertNotIn("§", statement)
        self.assertNotIn("import Contracts.UniswapV2.ERC20.Certified", statement)
        proof = (out / "Proof.lean").read_text()
        self.assertIn(
            "import Contracts.UniswapV2.ERC20.Certified.TransferExpected", proof
        )
        final = (out / "Final.lean").read_text()
        self.assertIn(
            "theorem final : Statement := Certified.erc20_any.Proof.statement", final
        )
        lake = (self.root / "lakefile.lean").read_text()
        self.assertIn(ROOTS_WITH_PROOF, lake)
        self.assertEqual(lake.count("lean_lib «erc20_any» where"), 1)
        # A second run leaves the lakefile as it is.
        self.assertEqual(gen(self.root, self.emit).returncode, 0)
        self.assertEqual((self.root / "lakefile.lean").read_text(), lake)

    def test_keeps_a_library_that_builds_the_proof(self):
        tree(self.root, ROOTS_WITH_PROOF)
        self.assertEqual(gen(self.root, fresh(self.emit)).returncode, 0)
        lake = (self.root / "lakefile.lean").read_text()
        self.assertEqual(lake.count("Certified.TransferExpected"), 1)
        self.assertIn("lean_lib «erc20_any» where", lake)

    def test_refuses_other_bytes(self):
        tree(self.root)
        self.refused("is not the fresh emit", fresh(self.emit, RUNTIME[:-1] + b"\x00"))

    def test_refuses_an_emit_of_two_contracts(self):
        tree(self.root)
        emit = fresh(self.emit, files=("UniswapV2ERC20.sol", "Other.sol"))
        self.refused("is not of UniswapV2ERC20.sol alone: ", emit)

    def test_refuses_an_emit_of_another_file(self):
        # Solar compiled some other file: every contract of the emit must be of the flattened
        # port, by its file name.
        tree(self.root)
        for files in [("Other.sol",), ("x/UniswapV2ERC20.sol",)]:
            with self.subTest(files):
                emit = fresh(self.emit, files=files)
                self.refused("is not of UniswapV2ERC20.sol alone: ", emit)

    def test_prints_the_pinned_options(self):
        r = subprocess.run(
            [sys.executable, str(GEN), "--options"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual((r.returncode, r.stdout), (0, "-Ogas\n--evm-version\nosaka\n"))

    def test_reads_the_flat_from_the_frozen_copy(self):
        # The checkout's flattened port changes after the copy solar compiled was frozen: gen.py
        # reads the copy alone (FLAT_SHA256 is the copy's digest).
        tree(self.root)
        copy = pathlib.Path(self.tmp.name) / "frozen.sol"
        copy.write_bytes(FLAT)
        (self.root / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol").write_bytes(
            b"contract B {}\n"
        )
        r = gen(
            self.root,
            fresh(self.emit),
            "erc20_any",
            "--flat",
            str(copy),
            flat_sha=sha(FLAT),
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        # A frozen copy that is not the stage sources' flattening is refused, whatever the
        # checkout holds.
        tree2 = pathlib.Path(self.tmp.name) / "lean2"
        tree(tree2)
        copy.chmod(0o600)
        copy.write_bytes(FLAT + b"// edited\n")
        r = gen(
            tree2,
            fresh(self.emit),
            "erc20_any",
            "--flat",
            str(copy),
            flat_sha=sha(FLAT + b"// edited\n"),
        )
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("is not the stage sources' flattening", r.stderr)

    def test_refuses_a_flat_with_an_import(self):
        tree(self.root)
        copy = pathlib.Path(self.tmp.name) / "frozen.sol"
        body = b'import "./Other.sol";\n' + FLAT
        copy.write_bytes(body)
        r = gen(
            self.root,
            fresh(self.emit),
            "erc20_any",
            "--flat",
            str(copy),
            flat_sha=sha(body),
        )
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("holds an import directive", r.stderr)

    def test_refuses_a_changed_source(self):
        tree(self.root)
        (self.root / ".cache/uniswap-v2/src/libraries/SafeMath.sol").write_bytes(
            b"library SafeMath { }\n"
        )
        self.refused(
            "libraries/SafeMath.sol does not have the manifest's digest",
            fresh(self.emit),
        )

    def test_refuses_a_changed_stage(self):
        tree(self.root)
        (self.root / "Certified/uv2_erc20/gen/UniswapV2ERC20/Stage0.lean").write_bytes(
            b"-- stage 1\n"
        )
        self.refused(
            "Stage0.lean does not have the manifest's digest", fresh(self.emit)
        )

    def test_refuses_other_options(self):
        tree(self.root)
        for opts in ["-Osize\n", "-Ogas\n--evm-version\nosaka\n--base-path\n/x\n"]:
            with self.subTest(opts):
                (self.root / "Certified/uv2_erc20/options").write_text(opts)
                self.refused(
                    "Certified/uv2_erc20/options is not -Ogas --evm-version osaka",
                    fresh(self.emit),
                )

    def test_refuses_a_manifest_without_a_compiler(self):
        tree(self.root)
        m = self.root / "Certified/uv2_erc20/gen/UniswapV2ERC20/Manifest.lean"
        m.write_text(m.read_text().replace("def compiler", "def compiled"))
        self.refused("no compiler in the stage manifest", fresh(self.emit))

    def test_refuses_unpinned_lakefile_roots(self):
        tree(
            self.root,
            "roots := #[§Contracts.UniswapV2.ERC20.Certified.Transfer]".replace(
                "§", TICK
            ),
        )
        self.refused("roots are not the pinned ones", fresh(self.emit))

    def test_refuses_a_bad_name(self):
        tree(self.root)
        self.refused("bad name", fresh(self.emit), name="Erc20")

    def test_refuses_without_the_compiled_digest(self):
        tree(self.root)
        self.refused("FLAT_SHA256 must be", fresh(self.emit), flat_sha="")

    def test_refuses_a_flat_solar_did_not_compile(self):
        tree(self.root)
        self.refused(
            "is not the flattened port solar compiled",
            fresh(self.emit),
            flat_sha=sha(b"x"),
        )

    def test_refuses_a_flat_edited_after_import(self):
        # The flattened file changes after the import, and the digest the
        # run records is the edited file's; the edit no longer is the stage sources' flattening.
        tree(self.root)
        flat = self.root / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol"
        flat.write_bytes(FLAT + b"// edited\n")
        self.refused("is not the stage sources' flattening", fresh(self.emit))

    def test_refuses_an_ast_imported_from_other_bytes(self):
        tree(self.root)
        (self.root / "Contracts/UniswapV2/ERC20/Source.lean").write_text(
            source_lean(self.root, FLAT + b" ")
        )
        self.refused("is not solc's AST of the flattened port", fresh(self.emit))

    def test_refuses_an_unpinned_solc(self):
        tree(self.root)
        (self.root / ".cache/solc-0.0.0").write_bytes(b"solc 0.0.1\n")
        self.refused("is not the solc 0.0.0", fresh(self.emit))

    def test_check_mode_writes_nothing(self):
        tree(self.root)
        lake = (self.root / "lakefile.lean").read_text()
        r = gen(self.root, fresh(self.emit), "erc20_any", "--check")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("is not this run's generation", r.stderr)
        self.assertFalse((self.root / "Certified/erc20_any").exists())
        self.assertEqual((self.root / "lakefile.lean").read_text(), lake)
        self.assertEqual(gen(self.root, self.emit).returncode, 0)
        r = gen(self.root, self.emit, "erc20_any", "--check")
        self.assertEqual(r.returncode, 0, r.stderr)
        statement = self.root / "Certified/erc20_any/Statement.lean"
        statement.write_text(statement.read_text() + "-- edited\n")
        r = gen(self.root, self.emit, "erc20_any", "--check")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("Statement.lean is not this run's generation", r.stderr)

    def test_check_writes_the_statement_it_generated(self):
        tree(self.root)
        self.assertEqual(gen(self.root, fresh(self.emit)).returncode, 0)
        out = self.root.parent / "statement-out.lean"
        r = gen(
            self.root, self.emit, "erc20_any", "--check", "--statement-out", str(out)
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(
            out.read_text(),
            (self.root / "Certified/erc20_any/Statement.lean").read_text(),
        )
        # Never over a file, and only with --check.
        r = gen(
            self.root, self.emit, "erc20_any", "--check", "--statement-out", str(out)
        )
        self.assertNotEqual(r.returncode, 0)
        out.unlink()
        r = gen(self.root, self.emit, "erc20_any", "--statement-out", str(out))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("--statement-out needs --check", r.stderr)
        self.assertFalse(out.exists())

    def test_refuses_an_unpinned_importer_or_recipe(self):
        # The checkout's importer or recipe changed: refused before it runs or is read for solc.
        for rel, extra in [
            ("scripts/verify/uniswap_v2_sources.py", "\nopen('/dev/null')\n"),
            ("scripts/solc_ast_to_lean_source.py", "\n# changed\n"),
            ("scripts/harness_cache.py", "\ndef enabled():\n    return True\n"),
            ("scripts/verify/uniswap_v2_gen.sh", "# changed\n"),
        ]:
            with self.subTest(rel):
                tree(self.root)
                p = self.root / rel
                p.write_text(p.read_text() + extra)
                self.refused(f"{rel} is not the one gen.pins pins", fresh(self.emit))
                shutil.rmtree(self.root)

    def test_solc_runs_from_a_private_copy(self):
        # The frontend checks that it, solc and the flattened port are in TMPDIR; the copy is
        # gone afterwards.
        tree(self.root)
        priv = pathlib.Path(self.tmp.name) / "priv"
        priv.mkdir()
        r = gen(self.root, fresh(self.emit), tmpdir=priv)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(list(priv.iterdir()), [])

    def test_frontend_runs_without_the_callers_python_or_cache_settings(self):
        tree(self.root)
        extra = {
            "PYTHONPATH": str(self.root),
            "CONTEST_CACHE_DIR": str(self.root / "cache"),
        }
        r = gen(self.root, fresh(self.emit), env_extra=extra)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.root / "cache").exists())

    def test_refuses_a_stage_source_outside_the_port(self):
        tree(self.root)
        m = self.root / "Certified/uv2_erc20/gen/UniswapV2ERC20/Manifest.lean"
        m.write_text(
            m.read_text().replace('("libraries/SafeMath.sol"', '("../SafeMath.sol"')
        )
        (self.root / ".cache/uniswap-v2/SafeMath.sol").write_bytes(
            SOURCES["libraries/SafeMath.sol"]
        )
        self.refused("names a source outside the port", fresh(self.emit))

    def test_refuses_output_that_does_not_name_the_copy_once(self):
        tree(self.root)
        p = self.root / "scripts/solc_ast_to_lean_source.py"
        text = FRONTEND + 'print("-- " + str(sol))\n'
        p.write_text(text)
        pins = GEN.parent / "gen.pins"
        saved = pins.read_text()
        pins.write_text(saved.replace(sha(FRONTEND.encode()), sha(text.encode())))
        try:
            self.refused("does not name the copied port once", fresh(self.emit))
        finally:
            pins.write_text(saved)


if __name__ == "__main__":
    unittest.main()
