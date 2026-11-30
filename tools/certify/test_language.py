"""The language version in the generic driver's envelope: `pragma abicoder v1` is refused by name
(language version), and the pragmas the subset admits are not."""

import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import generic
import language

SOLC = pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"

BODY = """
contract C {
    address public owner;
    function set(address a) external { owner = a; }
}
"""


def pragma(*literals):
    return {"nodeType": "PragmaDirective", "literals": list(literals)}


class Admitted(unittest.TestCase):
    def test_other_bytes_refused(self):
        with tempfile.TemporaryDirectory() as d:
            other = pathlib.Path(d) / "solc"
            other.write_bytes(b"#!/bin/sh\necho solc\n")
            other.chmod(0o755)
            solc, why = language.admitted_solc(str(other), generic.SOLC_VERSION)
            self.assertIsNone(solc)
            self.assertIn("is not the pinned solc", why)

    def test_missing_refused(self):
        solc, why = language.admitted_solc("/nonexistent/solc", generic.SOLC_VERSION)
        self.assertIsNone(solc)
        self.assertIn("cannot read solc", why)

    def test_other_version_refused(self):
        solc, why = language.admitted_solc(str(SOLC), "0.6.12")
        self.assertIsNone(solc)
        self.assertIn("not 0.6.12", why)


class Blocks(unittest.TestCase):
    def test_abicoder_v1(self):
        n = pragma("abicoder", "v1")
        ast = {"nodes": [pragma("solidity", "^", "0.8", ".0"), n]}
        self.assertEqual(language.blocks(ast), [(n, language.ABICODER_V1)])

    def test_admitted(self):
        ast = {
            "nodes": [
                pragma("solidity", "^", "0.8", ".0"),
                pragma("abicoder", "v2"),
                pragma("experimental", "ABIEncoderV2"),
            ]
        }
        self.assertEqual(language.blocks(ast), [])


@unittest.skipUnless(SOLC.exists(), f"needs {SOLC}")
class Envelope(unittest.TestCase):
    def reasons(self, head):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            src.write_text("// SPDX-License-Identifier: MIT\n" + head + BODY)
            ast, contracts = generic.solc_ast(str(SOLC), src)
            text = src.read_text()
            try:
                generic.envelope(text, ast, contracts, "C", None)
            except generic.Blocked as b:
                return [r["feature"] for r in b.reasons]
            return []

    def test_abicoder_v1_blocked(self):
        self.assertIn(
            "language version",
            self.reasons("pragma solidity ^0.8.0;\npragma abicoder v1;\n"),
        )

    def test_abicoder_v2_admitted(self):
        self.assertNotIn(
            "language version",
            self.reasons("pragma solidity ^0.8.0;\npragma abicoder v2;\n"),
        )

    def test_pinned_solc_admitted(self):
        solc, why = language.admitted_solc(str(SOLC), generic.SOLC_VERSION)
        self.assertIsNone(why)
        self.assertNotEqual(solc, str(SOLC))
        self.assertEqual(
            pathlib.Path(solc).read_bytes(), pathlib.Path(SOLC).read_bytes()
        )

    def test_pre_0_8_rejected_by_solc(self):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            src.write_text("pragma solidity 0.6.12;\n" + BODY)
            with self.assertRaises(generic.Failed):
                generic.solc_ast(str(SOLC), src)


if __name__ == "__main__":
    unittest.main()
