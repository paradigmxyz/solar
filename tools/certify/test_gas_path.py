"""Tests of each straight-line path's gas from the final EVM IR (tools/certify/gas_path.py).

  python3 tools/certify/test_gas_path.py

The case is w4 (set(v): x = v), whose final EVM IR is inlined below as solar exports it. Nothing
here is trusted: the numbers a module states from this tool are checked by the Lean kernel
(solidity-lean Verify/Gas/Path/W4Paths.lean against Verify/Gas/Path/W4.lean).
"""

import copy
import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import gas_path as m

W4 = json.loads(r'''{"schema":"solar-certify","version":"2.1","kind":"stage","body":{"contract":"Main","index":4,"pass":"cfg-simplify-early","program":{"evm":{"blocks":[{"instrs":[{"effect":{"arity":0,"effect":"callvalue"}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"effect":{"arity":1,"effect":"calldataload"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0xe0"}}}}}},{"op":{"op":{"stack":{"op":"shr"}}}},{"op":{"op":{"stack":{"op":{"dup":{"index":0}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x60fe47b1"}}}}}},{"op":{"op":{"stack":{"op":"sub"}}}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x24"}}}}}},{"op":{"op":{"stack":{"op":"calldatasize"}}}},{"op":{"op":{"stack":{"op":"lt"}}}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x4"}}}}}},{"effect":{"arity":1,"effect":"calldataload"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"effect":{"arity":2,"effect":"sstore"}},"stop"],"label":0},{"instrs":[{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},"revert"],"label":3}]}}}}''')


def blocks(stage=W4):
    return [b["instrs"] for b in stage["body"]["program"]["evm"]["blocks"]]


def push(v):
    return {"op": {"op": {"stack": {"op": {"push": {"value": hex(v)}}}}}}


SSTORE = {"effect": {"arity": 2, "effect": "sstore"}}
SLOAD = {"effect": {"arity": 1, "effect": "sload"}}
CDLOAD = {"effect": {"arity": 1, "effect": "calldataload"}}


class W4Paths(unittest.TestCase):
    def setUp(self):
        self.ps = m.paths(blocks())

    def test_six_paths(self):
        got = sorted((p["end"], tuple(c for _, c in p["cases"]), p["required"], p["charged"])
                     for p in self.ps)
        self.assertEqual(got, sorted([
            ("revert", (), 20, 20), ("revert", (), 53, 53), ("revert", (), 74, 74),
            ("stop", ("noop",), 2378, 2277), ("stop", ("fresh",), 22177, 22177),
            ("stop", ("reset",), 5077, 5077)]))

    def test_noop_sstore_debit_is_the_sentry(self):
        noop = next(p for p in self.ps if p["cases"] == [(0, "noop")])
        self.assertIn([2301, 2200], noop["debits"])
        self.assertEqual(len(noop["debits"]), 22)
        self.assertEqual(sum(c for _, c in noop["debits"][:20]), 77)

    def test_required_folds_minimum_over_cost(self):
        self.assertEqual(m.required([(2, 2), (2301, 100), (0, 0)]), 2303)
        self.assertEqual(m.required([(2301, 100), (5, 5)]), 2301)
        self.assertEqual(m.charged([(2301, 100), (5, 5)]), 105)

    def test_lean_check_states_the_numbers(self):
        text = m.lean_check(self.ps, "Verify.Gas.Path.W4")
        self.assertIn("required o o = 2378 ∧ charged o o = 2277", text)
        self.assertIn("(2301, 2200), (0, 0)]", text)
        self.assertIn("required 0#256 v = 22177", text)

    def test_cli(self):
        with tempfile.TemporaryDirectory() as d:
            g = pathlib.Path(d)
            (g / "Evm4.json").write_text(json.dumps(W4))
            out = g / "paths.json"
            m.main([str(g), "--final", "evm4", "--json", str(out)])
            self.assertEqual(json.loads(out.read_text())["max_required"], 22177)


class Refusals(unittest.TestCase):
    """Each refusal with a mutation that bites and the passing case above (W4Paths)."""

    def test_sentry_ignored_changes_the_noop_numbers(self):
        # The control the kernel refuses: without the sentry the noop path claims 2277 = charged,
        # and the module it writes fails to compile against W4.lean (receipt control-driver).
        ps = m.paths(blocks(), sentry=False)
        noop = next(p for p in ps if p["cases"] == [(0, "noop")])
        self.assertEqual((noop["required"], noop["charged"]), (2277, 2277))
        self.assertIn("required o o = 2277", m.lean_check(ps, "Verify.Gas.Path.W4"))

    def test_loop_refused(self):
        b = blocks()
        b = copy.deepcopy(b)
        b[1] = [{"jump": {"target": 0}}]
        with self.assertRaisesRegex(m.PathError, "a loop"):
            m.paths(b)

    def test_unfixed_slot_refused(self):
        b = [[CDLOAD, push(1), SSTORE, "stop"]]
        b[0] = [push(0), CDLOAD, CDLOAD, SSTORE, "stop"]
        with self.assertRaisesRegex(m.PathError, "slot no push fixes"):
            m.paths(b)

    def test_second_write_refused(self):
        b = [[push(1), push(0), SSTORE, push(2), push(0), SSTORE, "stop"]]
        with self.assertRaisesRegex(m.PathError, "written twice"):
            m.paths(b)

    def test_gas_opcode_refused(self):
        b = [[{"effect": {"arity": 0, "effect": "gas"}}, "stop"]]
        with self.assertRaisesRegex(m.PathError, "outside the straight-line fragment"):
            m.paths(b)

    def test_read_then_write_is_warm(self):
        b = [[push(0), SLOAD, push(7), push(0), SSTORE, "stop"]]
        got = {p["cases"][0][1]: (p["required"], p["charged"]) for p in m.paths(b)}
        # 2 (PUSH0) + 2100 (cold SLOAD) + 3 + 2 then SSTORE warm: noop 100, fresh 20000, reset 2900.
        self.assertEqual(got["noop"], (2107 + 2301, 2107 + 100))
        self.assertEqual(got["fresh"], (2107 + 20000, 2107 + 20000))
        self.assertEqual(got["reset"], (2107 + 2900, 2107 + 2900))

    def test_lean_check_needs_the_write_path(self):
        b = [[push(0), push(0), "revert"]]
        with self.assertRaisesRegex(m.PathError, "no single write path"):
            m.lean_check(m.paths(b), "Verify.Gas.Path.W4")


if __name__ == "__main__":
    unittest.main()
