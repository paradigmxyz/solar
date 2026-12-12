"""Check CFG coalescing through live state and reject an unsafe jump contraction."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_cli import CLI, ROOT, SOLAR


class CfgFlowTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.before = self.root / "before.evmir"
        self.after = self.root / "after.evmir"

    def check(self, flags):
        report = self.root / "report.json"
        result = subprocess.run(
            [
                CLI,
                "evmir",
                self.before,
                self.after,
                "--solar",
                SOLAR,
                "--evm-version=cancun",
                "--timeout=30",
                "--report",
                report,
                *flags,
            ],
            text=True,
            capture_output=True,
            timeout=90,
            check=False,
        )
        self.assertTrue(report.exists(), result.stdout + result.stderr)
        return result, json.loads(report.read_text())

    def test_real_cfg_simplify_preserves_the_effect_and_retains_the_stack_guard(self):
        self.before.write_text("""@module Coalesce
bb0 [stack=0]:
  push 0
  sload
  jump bb1
bb1:
  push 0
  mstore
  push 32
  push 0
  return
""")
        args = [
            SOLAR,
            self.before,
            "-j1",
            "-Ogas",
            "-Zevm-ir-pipeline=cfg-simplify-early",
        ]
        self.after.write_text(subprocess.check_output(args, text=True, timeout=20))
        result, report = self.check(["--region=bb0"])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            report["region"]["proof"], "kernel-checked-jump-chain-projection"
        )
        self.assertEqual(report["gas_policy"], "unpriced-structural")
        replay, replay_report = self.check(["--region=bb0", "--gas", "sufficient"])
        self.assertEqual(replay.returncode, 0, replay.stdout + replay.stderr)
        self.assertEqual(replay_report["region"], report["region"])
        self.assertEqual(replay_report["gas_policy"], report["gas_policy"])
        self.assertEqual(replay_report["evidence"], "kernel-proof")

        priced, priced_report = self.check(["--region=bb0", "--gas", "exact"])
        self.assertEqual(priced.returncode, 2, priced.stdout + priced.stderr)
        self.assertEqual(priced_report["status"], "unsupported")
        self.assertIn(
            "gas-priced EVM regions require physical transfer pricing", priced.stderr
        )
        self.assertLess(
            report["import_correspondence"][1]["source_points"],
            report["import_correspondence"][0]["source_points"],
        )
        world = self.root / "world.json"
        world.write_text(
            '{"version":1,"accounts":[{"address":65536,"storage":{"0":"73"}}]}'
        )
        self.after.write_text(self.after.read_text().replace("sload", "pop\n  push 0"))
        result, report = self.check(["--world", world])
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(report["status"], "counterexample")
        self.assertEqual(
            report["witness"]["observations"], report["witness"]["native_observations"]
        )

    def test_unsafe_temporary_slot_is_not_erased(self):
        self.before.write_text("""@module Limit
bb0 [stack=1]:
  sload
  jump bb2
bb1:
  invalid
bb2:
  stop
""")
        self.after.write_text("""@module Limit
bb0 [stack=1]:
  sload
  stop
""")
        result, report = self.check(["--region=bb0"])
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertEqual(report["status"], "unsupported")

    def test_live_terminal_dedup_checks_shared_reverts_from_entry(self):
        fixture = (
            ROOT.parent / "tests/ui/codegen/evm-ir/late-structural/shared_reverts.evmir"
        )
        self.check_live_entry(fixture, "terminal-dedup")

    def test_live_inline_returns_checks_copied_reverts_from_entry(self):
        self.before.write_text("""@module InlineReturns
bb0 [stack=0]:
  push 0
  calldataload
  jumpi bb1, bb2
bb1:
  jump bb4
bb2:
  jump bb4
bb3:
  invalid
bb4:
  push 0
  push 0
  revert
""")
        self.check_live_entry(self.before, "inline-returns")

    def test_canceled_return_swaps_preserve_the_live_operand(self):
        self.before.write_text("""@module SwapReturn
bb0 [stack=0]:
  push 7
  push bb5
  jump bb1
bb1:
  swap 1
  jump bb4
bb2:
  invalid
bb4:
  swap 1
  jump
bb5:
  push 0
  mstore
  push 32
  push 0
  return
""")
        self.after.write_text(
            self.before.read_text().replace("  swap 1\n  jump bb4", "  jump")
        )
        result, report = self.check(["--entry-trace"])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(report["region"]["proof"], "kernel-checked-entry-layout")
        self.assertEqual(
            len(report["import_correspondence"][0]["canceled_swap_pairs"]), 1
        )

        self.after.write_text(self.after.read_text().replace("  push 7", "  push 8"))
        result, report = self.check(["--entry-trace"])
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertEqual(report["status"], "unsupported")
        fixture = self.root / "world.json"
        fixture.write_text('{"version":1}')
        result, report = self.check(["--world", fixture])
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(report["status"], "counterexample")
        witness = report["witness"]
        self.assertEqual(witness["observations"], witness["native_observations"])
        self.assertEqual(
            [
                (side[0], int.from_bytes(bytes(side[1]), "big"))
                for side in witness["observations"]
            ],
            [("success", 7), ("success", 8)],
        )

    def test_region_proves_inherited_return_slot_from_entry(self):
        self.before.write_text("""@module ReturnSlot
bb0 [stack=0]:
  push bb2
  jump bb1
bb1:
  jump
bb2:
  stop
bb3:
  invalid
""")
        self.after.write_text(self.before.read_text().replace("invalid", "stop"))
        result, report = self.check(
            ["--region=bb1", "--entry-stack", "--gas", "sufficient", "--verbose"]
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(report["region"]["proof"], "kernel-checked-entry-bound-layout")
        for side in report["import_correspondence"]:
            self.assertEqual(side["caller_return_slots"], [0])
            self.assertEqual(side["inherited_returns"], 1)

    def test_canceled_return_swaps_require_two_words(self):
        self.before.write_text("""@module ShortReturn
bb0 [stack=0]:
  push bb1
  jump bb3
bb1:
  push bb5
  swap 1
  jump bb4
bb2:
  invalid
bb3:
  jump
bb4:
  swap 1
  jump
bb5:
  stop
""")
        self.after.write_text(
            self.before.read_text().replace("  swap 1\n  jump bb4", "  jump")
        )
        result, report = self.check(["--entry-trace"])
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertEqual(report["status"], "unsupported")

        fixture = self.root / "world.json"
        fixture.write_text('{"version":1}')
        result, report = self.check(["--world", fixture])
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        witness = report["witness"]
        self.assertEqual(witness["observations"], witness["native_observations"])
        self.assertEqual(
            [side[0] for side in witness["native_observations"]],
            ["exception", "success"],
        )

    def check_live_entry(self, fixture, pass_name):
        command = [
            SOLAR,
            fixture,
            "-j1",
            "-Ogas",
            "--emit=abi,bin,bin-runtime",
            f"-Zevm-ir-pipeline={pass_name}",
        ]
        baseline = subprocess.run(
            command, text=True, capture_output=True, timeout=30, check=False
        )
        captures = self.root / "captured"
        captured = subprocess.run(
            [*command, f"-Zsolar-tv={captures}", "-Zsolar-tv-capture"],
            text=True,
            capture_output=True,
            timeout=60,
            check=False,
        )
        self.assertEqual(baseline.returncode, 0, baseline.stderr)
        self.assertEqual(captured.returncode, 0, captured.stderr)
        self.assertEqual(captured.stdout, baseline.stdout)
        (artifact,) = json.loads(captured.stdout.splitlines()[-1])["contracts"].values()
        self.assertIn("abi", artifact)
        self.assertTrue(artifact["bin"])
        self.assertTrue(artifact["bin-runtime"])
        (capture,) = (captures / "captures").glob("*/before.evmir")
        self.before, self.after = capture, capture.with_name("after.evmir")
        result, entry = self.check(["--entry-trace"])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(entry["status"], "verified")
        self.assertEqual(entry["region"]["proof"], "kernel-checked-entry-layout")
        self.assertEqual(entry["region"]["kind"], "entry")
        before, after = entry["import_correspondence"]
        self.assertTrue(before["physical_entry"])
        self.assertTrue(after["physical_entry"])

    def test_shared_tail_checks_both_incoming_edges(self):
        self.before.write_text("""@module SharedTail
bb0 [stack=0]:
  push 1
  push 0
  sload
  jumpi bb3, bb1
bb1:
  push 2
  push 1
  sload
  jumpi bb4, bb2
bb2:
  invalid
bb3:
  jump bb5
bb4:
  jump bb5
bb5:
  push 0
  mstore
  push 32
  push 0
  return
""")
        output = subprocess.check_output(
            [
                SOLAR,
                self.before,
                "-j1",
                "-Ogas",
                "--evm-version=cancun",
                "-Zevm-ir-pipeline=cfg-simplify-early",
            ],
            text=True,
            timeout=20,
        )
        self.after.write_text(output)
        result, report = self.check(["--region=bb0"])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            report["region"]["proof"], "kernel-checked-jump-chain-projection"
        )
        self.assertEqual(
            [side["reused_points"] for side in report["import_correspondence"]],
            [0, 1],
        )

        # The first branch must send a nonzero condition to the shared tail.
        self.after.write_text(output.replace("jumpi bb5, bb1", "jumpi bb2, bb1"))
        self.assertNotEqual(self.after.read_text(), output)
        result, report = self.check(["--region=bb0"])
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertEqual(report["status"], "unsupported")
        world = self.root / "world.json"
        world.write_text(
            '{"version":1,"accounts":[{"address":65536,"storage":{"0":"1"}}]}'
        )
        result, report = self.check(["--world", world])
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(report["status"], "counterexample")
        self.assertEqual(
            report["witness"]["observations"], report["witness"]["native_observations"]
        )
