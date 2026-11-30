"""Reads of the block and the transaction in the generic driver's envelope: each is refused by name
(environment), and a variable named like a global is not."""

import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import environment
import generic

SOLC = pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"

SRC = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;
contract C {
    uint256 public deadline;
    function open() external view returns (bool) { return block.timestamp < deadline; }
    function sender() external view returns (bool) { return tx.origin == msg.sender; }
    function shadow(uint256 block) external pure returns (uint256) { return block + 1; }
}
"""


def member(member, name, type_string, decl, src="0:1:0"):
    expr = {"nodeType": "Identifier", "name": name, "referencedDeclaration": decl}
    expr["typeDescriptions"] = {"typeString": type_string}
    return {
        "nodeType": "MemberAccess",
        "memberName": member,
        "src": src,
        "expression": expr,
    }


class Reasons(unittest.TestCase):
    def test_globals(self):
        rs = environment.reasons(
            [
                member("timestamp", "block", "block", -4),
                member("origin", "tx", "tx", -26),
            ],
            "x",
        )
        self.assertEqual([r["feature"] for r in rs], ["environment", "environment"])
        self.assertIn("`block.timestamp`", rs[0]["detail"])
        self.assertIn("`tx.origin`", rs[1]["detail"])

    def test_not_globals(self):
        nodes = [
            member("sender", "msg", "msg", -15),
            member("x", "block", "struct S storage ref", 7),
            {"nodeType": "Identifier", "name": "block"},
        ]
        self.assertEqual(environment.reasons(nodes, "x"), [])

    def test_unreadable_refused(self):
        for n in [
            {"nodeType": "MemberAccess", "src": "0:1:0"},
            {
                "nodeType": "MemberAccess",
                "memberName": "timestamp",
                "src": "x",
                "expression": {"nodeType": "Identifier"},
            },
            {"nodeType": 3},
        ]:
            [r] = environment.reasons([n], "x")
            self.assertEqual(r["feature"], "environment", n)
            self.assertIn("cannot be read", r["detail"], n)


@unittest.skipUnless(SOLC.exists(), f"needs {SOLC}")
class Envelope(unittest.TestCase):
    def test_blocked_by_name(self):
        with tempfile.TemporaryDirectory() as d:
            src = pathlib.Path(d) / "C.sol"
            src.write_text(SRC)
            ast, contracts = generic.solc_ast(str(SOLC), src)
            with self.assertRaises(generic.Blocked) as b:
                generic.envelope(SRC, ast, contracts, "C", None)
            env = [r for r in b.exception.reasons if r["feature"] == "environment"]
            self.assertEqual([r["where"] for r in env], ["line 5", "line 6"])


if __name__ == "__main__":
    unittest.main()
