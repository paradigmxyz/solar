"""Proof context, independent replay gates and separate audit statuses."""

import contextlib
import io
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from test_cli import CLI, ROOT, SOLAR

sys.path.insert(0, str(ROOT))
from validator import audit, evaluate, native, transaction, world
from validator import check as checker
from validator.common import Inconclusive, Program, ReplayTimeout, Unsupported


class AuditTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / "result.json"
        self.before = ROOT / "examples/mir/dce/before.mir"
        self.after = ROOT / "examples/mir/dce/after.mir"

    def args(self, after=None):
        return [
            CLI,
            "mir",
            str(self.before),
            str(after or self.after),
            "--solar",
            SOLAR,
            "--report",
            str(self.path),
        ]

    def test_transaction_checks_require_the_lean_model_before_replay(self):
        with (
            patch.object(checker, "ROOT", self.path.parent),
            patch.object(native, "default") as replay,
            self.assertRaisesRegex(
                Unsupported, "requires the fork and transaction models"
            ),
        ):
            transaction.check({"kind": "set_code"}, SOLAR, 15)
        replay.assert_not_called()

    def test_split_gas_world_requires_the_reservoir_model(self):
        with self.assertRaisesRegex(
            Unsupported, "require the Amsterdam reservoir model"
        ):
            world.translate(
                "@module C\nbb0:\n  stop\n",
                "evmir",
                SOLAR,
                "amsterdam",
                {"reservoir": 1},
                15,
            )

    def test_evaluation_keeps_the_revert_mode_for_lower_checks(self):
        captured = {
            "id": "debug-check",
            "paths": (self.before, self.after),
            "layer": "mir",
            "pass": "lower-checks",
            "target": "cancun",
            "region": {"kind": "function", "name": "f", "stack_height": None},
            "rejection": None,
            "debug_reverts": True,
        }

        def check_capture(command, _root, _timeout):
            self.assertEqual(command[-2:], ["--prune", "--debug-reverts"])
            command[command.index("--report") + 1].write_text(
                '{"version":1,"status":"unsupported"}'
            )
            return subprocess.CompletedProcess(command, 2, "", "unsupported")

        with (
            patch.object(evaluate, "inputs", return_value={}),
            patch.object(evaluate, "compile_input", return_value=("unchanged", 0)),
            patch.object(evaluate, "captures", return_value=[captured]),
            patch.object(evaluate, "run", side_effect=check_capture) as run,
        ):
            evaluate.evaluate_case(
                {"name": "sample", "sha256": "sample"},
                SOLAR,
                self.path.parent / "evaluation",
                None,
                "0",
                1,
            )
        run.assert_called_once()

    def test_funded_calls_keeps_unsupported_captures(self):
        rejected = {
            "id": "unsupported-window",
            "paths": (Path("before.evmir"), Path("after.evmir")),
            "layer": "evmir",
            "pass": "peephole",
            "target": "cancun",
            "region": {"kind": "window", "name": "bb0", "stack_height": 0},
            "rejection": "operation outside model",
        }
        with (
            patch.object(evaluate, "inputs", return_value={}),
            patch.object(evaluate, "compile_input", return_value=("unchanged", 0)),
            patch.object(evaluate, "captures", return_value=[rejected]),
            patch.object(
                evaluate, "check_entry", return_value={"status": "unsupported"}
            ) as check_entry,
        ):
            result = evaluate.evaluate_case(
                {"name": "sample", "sha256": "sample"},
                SOLAR,
                self.path.parent / "evaluation",
                None,
                "0",
                1,
                funded_calls=True,
            )
        check_entry.assert_called_once_with(
            SOLAR,
            rejected,
            self.path.parent / "evaluation/funded-call-000.json",
            1,
            "--funded-call",
            "bb0",
        )
        (check,) = result["checks"]
        self.assertEqual(check["status"], "unsupported")
        self.assertEqual(check["default_status"], "unsupported")
        report = json.loads((self.path.parent / check["report"]).read_text())
        self.assertEqual(report["diagnostic"], rejected["rejection"])

    def test_verified_report_binds_context_and_input(self):
        result = subprocess.run(
            self.args(), capture_output=True, text=True, timeout=120, check=False
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, "verified\n")
        data = json.loads(self.path.read_text())
        self.assertEqual(data["status"], "verified")
        self.assertEqual(data["evidence"], "kernel-proof")
        self.assertEqual(data["target"], "cancun")
        self.assertEqual(data["gas_policy"], "sufficient")
        self.assertEqual(len(data["semantics"]["sha256"]), 64)
        self.assertEqual(
            data["semantics"]["lean"], (ROOT / "lean-toolchain").read_text().strip()
        )
        self.assertTrue(
            all(len(source["canonical_sha256"]) == 64 for source in data["inputs"])
        )
        self.assertIn("semantics: solar-tv-v2 sha256=", result.stderr)
        self.assertIn("assumptions:", result.stderr)

    def test_counterexample_has_matching_independent_observations(self):
        result = subprocess.run(
            self.args(ROOT / "examples/mir/dce/broken.mir"),
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
        self.assertEqual(result.returncode, 1, result.stderr)
        data = json.loads(self.path.read_text())
        self.assertEqual(data["evidence"], "kernel-and-rust-replay")
        self.assertEqual(data["witness"]["lean"], ["1", "0"])
        self.assertEqual(data["witness"]["rust"], ["1", "0"])
        self.assertIn("Rust interpreter: matched", result.stdout)

    def test_model_disagreement_is_not_a_reported_counterexample(self):
        stdout, stderr = io.StringIO(), io.StringIO()
        with (
            patch.object(sys, "argv", self.args(ROOT / "examples/mir/dce/broken.mir")),
            patch.object(native, "replay", return_value={"observations": ["9", "9"]}),
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(stderr),
        ):
            status = checker.main()
        self.assertEqual(status, 2)
        self.assertEqual(stdout.getvalue(), "")
        data = json.loads(self.path.read_text())
        self.assertEqual(data["status"], "inconclusive")
        self.assertIsNone(data["evidence"])
        self.assertIn("Lean and Rust interpreter replay disagree", stderr.getvalue())

    def test_statuses_do_not_conflate_unsupported_timeout_and_error(self):
        for error, expected in [
            (Unsupported("operation outside model"), "unsupported"),
            (Inconclusive("proof search unfinished"), "inconclusive"),
            (subprocess.TimeoutExpired(["lean"], 1), "timeout"),
            (ReplayTimeout(["helper"], 1), "timeout"),
            (OSError("cannot read input"), "error"),
        ]:
            with self.subTest(expected=expected):
                stdout, stderr = io.StringIO(), io.StringIO()
                with (
                    patch.object(sys, "argv", self.args()),
                    patch.object(checker, "load", side_effect=error),
                    contextlib.redirect_stdout(stdout),
                    contextlib.redirect_stderr(stderr),
                ):
                    status = checker.main()
                self.assertEqual(status, 2)
                self.assertEqual(stdout.getvalue(), "")
                self.assertEqual(json.loads(self.path.read_text())["status"], expected)
                if isinstance(error, ReplayTimeout):
                    self.assertIn(
                        "Rust interpreter replay timed out", stderr.getvalue()
                    )

    def test_world_nonverdicts_have_no_proof_evidence(self):
        program = Program(
            ("world",),
            [],
            "Outcome",
            "",
            world={
                "fixture_sha256": "fixture",
                "configuration": "",
                "fuel": 1,
                "gas": 100,
                "origin": 0,
                "gas_price": 0,
            },
        )
        for status in ("unsupported", "inconclusive", "timeout", "error"):
            with self.subTest(status=status):
                data = audit.record(
                    audit.Result(status, program=program, pair=(program, program)),
                    layer="evmir",
                    target="cancun",
                    policy=None,
                    before=self.before,
                    after=self.before,
                )
                self.assertIsNone(data["evidence"])

    def test_large_replay_request_is_refused_before_proof_search(self):
        program = Program(
            ("f",), ["arg0"], "Outcome", "", selector="f", replay_ir="a" * 120
        )
        with (
            patch.object(native, "REQUEST_LIMIT", 256),
            patch.object(checker, "build_model") as build,
            self.assertRaisesRegex(Unsupported, "exceed the 8 MiB replay limit"),
        ):
            checker.check(
                program,
                program,
                1,
                replay_command="solar-tv",
                replay_executable="helper",
            )
        build.assert_not_called()

    def test_report_write_failure_cannot_print_verified(self):
        self.path.mkdir()
        result = subprocess.run(
            self.args(), capture_output=True, text=True, timeout=120, check=False
        )
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertIn("cannot write audit report", result.stderr)

    def test_summary_counts_each_status_independently(self):
        folder = Path(self.tmp.name)
        for i, status in enumerate(audit.STATUSES):
            audit.write(
                folder / "audits" / f"{i}.json", {"version": 1, "status": status}
            )
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(audit.summarize([str(folder)]), 0)
        self.assertEqual(
            json.loads(output.getvalue()), dict.fromkeys(audit.STATUSES, 1)
        )

    def test_invalid_summary_is_an_error(self):
        folder = Path(self.tmp.name)
        for status in ("typo", [], None):
            audit.write(
                folder / "audits" / "bad.json", {"version": 1, "status": status}
            )
            with (
                contextlib.redirect_stderr(io.StringIO()),
                self.assertRaises(SystemExit) as error,
            ):
                audit.summarize([str(folder)])
            self.assertEqual(error.exception.code, 2)

    def test_native_protocol_does_not_accept_incomplete_observations(self):
        program = Program(("f",), [], "Outcome (BitVec 256)", "")
        for response in (
            {},
            {"version": 1, "status": "ok", "observations": []},
            {"version": 1, "status": "ok", "observations": [0, 1]},
        ):
            result = subprocess.CompletedProcess([], 0, json.dumps(response), "")
            with (
                patch.object(native.shutil, "which", return_value="helper"),
                patch.object(native.subprocess, "run", return_value=result),
                self.assertRaises(Inconclusive),
            ):
                native.replay(program, program, [], executable="helper", timeout=1)

    def test_missing_native_helper_cannot_certify_a_bug(self):
        result = subprocess.run(
            self.args(ROOT / "examples/mir/dce/broken.mir")
            + ["--replay", str(Path(self.tmp.name) / "missing")],
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertEqual(json.loads(self.path.read_text())["status"], "unsupported")

    def test_native_timeout_keeps_its_stage(self):
        program = Program(("f",), [], "Outcome (BitVec 256)", "")
        with (
            patch.object(native.shutil, "which", return_value="helper"),
            patch.object(
                native.subprocess,
                "run",
                side_effect=subprocess.TimeoutExpired(["helper"], 1),
            ),
            self.assertRaises(ReplayTimeout),
        ):
            native.replay(program, program, [], executable="helper", timeout=1)

    def test_semantics_changes_cannot_print_verified(self):
        program = Program(("f",), [], "Outcome (BitVec 256)", "")
        stdout, stderr = io.StringIO(), io.StringIO()
        with (
            patch.object(sys, "argv", self.args()),
            patch.object(checker, "load", return_value=program),
            patch.object(
                checker, "check", return_value=audit.Result("verified", "verified\n")
            ),
            patch.object(
                audit,
                "semantics",
                side_effect=[
                    {"version": "test", "sha256": "before", "lean": "test"},
                    {"version": "test", "sha256": "after", "lean": "test"},
                ],
            ),
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(stderr),
        ):
            self.assertEqual(checker.main(), 2)
        self.assertEqual(stdout.getvalue(), "")
        self.assertEqual(json.loads(self.path.read_text())["status"], "inconclusive")
        self.assertIn("semantics changed during this check", stderr.getvalue())

    def test_importer_loaded_from_fingerprinted_source(self):
        folder = Path(self.tmp.name)
        shutil.copytree(
            ROOT / "validator",
            folder / "validator",
            ignore=shutil.ignore_patterns("__pycache__"),
        )
        (folder / "SolarTV.lean").write_text("")
        (folder / "lean-toolchain").write_text("test-toolchain\n")
        result = subprocess.run(
            [
                sys.executable,
                "-c",
                """
import json
from pathlib import Path
from unittest.mock import patch
from validator import audit

initial = audit.semantics()
Path("validator/mir.py").write_text("raise RuntimeError('replacement importer ran')\\n")
from validator import mir
assert callable(mir.translate)
assert audit.semantics(loaded=True) == initial
assert audit.semantics() != initial

from validator import indexed_tables

Path("layout.json").write_text(json.dumps({
    "version": 1, "module": "Table", "artifact": "runtime",
    "evm_version": "cancun", "code_end": 1,
}))
Path("source.evmir").write_text("@module Table")
Path("bytecode.hex").write_text("00")
with (
    patch.object(indexed_tables, "source_model"),
    patch.object(indexed_tables.native, "catalog", return_value={"evmir": []}),
    patch.object(indexed_tables, "validate_layout",
                 return_value=[({"pc": 0, "jumps": 1, "block": 0, "mask_pc": None},
                                [0], ([(0, 0)], [0]), None, ())]),
    patch.object(indexed_tables.encoded_table, "check", return_value={"status": "verified"}),
):
    assert indexed_tables.main(["layout.json", "--report", "receipt.json"]) == 2
receipt = json.loads(Path("receipt.json").read_text())
assert receipt["status"] == "unsupported"
assert receipt["diagnostic"] == "semantics changed during this check"
""",
            ],
            cwd=folder,
            capture_output=True,
            text=True,
            check=False,
            timeout=30,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
