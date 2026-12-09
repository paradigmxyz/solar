#!/usr/bin/env python3
"""Tests of the call route's plan (call_route.plan): what it takes and what it refuses, on small
sources compiled with solc (SOLC, default ~/.cache/solc/solc-0.8.35)."""

import os
import pathlib
import sys
import tempfile
import unittest

here = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(here))
import call_route
import generic

SOLC = os.environ.get("SOLC", str(pathlib.Path.home() / ".cache/solc/solc-0.8.35"))

READER = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;
interface IOracle { function price() external view returns (uint256); }
contract Reader {
    function read(IOracle o) external view returns (uint256) { return o.price() + 1; }
    function plain(uint256 x) external pure returns (uint256) { return x; }
}
"""


def plan_of(src, contract, natspec=False):
    with tempfile.TemporaryDirectory() as d:
        p = pathlib.Path(d) / "C.sol"
        p.write_text(src)
        ast, contracts = generic.solc_ast(SOLC, p)
        return call_route.plan(ast, contracts, contract, natspec)


@unittest.skipUnless(pathlib.Path(SOLC).exists(), "solc not found")
class Plan(unittest.TestCase):
    def test_reader(self):
        p = plan_of(READER, "Reader")
        fns = {f["sig"]: f for f in p["fns"]}
        self.assertEqual(fns["read(address)"]["target"], 0)
        self.assertEqual(fns["read(address)"]["sel"], 0xA087A87E)
        self.assertIsNone(fns["plain(uint256)"]["target"])
        self.assertIn(("price()", 0xA035B1FE), p["sigs"])

    def test_natspec_refused(self):
        with self.assertRaises(call_route.Refused) as e:
            plan_of(READER, "Reader", natspec=True)
        self.assertEqual(e.exception.step, "spec")

    def test_call_refused(self):
        src = READER.replace(
            "external view returns (uint256); }", "external returns (uint256); }"
        ).replace(
            "external view returns (uint256) { return o.price()",
            "external returns (uint256) { return o.price()",
        )
        with self.assertRaises(call_route.Refused) as e:
            plan_of(src, "Reader")
        self.assertIn("not a view function", e.exception.why)

    def test_arguments_refused(self):
        src = READER.replace(
            "function price() external view", "function price(uint256 k) external view"
        ).replace("o.price()", "o.price(7)")
        with self.assertRaises(call_route.Refused) as e:
            plan_of(src, "Reader")
        self.assertIn("arguments", e.exception.why)

    def test_target_not_parameter(self):
        src = READER.replace(
            "function read(IOracle o) external view returns (uint256) { return o.price() + 1; }",
            "IOracle o; function read(uint256) external view returns (uint256) { return o.price() + 1; }",
        )
        with self.assertRaises(call_route.Refused) as e:
            plan_of(src, "Reader")
        self.assertIn("not a parameter", e.exception.why)

    def test_route_class(self):
        self.assertTrue(call_route.route_class("external call"))
        self.assertTrue(
            call_route.route_class("bytecode opcode outside fragment: STATICCALL")
        )
        self.assertTrue(call_route.route_class("assembly fragment: effect gas"))
        self.assertFalse(
            call_route.route_class("bytecode opcode outside fragment: CALL")
        )
        self.assertFalse(call_route.route_class("assembly fragment: stack signextend"))

    def test_shape_scope(self):
        """The shape's excluded list names the precompile sets and that the answer is some admitted
        world's, not the actual callee's."""
        ex = " ".join(
            call_route.shape("R", "Reader", None, "SolarTV.Export.Reader")["excluded"]
        )
        self.assertIn("0x01-0x11 and 0x100", ex)
        self.assertIn("0x01-0x0a", ex)
        self.assertIn(
            "not necessarily the answer this environment's actual callee gives", ex
        )


SOLAR = os.environ.get("SOLAR", str(here.parents[1] / "target/release/solar"))


@unittest.skipUnless(
    pathlib.Path(SOLC).exists() and pathlib.Path(SOLAR).exists(),
    "solc or solar not found",
)
class Bytes(unittest.TestCase):
    def test_asm_ctx_static(self):
        """asm_ctx.py states the open bytes edge (bytecode_run) for bytes whose only calls are
        STATICCALLs, and no bytes theorem for bytes with a CALL."""
        import subprocess

        for src, static in (
            (READER, True),
            (
                READER.replace("view returns", "returns").replace(
                    "external view returns (uint256) { return o.price()",
                    "external returns (uint256) { return o.price()",
                ),
                False,
            ),
        ):
            with tempfile.TemporaryDirectory() as d:
                p = pathlib.Path(d) / "C.sol"
                p.write_text(src)
                out = pathlib.Path(d) / "probe"
                exported, err = generic.export_stages(SOLAR, p, "Reader", out)
                self.assertIsNotNone(exported, err)
                r = subprocess.run(
                    [
                        sys.executable,
                        str(here / "asm_ctx.py"),
                        str(out / "gen" / "Reader"),
                        "--gen-module",
                        "t.gen.Reader",
                        "--out",
                        str(pathlib.Path(d) / "Ctx.lean"),
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(r.returncode, 0, r.stderr)
                text = (pathlib.Path(d) / "Ctx.lean").read_text()
                self.assertEqual("theorem bytecode_run" in text, static)
                self.assertEqual(
                    "import SolidCore.Refinement.Solar.AssembleCallOpen" in text, static
                )
                self.assertIn("theorem not_call_free", text)


if __name__ == "__main__":
    unittest.main()
