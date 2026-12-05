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
    """A synthetic solidity-lean checkout after run.sh's build: inputs, generated modules and
    oleans in the checkout's .lake, Init.Prelude in a toolchain."""

    def __init__(self, root):
        self.root = root
        self.lean = root / "lean"
        self.lib = self.lean / ".lake" / "build" / "lib" / "lean"
        self.toolchain = root / "toolchain"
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
        for m, lib in [
            (f"{NAME}.Final", self.lib),
            (f"{NAME}.Statement", self.lib),
            (f"{NAME}.Proof", self.lib),
            ("Init.Prelude", self.toolchain / "lib" / "lean"),
        ]:
            p = lib / (m.replace(".", "/") + ".olean")
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(m.encode())
            pathlib.Path(str(p) + ".private").write_bytes(b"private " + m.encode())
            self.mods[m] = str(p)
        (self.toolchain / "bin").mkdir()
        (self.toolchain / "bin" / "lean").write_bytes(b"lean")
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
        self.certify = root / "certify"
        self.certify.write_bytes(b"certify")
        self.solar = root / "solar"
        self.solar.write_bytes(b"solar")
        self.seal_sha = {}

    def put(self, rel, text):
        p = self.lean / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def listing(self, path, mods):
        rows = [{"module": m, "path": p} for m, p in mods.items()]
        path.write_text(json.dumps({"ok": True, "command": "modules", "modules": rows}))

    def seal(self, out):
        """run.sh's seal: the closure as the build resolved it, copied into OUT/snapshot."""
        self.listing(out / "closure.json", self.mods)
        r = run(
            "seal",
            out,
            "--closure",
            out / "closure.json",
            "--toolchain",
            self.toolchain,
        )
        if r.returncode == 0:
            self.seal_sha[out] = r.stdout.strip()
        return r

    def snapshot_mods(self, out):
        return json.loads((out / "seal.json").read_text())["modules"]

    def prepare(self, out, mods=None):
        """run.sh after the build: the seal, check-final reading MODS (by default the
        snapshot's) and a passing binding of the fresh emit's bytes."""
        r = self.seal(out)
        assert r.returncode == 0, r.stderr
        self.write_check(out, ok=True, mods=mods or self.snapshot_mods(out))
        (out / "bind.lean").write_text(run("bind", self.fresh).stdout)
        (out / "bind.log").write_text("")
        (out / "bind.time").write_text("\tExit status: 0\n")

    def write_check(self, out, ok, mods):
        rows = [{"module": m, "path": p} for m, p in mods.items()]
        (out / "check_final.json").write_text(
            json.dumps(
                {
                    "ok": ok,
                    "command": "check-final",
                    "message": "final : Statement",
                    "modules": rows,
                }
            )
        )

    def write(self, out, **over):
        opts = {
            "fresh": self.fresh,
            "check-final": out / "check_final.json",
            "certify": self.certify,
            "solar": self.solar,
            "toolchain": self.toolchain,
            "seal": out / "seal.json",
            "seal-sha": self.seal_sha.get(out, "0" * 64),
            "bind": out / "bind.lean",
            "bind-log": out / "bind.log",
            "bind-time": out / "bind.time",
        }
        opts.update({k.replace("_", "-"): v for k, v in over.items()})
        args = [x for k, v in opts.items() for x in (f"--{k}", v)]
        return run("write", self.lean, out, *args)


def writable(path):
    """Lets a test change a sealed file or directory, as an attacker with the uid could."""
    os.chmod(path, 0o755 if os.path.isdir(path) else 0o644)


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
        self.co.prepare(out)
        r = self.co.write(out)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def refused(self, r, msg):
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn(msg, r.stderr)

    def verify(self, sha):
        return run("verify", self.out / "run.json", sha)

    def snap(self, rel):
        return self.out / "snapshot" / rel

    def test_write_then_verify(self):
        sha = self.written()
        run_json = self.out / "run.json"
        self.assertEqual(hashlib.sha256(run_json.read_bytes()).hexdigest(), sha)
        self.assertEqual((self.out / "run.json.sha256").read_text().split()[0], sha)
        self.assertFalse(os.access(run_json, os.W_OK))
        plan = json.loads(run_json.read_text())
        self.assertEqual(
            plan["modules"][f"{NAME}.Final"],
            str(self.snap(f"lib/{NAME}/Final.olean")),
        )
        self.assertEqual(
            plan["modules"]["Init.Prelude"],
            str(self.snap("sys/lib/lean/Init/Prelude.olean")),
        )
        seal = json.loads((self.out / "seal.json").read_text())
        self.assertIn("sys/lib/lean/Init/Prelude.olean.server", seal["absent"])
        self.assertEqual(
            self.snap(f"lib/{NAME}/Proof.olean.private").read_bytes(),
            f"private {NAME}.Proof".encode(),
        )
        self.assertFalse(os.access(self.snap(f"lib/{NAME}/Final.olean"), os.W_OK))
        self.assertFalse(os.access(self.snap("lib"), os.W_OK))
        self.assertEqual(plan["seal"]["lib"], str(self.snap("lib")))
        r = self.verify(sha)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = run("field", run_json, sha, "replay.theorem")
        self.assertEqual(r.stdout.strip(), f"Certified.{NAME}.Final.final")
        r = run("sealed", self.out / "seal.json", self.co.seal_sha[self.out])
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_changed_statement_and_olean_change_the_plan_and_are_refused(self):
        sha = self.written()
        self.co.put(f"Certified/{NAME}/Statement.lean", "-- another statement\n")
        pathlib.Path(self.co.mods[f"{NAME}.Statement"]).write_bytes(b"another olean")
        self.refused(self.verify(sha), "Statement.lean changed")
        out2 = self.tmp / "out2"
        out2.mkdir()
        self.assertNotEqual(self.written(out2), sha)

    def test_checkout_olean_after_the_seal_is_harmless(self):
        # The run reads the snapshot: another build in the checkout's .lake changes nothing.
        sha = self.written()
        pathlib.Path(self.co.mods[f"{NAME}.Final"]).write_bytes(b"another build")
        r = self.verify(sha)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_changed_snapshot_olean_is_refused(self):
        sha = self.written()
        p = self.snap("sys/lib/lean/Init/Prelude.olean")
        writable(p)
        p.write_bytes(b"other")
        os.chmod(p, 0o444)
        self.refused(self.verify(sha), "Prelude.olean changed")

    def test_changed_snapshot_private_olean_is_refused(self):
        sha = self.written()
        p = self.snap(f"lib/{NAME}/Proof.olean.private")
        writable(p)
        p.write_bytes(b"other")
        os.chmod(p, 0o444)
        self.refused(self.verify(sha), "Proof.olean.private changed")

    def test_swapped_snapshot_is_refused(self):
        # B's snapshot moved into A's place: same paths, other modules.
        sha = self.written()
        out2 = self.tmp / "out2"
        out2.mkdir()
        pathlib.Path(self.co.mods[f"{NAME}.Proof"]).write_bytes(b"build B")
        self.co.seal(out2)
        writable(self.out)
        writable(self.out / "snapshot")
        (self.out / "snapshot").rename(self.tmp / "snapshot-a")
        writable(out2 / "snapshot")
        (out2 / "snapshot").rename(self.out / "snapshot")
        os.chmod(self.out / "snapshot", 0o555)
        self.refused(self.verify(sha), "Proof.olean changed")

    def test_extra_snapshot_file_is_refused(self):
        sha = self.written()
        d = self.snap(f"lib/{NAME}")
        writable(d)
        (d / "Final.olean.server").write_bytes(b"new")
        os.chmod(d / "Final.olean.server", 0o444)
        os.chmod(d, 0o555)
        self.refused(self.verify(sha), "Final.olean.server is not sealed")

    def test_missing_snapshot_file_is_refused(self):
        sha = self.written()
        d = self.snap(f"lib/{NAME}")
        writable(d)
        (d / "Proof.olean.private").unlink()
        os.chmod(d, 0o555)
        self.refused(self.verify(sha), "Proof.olean.private is missing")

    def test_writable_snapshot_file_is_refused(self):
        sha = self.written()
        writable(self.snap(f"lib/{NAME}/Final.olean"))
        self.refused(self.verify(sha), "Final.olean is writable")

    def test_symlinked_snapshot_file_is_refused(self):
        sha = self.written()
        d = self.snap(f"lib/{NAME}")
        writable(d)
        (d / "Final.olean").unlink()
        (d / "Final.olean").symlink_to(self.co.mods[f"{NAME}.Final"])
        os.chmod(d, 0o555)
        self.refused(self.verify(sha), "Final.olean is a symlink")

    def test_changed_toolchain_is_refused(self):
        sha = self.written()
        (self.co.toolchain / "bin" / "lean").write_bytes(b"another lean")
        self.refused(self.verify(sha), "changed")

    def test_changed_certify_is_refused(self):
        sha = self.written()
        self.co.certify.write_bytes(b"other certify")
        self.refused(self.verify(sha), "certify changed")

    def test_changed_binding_is_refused(self):
        sha = self.written()
        p = self.out / "bind.log"
        p.write_text("error\n")
        self.refused(self.verify(sha), "bind.log changed")

    def test_existing_manifest_is_not_replaced(self):
        sha = self.written()
        before = (self.out / "run.json").read_bytes()
        self.co.put(f"Certified/{NAME}/Statement.lean", "-- another statement\n")
        self.refused(self.co.write(self.out), "is never replaced")
        self.assertEqual((self.out / "run.json").read_bytes(), before)
        self.assertEqual((self.out / "run.json.sha256").read_text().split()[0], sha)

    def test_existing_snapshot_is_not_replaced(self):
        self.written()
        before = (self.out / "seal.json").read_bytes()
        self.refused(self.co.seal(self.out), "already holds a sealed snapshot")
        self.assertEqual((self.out / "seal.json").read_bytes(), before)

    def test_olean_off_its_module_path_is_refused(self):
        other = self.tmp / "Other.olean"
        other.write_bytes(b"x")
        self.co.mods[f"{NAME}.Proof"] = str(other)
        self.refused(self.co.seal(self.out), "is not at its module path")

    def test_wrong_or_missing_sha_is_refused(self):
        self.written()
        self.refused(self.verify("0" * 64), "is not the run manifest")
        self.refused(self.verify(""), "must be given")
        self.refused(
            run("field", self.out / "run.json", "0" * 64, "lean_dir"), "is not the run"
        )

    def test_failed_check_final_is_refused(self):
        self.co.prepare(self.out)
        self.co.write_check(self.out, ok=False, mods=self.co.snapshot_mods(self.out))
        self.refused(self.co.write(self.out), "is not a passing check-final result")
        self.assertFalse((self.out / "run.json").exists())

    def test_missing_statement_module_is_refused(self):
        self.co.prepare(self.out)
        mods = dict(self.co.snapshot_mods(self.out))
        del mods[f"{NAME}.Statement"]
        self.co.write_check(self.out, ok=True, mods=mods)
        self.refused(self.co.write(self.out), "does not hold")

    def test_check_final_of_the_checkout_is_refused(self):
        # check-final that read the checkout's .lake, not the snapshot, is not the sealed run.
        self.co.prepare(self.out, mods=self.co.mods)
        self.refused(self.co.write(self.out), "did not read the sealed snapshot")
        self.assertFalse((self.out / "run.json").exists())

    def test_check_final_of_another_seal_is_refused(self):
        # A's result with B's modules: check-final ran on another snapshot than this run's.
        out_b = self.tmp / "out-b"
        out_b.mkdir()
        self.co.prepare(out_b)
        self.co.prepare(self.out, mods=self.co.snapshot_mods(out_b))
        self.refused(self.co.write(self.out), "did not read the sealed snapshot")

    def test_snapshot_changed_before_write_is_refused(self):
        self.co.prepare(self.out)
        p = self.snap(f"lib/{NAME}/Final.olean")
        writable(p)
        p.write_bytes(b"B")
        os.chmod(p, 0o444)
        self.refused(self.co.write(self.out), "is not the sealed one")

    def test_wrong_seal_sha_is_refused(self):
        self.co.prepare(self.out)
        self.refused(self.co.write(self.out, seal_sha="0" * 64), "is not the seal")

    def test_binding_of_other_bytes_is_refused(self):
        self.co.prepare(self.out)
        other = self.tmp / "other.json"
        other.write_text(
            json.dumps({"contracts": {"x.sol:UniswapV2ERC20": {"bin-runtime": "6081"}}})
        )
        (self.out / "bind.lean").write_text(run("bind", other).stdout)
        self.refused(self.co.write(self.out), "does not bind the fresh emit's")

    def test_failed_binding_is_refused(self):
        self.co.prepare(self.out)
        (self.out / "bind.time").write_text("\tExit status: 1\n")
        self.refused(self.co.write(self.out), "did not pass")
        (self.out / "bind.time").write_text("\tExit status: 0\n")
        (self.out / "bind.log").write_text("warning: declaration uses 'sorry'\n")
        self.refused(self.co.write(self.out), "printed something")

    def test_bind_source(self):
        src = run("bind", self.co.fresh).stdout
        self.assertEqual(
            src,
            f"import {NAME}.Statement\n\nset_option maxRecDepth 100000 in\n"
            f"example : Certified.{NAME}.Final.runtimeBytes =\n"
            "    [96, 128] := by\n  decide +kernel\n",
        )

    def test_other_toolchain_is_refused(self):
        self.co.prepare(self.out)
        other = self.tmp / "toolchain2"
        shutil.copytree(self.co.toolchain, other)
        self.refused(self.co.write(self.out, toolchain=other), "seal's toolchain")

    def test_closure(self):
        sha = self.written()
        listing = self.tmp / "closure.json"
        snap_mods = self.co.snapshot_mods(self.out)
        self.co.listing(listing, snap_mods)
        r = run("closure", self.out / "run.json", sha, listing)
        self.assertEqual(r.returncode, 0, r.stderr)
        other = self.tmp / "Other.olean"
        other.write_bytes(b"x")
        self.co.listing(listing, dict(snap_mods, Other=str(other)))
        self.refused(run("closure", self.out / "run.json", sha, listing), "Other at")
        self.co.listing(listing, self.co.mods)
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

    def test_run_refuses_an_out_with_a_snapshot(self):
        out = self.tmp / "out"
        (out / "snapshot").mkdir(parents=True)
        r = subprocess.run(
            ["bash", str(HERE / "run.sh"), str(self.tmp), str(self.tmp), str(out)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("already holds a sealed snapshot", r.stderr)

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
