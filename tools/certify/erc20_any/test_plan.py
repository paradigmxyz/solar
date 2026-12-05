"""Tests of plan.py, the erc20_any run manifest, on a synthetic checkout.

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
PLAN = HERE / "plan.py"
NAME = "erc20_any"


def run(*args, env=None):
    return subprocess.run(
        [sys.executable, str(PLAN), *map(str, args)],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


class Checkout:
    """A synthetic solidity-lean checkout after run.sh: inputs, generated modules and oleans."""

    def __init__(self, root):
        self.root = root
        self.lean = root / "lean"
        self.lib = self.lean / ".lake" / "build" / "lib" / "lean"
        for f in [
            "lakefile.lean",
            "lake-manifest.json",
            "Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean",
            "Contracts/UniswapV2/ERC20/Source.lean",
            "scripts/verify/uniswap-v2/UniswapV2ERC20.sol",
            "Certified/uv2_erc20/options",
            "Certified/uv2_erc20/gen/UniswapV2ERC20/manifest.json",
            "Certified/uv2_erc20/gen/UniswapV2ERC20/Manifest.lean",
            f"Certified/{NAME}/Statement.lean",
            f"Certified/{NAME}/Proof.lean",
            f"Certified/{NAME}/Final.lean",
        ]:
            self.put(f, f"-- {f}\n")
        self.mods = {}
        for m in [
            f"{NAME}.Final",
            f"{NAME}.Statement",
            f"{NAME}.Proof",
            "Init.Prelude",
        ]:
            p = self.lib / (m.replace(".", "/") + ".olean")
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(m.encode())
            pathlib.Path(str(p) + ".private").write_bytes(b"private " + m.encode())
            self.mods[m] = str(p)
        subprocess.run(["git", "init", "-q", str(self.lean)], check=True)
        subprocess.run(
            [
                "git",
                "-C",
                str(self.lean),
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "base",
            ],
            check=True,
        )
        self.fresh = root / "fresh.json"
        self.fresh.write_text(
            json.dumps(
                {
                    "contracts": {
                        "UniswapV2ERC20.sol:UniswapV2ERC20": {"bin-runtime": "6080"}
                    }
                }
            )
        )
        self.check = root / "check_final.json"
        self.write_check(ok=True)
        self.certify = root / "certify"
        self.certify.write_bytes(b"certify")
        self.solar = root / "solar"
        self.solar.write_bytes(b"solar")
        self.toolchain = root / "toolchain"
        self.toolchain.mkdir()

    def put(self, rel, text):
        p = self.lean / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def write_check(self, ok, mods=None):
        rows = [{"module": m, "path": p} for m, p in (mods or self.mods).items()]
        self.check.write_text(
            json.dumps(
                {
                    "ok": ok,
                    "command": "check-final",
                    "message": "final : Statement",
                    "modules": rows,
                }
            )
        )

    def write(self, out):
        return run(
            "write",
            self.lean,
            out,
            "--fresh",
            self.fresh,
            "--check-final",
            self.check,
            "--certify",
            self.certify,
            "--solar",
            self.solar,
            "--toolchain",
            self.toolchain,
        )


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.co = Checkout(self.tmp)
        self.out = self.tmp / "out"
        self.out.mkdir()

    def tearDown(self):
        for d, _, fs in os.walk(self.tmp):
            os.chmod(d, 0o755)
            for f in fs:
                if not os.path.islink(os.path.join(d, f)):
                    os.chmod(os.path.join(d, f), 0o644)
        shutil.rmtree(self.tmp)

    def written(self, out=None):
        out = out or self.out
        r = self.co.write(out)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def refused(self, r, msg):
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn(msg, r.stderr)

    def test_write_then_verify(self):
        sha = self.written()
        run_json = self.out / "run.json"
        self.assertEqual(hashlib.sha256(run_json.read_bytes()).hexdigest(), sha)
        self.assertEqual((self.out / "run.json.sha256").read_text().split()[0], sha)
        self.assertFalse(os.access(run_json, os.W_OK))
        plan = json.loads(run_json.read_text())
        self.assertEqual(
            plan["modules"][f"{NAME}.Final"], self.co.mods[f"{NAME}.Final"]
        )
        self.assertIn(self.co.mods["Init.Prelude"] + ".server", plan["absent"])
        r = run("verify", run_json, sha)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = run("field", run_json, sha, "replay.theorem")
        self.assertEqual(r.stdout.strip(), f"Certified.{NAME}.Final.final")

    def test_changed_statement_and_olean_change_the_plan_and_are_refused(self):
        sha = self.written()
        self.co.put(f"Certified/{NAME}/Statement.lean", "-- another statement\n")
        pathlib.Path(self.co.mods[f"{NAME}.Statement"]).write_bytes(b"another olean")
        self.refused(
            run("verify", self.out / "run.json", sha), "Statement.lean changed"
        )
        out2 = self.tmp / "out2"
        out2.mkdir()
        self.assertNotEqual(self.written(out2), sha)

    def test_changed_olean_alone_is_refused(self):
        sha = self.written()
        pathlib.Path(self.co.mods["Init.Prelude"]).write_bytes(b"other")
        self.refused(run("verify", self.out / "run.json", sha), "Prelude.olean changed")

    def test_changed_private_olean_is_refused(self):
        sha = self.written()
        pathlib.Path(self.co.mods[f"{NAME}.Proof"] + ".private").write_bytes(b"other")
        self.refused(
            run("verify", self.out / "run.json", sha), "Proof.olean.private changed"
        )

    def test_appeared_variant_is_refused(self):
        sha = self.written()
        pathlib.Path(self.co.mods[f"{NAME}.Final"] + ".server").write_bytes(b"new")
        self.refused(
            run("verify", self.out / "run.json", sha), "Final.olean.server appeared"
        )

    def test_changed_certify_is_refused(self):
        sha = self.written()
        self.co.certify.write_bytes(b"other certify")
        self.refused(run("verify", self.out / "run.json", sha), "certify changed")

    def test_existing_manifest_is_not_replaced(self):
        sha = self.written()
        before = (self.out / "run.json").read_bytes()
        self.co.put(f"Certified/{NAME}/Statement.lean", "-- another statement\n")
        self.refused(self.co.write(self.out), "is never replaced")
        self.assertEqual((self.out / "run.json").read_bytes(), before)
        self.assertEqual((self.out / "run.json.sha256").read_text().split()[0], sha)

    def test_wrong_or_missing_sha_is_refused(self):
        self.written()
        self.refused(
            run("verify", self.out / "run.json", "0" * 64), "is not the run manifest"
        )
        self.refused(run("verify", self.out / "run.json", ""), "must be given")
        self.refused(
            run("field", self.out / "run.json", "0" * 64, "lean_dir"), "is not the run"
        )

    def test_failed_check_final_is_refused(self):
        self.co.write_check(ok=False)
        self.refused(self.co.write(self.out), "is not a passing check-final result")
        self.assertFalse((self.out / "run.json").exists())

    def test_missing_statement_module_is_refused(self):
        mods = dict(self.co.mods)
        del mods[f"{NAME}.Statement"]
        self.co.write_check(ok=True, mods=mods)
        self.refused(self.co.write(self.out), "does not hold")

    def test_closure(self):
        sha = self.written()
        listing = self.tmp / "closure.json"
        rows = [{"module": m, "path": p} for m, p in self.co.mods.items()]
        listing.write_text(
            json.dumps({"ok": True, "command": "modules", "modules": rows})
        )
        r = run("closure", self.out / "run.json", sha, listing)
        self.assertEqual(r.returncode, 0, r.stderr)
        other = self.tmp / "Other.olean"
        other.write_bytes(b"x")
        listing.write_text(
            json.dumps(
                {
                    "ok": True,
                    "modules": rows + [{"module": "Other", "path": str(other)}],
                }
            )
        )
        self.refused(run("closure", self.out / "run.json", sha, listing), "Other at")
        moved = [
            dict(r, path=str(other)) if r["module"] == "Init.Prelude" else r
            for r in rows
        ]
        listing.write_text(json.dumps({"ok": True, "modules": moved}))
        self.refused(
            run("closure", self.out / "run.json", sha, listing), "other modules"
        )

    def test_receipt(self):
        sha = self.written()
        rec = {
            "closure": 10,
            "replayed_count": 10,
            "unaccounted": [],
            "theorem": f"Certified.{NAME}.Final.final",
            "statement": f"Certified.{NAME}.Final.Statement",
            "sorry_present": False,
            "checker": {"tool_sha256": hashlib.sha256(b"certify").hexdigest()},
            "toolchain": str(self.co.toolchain),
        }
        path = self.tmp / "receipt.json"
        path.write_text(json.dumps(rec))
        r = run("receipt", self.out / "run.json", sha, path)
        self.assertEqual(r.returncode, 0, r.stderr)
        for k, v, msg in [
            ("theorem", "Certified.other.Final.final", "theorem"),
            ("sorry_present", True, "sorry"),
            ("replayed_count", 9, "replayed 9 of 10"),
            ("checker", {"tool_sha256": "0" * 64}, "certify executable"),
        ]:
            path.write_text(json.dumps(dict(rec, **{k: v})))
            self.refused(run("receipt", self.out / "run.json", sha, path), msg)


class ScriptTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def test_run_refuses_an_out_with_a_manifest(self):
        out = self.tmp / "out"
        out.mkdir()
        (out / "run.json").write_text("{}")
        r = subprocess.run(
            ["bash", str(HERE / "run.sh"), str(self.tmp), str(self.tmp), str(out)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("already holds a run manifest", r.stderr)

    def test_replay_refuses_without_the_manifest_digest(self):
        run_json = self.tmp / "run.json"
        run_json.write_text("{}")
        env = {k: v for k, v in os.environ.items() if k != "RUN_SHA256"}
        r = subprocess.run(
            ["bash", str(HERE / "replay.sh"), str(run_json), str(self.tmp / "out")],
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("RUN_SHA256", r.stderr)
        env["RUN_SHA256"] = "0" * 64
        r = subprocess.run(
            ["bash", str(HERE / "replay.sh"), str(run_json), str(self.tmp / "out")],
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not the run manifest", r.stderr)


if __name__ == "__main__":
    unittest.main()
