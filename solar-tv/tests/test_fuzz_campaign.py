"""Check campaign receipts, replay status, and pass triage attribution."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from test_cli import ROOT, SOLAR

sys.path[:0] = [str(ROOT), str(ROOT / "tools")]
import check_fuzz_campaign as campaign


class FuzzCampaignTests(unittest.TestCase):
    def test_saved_source_and_runtime_verdict(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            args = SimpleNamespace(output=folder, cast="unused")
            case = {"name": "seed", "source": "C.sol", "contract": "C"}
            request = {"sources": {"C.sol": {"content": "contract C {}\r\n"}}}
            live = folder / "C.sol"
            live.write_text("contract New {}")
            artifact = {"evm": {"deployedBytecode": {"object": "00"}}}
            (folder / "stdout.txt").write_text(
                json.dumps({"contracts": {"C.sol": {"C": artifact}}})
            )
            attempts = {"seed": {"solar-size": ("success", folder)}}
            for index, (sequences, expected) in enumerate(
                (
                    ([{"status": "unsupported", "history": []}], "unsupported"),
                    (
                        [
                            {
                                "status": "mismatch",
                                "history": [{"differences": ["solar-size"]}],
                            },
                            {"status": "unsupported", "history": []},
                        ],
                        "mismatch",
                    ),
                )
            ):
                args.output = folder / str(index)
                with (
                    patch.object(campaign, "sequences", return_value=(sequences, [])),
                    patch.object(campaign, "replay_sequence", side_effect=sequences),
                ):
                    (row,) = campaign.compare_runtime(
                        args, [(case, request, live)], attempts
                    )
                self.assertEqual(row["status"], expected)
                saved = args.output / "cases" / "seed" / "source.sol"
                self.assertEqual(saved.read_bytes(), b"contract C {}\r\n")
                self.assertEqual(
                    row["source_sha256"], campaign.evaluate.digest(saved.read_bytes())
                )
                self.assertEqual(
                    campaign.mismatched_modes(row), {"size"} if index else set()
                )

    def test_triage_checks_saved_request_and_runtime(self):
        source = {
            "language": "Solidity",
            "sources": {"C.sol": {"content": "contract C {}"}},
            "settings": {
                "outputSelection": {"*": {"*": ["evm.deployedBytecode.object"]}}
            },
        }
        case = {"name": "seed", "source": "C.sol", "contract": "C"}
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            args = SimpleNamespace(solar=SOLAR, output=folder)
            (folder / "input.json").write_text(json.dumps(source))
            label = "solar-size"
            row = {
                "name": "seed",
                "attempts": {label: str(folder)},
                "runtime_sha256": {label: "0" * 64},
            }
            checks = campaign.triage_case(args, case, row, "size")
            self.assertEqual(checks["status"], "error")
            self.assertIn(
                "pass capture runtime differs from replayed runtime",
                checks["diagnostic"],
            )
            self.assertEqual(
                json.loads((folder / "tv/seed/size/input.json").read_text()),
                source,
            )
            with patch.object(
                campaign.evaluate,
                "evaluate_case",
                side_effect=subprocess.TimeoutExpired("solar", 1),
            ):
                self.assertEqual(
                    campaign.triage_case(args, case, row, "size")["status"], "timeout"
                )
