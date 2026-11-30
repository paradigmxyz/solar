"""Tests of gen_ctxgas.exact_bound, the exact gas of straight-line paths next to gas_bound.

  python3 tools/certify/test_gen_ctxgas_exact.py
"""

import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import gen_ctxgas
import test_gas_path


class ExactBound(unittest.TestCase):
    def gen(self, stage):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        (pathlib.Path(d.name) / "Evm4.json").write_text(json.dumps(stage))
        return d.name

    def test_w4_bound_is_the_fresh_write(self):
        bound, ps = gen_ctxgas.exact_bound(self.gen(test_gas_path.W4), "evm4")
        self.assertEqual(bound, 22177)
        self.assertEqual(len(ps), 6)
        # gas_bound for w4's inference (costs [22, 4], top 0, fuel 2) is 22100 * (2 * 22).
        coarse = gen_ctxgas.gas_bound({"costs": [22, 4], "top": 0}, 2)
        self.assertEqual(coarse, 972400)
        self.assertLess(bound, coarse)

    def test_loop_is_a_ctxgas_error(self):
        stage = json.loads(json.dumps(test_gas_path.W4))
        stage["body"]["program"]["evm"]["blocks"][1]["instrs"] = [{"jump": {"target": 0}}]
        with self.assertRaisesRegex(gen_ctxgas.CtxGasError, "a loop"):
            gen_ctxgas.exact_bound(self.gen(stage), "evm4")


if __name__ == "__main__":
    unittest.main()
