"""Tests of the fixed-fuel gas stage (tools/certify/fixed_fuel.py).

  python3 tools/certify/test_fixed_fuel.py        # SOLAR names the solar binary for the contract cases

The control-flow cases need nothing. The contract cases run the stage on
examples/fixed_fuel: a loop with a literal limit is BOUNDED (exit 0), a loop to an argument word is
REJECTED for resources (out of gas, exit 1), and nested loops are BLOCKED (exit 3).
"""

import json
import os
import pathlib
import subprocess
import sys
import unittest
from typing import ClassVar

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import fixed_fuel

SOLAR = os.environ.get("SOLAR", str(HERE.parent.parent / "target" / "debug" / "solar"))


def op(*instr):
    return list(instr)


class ControlFlow(unittest.TestCase):
    # bb0 -> bb2 (header); bb2 -> bb1 (body) or falls to bb3 (stop); bb1 -> bb2.
    LOOP: ClassVar = [[op("jump", 2)], [op("jump", 2)], [op("jumpi", 1)], [op("stop")]]

    def test_successors(self):
        self.assertEqual(fixed_fuel.successors(self.LOOP), [[2], [2], [1, 3], [], []])

    def test_fuel(self):
        f = fixed_fuel.fuel(self.LOOP, 10)
        self.assertEqual((f.header, f.B, f.E, f.X), (2, 2, 1, 2))
        self.assertEqual(f.F, f.E + 10 * f.B + f.X)

    def test_fuel_counts_a_revert_exit(self):
        # The body can revert (bb3): the exit path through it is longer and counts.
        blocks = [
            [op("jump", 1)],
            [op("jumpi", 2), op("stop")],
            [op("jumpi", 3), op("jump", 1)],
            [op("revert")],
        ]
        f = fixed_fuel.fuel(blocks, 4)
        self.assertEqual((f.header, f.B, f.X), (1, 2, 3))

    def test_no_loop(self):
        with self.assertRaisesRegex(fixed_fuel.Unsupported, "0 loops"):
            fixed_fuel.fuel([[op("stop")]], 1)

    def test_two_loops(self):
        blocks = [[op("jumpi", 0)], [op("jumpi", 1)], [op("stop")]]
        with self.assertRaisesRegex(fixed_fuel.Unsupported, "2 loops"):
            fixed_fuel.fuel(blocks, 1)

    def test_two_entries(self):
        # bb1 and bb2 form the loop, entered at both from bb0.
        blocks = [
            [op("jumpi", 2), op("jump", 1)],
            [op("jump", 2)],
            [op("jumpi", 1)],
            [op("stop")],
        ]
        with self.assertRaisesRegex(fixed_fuel.Unsupported, "2 entry blocks"):
            fixed_fuel.fuel(blocks, 1)

    def test_gas_split(self):
        # gasBoundL c (E + M * B + X) = M * perIter + exit (Verify.Gas.FixedFuel.gasBoundL_eq).
        E, B, X, M, bmax, mem = 1, 2, 3, 10, 22, 12
        G = fixed_fuel.ITEM * ((E + M * B + X) * bmax) + mem
        self.assertEqual(
            G,
            M * fixed_fuel.ITEM * (B * bmax) + fixed_fuel.ITEM * ((E + X) * bmax) + mem,
        )


@unittest.skipUnless(os.access(SOLAR, os.X_OK), "no solar binary (set SOLAR)")
class Contracts(unittest.TestCase):
    def stage(self, name):
        p = subprocess.run(
            [
                sys.executable,
                str(HERE / "fixed_fuel.py"),
                str(HERE / "examples" / "fixed_fuel" / name),
                "--solar",
                SOLAR,
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        out = p.stdout.strip().splitlines()
        return p.returncode, json.loads("\n".join(out[:-1])), out[-1]

    def test_bounded(self):
        code, ob, line = self.stage("bounded.sol")
        self.assertEqual(
            (code, ob["verdict"], ob["M"], ob["loop"]["limit"]),
            (0, "bounded", 10, "literal"),
        )
        self.assertLess(ob["G"], 2**64)
        self.assertEqual(ob["G"], ob["M"] * ob["per_iteration_gas"] + ob["exit_gas"])
        self.assertTrue(line.startswith(f"BOUNDED {ob['G']}"))

    def test_word_limit_is_rejected_for_resources(self):
        code, ob, line = self.stage("word_limit.sol")
        self.assertEqual(
            (code, ob["verdict"], ob["M"], ob["loop"]["limit"]),
            (1, "out-of-gas", 2**256 - 1, "word"),
        )
        self.assertGreaterEqual(ob["G"], 2**64)
        self.assertTrue(line.startswith("REJECTED: resource: out of gas"))

    def test_nested_is_unsupported(self):
        code, ob, line = self.stage("nested.sol")
        self.assertEqual((code, ob["verdict"]), (3, "unsupported"))
        self.assertTrue(line.startswith("BLOCKED: loop: a nested loop"))


class Documents(unittest.TestCase):
    """The obligation record and the certificate's view are parsed strictly: an unknown key and a
    wrongly typed field are refused, the message naming the key."""

    OB: ClassVar = {
        "kind": "fixed-fuel",
        "loop": {"function": "run", "src": "1:2:0", "M": 10, "limit": "literal"},
        "final_evm_ir": "Evm7",
        "header": 5,
        "B": 2,
        "X": 3,
        "E": 1,
        "F": 24,
        "M": 10,
        "bmax": 22,
        "memory": 6,
        "per_iteration_gas": 972400,
        "exit_gas": 1944806,
        "G": 11668806,
        "verdict": "bounded",
        "lean": "Verify.Gas.FixedFuel.verdictOf (some 10) 972400 1944806",
    }

    def test_passes(self):
        self.assertEqual(
            fixed_fuel.verdict_line(self.OB),
            (0, "BOUNDED 11668806: 10 iterations of at most 2 blocks, fuel 24"),
        )

    def test_unknown_key(self):
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError, r"fixed-fuel obligation: unknown key 'Kmax'"
        ):
            fixed_fuel.verdict_line({**self.OB, "Kmax": 1})
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"fixed-fuel obligation\.loop: unknown key 'fn'",
        ):
            fixed_fuel.verdict_line(
                {**self.OB, "loop": {**self.OB["loop"], "fn": "run"}}
            )

    def test_wrong_type(self):
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"fixed-fuel obligation\.G: expected an integer, not a string",
        ):
            fixed_fuel.verdict_line({**self.OB, "G": "11668806"})
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"fixed-fuel obligation\.verdict: expected one of",
        ):
            fixed_fuel.verdict_line({**self.OB, "verdict": "fine"})

    def test_certificate_view(self):
        v = fixed_fuel.schema.parse(
            fixed_fuel.CertFacts,
            {"costs": [3, 9], "top": 128, "env": False},
            "certificate",
        )
        self.assertEqual(fixed_fuel.gas_parts(v), (9, 12 + 16 // 512))
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"certificate\.top: expected an integer, not a string",
        ):
            fixed_fuel.schema.parse(
                fixed_fuel.CertFacts, {"costs": [3], "top": "128"}, "certificate"
            )


class AstView(unittest.TestCase):
    """The AST view validates every key the stage consumes when it is built: a wrongly typed
    consumed key is refused, naming its path; a key the stage does not consume stays opaque."""

    LIT: ClassVar = {
        "nodeType": "Literal",
        "kind": "number",
        "value": "10",
        "id": 5,
        "src": "1:2:0",
    }

    def ast(self, cond):
        loop = {
            "nodeType": "ForStatement",
            "id": 4,
            "src": "0:9:0",
            "initializationExpression": {
                "nodeType": "VariableDeclarationStatement",
                "id": 3,
                "declarations": [
                    {
                        "nodeType": "VariableDeclaration",
                        "id": 2,
                        "name": "i",
                        "typeDescriptions": {"typeString": "uint256"},
                        # VariableDeclaration's own value (a node or null) is not consumed: opaque.
                        "value": None,
                    }
                ],
                "initialValue": {**self.LIT, "value": "0"},
            },
            "condition": cond,
            "loopExpression": {
                "nodeType": "ExpressionStatement",
                "id": 7,
                "expression": {
                    "nodeType": "UnaryOperation",
                    "id": 8,
                    "operator": "++",
                    "subExpression": {
                        "nodeType": "Identifier",
                        "id": 9,
                        "referencedDeclaration": 2,
                    },
                },
            },
            "body": {"nodeType": "Block", "id": 10, "statements": []},
        }
        fn = {
            "nodeType": "FunctionDefinition",
            "id": 11,
            "name": "run",
            "kind": "function",
            "body": {"nodeType": "Block", "id": 12, "statements": [loop]},
        }
        c = {
            "nodeType": "ContractDefinition",
            "id": 13,
            "name": "C",
            "contractKind": "contract",
            "abstract": False,
            "nodes": [fn],
        }
        return {"nodeType": "SourceUnit", "id": 14, "nodes": [c]}

    def cond(self, **kw):
        return {
            "nodeType": "BinaryOperation",
            "id": 6,
            "operator": "<",
            "leftExpression": {
                "nodeType": "Identifier",
                "id": 15,
                "referencedDeclaration": 2,
            },
            "rightExpression": self.LIT,
            **kw,
        }

    def test_passes(self):
        (lp,) = fixed_fuel.source_loops(self.ast(self.cond()), "C")
        self.assertEqual((lp.function, lp.M, lp.limit), ("run", 10, "literal"))

    def test_wrong_literal_value(self):
        bad = self.cond(rightExpression={**self.LIT, "value": 10})
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"^ast\.nodes\[0\]\.nodes\[0\]\.body\.statements\[0\]\.condition\.rightExpression\.value: "
            r"expected a string or null, not an integer$",
        ):
            fixed_fuel.source_loops(self.ast(bad), "C")

    def test_wrong_reference(self):
        bad = self.cond(
            leftExpression={
                "nodeType": "Identifier",
                "id": 15,
                "referencedDeclaration": "2",
            }
        )
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"condition\.leftExpression\.referencedDeclaration: expected an integer or null, not a string$",
        ):
            fixed_fuel.source_loops(self.ast(bad), "C")

    def test_wrong_child(self):
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"\.condition: expected an object or null, not a string$",
        ):
            fixed_fuel.source_loops(self.ast("i < 10"), "C")

    def test_wrong_type_string(self):
        ast = self.ast(self.cond())
        decl = ast["nodes"][0]["nodes"][0]["body"]["statements"][0][
            "initializationExpression"
        ]
        decl["declarations"][0]["typeDescriptions"]["typeString"] = 256
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"declarations\[0\]\.typeDescriptions\.typeString: expected a string or null",
        ):
            fixed_fuel.source_loops(ast, "C")

    def test_missing_ids_refused(self):
        """A counter declaration with no id and an Identifier with no referencedDeclaration would
        compare equal (None == None); each is refused, naming its key."""
        ast = self.ast(self.cond())
        loop = ast["nodes"][0]["nodes"][0]["body"]["statements"][0]
        del loop["initializationExpression"]["declarations"][0]["id"]
        del loop["condition"]["leftExpression"]["referencedDeclaration"]
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"^ast\.nodes\[0\]\.nodes\[0\]\.body\.statements\[0\]\.initializationExpression"
            r"\.declarations\[0\]: missing key 'id'$",
        ):
            fixed_fuel.source_loops(ast, "C")
        ast = self.ast(self.cond())
        loop = ast["nodes"][0]["nodes"][0]["body"]["statements"][0]
        del loop["condition"]["leftExpression"]["referencedDeclaration"]
        with self.assertRaisesRegex(
            fixed_fuel.schema.SchemaError,
            r"\.condition\.leftExpression: missing key 'referencedDeclaration'$",
        ):
            fixed_fuel.source_loops(ast, "C")

    def test_value_opaque_off_literal(self):
        ast = self.ast(self.cond())
        decl = ast["nodes"][0]["nodes"][0]["body"]["statements"][0][
            "initializationExpression"
        ]
        decl["declarations"][0]["value"] = {
            "nodeType": "Literal",
            "kind": "number",
            "value": "1",
        }
        self.assertEqual(len(fixed_fuel.source_loops(ast, "C")), 1)


class StackBound(unittest.TestCase):
    """The loop checker's inference refuses a stack with no bound by SystemExit (asm_cert.Unbounded,
    for its command line); the stage's own infer turns it into Unsupported, which the driver
    records, on the checked-in testdata/asm_cert_returns."""

    def test_unbounded_is_unsupported(self):
        d = HERE / "testdata" / "asm_cert_returns"
        code = bytes.fromhex(json.loads((d / "manifest.json").read_text())["bytecode"])
        with self.assertRaises(fixed_fuel.Unsupported) as e:
            fixed_fuel.infer((d / "Evm5.lean").read_text(), code)
        self.assertIn("the cycle bb3 -> bb4 -> bb3 gains stack words", str(e.exception))


if __name__ == "__main__":
    unittest.main()
