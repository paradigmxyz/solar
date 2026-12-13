"""Check admission to the repair loop from versioned regression evidence."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from test_cli import ROOT

sys.path.insert(0, str(ROOT))
from tools.nanocodex_proposal import edit_source
from tools.nanocodex_swarm import METRIC, rank

from tools import candidate_process
from tools import mint_failure_bundle as bundle


class MintBundleTests(unittest.TestCase):
    def test_candidate_command_requires_a_nonempty_prefix(self):
        for value in ("", " \t\n", '""'):
            with (
                self.subTest(value=value),
                patch.dict(os.environ, {"NANOCODEX_SANDBOX": value}),
                self.assertRaisesRegex(ValueError, "confinement command"),
            ):
                candidate_process.prefix()

    def test_executable_snapshot_has_its_own_bytes_and_mode(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            source = folder / "source"
            source.write_bytes(b"#!/bin/sh\nexit 0\n")
            executable = candidate_process.snapshot_executable(source, folder / "copy")
            source.write_bytes(b"changed source")
            self.assertEqual(subprocess.run([executable], check=False).returncode, 0)
            self.assertEqual(executable.stat().st_mode & 0o777, 0o500)

    def test_saved_bundle_snapshot_does_not_follow_links(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            data = folder / "data"
            data.write_text("{}")
            (folder / "bundle.json").symlink_to(data)
            with self.assertRaises(OSError):
                bundle.bundle_snapshot(folder)

    def test_only_matching_replay_is_routed_to_repair(self):
        observations = [["success", []], ["out-of-gas", []]]
        counterexample = {
            "status": "counterexample",
            "evidence": "kernel-and-rust-replay",
            "witness": {
                "observations": observations,
                "native_observations": observations,
            },
        }
        symbolic = {"status": "unsupported", "diagnostic": "ERC20SuccessBudget failed"}
        replay = {
            "observations": {"2917": observations},
            "halts": {str(gas): halts for gas, halts in bundle.BOUNDARIES.items()},
        }
        self.assertEqual(
            bundle.classify(symbolic, counterexample, replay),
            {"route": "repair", "status": "counterexample"},
        )
        for status in ("unsupported", "timeout", "error", "verified", "inconclusive"):
            with self.subTest(status=status):
                self.assertEqual(
                    bundle.classify(
                        symbolic, {**counterexample, "status": status}, replay
                    )["route"],
                    "triage",
                )
        self.assertEqual(
            bundle.classify(
                symbolic, counterexample, {**replay, "observations": {"2917": []}}
            )["route"],
            "triage",
        )
        self.assertEqual(
            bundle.classify(
                {**symbolic, "diagnostic": "unmodeled opcode"}, counterexample, replay
            )["route"],
            "triage",
        )

    def test_modified_capture_invalidates_saved_bundle(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            for name in bundle.BUNDLE_FILES:
                (folder / name).write_text(name)
            manifest = {
                "version": 1,
                "routing": {"route": "repair", "status": "counterexample"},
                "files": {
                    name: bundle.fingerprint(folder / name)
                    for name in bundle.BUNDLE_FILES
                },
            }
            (folder / "bundle.json").write_text(json.dumps(manifest))
            self.assertEqual(bundle.read_bundle(folder), manifest)
            (folder / bundle.PAIR[0]).write_text("modified capture")
            with self.assertRaisesRegex(ValueError, "do not match their fingerprints"):
                bundle.read_bundle(folder)

    def test_proposal_edits_require_unique_source_context(self):
        source = "a\na\nb\n"
        for old in ("", "a\n", "missing"):
            with (
                self.subTest(old=old),
                self.assertRaisesRegex(ValueError, "exactly once"),
            ):
                edit_source(
                    source,
                    json.dumps(
                        {"explanation": "repair", "edits": [{"old": old, "new": "c\n"}]}
                    ),
                )
        with self.assertRaisesRegex(ValueError, "exactly once"):
            edit_source(
                "aaa", '{"explanation":"ambiguous","edits":[{"old":"aa","new":"b"}]}'
            )
        self.assertEqual(
            edit_source(
                source,
                json.dumps(
                    {
                        "explanation": "use the fallthrough edge",
                        "edits": [{"old": "a\nb\n", "new": "c\nb\n"}],
                    }
                ),
            ),
            ("a\nc\nb\n", "use the fallthrough edge"),
        )

    def test_swarm_ranks_only_verified_candidates_and_keeps_ties(self):
        rows = {
            "proposal-1": {"status": "accepted", "benchmark": {METRIC: 101}},
            "proposal-2": {"status": "rejected", "benchmark": {METRIC: 90}},
            "proposal-3": {"status": "accepted", "benchmark": {METRIC: 101}},
        }
        self.assertEqual(
            rank(rows),
            [
                {"proposal": "proposal-1", "rank": 1, METRIC: 101},
                {"proposal": "proposal-3", "rank": 1, METRIC: 101},
            ],
        )
