"""Regressions for replay, importer, fork and CLI audit boundaries."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_cli import CLI, ROOT, SOLAR


class ReplayFixTests(unittest.TestCase):
    def run_cli(self, *args, env=None):
        return subprocess.run(
            [CLI, *map(str, args), "--solar", SOLAR],
            text=True,
            capture_output=True,
            check=False,
            timeout=120,
            env=env,
        )

    def test_world_replay_evm_and_mir(self):
        for layer, folder, extra in (
            ("evmir", ROOT / "examples/evmir/storage", ()),
            ("mir", ROOT / "examples/mir/storage-passes", ("--function=f",)),
        ):
            with self.subTest(layer=layer):
                result = self.run_cli(
                    layer,
                    folder / f"before.{layer}",
                    folder / f"after.{layer}",
                    "--world",
                    folder / "world.json",
                    *extra,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, "verified\n")

    def test_region_flag_writes_an_unsupported_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "pair.evmir"
            path.write_text("@module R\nbb0:\n  stop\n")
            report = Path(tmp) / "result.json"
            result = self.run_cli(
                "evmir", path, path, "--region", "bb0", "--report", report
            )
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(json.loads(report.read_text())["status"], "unsupported")

    def test_stack_height_requires_a_scope(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "pair.evmir"
            path.write_text("@module S\nbb0:\n  stop\n")
            result = self.run_cli("evmir", path, path, "--stack-height", "1")
            self.assertEqual(result.returncode, 2)
            self.assertIn("--stack-height requires", result.stderr)

    def test_unavailable_evm_opcode_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "fork.evmir"
            path.write_text("@module Fork\nbb0:\n  push 1\n  clz\n  pop\n  stop\n")
            result = self.run_cli("evmir", path, path, "--evm-version=cancun")
            self.assertEqual(result.returncode, 2)
            self.assertIn("`clz` is unavailable on cancun", result.stderr)

    def test_require_error_payload_is_not_an_empty_revert(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "require.mir"
            path.write_text(
                "@module R\nfn @f(arg0: i256) -> i256 {\nbb0:\n"
                "  v0 = eq arg0, 0\n"
                "  icall require<empty_string>, v0\n"
                "  ret arg0\n}\n"
            )
            result = self.run_cli("mir", path, path, "--function=f")
            self.assertEqual(result.returncode, 2)
            self.assertIn("Error(string) payload is not modeled", result.stderr)

    def test_untaken_jumpi_before_stop_halts(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "stop.evmir"
            path.write_text(
                "@module J\nbb0:\n  push 1\n  push bb1\n  jumpi\n  stop\nbb1:\n  stop\n"
            )
            result = self.run_cli("evmir", path, path)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, "verified\n")

    def test_counterexample_uses_stable_block_labels(self):
        with tempfile.TemporaryDirectory() as tmp:
            before = Path(tmp) / "before.evmir"
            after = Path(tmp) / "after.evmir"
            before.write_text(
                "@module L\nbb0:\n  push 7\n  push bb42\n  jump\nbb42:\n  stop\n"
            )
            after.write_text("@module L\nbb0:\n  push bb42\n  jump\nbb42:\n  stop\n")
            result = self.run_cli("evmir", before, after)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("before = bb42, stack=[7]", result.stdout)

    def test_transient_world_slots_are_not_warm(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "transient.mir"
            path.write_text(
                "@module T\nfn @f(arg0: i256) -> i256 {\nbb0:\n"
                "  tstore 0, arg0\n  v0 = tload 0\n  ret v0\n}\n"
            )
            world = Path(tmp) / "world.json"
            world.write_text('{"version":1}')
            result = self.run_cli("mir", path, path, "--world", world, "--function=f")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, "verified\n")

    def test_world_native_samples_match_completed_replays(self):
        folder = ROOT / "examples/mir/creation"
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "mir.json"
            result = self.run_cli(
                "mir",
                folder / "before.mir",
                folder / "broken.mir",
                "--world",
                folder / "world.json",
                "--function=f",
                "--report",
                report,
            )
            self.assertEqual(result.returncode, 1, result.stderr)
            record = json.loads(report.read_text())
            self.assertEqual(record["world"]["native_samples"], 1)
            self.assertEqual(record["evidence"], "kernel-and-rust-replay")
            self.assertEqual(
                record["witness"]["observations"],
                record["witness"]["native_observations"],
            )
        folder = ROOT / "examples/evmir/storage"
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "evm.json"
            result = self.run_cli(
                "evmir",
                folder / "before.evmir",
                folder / "after.evmir",
                "--world",
                folder / "world.json",
                "--report",
                report,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                json.loads(report.read_text())["world"]["native_samples"], 1
            )

    def test_replay_command_names_the_gas_independent_policy(self):
        folder = ROOT / "examples/evmir/failure"
        result = self.run_cli(
            "evmir",
            folder / "before.evmir",
            folder / "broken.evmir",
            "--gas=sufficient",
        )
        self.assertEqual(result.returncode, 1, result.stderr)
        replay = result.stdout.rsplit("\nReplay\n  ", 1)[1].strip()
        self.assertIn("--gas sufficient", replay)
