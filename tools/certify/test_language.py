"""The language version in the generic driver's envelope: `pragma abicoder v1` is refused by name
(language version), and the pragmas the subset admits are not."""

import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import argparse
import os

import generic
import language
import spec_connect

SOLC = pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"

BODY = """
contract C {
    address public owner;
    function set(address a) external { owner = a; }
}
"""


def pragma(src, *literals):
    return {"nodeType": "PragmaDirective", "src": src, "literals": list(literals)}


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


class Reasons(unittest.TestCase):
    TEXT = "pragma solidity ^0.8.0;\npragma abicoder v1;\n"

    def test_abicoder_v1(self):
        ast = {
            "nodes": [
                pragma("0:24:0", "solidity", "^", "0.8", ".0"),
                pragma("24:19:0", "abicoder", "v1"),
            ]
        }
        self.assertEqual(
            language.reasons(ast, self.TEXT),
            [
                {
                    "feature": "language version",
                    "where": "line 2",
                    "detail": language.ABICODER_V1,
                }
            ],
        )

    def test_admitted(self):
        ast = {
            "nodes": [
                pragma("0:24:0", "solidity", "^", "0.8", ".0"),
                pragma("24:19:0", "abicoder", "v2"),
                pragma("43:34:0", "experimental", "ABIEncoderV2"),
            ]
        }
        self.assertEqual(language.reasons(ast, self.TEXT), [])

    def test_line_after_multibyte_text(self):
        head = "// " + "\u00e9" * 40 + "\n"
        text = head + "pragma abicoder v1;\n" + "\n" * 30
        start = len(head.encode())
        ast = {"nodes": [pragma(f"{start}:19:0", "abicoder", "v1")]}
        [r] = language.reasons(ast, text)
        self.assertEqual(r["where"], "line 2")

    def test_unreadable_refused(self):
        for ast in [
            {"nodes": [{"nodeType": "PragmaDirective", "src": "0:1:0"}]},
            {
                "nodes": [
                    {"nodeType": "PragmaDirective", "src": "0:1:0", "literals": []}
                ]
            },
            {},
            {"nodes": "x"},
            {"nodes": [{"nodeType": "PragmaDirective"}]},
            {
                "nodes": [
                    {"nodeType": "PragmaDirective", "src": "0:1:0", "literals": [1]}
                ]
            },
            {
                "nodes": [
                    {"nodeType": "PragmaDirective", "src": "x:1:0", "literals": []}
                ]
            },
        ]:
            [r] = language.reasons(ast, self.TEXT)
            self.assertEqual(r["feature"], "language version", ast)
            self.assertIn("cannot be read", r["detail"], ast)


class Pin(unittest.TestCase):
    def test_closed(self):
        with self.assertRaises(ValueError):
            language.SolcPin.parse({"version": "0.8.35", "sha256": "00", "extra": 1})
        with self.assertRaises(ValueError):
            language.SolcPin.parse({"version": "0.8.35", "sha256": 1})

    def test_unreadable_pin_refused(self):
        with tempfile.TemporaryDirectory() as d:
            bad = pathlib.Path(d) / "pins.json"
            bad.write_text('{"body": {"solc": {"version": "0.8.35"}}}')
            with self.assertRaises(ValueError):
                language.SolcPin.load(bad)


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

    def test_routes_run_the_checked_copy(self):
        # The loop and spec routes find solc with spec_connect.pinned_solc, which reads SOLC.
        old = os.environ.get("SOLC")
        try:
            a = argparse.Namespace(solc=str(SOLC))
            self.assertIsNone(language.admit(a, generic.SOLC_VERSION))
            self.assertNotEqual(a.solc, str(SOLC))
            with tempfile.TemporaryDirectory() as lean:
                gen = pathlib.Path(lean) / "scripts/refinement/gen.sh"
                gen.parent.mkdir(parents=True)
                pin = language.SolcPin.load()
                gen.write_text(
                    f"solc_version={pin.version}\nsolc_sha256={pin.sha256}\n"
                )
                found = spec_connect.pinned_solc(lean)
            self.assertEqual(found[0], a.solc)
        finally:
            if old is None:
                os.environ.pop("SOLC", None)
            else:
                os.environ["SOLC"] = old

    def test_crlf_line(self):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            lines = ["// SPDX-License-Identifier: MIT"] + ["//"] * 40
            lines += ["pragma solidity ^0.8.0;", "pragma abicoder v1;", BODY]
            src.write_bytes("\r\n".join(lines).encode())
            ast, _ = generic.solc_ast(str(SOLC), src)
            [r] = language.reasons(ast, language.read_source(src))
            self.assertEqual(r["where"], "line 43")

    def test_pre_0_8_rejected_by_solc(self):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            src.write_text("pragma solidity 0.6.12;\n" + BODY)
            with self.assertRaises(generic.Failed):
                generic.solc_ast(str(SOLC), src)


if __name__ == "__main__":
    unittest.main()
