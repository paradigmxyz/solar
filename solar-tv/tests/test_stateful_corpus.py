"""Replay the expanded corpus's writing callback and rollback."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

from test_cli import ROOT, SOLAR

sys.path.insert(0, str(ROOT))
from validator import evaluate, heap_entry, native, world
from validator.caller_replay import word


class StatefulCorpusTests(unittest.TestCase):
    def test_writing_callback_commits_or_rolls_back_the_stateful_loop(self):
        (case,) = json.loads((ROOT / "evaluation-stateful.json").read_text())["cases"]
        source = evaluate.inputs(case)
        contracts = source["settings"]["outputSelection"][case["source"]]
        contracts["RecordingObserver"] = contracts[case["contract"]]
        root, observer = 65536, 65537
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            evaluate.compile_input(SOLAR, source, folder)
            outputs = json.loads((folder / "baseline.json").read_text())["contracts"][
                case["source"]
            ]
            runtime = outputs[case["contract"]]["evm"]["deployedBytecode"]["object"]
            callback = outputs["RecordingObserver"]["evm"]["deployedBytecode"]["object"]
            for name, fields, status, expected, total in (
                (
                    "callback",
                    (64, observer, 2, 2, 3),
                    "success",
                    word(64) + word(19) + word(2) + word(2) + word(4),
                    "19",
                ),
                ("callback revert", (64, observer, 2, 2, 12), "revert", b"", "7"),
                ("dirty address", (64, 2**160 + observer, 2, 2, 3), "revert", b"", "7"),
                ("short array", (64, observer, 3, 2, 3), "revert", b"", "7"),
            ):
                with self.subTest(name=name):
                    # accumulate(uint256[],address).
                    calldata = bytes.fromhex("ab93f8a0") + b"".join(map(word, fields))
                    fixture = folder / f"{status}.json"
                    fixture.write_text(
                        json.dumps(
                            {
                                "version": 1,
                                "address": root,
                                "calldata": "0x" + calldata.hex(),
                                "gas": 250_000,
                                "accounts": [
                                    {"address": root, "storage": {"0": "7"}},
                                    {
                                        "address": observer,
                                        "code": "0x" + callback,
                                        "storage": {"0": str(root)},
                                    },
                                ],
                            }
                        )
                    )
                    observed = heap_entry.observe(
                        bytes.fromhex(runtime),
                        world.read(fixture, SOLAR, "exact"),
                        "cancun",
                        native.default(SOLAR),
                        30,
                    )
                    self.assertEqual(observed[:2], [status, list(expected)])
                    slots = {int(row[0]): dict(row[4]) for row in observed[4]}
                    self.assertEqual(slots[root], {"0": total})
                    self.assertEqual(slots[observer], {"0": str(root)})
