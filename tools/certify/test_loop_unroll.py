"""Tests of loop_unroll.py: which loops the generic route unrolls (it only routes; the kernel
decides every unrolled tree). Runs without solc or Lean, on hand-written solc AST nodes."""

import unittest

import loop_unroll as lu

_ids = iter(range(1000, 100000))


def lit(n):
    return {"nodeType": "Literal", "kind": "number", "value": str(n)}


def ident(decl):
    return {"nodeType": "Identifier", "referencedDeclaration": decl}


def local(ty="uint256"):
    return {
        "nodeType": "VariableDeclaration",
        "id": next(_ids),
        "stateVariable": False,
        "storageLocation": "default",
        "typeDescriptions": {"typeString": ty},
    }


def for_loop(decl, init, op, bound, step="++", body=None):
    return {
        "nodeType": "ForStatement",
        "initializationExpression": {
            "nodeType": "VariableDeclarationStatement",
            "declarations": [decl],
            "initialValue": init,
        },
        "condition": {
            "nodeType": "BinaryOperation",
            "operator": op,
            "leftExpression": ident(decl["id"]),
            "rightExpression": bound,
        },
        "loopExpression": {
            "nodeType": "ExpressionStatement",
            "expression": {
                "nodeType": "UnaryOperation",
                "operator": step,
                "subExpression": ident(decl["id"]),
            },
        },
        "body": body or {"nodeType": "Block", "statements": []},
    }


def fn(*loops, kind="FunctionDefinition", params=(), modifiers=()):
    return {
        "nodeType": kind,
        "id": next(_ids),
        "name": "f",
        "parameters": {"parameters": list(params)},
        "modifiers": list(modifiers),
        "body": {"nodeType": "Block", "statements": list(loops)},
    }


class TripCount(unittest.TestCase):
    def test_literal_limit(self):
        d = local()
        loop = for_loop(d, lit(0), "<", lit(10))
        self.assertEqual(lu.trip_count(loop, fn(loop), {}), 10)

    def test_no_initial_value_is_zero(self):
        d = local()
        loop = for_loop(d, None, "<", lit(3))
        self.assertEqual(lu.trip_count(loop, fn(loop), {}), 3)

    def test_argument_limit_is_refused(self):
        d, a = local(), local()
        loop = for_loop(d, lit(0), "<", ident(a["id"]))
        self.assertIsNone(lu.trip_count(loop, fn(loop, params=[a]), {}))

    def test_narrow_counter_is_refused(self):
        d = local("uint8")
        loop = for_loop(d, lit(0), "<", lit(3))
        self.assertIsNone(lu.trip_count(loop, fn(loop), {}))

    def test_break_and_continue_are_refused(self):
        for t in ("Break", "Continue"):
            d = local()
            body = {"nodeType": "Block", "statements": [{"nodeType": t}]}
            loop = for_loop(d, lit(0), "<", lit(3), body=body)
            self.assertIsNone(lu.trip_count(loop, fn(loop), {}), t)

    def test_counter_written_in_body_is_refused(self):
        d = local()
        w = {
            "nodeType": "ExpressionStatement",
            "expression": {
                "nodeType": "Assignment",
                "operator": "=",
                "leftHandSide": ident(d["id"]),
                "rightHandSide": lit(0),
            },
        }
        loop = for_loop(
            d, lit(0), "<", lit(3), body={"nodeType": "Block", "statements": [w]}
        )
        self.assertIsNone(lu.trip_count(loop, fn(loop), {}))

    def test_budget(self):
        d = local()
        ok = for_loop(d, lit(0), "<", lit(lu.UNROLL_BUDGET))
        self.assertEqual(lu.trip_count(ok, fn(ok), {}), lu.UNROLL_BUDGET)
        d = local()
        over = for_loop(d, lit(0), "<", lit(lu.UNROLL_BUDGET + 1))
        self.assertIsNone(lu.trip_count(over, fn(over), {}))

    def test_while_is_refused(self):
        loop = {
            "nodeType": "WhileStatement",
            "condition": lit(0),
            "body": {"nodeType": "Block", "statements": []},
        }
        self.assertIsNone(lu.trip_count(loop, fn(loop), {}))


class Modifiers(unittest.TestCase):
    def mod_and_fn(self, *args):
        p = local()
        d = local()
        loop = for_loop(d, lit(0), "<", ident(p["id"]))
        mod = fn(loop, kind="ModifierDefinition", params=[p])
        users = [
            fn(
                modifiers=[
                    {
                        "modifierName": {"referencedDeclaration": mod["id"]},
                        "arguments": [a],
                    }
                ]
            )
            for a in args
        ]
        return loop, {"nodeType": "ContractDefinition", "nodes": [mod, *users]}

    def test_literal_arguments(self):
        loop, c = self.mod_and_fn(lit(4), lit(7))
        self.assertEqual(lu.unrolled([c])[id(loop)][1], 7)

    def test_a_word_argument_is_refused(self):
        a = local()
        loop, c = self.mod_and_fn(lit(4), ident(a["id"]))
        self.assertNotIn(id(loop), lu.unrolled([c]))

    def test_no_invocation_is_refused(self):
        loop, c = self.mod_and_fn()
        self.assertNotIn(id(loop), lu.unrolled([c]))


if __name__ == "__main__":
    unittest.main()
