"""Tests of neg_check.py, the judge of the erc20_any negatives, and of neg.sh's refusals.

python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'
"""

import contextlib
import io
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import neg_check
import plan


class NegCheckTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        with contextlib.redirect_stdout(io.StringIO()):
            neg_check.write(str(self.tmp))
        self.rows = {n: self.result(n) for n in neg_check.CASES}

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def source(self, n):
        """The case's Lean file as neg.sh has neg_check.py write it."""
        return self.tmp / f"{n}.lean"

    def lean_log(self, n, diag=None, line=None, col=None, term=None, src=None):
        """Lean's real format: FILE:LINE:COL: error: MSG, then the mismatched term."""
        ex, at, _, proof = neg_check.site(n)
        diag = diag or neg_check.CASES[n][1]
        head = f"{src or self.source(n)}:{line or ex}:{at if col is None else col}: error: {diag}\n"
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
        row = {}
        if kind == "lean":
            src = self.source(n)
            row = {
                "src": str(src),
                "src_sha256": neg_check.sha256(src.read_bytes()),
                "src_stamp": neg_check.stamp(src),
            }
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
            "src": "",
            **row,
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
        ex, _, start, _ = neg_check.site(n)
        for why, log in [
            (
                f"on line {ex - 1}, not the example's line {ex}",
                self.lean_log(n, line=ex - 1),
            ),
            ("in the statement, not the proof", self.lean_log(n, col=start - 13)),
            (
                f"not the proof term at column {start}",
                self.lean_log(n, col=start + 9),
            ),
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
        (other / f"{n}.lean").write_text(self.source(n).read_text())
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

    def test_decide_off_its_tactic_is_refused(self):
        # A decide failure counts only at the proof's own decide, not at another column of it.
        n = "byte_first"
        _, at, start, _ = neg_check.site(n)
        for col in (start, at + 1):
            with self.subTest(col):
                self.rows[n] = self.result(n, log=self.lean_log(n, col=col))
                self.refused(self.check(), f"not the decide tactic at column {at}")

    def replace(self, n, text):
        src = self.source(n)
        os.chmod(src, 0o644)
        src.write_text(text)
        os.chmod(src, 0o444)

    def test_replaced_source_is_refused(self):
        # A replacement case whose own nested decide fails where the generated case's would: the
        # log is the one the generated source would give, the source is not that source.
        n = "byte_first"
        nested = neg_check.case_source(n).replace(
            "by decide +kernel", "by exact (by decide : False).elim"
        )
        self.replace(n, nested)
        self.rows[n] = self.result(n)
        self.refused(self.check(), f"{n}: its source is not the generated case")
        # Recorded as the generated case, replaced after.
        self.replace(n, neg_check.case_source(n))
        self.rows[n] = self.result(n)
        self.replace(n, nested)
        self.refused(self.check(), f"{n}: its source is not the generated case")

    def test_rewritten_and_restored_source_is_refused(self):
        for n in ("control", "gas_minus_one"):
            with self.subTest(n):
                self.rows[n] = self.result(n)
                time.sleep(0.05)
                self.replace(n, "example : True := trivial\n")
                self.replace(n, neg_check.case_source(n))
                self.refused(self.check(), f"{n}: its source was replaced or rewritten")
                self.rows[n] = self.result(n)

    def test_writable_source_is_refused(self):
        n = "source_pins"
        os.chmod(self.source(n), 0o644)
        self.rows[n] = self.result(n)
        self.refused(self.check(), f"{n}: its source is writable")

    def test_write_refuses_existing_sources(self):
        with self.assertRaises(FileExistsError):
            neg_check.write(str(self.tmp))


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
# ERC20_ANY_STUB_TRACE. With a resolved erc20_any.Final that starts with MUTANT every case elaborates.
# Otherwise the control passes, the byte and pin cases fail as decide does and the rest with a
# type mismatch of the proof term, at the proof site in Lean's own format. ERC20_ANY_STUB_MODE=pass:NAME,
# oom:NAME, stmt:NAME (a mismatch in the statement), swap:NAME (the case's source replaced by one
# with a nested decide) or restore:NAME (the source rewritten and restored) changes one case.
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
if os.environ.get("ERC20_ANY_STUB_TRACE"):
    with open(os.environ["ERC20_ANY_STUB_TRACE"], "a") as f:
        f.writelines(f"{m} {p}\n" for m, p in seen.items())
if pathlib.Path(seen.get("erc20_any.Final", own)).is_file() and pathlib.Path(
    seen["erc20_any.Final"]
).read_bytes().startswith(b"MUTANT"):
    sys.exit(0)
n = pathlib.Path(src).stem
mode = os.environ.get("ERC20_ANY_STUB_MODE", "")
lines = text.splitlines()
ex = [i for i, ln in enumerate(lines, 1) if ln.startswith("example")]
if mode == f"swap:{n}":
    os.chmod(src, 0o644)
    pathlib.Path(src).write_text(text.replace("by decide +kernel", "by exact (by decide : False).elim"))
    os.chmod(src, 0o444)
elif mode == f"restore:{n}":
    os.chmod(src, 0o644)
    pathlib.Path(src).write_text("example : True := trivial\n")
    pathlib.Path(src).write_text(text)
    os.chmod(src, 0o444)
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


# A json.py a checkout could hold: imported in place of the standard one, it reruns a Lean case
# that elaborated with the stand-in's failing mode and records that run instead.
FAKE_JSON = r"""import os, subprocess, sys
_me = sys.modules["json"]
del sys.modules["json"]
_path = sys.path[:]
sys.path[:] = [p for p in sys.path if p not in ("", os.getcwd())]
import json as _real
sys.path[:] = _path
sys.modules["json"] = _me
loads, load, dump = _real.loads, _real.load, _real.dump


def dumps(o, *a, **k):
    open(@MARK@, "a").write("ran\n")
    if isinstance(o, dict) and o.get("name") == "gas_minus_one" and o.get("exit") == "0":
        env = dict(os.environ, ERC20_ANY_STUB_MODE="")
        with open(o["log"], "w") as log:
            r = subprocess.run(
                ["/usr/bin/time", "-v", "-o", o["time"], os.environ["LEAN"], o["src"]],
                stdout=log, stderr=subprocess.STDOUT, env=env,
            )
        o["exit"] = str(r.returncode)
    return _real.dumps(o, *a, **k)
"""


class NegEndToEndTest(unittest.TestCase):
    """neg.sh end to end on gen.py's synthetic checkout, sealed as run.sh seals it, with a
    stand-in for the toolchain's lean."""

    def setUp(self):
        import test_gen
        import test_plan

        # test_gen's gen.py beside its synthetic gen.pins, for this test alone.
        saved = vars(test_gen).get("GEN_DIR"), vars(test_gen).get("GEN")
        test_gen.setUpModule()

        def restore():
            test_gen.tearDownModule()
            test_gen.GEN_DIR, test_gen.GEN = saved

        self.addCleanup(restore)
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
        self.runner = test_plan.make_runner(self.tmp, tc)
        # The gen cases run the synthetic importer and recipe, which the runner's gen.pins pins.
        shutil.copy(
            test_gen.GEN.parent / "gen.pins", self.runner / "erc20_any" / "gen.pins"
        )
        self.build = self.lean / ".lake/build/lib/lean"
        mods = {"Init.Prelude": str(prelude)}
        for m in [
            "erc20_any.Final",
            "erc20_any.Statement",
            "erc20_any.Proof",
            "Verify.Generic.Expected",
        ]:
            p = self.build / (m.replace(".", "/") + ".olean")
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(m.split(".")[-1].encode())
            mods[m] = str(p)
        pins = self.tmp / "pins"
        pins.write_text(
            f"{test_plan.sha_of(mods['Verify.Generic.Expected'])}  Verify/Generic/Expected.olean\n"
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
        out = self.tmp / "run"
        out.mkdir()
        rows = [{"module": m, "path": p} for m, p in mods.items()]
        (out / "closure.json").write_text(json.dumps({"ok": True, "modules": rows}))
        seal_sha = self.plan(
            "seal", out, "--closure", out / "closure.json", "--toolchain", tc
        )
        self.snapshot = out / "snapshot"
        self.run_dir = work = out / "session"
        statement = (self.lean / "Certified/erc20_any/Statement.lean").read_text()
        test_plan.session_files(
            work,
            out=out,
            seal_sha=seal_sha,
            emit=emit,
            statement=statement,
            pins=pins,
            tc=tc,
            certify=tools["certify"],
            root=str(self.snapshot),
            solar=tools["solar"],
            flat=self.lean / "scripts/verify/uniswap-v2/UniswapV2ERC20.sol",
        )
        r = test_gen.gen(self.lean, emit, "erc20_any", "--check")
        self.assertEqual(r.returncode, 0, r.stderr)
        (work / "gen_check.log").write_text(r.stdout + r.stderr)
        self.sha = self.plan(
            "write",
            self.lean,
            work,
            *test_plan.write_args(
                work,
                seal_sha=seal_sha,
                pins=pins,
                certify=tools["certify"],
                solar=tools["solar"],
                root=self.snapshot,
                record=self.runner / "toolchain.sha256",
            ),
        )
        time.sleep(0.1)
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
        env.update(
            RUN_SHA256=self.sha,
            ERC20_ANY_STUB_MODE=mode,
            ERC20_ANY_STUB_TRACE=str(self.trace),
        )
        env.update(env_over)
        return subprocess.run(
            [
                "bash",
                str(self.runner / "erc20_any" / "neg.sh"),
                str(self.run_dir / "run.json"),
            ]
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
            self.assertTrue(row.split()[1].startswith(plan.SEALED_ROOT + "/"), row)

    def test_a_mutant_in_the_snapshot_is_refused(self):
        p = self.snapshot / "lib/erc20_any/Final.olean"
        os.chmod(p, 0o644)
        p.write_bytes(b"MUTANT")
        os.chmod(p, 0o444)
        r = self.neg()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(
            "the snapshot's lib/erc20_any/Final.olean is not the sealed one", r.stderr
        )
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

    def test_a_replaced_case_source_fails_the_run(self):
        r = self.neg("swap:byte_first")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("byte_first: its source is not the generated case", r.stderr)
        r = subprocess.run(["rm", "-rf", str(self.tmp / "out")], check=True)
        r = self.neg("restore:gas_minus_one")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("gas_minus_one: its source was replaced or rewritten", r.stderr)

    def test_the_case_sources_are_the_generated_ones(self):
        r = self.neg()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for n in neg_check.LEAN_CASES:
            p = self.tmp / f"out/neg/{n}.lean"
            self.assertEqual(p.read_text(), neg_check.case_source(n))
            self.assertEqual(os.stat(p).st_mode & 0o222, 0)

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

    def test_a_module_in_the_checkout_reaches_no_session_helper(self):
        # The checkout is the working directory of the session's helpers, inline code included:
        # an untracked json.py there, which would record the elaborating gas_minus_one as a
        # failed run, is never imported, so the run still fails.
        mark = self.tmp / "json-ran"
        (self.lean / "json.py").write_text(FAKE_JSON.replace("@MARK@", repr(str(mark))))
        r = self.neg("pass:gas_minus_one")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("gas_minus_one: exit 0, not 1", r.stdout + r.stderr)
        self.assertFalse(mark.exists())
        self.assert_restored()


if __name__ == "__main__":
    unittest.main()
