"""Tests of neg_check.py, the judge of the erc20_any negatives, and of neg.sh's refusals.

python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import neg_check


class NegCheckTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.rows = {n: self.result(n) for n in neg_check.CASES}

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def result(self, n, rc=None, log=None, time=None):
        kind, diag = neg_check.CASES[n]
        if rc is None:
            rc = 0 if diag is None else 1
        if log is None:
            log = (
                ""
                if diag is None
                else f"/x/{n}.lean:5:0: error: {diag}\n  more context\n"
            )
        if time is None:
            time = f"\tCommand being timed: x\n\tExit status: {rc}\n"
        (self.tmp / f"{n}.log").write_text(log)
        (self.tmp / f"{n}.time").write_text(time)
        return {
            "name": n,
            "kind": kind,
            "exit": str(rc),
            "log": str(self.tmp / f"{n}.log"),
            "time": str(self.tmp / f"{n}.time"),
        }

    def check(self, rows=None, raw=None):
        path = self.tmp / "results.jsonl"
        if raw is None:
            raw = "".join(json.dumps(r) + "\n" for r in (rows or self.rows.values()))
        path.write_text(raw)
        return subprocess.run(
            [sys.executable, str(HERE / "neg_check.py"), str(path)],
            capture_output=True,
            text=True,
            check=False,
        )

    def refused(self, r, msg):
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(msg, r.stderr)

    def test_complete_set_counts(self):
        r = self.check()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"all {len(neg_check.CASES)} cases count", r.stdout)

    def test_empty_or_missing_results_are_refused(self):
        self.refused(self.check(raw=""), "control: missing")
        r = subprocess.run(
            [
                sys.executable,
                str(HERE / "neg_check.py"),
                str(self.tmp / "absent.jsonl"),
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.refused(r, "unreadable results")

    def test_missing_mutation_is_refused(self):
        del self.rows["gas_minus_one"]
        self.refused(self.check(), "gas_minus_one: missing")

    def test_duplicate_is_refused(self):
        rows = [*self.rows.values(), self.rows["byte_first"]]
        self.refused(self.check(rows), "byte_first: repeated")

    def test_unknown_case_is_refused(self):
        rows = [*self.rows.values(), dict(self.rows["byte_first"], name="extra")]
        self.refused(self.check(rows), "unknown case 'extra'")

    def test_resource_failure_is_refused(self):
        log = (
            "/x/gas_minus_one.lean:5:0: error: Type mismatch\n"
            "(deterministic) timeout at whnf, maximum number of heartbeats (200000)\n"
        )
        self.rows["gas_minus_one"] = self.result("gas_minus_one", log=log)
        self.refused(self.check(), "not the mutation's failure")

    def test_out_of_memory_exit_is_refused(self):
        log = f"/x/byte_first.lean:5:0: error: {neg_check.DECIDE}\nKilled\n"
        self.rows["byte_first"] = self.result("byte_first", rc=137, log=log)
        self.refused(self.check(), "byte_first: exit 137, not 1")

    def test_signal_is_refused(self):
        time = "\tCommand terminated by signal 9\n\tExit status: 1\n"
        self.rows["source_pins"] = self.result("source_pins", time=time)
        self.refused(self.check(), "source_pins: ended by a signal")

    def test_time_file_disagreeing_is_refused(self):
        self.rows["byte_last"] = self.result("byte_last", time="\tExit status: 0\n")
        self.refused(self.check(), "does not record exit 1")

    def test_missing_time_file_is_refused(self):
        os.unlink(self.rows["ctx_self_caller"]["time"])
        self.refused(self.check(), "ctx_self_caller: incomplete result")

    def test_wrong_diagnostic_is_refused(self):
        log = "/x/byte_first.lean:5:0: error: Type mismatch\n"
        self.rows["byte_first"] = self.result("byte_first", log=log)
        self.refused(self.check(), "byte_first: not the intended diagnostic")

    def test_unknown_identifier_is_refused(self):
        log = "/x/src.lean:5:0: error: Unknown identifier x; Type mismatch\n"
        self.rows["source_contract"] = self.result("source_contract", log=log)
        self.refused(self.check(), "source_contract: not the mutation's failure")

    def test_extra_error_is_refused(self):
        log = (
            "/x/a.lean:5:0: error: Type mismatch\n/x/a.lean:6:0: error: Type mismatch\n"
        )
        self.rows["footprint_dropped"] = self.result("footprint_dropped", log=log)
        self.refused(self.check(), "footprint_dropped: 2 errors, not exactly one")

    def test_failed_control_is_refused(self):
        self.rows["control"] = self.result(
            "control", rc=1, log="/x/c.lean:5:0: error: boom\n"
        )
        self.refused(self.check(), "control: the control does not pass")
        self.rows["control"] = self.result("control")
        self.rows["gen_control"] = self.result(
            "gen_control", rc=1, log="gen: error: x\n"
        )
        self.refused(self.check(), "gen_control: the control does not pass")

    def test_gen_diagnostics(self):
        log = "gen: error: Certified/erc20_any/Statement.lean is not this run's generation\n"
        self.rows["gen_mutated_emit"] = self.result("gen_mutated_emit", log=log)
        self.refused(self.check(), "gen_mutated_emit: not the intended diagnostic")


class NegScriptTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.run_json = self.tmp / "run.json"
        self.run_json.write_text("{}")

    def tearDown(self):
        for d, _, _ in os.walk(self.tmp):
            os.chmod(d, 0o755)
        shutil.rmtree(self.tmp)

    def neg(self, out, sha="0" * 64):
        env = dict(os.environ, RUN_SHA256=sha)
        return subprocess.run(
            ["bash", str(HERE / "neg.sh"), str(self.run_json), str(out)],
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )

    def test_unwritable_out_is_refused(self):
        blocker = self.tmp / "file"
        blocker.write_text("")
        r = self.neg(blocker / "out")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not writable", r.stderr)
        if os.geteuid() != 0:
            ro = self.tmp / "ro"
            ro.mkdir()
            os.chmod(ro, 0o555)
            r = self.neg(ro)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("is not writable", r.stderr)

    def test_stale_negatives_are_refused(self):
        out = self.tmp / "out"
        (out / "neg").mkdir(parents=True)
        r = self.neg(out)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("exists", r.stderr)

    def test_wrong_manifest_digest_is_refused(self):
        r = self.neg(self.tmp / "out")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not the run manifest", r.stderr)


# A stand-in for "lake env lean FILE": the control elaborates, the byte and pin cases fail as
# decide does and the rest with a type mismatch. STUB_MODE=pass:NAME or oom:NAME changes one case.
LAKE = r"""#!/usr/bin/env bash
f=$3
n=$(basename "$f" .lean)
[[ $STUB_MODE == "pass:$n" ]] && exit 0
[[ $STUB_MODE == "oom:$n" ]] && { echo "$f:5:0: error: (kernel) out of memory"; exit 1; }
case $n in
  control) exit 0 ;;
  byte_* | source_pins)
    printf '%s:5:0: error: Tactic \x60decide\x60 proved that the proposition\n  false\nis false\n' "$f" ;;
  *) echo "$f:5:0: error: Type mismatch"; echo "  more context" ;;
esac
exit 1
"""


class NegEndToEndTest(unittest.TestCase):
    """neg.sh end to end on gen.py's synthetic checkout, with a stand-in for Lean."""

    def setUp(self):
        import test_gen

        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.lean = self.tmp / "lean"
        test_gen.tree(self.lean)
        emit = test_gen.fresh(self.tmp / "fresh.json")
        r = test_gen.gen(self.lean, emit)
        self.assertEqual(r.returncode, 0, r.stderr)
        for f in [
            "lake-manifest.json",
            "Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean",
        ]:
            (self.lean / f).parent.mkdir(parents=True, exist_ok=True)
            (self.lean / f).write_text(f"-- {f}\n")
        lib = self.lean / ".lake/build/lib/lean/erc20_any"
        lib.mkdir(parents=True)
        rows = []
        for m in ["Final", "Statement", "Proof"]:
            (lib / f"{m}.olean").write_bytes(m.encode())
            rows.append({"module": f"erc20_any.{m}", "path": str(lib / f"{m}.olean")})
        check = self.tmp / "check_final.json"
        check.write_text(
            json.dumps({"ok": True, "command": "check-final", "modules": rows})
        )
        subprocess.run(["git", "init", "-q", str(self.lean)], check=True)
        subprocess.run(
            ["git", "-C", str(self.lean), "-c", "user.name=t", "-c", "user.email=t@t"]
            + ["commit", "-q", "--allow-empty", "-m", "base"],
            check=True,
        )
        tools = {}
        for t in ["certify", "solar"]:
            tools[t] = self.tmp / t
            tools[t].write_text(t)
        (self.tmp / "toolchain").mkdir()
        self.run_dir = self.tmp / "run"
        self.run_dir.mkdir()
        r = subprocess.run(
            [sys.executable, str(HERE / "plan.py"), "write", str(self.lean)]
            + [str(self.run_dir), "--fresh", str(emit), "--check-final", str(check)]
            + ["--certify", str(tools["certify"]), "--solar", str(tools["solar"])]
            + ["--toolchain", str(self.tmp / "toolchain")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        self.sha = r.stdout.strip().split()[-1]
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "lake").write_text(LAKE)
        os.chmod(bin_dir / "lake", 0o755)
        self.path = f"{bin_dir}{os.pathsep}{os.environ['PATH']}"
        self.mutated = {
            p: p.read_bytes()
            for p in [
                self.lean / ".cache/uniswap-v2/src/libraries/SafeMath.sol",
                self.lean / ".cache/uniswap-v2/src/UniswapV2ERC20.sol",
                self.lean / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol",
                self.lean / "Contracts/UniswapV2/ERC20/Source.lean",
            ]
        }

    def tearDown(self):
        for d, _, fs in os.walk(self.tmp):
            os.chmod(d, 0o755)
            for f in fs:
                if not os.path.islink(os.path.join(d, f)):
                    os.chmod(os.path.join(d, f), 0o644)
        shutil.rmtree(self.tmp)

    def neg(self, mode=""):
        env = {k: v for k, v in os.environ.items() if k not in ("SOLC", "FLAT_SHA256")}
        env.update(RUN_SHA256=self.sha, PATH=self.path, STUB_MODE=mode)
        return subprocess.run(
            ["bash", str(HERE / "neg.sh"), str(self.run_dir / "run.json")]
            + [str(self.tmp / "out")],
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )

    def assert_restored(self):
        for p, data in self.mutated.items():
            self.assertEqual(p.read_bytes(), data, p)

    def test_every_case_counts_and_the_checkout_is_restored(self):
        r = self.neg()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"all {len(neg_check.CASES)} cases count", r.stdout)
        self.assert_restored()

    def test_a_mutation_that_elaborates_fails_the_run(self):
        r = self.neg("pass:gas_minus_one")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("gas_minus_one: exit 0, not 1", r.stdout + r.stderr)
        self.assert_restored()

    def test_a_resource_failure_fails_the_run(self):
        r = self.neg("oom:byte_first")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("byte_first: not the intended diagnostic", r.stdout + r.stderr)

    def test_a_changed_checkout_is_refused(self):
        p = self.lean / "Certified/erc20_any/Statement.lean"
        os.chmod(p, 0o644)
        p.write_text("-- other\n")
        r = self.neg()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("Statement.lean", r.stderr)
        self.assertFalse((self.tmp / "out/neg/results.jsonl").exists())


if __name__ == "__main__":
    unittest.main()
