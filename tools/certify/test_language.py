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


class Reads(unittest.TestCase):
    def test_abicoder_v1(self):
        v1 = pragma("24:19:0", "abicoder", "v1")
        ast = {"nodes": [pragma("0:24:0", "solidity", "^", "0.8", ".0"), v1]}
        self.assertEqual(language.reads([ast]), [(v1, language.ABICODER_V1)])

    def test_every_unit(self):
        v1 = pragma("0:19:1", "abicoder", "v1")
        entry = {"nodes": [pragma("0:24:0", "solidity", "^", "0.8", ".0")]}
        self.assertEqual(
            language.reads([entry, {"nodes": [v1]}]), [(v1, language.ABICODER_V1)]
        )

    def test_admitted(self):
        ast = {
            "nodes": [
                pragma("0:24:0", "solidity", "^", "0.8", ".0"),
                pragma("24:19:0", "abicoder", "v2"),
                pragma("43:34:0", "experimental", "ABIEncoderV2"),
            ]
        }
        self.assertEqual(language.reads([ast]), [])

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
                    {"nodeType": "PragmaDirective", "src": "x:1:0", "literals": ["x"]}
                ]
            },
        ]:
            [(node, why)] = language.reads([ast])
            self.assertIsNone(node, ast)
            self.assertIn("cannot be read", why, ast)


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
        return [r["feature"] for r in self.where(head)]

    def where(self, head, files=None, raw=None):
        """The envelope's reasons for C.sol, `head` + BODY (or the bytes `raw`), with `files`."""
        with tempfile.TemporaryDirectory() as d:
            for name, text in (files or {}).items():
                (pathlib.Path(d) / name).write_text(text)
            src = pathlib.Path(d) / "C.sol"
            if raw is None:
                src.write_text("// SPDX-License-Identifier: MIT\n" + head + BODY)
            else:
                src.write_bytes(raw)
            ast, contracts = generic.solc_ast(str(SOLC), src)
            try:
                generic.envelope(language.read_source(src), ast, contracts, "C", None)
            except generic.Blocked as b:
                return b.reasons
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
        lines = ["// SPDX-License-Identifier: MIT"] + ["//"] * 40
        lines += ["pragma solidity ^0.8.0;", "pragma abicoder v1;", BODY]
        rs = self.where("", raw="\r\n".join(lines).encode())
        self.assertEqual(
            [r["where"] for r in rs if r["feature"] == "language version"], ["line 43"]
        )

    def test_line_after_multibyte_text(self):
        head = (
            "// "
            + "\u00e9" * 40
            + "\npragma solidity ^0.8.0;\npragma abicoder v1;\n"
            + "//\n" * 30
        )
        rs = self.where(head)
        self.assertEqual(
            [r["where"] for r in rs if r["feature"] == "language version"], ["line 4"]
        )

    def test_imported_abicoder_v1(self):
        lib = "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.0;\npragma abicoder v1;\nlibrary L {}\n"
        rs = self.where(
            'pragma solidity ^0.8.0;\nimport "./L.sol";\n', files={"L.sol": lib}
        )
        self.assertEqual(
            [r["where"] for r in rs if r["feature"] == "language version"],
            ["L.sol line 3"],
        )

    def test_pre_0_8_rejected_by_solc(self):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            src.write_text("pragma solidity 0.6.12;\n" + BODY)
            with self.assertRaises(generic.Failed):
                generic.solc_ast(str(SOLC), src)


if __name__ == "__main__":
    unittest.main()
