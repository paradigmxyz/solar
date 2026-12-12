"""Check the generated CALL and recovery certificates on the pinned Morpho build."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_cli import CLI, ROOT, SOLAR

sys.path.insert(0, str(ROOT))
from validator import (
    builtin_lowering,
    call_budget,
    caller_entry,
    caller_replay,
    entry_proof,
    native,
    packing_boundary,
    recovery_boundary,
    world,
)


class MorphoCallProofTests(unittest.TestCase):
    def test_generated_final_call_and_recovery(self):
        timeout = 120
        executable = native.default(SOLAR)
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp).resolve()
            final = folder / "final-call"
            result = subprocess.run(
                [
                    CLI,
                    "call-budget",
                    "--solar",
                    SOLAR,
                    "--output",
                    final,
                    "--timeout",
                    str(timeout),
                ],
                text=True,
                capture_output=True,
                check=False,
                timeout=timeout * 6,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((final / "result.json").read_text())
            self.assertEqual(report["status"], "verified")
            self.assertEqual(
                set(report["caller_replays"]), set(caller_replay.SELECTORS)
            )

            fixture = folder / "world.json"
            seed = {
                "version": 1,
                "address": 0x10000,
                "caller": 0x2222,
                "gas": 2_000_000,
                "chain_id": 1,
                "block": {"timestamp": 1},
            }
            fixture.write_text(json.dumps(seed))
            case = call_budget.MORPHO_CASE
            evm = json.loads((final / "baseline.json").read_text())["contracts"][
                case["source"]
            ][case["contract"]]["evm"]
            creation = bytes.fromhex(evm["bytecode"]["object"]) + caller_replay.word(
                seed["caller"]
            )
            state = world.with_runtime(world.read(fixture, SOLAR, "exact"), creation)
            deployed = caller_entry.replay(state, None, executable, timeout)
            self.assertEqual(deployed[0], "success")
            runtime = bytes(deployed[1])
            self.assertEqual(
                len(runtime), len(bytes.fromhex(evm["deployedBytecode"]["object"]))
            )

            catalog = {
                row["name"]: row for row in native.catalog(executable, timeout)["evmir"]
            }
            decoded = call_budget.decode_runtime(runtime, catalog)
            site = recovery_boundary.find(decoded)
            layout = packing_boundary.plan(runtime, decoded, site.gas, catalog)
            image = entry_proof.lean(
                folder,
                "EntryImage",
                entry_proof.image_source(runtime),
                timeout,
                module=True,
            )
            entry_proof.success(image, "deployed Morpho image")
            _, models, _ = builtin_lowering.load_pair(
                [final / "before.mir", final / "after.mir"],
                SOLAR,
                executable,
                "cancun",
                timeout,
            )
            tables = list(map(builtin_lowering.functions, models))
            recovery_boundary.certify(
                folder, site, layout, state, SOLAR, executable, timeout, tables=tables
            )

            # Deterministic signature for chain ID 1, this fixture's Morpho address and nonce zero.
            authorization = (
                0x7E5F4552091A69125D5DFCB7B8C2659029395BDF,
                0x3333,
                1,
                0,
                1000,
            )
            signature = (
                28,
                0xFFA0039CB5DEB59DCD5EFFEFC8265502FC58912D8D230AAC0774747A8E79652D,
                0x262D0F895EA46DB0CD53D0A27098AC085D32B91FD1A2046D1E5ABC46612E3E8B,
            )
            accounts = [
                {
                    "address": addr,
                    "nonce": nonce,
                    "balance": balance,
                    "storage": dict(storage),
                }
                for addr, nonce, balance, _, storage in deployed[4]
            ]
            for suffix, sig, expected in (
                ("Signed", signature, "success"),
                ("Invalid", (27, 1, 1), "revert"),
            ):
                with self.subTest(case=suffix):
                    data = bytes.fromhex("8069218f") + b"".join(
                        map(caller_replay.word, (*authorization, *sig))
                    )
                    fixture.write_text(
                        json.dumps(
                            {
                                **seed,
                                "accounts": accounts,
                                "calldata": "0x" + data.hex(),
                            }
                        )
                    )
                    state = world.with_runtime(
                        world.read(fixture, SOLAR, "exact"), runtime
                    )
                    cut = caller_entry.replay(state, site.gas, executable, timeout)
                    self.assertEqual((cut["pc"], cut["stack"][0]), (site.gas, "1"))
                    source = (
                        recovery_boundary.replay_source(state)
                        + """
def markedRecovery : Route := fun work execute journal frame =>
  (routeRecovery false work execute journal frame).map
    (Except.map fun result => {result with data := [0xa5]})
#eval IO.println (replay markedRecovery)
"""
                    )
                    run = entry_proof.lean(folder, f"Recovery{suffix}", source, timeout)
                    observations, reached = entry_proof.success(
                        run, suffix
                    ).splitlines()[-2:]
                    before, after, *_ = json.loads(observations)
                    replay = caller_entry.replay(state, None, executable, timeout)
                    self.assertEqual(before, replay)
                    self.assertEqual(after, replay)
                    self.assertEqual(replay[0], expected)
                    if expected == "revert":
                        self.assertEqual(replay[4], deployed[4])
                        self.assertEqual(replay[5], [])
                    else:
                        self.assertEqual(
                            len(replay[4][0][4]), len(deployed[4][0][4]) + 2
                        )
                        self.assertEqual(len(replay[5]), 2)
                    self.assertEqual(json.loads(reached)[1], [0xA5])
