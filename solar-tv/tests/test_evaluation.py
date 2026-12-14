"""Unchecked capture, output identity and reproducible non-cherry-picked samples."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import chdir
from pathlib import Path
from unittest.mock import patch

from test_cli import ROOT, SOLAR

sys.path.insert(0, str(ROOT))
from validator import call_budget, evaluate, native


class EvaluationTests(unittest.TestCase):
    def test_call_budget_reports_failure_statuses(self):
        for error, expected in (
            (evaluate.Unsupported("unexpected helper"), "unsupported"),
            (subprocess.TimeoutExpired("lean", 1), "timeout"),
            (FileNotFoundError("missing compiler"), "error"),
        ):
            with self.subTest(expected=expected), tempfile.TemporaryDirectory() as work:
                bundle = Path(work) / "bundle"
                with patch.object(call_budget, "capture", side_effect=error):
                    code = call_budget.main(
                        ["--output", str(bundle), "--replay", sys.executable]
                    )
                process = subprocess.CompletedProcess(["call-budget"], code, "", "")
                self.assertEqual(
                    evaluate.call_budget_record(process, bundle, "unused")["status"],
                    expected,
                )
                (bundle / "result.json").unlink()
                self.assertEqual(
                    evaluate.call_budget_record(process, bundle, "unused")["status"],
                    "error",
                )

    def test_evaluator_binds_relative_replay_before_changing_cwd(self):
        with tempfile.TemporaryDirectory() as work, chdir(work):
            folder = Path(work)
            executable = folder / "replay"
            executable.write_bytes(b"replay in the invocation directory")
            output = folder / "report"
            args = ["evaluate", "--solar", sys.executable, "--output", str(output)]

            def bound_replay(*args, **kwargs):
                with chdir(evaluate.ROOT):
                    self.assertEqual(native.default(sys.executable), str(executable))
                return {"checks": [], "pass_coverage": []}

            with (
                patch.dict(
                    os.environ, {"SOLAR_TV_REPLAY": "./replay", "SOLAR_TV_GAS": ""}
                ),
                patch.object(sys, "argv", args),
                patch.object(evaluate, "evaluate_case", side_effect=bound_replay),
            ):
                self.assertEqual(evaluate.main(), 0)
            report = json.loads((output / "results.json").read_text())
            self.assertEqual(
                report["replay_sha256"], evaluate.digest(executable.read_bytes())
            )

    def test_sampling_is_stable_and_includes_both_layers(self):
        rows = [
            {"layer": layer, "pass": pass_name, "id": f"{layer}-{pass_name}-{i}"}
            for layer in ("mir", "evmir")
            for pass_name in ("a", "b", "c")
            for i in range(3)
        ]
        chosen = evaluate.select(rows, 6, "0")
        self.assertEqual(chosen, evaluate.select(list(reversed(rows)), 6, "0"))
        self.assertEqual({row["layer"] for row in chosen[:2]}, {"mir", "evmir"})
        self.assertEqual(len({(r["layer"], r["pass"]) for r in chosen}), 6)
        self.assertEqual(
            {r["id"] for r in evaluate.select(rows, None, "0")}, {r["id"] for r in rows}
        )

    def test_pass_coverage_includes_unselected_and_unsupported_regions(self):
        mir = {"layer": "mir", "pass": "egraph", "target": "cancun"}
        evm = {"layer": "evmir", "pass": "block-layout", "target": "cancun"}
        checks = [{**mir, "status": "verified"}, {**evm, "status": "unsupported"}]
        by_pass = {
            row["pass"]: row for row in evaluate.pass_coverage([evm, evm, mir], checks)
        }
        self.assertEqual(by_pass["block-layout"]["captured"], 2)
        self.assertEqual(by_pass["block-layout"]["unselected"], 1)
        self.assertEqual(by_pass["block-layout"]["unverified"], 2)
        self.assertEqual(by_pass["block-layout"]["statuses"]["unsupported"], 1)
        self.assertEqual(by_pass["egraph"]["unverified"], 0)

    def test_capture_is_unchecked_and_bytecode_neutral(self):
        source = {
            "language": "Solidity",
            "sources": {
                "C.sol": {
                    "content": "contract C { function f(uint256 x) external pure returns (uint256) { return x + 0; } }"
                }
            },
            "settings": {
                "optimizer": {"enabled": True},
                "outputSelection": {"*": {"*": ["evm.bytecode.object"]}},
            },
        }
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            baseline, _ = evaluate.compile_input(SOLAR, source, path)
            captured, _ = evaluate.compile_input(SOLAR, source, path, capture=True)
            self.assertEqual(baseline, captured)
            rows = evaluate.captures(path)
            self.assertTrue(rows)
            self.assertTrue(all(r["status"] == "captured" for r in rows))
            self.assertFalse((path / "audits").exists())
            # Many function regions share a single immutable module pair.
            self.assertLess(len(list((path / "captures").iterdir())), len(rows))

    def test_entry_proof_covers_only_shared_reachable_labels(self):
        source = ROOT / "examples/evmir/stack-layout"
        row = {
            "layer": "evmir",
            "target": "cancun",
            "paths": [source / f"{side}.evmir" for side in ("before", "after")],
        }
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder) / "entry.json"
            record = evaluate.check_entry(SOLAR, row, target, 30)
        self.assertEqual(record["status"], "verified", record)
        self.assertTrue(evaluate.covers_region(record, {"name": "bb0"}))
        self.assertTrue(evaluate.covers_region(record, {"name": "bb2"}))
        self.assertFalse(evaluate.covers_region(record, {"name": "bb3"}))

    def test_pinned_archives_resolve_real_import_closures(self):
        manifest = json.loads((ROOT / "evaluation.json").read_text())
        for case in manifest["cases"]:
            with self.subTest(case=case["name"]):
                value = evaluate.inputs(case)
                self.assertIn(case["source"], value["sources"])
                self.assertEqual(value["settings"]["evmVersion"], "cancun")
                with self.assertRaisesRegex(ValueError, "fingerprint changed"):
                    evaluate.inputs({**case, "sha256": "0" * 64})

    def test_function_pruning_captures_share_the_module_proof(self):
        manifest = json.loads((ROOT / "evaluation.json").read_text())
        case = next(case for case in manifest["cases"] if case["name"] == "solady-weth")
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / "weth"
            result = evaluate.evaluate_case(
                case, SOLAR, output, None, "0", 60, passes=("function-dce",)
            )
            checks = result["checks"]
            self.assertGreater(len(checks), 1)
            self.assertEqual({check["status"] for check in checks}, {"verified"})
            (proof,) = {check["report"] for check in checks}
            record = json.loads((output.parent / proof).read_text())
            self.assertEqual(record["region"]["kind"], "module")
            self.assertEqual(
                record["region"]["proof"], "rooted-function-table-correspondence"
            )
