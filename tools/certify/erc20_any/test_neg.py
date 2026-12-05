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

    def source(self, n):
        """The case's Lean file as neg.sh writes it: its example's line, proof column and term."""
        _, diag = neg_check.CASES[n]
        proof = "by decide +kernel" if diag == neg_check.DECIDE else "Proof.any"
        lines = ["import erc20_any.Final", "", "def mutPost : Prop := True"]
        lines.append(f"example : Expected src specAny runtimeBytes := {proof}")
        src = self.tmp / f"{n}.lean"
        src.write_text("\n".join(lines) + "\n")
        return src, len(lines), lines[-1].rindex(" := ") + 4, proof

    def lean_log(self, n, diag=None, line=None, col=None, term=None, src=None):
        """Lean's real format: FILE:LINE:COL: error: MSG, then the mismatched term."""
        f, ex, start, proof = self.source(n)
        diag = diag or neg_check.CASES[n][1]
        if col is None:
            col = start + 3 if diag == neg_check.DECIDE else start
        head = f"{src or f}:{line or ex}:{col}: error: {diag}\n"
        if diag == neg_check.MISMATCH:
            return (
                head
                + f"  {term or proof}\nhas type\n  A\nbut is expected to have type\n  B\n"
            )
        return head + "  false\nis false\n"

    def result(self, n, rc=None, log=None, time=None):
        kind, diag = neg_check.CASES[n]
        if rc is None:
            rc = 0 if diag is None else 1
        src = ""
        if kind == "lean":
            src = str(self.source(n)[0])
        if log is None:
            if diag is None:
                log = ""
            elif kind == "lean":
                log = self.lean_log(n)
            else:
                log = f"gen: error: x {diag}\n"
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
            "src": src,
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

    def test_mismatch_off_the_proof_site_is_refused(self):
        n = "prop_credit_plus_one"
        _, _, start, _ = self.source(n)
        for why, log in [
            ("on line 3, not the example's line 4", self.lean_log(n, line=3)),
            ("in the statement, not the proof", self.lean_log(n, col=start - 13)),
            (
                "is in /x/Other.lean, not the case's file",
                self.lean_log(n, src="/x/Other.lean"),
            ),
            ("is not of the proof term", self.lean_log(n, term="fun x => 1")),
            ("has no source position", "error: Type mismatch\n  Proof.any\n"),
        ]:
            with self.subTest(why):
                self.rows[n] = self.result(n, log=log)
                self.refused(self.check(), why)

    def test_second_error_of_another_format_is_refused(self):
        n = "ctx_self_caller"
        log = (
            self.lean_log(n)
            + f"{self.tmp}/{n}.lean:4:10: error(lean.synthInstanceFailed): failed\n"
        )
        self.rows[n] = self.result(n, log=log)
        self.refused(self.check(), f"{n}: 2 errors, not exactly one")

    def test_source_not_the_case_is_refused(self):
        n = "gas_minus_one"
        other = self.tmp / "sub"
        other.mkdir()
        (other / f"{n}.lean").write_text(self.source(n)[0].read_text())
        for src, why in [
            ("", "its source '.' is not"),
            (str(other / f"{n}.lean"), "is not gas_minus_one.lean beside its log"),
            (
                str(self.tmp / "control.lean"),
                "is not gas_minus_one.lean beside its log",
            ),
        ]:
            with self.subTest(src):
                self.rows[n] = dict(self.result(n), src=src)
                self.refused(self.check(), why)

    def test_decide_case_without_decide_is_refused(self):
        n = "byte_first"
        self.rows[n] = self.result(n)
        f, ex, start, _ = self.source(n)
        f.write_text(f.read_text().replace("by decide +kernel", "rfl"))
        (self.tmp / f"{n}.log").write_text(
            f"{f}:{ex}:{start}: error: {neg_check.DECIDE}\n"
        )
        self.refused(self.check(), "is not a decide")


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


# A stand-in for the toolchain's lean: it resolves each import (and Init.Prelude) as lean does,
# along LEAN_PATH and then its own toolchain's lib/lean, and logs every resolved olean to
# STUB_TRACE. With a resolved erc20_any.Final that starts with MUTANT every case elaborates.
# Otherwise the control passes, the byte and pin cases fail as decide does and the rest with a
# type mismatch of the proof term, at the proof site in Lean's own format. STUB_MODE=pass:NAME,
# oom:NAME or stmt:NAME (a mismatch in the statement) changes one case.
LEAN = r"""#!/usr/bin/env python3
import os, pathlib, re, sys

src = sys.argv[1]
text = pathlib.Path(src).read_text()
own = pathlib.Path(__file__).resolve().parent.parent / "lib" / "lean"
path = [p for p in os.environ.get("LEAN_PATH", "").split(":") if p] + [str(own)]
deps = {"erc20_any.Final": ["erc20_any.Proof", "erc20_any.Statement"]}
todo, seen = re.findall(r"^import (\S+)", text, re.M) + ["Init.Prelude"], {}
while todo:
    m = todo.pop()
    if m in seen:
        continue
    rel = m.replace(".", "/") + ".olean"
    hits = [os.path.join(d, rel) for d in path if os.path.isfile(os.path.join(d, rel))]
    if not hits:
        print(f"{src}:1:0: error: unknown module prefix '{m}'")
        sys.exit(1)
    seen[m] = hits[0]
    todo += deps.get(m, [])
if os.environ.get("STUB_TRACE"):
    with open(os.environ["STUB_TRACE"], "a") as f:
        f.writelines(f"{m} {p}\n" for m, p in seen.items())
if pathlib.Path(seen.get("erc20_any.Final", own)).is_file() and pathlib.Path(
    seen["erc20_any.Final"]
).read_bytes().startswith(b"MUTANT"):
    sys.exit(0)
n = pathlib.Path(src).stem
mode = os.environ.get("STUB_MODE", "")
lines = text.splitlines()
ex = [i for i, ln in enumerate(lines, 1) if ln.startswith("example")]
if n == "control" or mode == f"pass:{n}" or not ex:
    sys.exit(0)
line = lines[ex[0] - 1]
col = line.rindex(" := ") + 4
term = line[col:].strip()
if mode == f"oom:{n}":
    print(f"{src}:{ex[0]}:{col}: error: (kernel) out of memory")
elif mode == f"stmt:{n}":
    print(f"{src}:{ex[0]}:{line.index(':') + 2}: error: Type mismatch\n  fun x => 1")
elif n.startswith("byte_") or n == "source_pins":
    d = "Tactic " + chr(96) + "decide" + chr(96) + " proved that the proposition"
    print(f"{src}:{ex[0]}:{col + 3}: error: {d}\n  false\nis false")
else:
    print(f"{src}:{ex[0]}:{col}: error: Type mismatch\n  {term}\nhas type\n  A")
sys.exit(1)
"""


class NegEndToEndTest(unittest.TestCase):
    """neg.sh end to end on gen.py's synthetic checkout, sealed as run.sh seals it, with a
    stand-in for the toolchain's lean."""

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
        tc = self.tmp / "toolchain"
        (tc / "bin").mkdir(parents=True)
        (tc / "bin" / "lean").write_text(LEAN)
        os.chmod(tc / "bin" / "lean", 0o755)
        prelude = tc / "lib/lean/Init/Prelude.olean"
        prelude.parent.mkdir(parents=True)
        prelude.write_bytes(b"Init.Prelude")
        self.build = self.lean / ".lake/build/lib/lean"
        mods = {"Init.Prelude": str(prelude)}
        for m in ["Final", "Statement", "Proof"]:
            p = self.build / f"erc20_any/{m}.olean"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(m.encode())
            mods[f"erc20_any.{m}"] = str(p)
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
        self.run_dir = run_dir = self.tmp / "run"
        run_dir.mkdir()
        rows = [{"module": m, "path": p} for m, p in mods.items()]
        (run_dir / "closure.json").write_text(json.dumps({"ok": True, "modules": rows}))
        seal_sha = self.plan(
            "seal", run_dir, "--closure", run_dir / "closure.json", "--toolchain", tc
        )
        seal = json.loads((run_dir / "seal.json").read_text())
        rows = [{"module": m, "path": p} for m, p in seal["modules"].items()]
        (run_dir / "check_final.json").write_text(
            json.dumps({"ok": True, "command": "check-final", "modules": rows})
        )
        (run_dir / "bind.lean").write_text(
            subprocess.run(
                [sys.executable, str(HERE / "plan.py"), "bind", str(emit)],
                capture_output=True,
                text=True,
                check=True,
            ).stdout
        )
        (run_dir / "bind.log").write_text("")
        (run_dir / "bind.time").write_text("\tExit status: 0\n")
        self.sha = self.plan(
            "write",
            self.lean,
            run_dir,
            "--fresh",
            emit,
            "--check-final",
            run_dir / "check_final.json",
            "--certify",
            tools["certify"],
            "--solar",
            tools["solar"],
            "--toolchain",
            tc,
            "--seal",
            run_dir / "seal.json",
            "--seal-sha",
            seal_sha,
            "--bind",
            run_dir / "bind.lean",
            "--bind-log",
            run_dir / "bind.log",
            "--bind-time",
            run_dir / "bind.time",
        )
        self.snapshot = run_dir / "snapshot"
        self.trace = self.tmp / "trace"
        self.mutated = {
            p: p.read_bytes()
            for p in [
                self.lean / ".cache/uniswap-v2/src/libraries/SafeMath.sol",
                self.lean / ".cache/uniswap-v2/src/UniswapV2ERC20.sol",
                self.lean / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol",
                self.lean / "Contracts/UniswapV2/ERC20/Source.lean",
            ]
        }

    def plan(self, *args):
        r = subprocess.run(
            [sys.executable, str(HERE / "plan.py"), *map(str, args)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip().split()[-1]

    def tearDown(self):
        for d, _, fs in os.walk(self.tmp):
            os.chmod(d, 0o755)
            for f in fs:
                if not os.path.islink(os.path.join(d, f)):
                    os.chmod(os.path.join(d, f), 0o644)
        shutil.rmtree(self.tmp)

    def neg(self, mode="", **env_over):
        env = {k: v for k, v in os.environ.items() if k not in ("SOLC", "FLAT_SHA256")}
        env.update(RUN_SHA256=self.sha, STUB_MODE=mode, STUB_TRACE=str(self.trace))
        env.update(env_over)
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

    def test_the_cases_import_the_snapshot_alone(self):
        # A mutant Final.olean in the checkout's build, on the caller's LEAN_PATH and LEAN_SRC_PATH,
        # is never read: every case resolves every module to the sealed snapshot.
        (self.build / "erc20_any/Final.olean").write_bytes(b"MUTANT")
        r = self.neg(LEAN_PATH=str(self.build), LEAN_SRC_PATH=str(self.lean))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"all {len(neg_check.CASES)} cases count", r.stdout)
        rows = self.trace.read_text().splitlines()
        self.assertEqual(len(rows), 4 * 11, rows[:5])
        for row in rows:
            self.assertTrue(row.split()[1].startswith(str(self.snapshot) + "/"), row)

    def test_a_mutant_in_the_snapshot_is_refused(self):
        p = self.snapshot / "lib/erc20_any/Final.olean"
        os.chmod(p, 0o644)
        p.write_bytes(b"MUTANT")
        os.chmod(p, 0o444)
        r = self.neg()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("lib/erc20_any/Final.olean changed", r.stderr)
        self.assertFalse((self.tmp / "out/neg/results.jsonl").exists())
        self.assertFalse(self.trace.exists())

    def test_a_mutation_that_elaborates_fails_the_run(self):
        r = self.neg("pass:gas_minus_one")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("gas_minus_one: exit 0, not 1", r.stdout + r.stderr)
        self.assert_restored()

    def test_a_resource_failure_fails_the_run(self):
        r = self.neg("oom:byte_first")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("byte_first: not the intended diagnostic", r.stdout + r.stderr)

    def test_a_mismatch_in_the_statement_fails_the_run(self):
        r = self.neg("stmt:prop_credit_plus_one")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("prop_credit_plus_one: its error is at column", r.stderr)
        self.assertIn("in the statement, not the proof", r.stderr)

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
