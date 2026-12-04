"""Tests of the per-call loop gas stage (tools/certify/loop_gas.py).

  python3 tools/certify/test_loop_gas.py      # SOLAR and SOLC name the binaries for the contract cases

The obligation cases need nothing: the bytes' per-iteration and exit gas pass, and a claim of one
less per-iteration or exit gas, or of an iteration bound whose gas reaches 2^64, is refused with its
mismatch. The contract cases run the stage on a counted loop to its argument word (PER-CALL, exit 0),
and refuse a limit read from storage, a counter stepped by two and a literal limit (exit 3).
"""

import dataclasses
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import loop_gas

SOLAR = os.environ.get("SOLAR", str(HERE.parent.parent / "target" / "debug" / "solar"))
SOLC = os.environ.get("SOLC", str(pathlib.Path.home() / ".cache/solc/solc-0.8.35"))

# A counted loop's obligation as loop_resources.obligation gives it (header 8, two blocks an
# iteration, the largest block 32 items, memory 12).
OB = {
    "header": 8,
    "B": 2,
    "X": 3,
    "E": 2,
    "F": 7,
    "M": "K",
    "gas_term": {
        "kind": "per-call",
        "term": "K * 1414400 + 3536012",
        "lean": "Verify.Gas.Loop.callGas 1414400 3536012",
        "valid": "Verify.Gas.Loop.Fits Valid iters 1414400 3536012",
        "fits_up_to": 13042098468400,
        "tree": "Verify.Gas.Loop.LTree.seq (.leaf 2) (.loop K (.leaf 2) 3)",
        "proof": {
            "certified": "Verify.Gas.Loop.certified_per_call",
            "resources": "Verify.Gas.Loop.resources_per_call",
            "tree": "Verify.Gas.Loop.resources_of_tree",
            "past": "Verify.Gas.Loop.equiv_past",
        },
    },
    "final_evm_ir": "Evm7",
    "bmax": 32,
    "memory": 12,
    "per_iteration_gas": 1414400,
    "exit_gas": 3536012,
    "selector": "0xb20eb4c4",
}


def typed(ob):
    """The obligation's JSON, parsed at its boundary as loop_resources.generate does."""
    return loop_gas.schema.parse(loop_gas.loop_resources.Obligation, ob, "obligation")


def claim(d):
    """A --claim, parsed at the command line's boundary."""
    return loop_gas.parse_claim(json.dumps(d))


class Obligation(unittest.TestCase):
    def test_bytes_gas(self):
        self.assertEqual(loop_gas.bytes_gas(typed(OB)), (1414400, 3536012))

    def test_passes(self):
        g = loop_gas.per_call(typed(OB), 0)
        self.assertEqual(g.term, "iters call * 1414400 + 3536012")
        self.assertEqual(g.fits_up_to, 13042098468400)
        self.assertLess(g.fits_up_to * 1414400 + 3536012, 2**64)
        self.assertGreaterEqual((g.fits_up_to + 1) * 1414400 + 3536012, 2**64)

    def test_per_iteration_one_too_small(self):
        with self.assertRaisesRegex(
            loop_gas.Refused, "per iteration gas 1414399 is below the bytes' 1414400"
        ):
            loop_gas.per_call(typed(OB), 0, claim({"per_iteration_gas": 1414399}))

    def test_exit_one_too_small(self):
        with self.assertRaisesRegex(
            loop_gas.Refused, "exit gas 3536011 is below the bytes' 3536012"
        ):
            loop_gas.per_call(typed(OB), 0, claim({"exit_gas": 3536011}))

    def test_bound_at_or_above_2_64(self):
        loop_gas.per_call(typed(OB), 0, claim({"bound": 13042098468400}))
        with self.assertRaisesRegex(
            loop_gas.Refused, "bound claimed at or above 2\\^64"
        ):
            loop_gas.per_call(typed(OB), 0, claim({"bound": 13042098468401}))

    def test_obligation_numbers_must_be_the_bytes(self):
        with self.assertRaisesRegex(loop_gas.Refused, "per iteration gas 1 is below"):
            loop_gas.per_call(typed({**OB, "per_iteration_gas": 1}), 0)

    def test_exit_alone_out_of_gas(self):
        big = {**OB, "memory": 2**64, "exit_gas": 22100 * 5 * 32 + 2**64}
        with self.assertRaisesRegex(loop_gas.Refused, "exit alone"):
            loop_gas.per_call(typed(big), 0)

    def test_emit_only_one_word(self):
        pc = loop_gas.per_call(typed(OB), 0)
        g = loop_gas.LoopGas(
            **{
                f.name: getattr(pc, f.name)
                for f in dataclasses.fields(loop_gas.PerCall)
            },
            header=8,
            B=2,
            E=2,
            X=3,
            bmax=32,
            memory=12,
            final_evm_ir="Evm7",
            selector="0xb20eb4c4",
            nargs=2,
        )
        with self.assertRaisesRegex(loop_gas.Refused, "2 argument words"):
            loop_gas.emit("N", "M", [], "P", g, 1)


class Documents(unittest.TestCase):
    """The obligation, the claim and solc's ABI view are parsed strictly: an unknown key and a
    wrongly typed field are refused, the message naming the key."""

    S = loop_gas.schema

    def test_obligation(self):
        with self.assertRaisesRegex(
            self.S.SchemaError, r"^obligation: unknown key 'gas'$"
        ):
            typed({**OB, "gas": 1})
        with self.assertRaisesRegex(
            self.S.SchemaError, r"^obligation\.B: expected an integer, not a string$"
        ):
            typed({**OB, "B": "2"})

    def test_claim(self):
        with self.assertRaisesRegex(self.S.SchemaError, r"^claim: unknown key 'pi'$"):
            loop_gas.per_call(typed(OB), 0, claim({"pi": 1}))
        with self.assertRaisesRegex(
            self.S.SchemaError,
            r"^claim\.per_iteration_gas: expected an integer, not a string$",
        ):
            loop_gas.per_call(typed(OB), 0, claim({"per_iteration_gas": "1414400"}))

    def test_abi_view(self):
        abi = {
            "C": {
                "abi": [
                    {
                        "type": "function",
                        "name": "bump",
                        "inputs": [{"type": "uint256", "name": "n"}],
                        "outputs": [],
                        "stateMutability": "nonpayable",
                    }
                ]
            }
        }
        self.assertEqual(loop_gas.selector_of(abi, "C", "bump"), 0xB20EB4C4)
        with self.assertRaisesRegex(
            self.S.SchemaError,
            r"^solc output\.C\.abi\[0\]\.inputs\[0\]\.type: expected a string, not an integer$",
        ):
            loop_gas.selector_of(
                {
                    "C": {
                        "abi": [
                            {
                                "type": "function",
                                "name": "bump",
                                "inputs": [{"type": 1}],
                            }
                        ]
                    }
                },
                "C",
                "bump",
            )


SRC = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;
contract C {
    uint256 public count;
    uint256 public limit;
    function bump(uint256 n) external {
        for (uint256 i = 0; i < LIMIT; STEP) {
            count++;
        }
    }
}
"""


@unittest.skipUnless(
    os.access(SOLAR, os.X_OK) and os.access(SOLC, os.X_OK), "no solar or solc"
)
class Contract(unittest.TestCase):
    def run_stage(self, limit="n", step="i++", claim=None):
        with tempfile.TemporaryDirectory() as tmp:
            src = pathlib.Path(tmp) / "C.sol"
            src.write_text(SRC.replace("LIMIT", limit).replace("STEP", step))
            cmd = [
                sys.executable,
                str(HERE / "loop_gas.py"),
                str(src),
                "--function",
                "bump",
                "--solar",
                SOLAR,
                "--solc",
                SOLC,
            ]
            if claim:
                cmd += ["--claim", json.dumps(claim)]
            p = subprocess.run(cmd, capture_output=True, text=True, check=False)
        return p.returncode, p.stdout.strip().splitlines()[-1]

    def test_argument_word_passes(self):
        code, line = self.run_stage()
        self.assertEqual(code, 0, line)
        self.assertTrue(line.startswith("PER-CALL iters call * "), line)

    def test_claim_one_less_per_iteration(self):
        code, line = self.run_stage()
        pi = int(line.split("* ")[1].split(" ")[0])
        code, line = self.run_stage(claim={"per_iteration_gas": pi - 1})
        self.assertEqual(code, 3, line)
        self.assertIn(f"is below the bytes' {pi}", line)

    def test_limit_from_storage(self):
        code, line = self.run_stage(limit="limit")
        self.assertEqual(code, 3, line)
        self.assertIn("iterations not tied to the call's word", line)

    def test_literal_limit(self):
        code, line = self.run_stage(limit="10")
        self.assertEqual(code, 3, line)
        self.assertIn("iterations not tied to the call's word", line)

    def test_step_by_two(self):
        code, line = self.run_stage(step="i += 2")
        self.assertEqual(code, 3, line)
        self.assertIn("not the counter stepped by one", line)


if __name__ == "__main__":
    unittest.main()
