#!/usr/bin/env python3
"""tools/certify/target_slice.py: what a target's slice keeps, drops and refuses. Needs solc, no
Lean. Run: python3 tools/certify/test_target_slice.py"""

import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import target_slice

SOLC = pathlib.Path.home() / ".cache/solc/solc-0.8.35"

SIBLINGS = """pragma solidity ^0.8.20;
interface IView { function v(uint256 k) external view returns (uint256); }
interface ICode { function poke() external; }
/// A sibling the compiler rejects: a contract type has no code member.
/// @custom:invariant false
contract CodeEpoch {
    function f(ICode a) external view returns (uint256) { return a.code.length; }
}
/// The target.
contract Target {
    /// @custom:ensures o.v(k) > 0
    function g(IView o, uint256 k) external view { require(o.v(k) > 0); }
}
"""


def slice_of(text, contract):
    with tempfile.TemporaryDirectory() as d:
        src = pathlib.Path(d) / "s.sol"
        src.write_text(text)
        return target_slice.slice_source(
            src.read_bytes(), target_slice.parse_ast(SOLC, src), contract
        )


def compiles(data):
    with tempfile.TemporaryDirectory() as d:
        src = pathlib.Path(d) / "s.sol"
        src.write_bytes(data)
        p = subprocess.run(
            [str(SOLC), "--bin", "s.sol"],
            cwd=d,
            capture_output=True,
            text=True,
            check=False,
        )
        return p.returncode == 0, p.stderr


@unittest.skipUnless(SOLC.exists(), f"no solc at {SOLC}")
class TargetSlice(unittest.TestCase):
    def test_rejected_sibling_dropped_with_its_natspec(self):
        self.assertFalse(compiles(SIBLINGS.encode())[0])
        out, dropped = slice_of(SIBLINGS, "Target")
        self.assertEqual(
            dropped, ["ContractDefinition ICode", "ContractDefinition CodeEpoch"]
        )
        text = out.decode()
        self.assertNotIn("CodeEpoch", text)
        self.assertNotIn("invariant false", text)
        self.assertIn("contract Target", text)
        self.assertIn("interface IView", text)
        ok, err = compiles(out)
        self.assertTrue(ok, err)

    def test_every_kept_byte_stays_in_place(self):
        out, _ = slice_of(SIBLINGS, "Target")
        src = SIBLINGS.encode()
        self.assertEqual(len(out), len(src))
        for a, b in zip(src, out):
            self.assertTrue(a == b or b == 0x20, (a, b))
            if a == 0x0A:
                self.assertEqual(b, 0x0A)

    def test_a_name_in_natspec_keeps_its_declaration(self):
        text = """pragma solidity ^0.8.20;
uint256 constant LIMIT = 10;
uint256 constant OTHER = 11;
contract Bad { function f() external pure { uint256[2] memory a; a[2] = 1; } }
contract Target {
    /// @custom:ensures result < LIMIT
    function g() external pure returns (uint256 result) { result = 1; }
}
"""
        out, dropped = slice_of(text, "Target")
        self.assertEqual(
            dropped, ["VariableDeclaration OTHER", "ContractDefinition Bad"]
        )
        self.assertIn("LIMIT = 10", out.decode())
        self.assertTrue(compiles(out)[0])

    def test_overloads_and_bases_kept_transitively(self):
        text = """pragma solidity ^0.8.20;
function h(uint256 x) pure returns (uint256) { return x; }
function h(uint256 x, uint256 y) pure returns (uint256) { return x + y; }
library L { function k(uint256 x) internal pure returns (uint256) { return h(x, 1); } }
abstract contract B { function b() internal pure returns (uint256) { return L.k(2); } }
contract Bad { function f() external pure { uint256[2] memory a; a[2] = 1; } }
contract Target is B { function g() external pure returns (uint256) { return b(); } }
"""
        out, dropped = slice_of(text, "Target")
        self.assertEqual(dropped, ["ContractDefinition Bad"])
        self.assertEqual(out.decode().count("function h("), 2)
        self.assertTrue(compiles(out)[0])

    def test_refused_when_the_target_reaches_everything(self):
        text = """pragma solidity ^0.8.20;
interface I { enum W { X, Y } }
contract W {}
contract C { function f(W w, I.W e) external pure returns (uint256) { return uint256(e); } }
"""
        with self.assertRaisesRegex(target_slice.Refused, "nothing to drop"):
            slice_of(text, "C")

    def test_refused_without_the_target(self):
        with self.assertRaisesRegex(target_slice.Refused, "0 top-level"):
            slice_of(SIBLINGS, "Missing")

    def test_refused_when_the_source_does_not_parse(self):
        with self.assertRaisesRegex(target_slice.Refused, "does not parse"):
            slice_of("contract C { function f( }", "C")


if __name__ == "__main__":
    unittest.main()
