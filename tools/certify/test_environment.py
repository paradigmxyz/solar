"""Reads of the block and the transaction in the generic driver's envelope: each is refused by name
(environment), whatever the base's spelling and in imported library code, placed in the file it is
in, and a variable named like a global is not."""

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
    function paren() external view returns (uint256) { return (block).number; }
    function shadow(uint256 block) external pure returns (uint256) { return block + 1; }
}
"""

CLOCK = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

library Clock {
    function after_(uint256 t) internal view returns (bool) {
        return block.timestamp > t;
    }
}
"""

TOP = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;
import {Clock} from "./Clock.sol";
contract C {
    uint256 public deadline;
    function later() external view returns (bool) { return Clock.after_(deadline); }
}
"""


def member(member, type_string):
    expr = {"nodeType": "Identifier", "typeDescriptions": {"typeString": type_string}}
    return {
        "nodeType": "MemberAccess",
        "memberName": member,
        "src": "0:1:0",
        "expression": expr,
    }


def envelope(files, entry):
    with tempfile.TemporaryDirectory() as d:
        for name, text in files.items():
            (pathlib.Path(d) / name).write_text(text)
        src = pathlib.Path(d) / entry
        ast, contracts = generic.solc_ast(str(SOLC), src)
        try:
            generic.envelope(files[entry], ast, contracts, "C", None)
        except generic.Blocked as b:
            return b.reasons
        return []


class Reads(unittest.TestCase):
    def test_globals(self):
        rs = environment.reads([member("timestamp", "block"), member("origin", "tx")])
        self.assertIn("`block.timestamp`", rs[0][1])
        self.assertIn("`tx.origin`", rs[1][1])

    def test_not_globals(self):
        nodes = [
            member("sender", "msg"),
            member("x", "struct S storage ref"),
            {"nodeType": "Identifier", "name": "block"},
        ]
        self.assertEqual(environment.reads(nodes), [])

    def test_unreadable_refused(self):
        for n in [
            {"nodeType": "MemberAccess", "src": "0:1:0"},
            {"nodeType": "MemberAccess", "memberName": 1, "expression": {}},
            {"nodeType": 3},
        ]:
            [(_, why)] = environment.reads([n])
            self.assertIn("cannot be read", why, n)


@unittest.skipUnless(SOLC.exists(), f"needs {SOLC}")
class Envelope(unittest.TestCase):
    def test_blocked_by_name(self):
        rs = [
            r
            for r in envelope({"C.sol": SRC}, "C.sol")
            if r["feature"] == "environment"
        ]
        self.assertEqual([r["where"] for r in rs], ["line 5", "line 6", "line 7"])

    def test_imported_read_in_its_file(self):
        rs = envelope({"C.sol": TOP, "Clock.sol": CLOCK}, "C.sol")
        env = [r["where"] for r in rs if r["feature"] == "environment"]
        self.assertEqual(env, ["Clock.sol line 6"])


if __name__ == "__main__":
    unittest.main()
