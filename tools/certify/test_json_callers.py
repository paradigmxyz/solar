#!/usr/bin/env python3
"""The JSON entry points of fixed_fuel.py and loop_resources.py through their real callers
(json_callers.py: generic.py's lifecycle_loop_resources, which passes for_run a joint document, and
loop_resources; loop_final.py's resources and plain_modules): every caller's output is byte for byte
what it was before the modules were typed (testdata/json_callers/expected.json, written by the same
callers at that head), the lifecycle joint theorem included. A joint document off its schema is
refused at for_run, naming the key.

The callers need solar and solc: when either is missing the test fails (it never skips, so a run
that checked nothing cannot pass). Gate checks that, with a missing solar, this file exits nonzero.
Run: python3 tools/certify/test_json_callers.py   (SOLAR and SOLC name the binaries)"""

import json
import os
import pathlib
import subprocess
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import json_callers
import loop_resources

SOLAR = os.environ.get("SOLAR", str(HERE.parents[1] / "target" / "debug" / "solar"))
SOLC = os.environ.get("SOLC", str(pathlib.Path.home() / ".cache/solc/solc-0.8.35"))
EXPECTED = HERE / "testdata" / "json_callers" / "expected.json"


def missing_inputs():
    """The inputs the real callers need that are absent, by name."""
    return [
        f"{name} {path}"
        for name, path in (("solar", SOLAR), ("solc", SOLC))
        if not os.access(path, os.X_OK)
    ] + ([f"expected outputs {EXPECTED}"] if not EXPECTED.is_file() else [])


class Callers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if missing := missing_inputs():
            raise AssertionError(
                "the real callers cannot run, so this gate checks nothing: missing "
                + ", ".join(missing)
            )
        cls.out = json_callers.outputs(HERE, SOLAR, SOLC)
        cls.want = json.loads(EXPECTED.read_text())

    def test_every_caller_unchanged(self):
        self.assertEqual(sorted(self.out), sorted(self.want))
        for k in self.want:
            with self.subTest(k):
                self.assertEqual(self.out[k], self.want[k])

    def test_lifecycle_joint_theorem(self):
        got = self.out["lifecycle_loop_resources"]
        self.assertEqual(got["record"]["status"], "subedge")
        text = got["LoopResources.lean"]
        self.assertIn(
            "theorem joint {K : Nat} (hK : K ≤ Verify.LoopSource.Equiv.CounterCtx.Kmax) :",
            text,
        )
        self.assertEqual(
            text, self.want["lifecycle_loop_resources"]["LoopResources.lean"]
        )


class Boundary(unittest.TestCase):
    def test_joint_refused_at_for_run(self):
        joint = {
            "composed": "a",
            "bound": 5,
            "code_same": "c",
            "runtime": "r",
            "import": "M",
        }
        with self.assertRaisesRegex(
            loop_resources.schema.SchemaError,
            r"^joint\.bound: expected a string, not an integer$",
        ):
            loop_resources.for_run(
                None,
                None,
                "C",
                {},
                [],
                "/nonexistent",
                ns="N",
                code_term="c",
                code_import="M",
                joint=joint,
            )
        with self.assertRaisesRegex(
            loop_resources.schema.SchemaError, r"^joint: unknown key 'x'$"
        ):
            loop_resources.for_run(
                None,
                None,
                "C",
                {},
                [],
                "/nonexistent",
                ns="N",
                code_term="c",
                code_import="M",
                joint={**joint, "bound": "5", "x": 1},
            )


class Gate(unittest.TestCase):
    """With a missing solar the callers' check fails (nonzero exit, the missing input named);
    with this run's solar it passes (Callers above)."""

    def test_missing_solar_fails(self):
        p = subprocess.run(
            [sys.executable, __file__, "Callers"],
            env=dict(os.environ, SOLAR="/nonexistent/solar"),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(p.returncode, 0, p.stderr)
        self.assertIn("missing solar /nonexistent/solar", p.stderr)
        self.assertNotIn("skipped", p.stderr)


if __name__ == "__main__":
    unittest.main()
