"""Pins the record and bind wording the driver writes (tools/certify/generic.py's shape and record
fields, scripts/certify's statuses and caveats), so a change to it is a deliberate one.

  python3 tools/certify/test_record_wording.py
"""

import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import generic

CERTIFY = (HERE.parents[1] / "scripts" / "certify").read_text()
FNS = [{"sig": "get()", "sel": 0x6D4CE63C, "params": []}]

# The any route with the spec from every caller: exactly the statement's two any-caller conjuncts
# (AnyCaller.published_any, published_any_spec).
CALLS_ANY = (
    "calls: one frame; the equivalence and the specification hold from every caller below 2^160 "
    "other than the contract (ctx.Ok), with the contract address and the block and transaction "
    "fixed; no external calls, GAS reads or return data in the code (the loop checker's fragment)"
)
# The any route without it: the equivalence conjunct alone quantifies the caller.
CALLS_ANY_EQ = (
    "calls: one frame; the equivalence holds from every caller below 2^160 other than the "
    "contract (ctx.Ok), with the contract address and the block and transaction fixed; the "
    "specification holds in the Expected conjunct's fixed frame only (caller 0x2000, contract at "
    "0x1000); no external calls, GAS reads or return data in the code (the loop checker's fragment)"
)
CALLS_FIXED = (
    "calls: one frame, caller 0x2000, contract at 0x1000, the block and transaction of "
    "Target.message; no external calls, GAS reads or return data in the code (the loop checker's "
    "fragment)"
)
CALLERS = (
    "callers: from every caller below 2^160 other than the contract, at every gas from the bound "
    "of the checker with contexts (3845403): on every valid call the exact bytecode's result is the "
    "source's run sent by that caller, and every result the bytecode returns meets the exported "
    "specification's postcondition and allowed statuses read in that caller's context "
    "(AnyCaller.ctxOfCallFrom: msg.sender the caller, the contract at 0x1000, block timestamp 1; "
    "partial correctness); the Expected conjunct keeps the fixed frame"
)
WHY = "mapping state (m): the every-caller spec does not cover mapping reads"
CALLERS_EQ = (
    "callers: from every caller below 2^160 other than the contract, at every gas from the bound "
    "of the checker with contexts (3845403): on every valid call the exact bytecode's result is the "
    "source's run sent by that caller; the exported specification is not stated from these "
    "callers, only in the Expected conjunct's fixed frame (caller 0x2000): " + WHY
)
ENV_ANY = (
    "caller quantified (every caller below 2^160 other than the contract) for the any-caller "
    "conjuncts; the contract address, block and transaction fixed; the Expected conjunct uses the "
    "fixed frame caller 0x2000, contract 0x1000"
)
VALID = (
    "valid calls: get() ABI-encoded with clean argument words, any value below 2^256 (no function "
    "is payable: the value reverts on both sides), any storage covering the constructor's slots; "
    "other call data is outside the statement; payable functions not exercised"
)
CAVEAT = (
    "not end to end: no solidity-lean headline theorem for {m[1]}; the source and "
    '"\n                "specification facts are those of Final.Statement (Expected assumed, OPEN)'
)
ASSUMED = "Expected (Generic.Expected src spec runtimeBytes) is driver-fixed and assumed: OPEN"


def shape(any_gas=None, any_spec=(True, None)):
    return generic.shape_json(
        "n_0000abcd",
        "C",
        FNS,
        3580203,
        "spec",
        "get",
        any_gas=any_gas,
        any_spec=any_spec,
    )


def unit(*state):
    """A source unit's AST with one contract whose state variables are STATE (name, type node)."""
    return {
        "nodeType": "SourceUnit",
        "nodes": [
            {
                "nodeType": "ContractDefinition",
                "id": 1,
                "name": "C",
                "nodes": [
                    {
                        "nodeType": "VariableDeclaration",
                        "stateVariable": True,
                        "name": n,
                        "typeName": {"nodeType": t},
                    }
                    for n, t in state
                ]
                + [
                    {
                        "nodeType": "VariableDeclaration",
                        "stateVariable": False,
                        "name": "l",
                        "typeName": {"nodeType": "Mapping"},
                    }
                ],
            }
        ],
    }


class Shape(unittest.TestCase):
    def test_every_caller_spec_reason(self):
        # The record names the checker's refusal of the every-caller spec, word for word.
        self.assertEqual(
            generic.NO_EVERY_CALLER_SPEC,
            "the pinned checker builds no non-vacuity instance for the every-caller spec: "
            "certify_sat% refuses its allowed statuses (bundleAllowed), a disjunction with a "
            "hypothesis inside (a disjunction has a hypothesis inside: which branch must be "
            "satisfiable is unknown)",
        )
        s = shape(3845403, (False, generic.NO_EVERY_CALLER_SPEC))
        self.assertTrue(s["excluded"][-1].endswith(generic.NO_EVERY_CALLER_SPEC))

    def test_any_caller_calls_and_callers(self):
        s = shape(3845403)
        ex = s["excluded"]
        self.assertIn(CALLS_ANY, ex)
        self.assertNotIn(CALLS_FIXED, ex)
        self.assertNotIn(CALLS_ANY_EQ, ex)
        self.assertEqual(ex[-1], CALLERS)
        # The wording claims the spec from every caller only with the conjunct that states it.
        self.assertIs(s["generic"]["spec_connect"]["any_caller"], True)
        self.assertEqual(
            s["any_caller"]["spec"], "Certified.n_0000abcd.AnyCaller.published_any_spec"
        )

    def test_any_caller_equivalence_only(self):
        s = shape(3845403, (False, WHY))
        ex = s["excluded"]
        self.assertIn(CALLS_ANY_EQ, ex)
        self.assertNotIn(CALLS_ANY, ex)
        self.assertEqual(ex[-1], CALLERS_EQ)
        self.assertNotIn("any_caller", s["generic"]["spec_connect"])
        self.assertNotIn("spec", s["any_caller"])
        # Without the driver's decision it never claims the spec from every caller.
        s = shape(3845403, None)
        self.assertIn(CALLS_ANY_EQ, s["excluded"])
        self.assertNotIn("spec", s["any_caller"])

    def test_any_caller_spec_decision(self):
        # The pinned checker's walk has no instance for the spec from every caller, so the route
        # states it nowhere (generic.any_caller_spec's last reason).
        self.assertEqual(
            generic.any_caller_spec(unit(("x", "ElementaryTypeName")), generic.Fns()),
            (False, generic.NO_EVERY_CALLER_SPEC),
        )
        self.assertEqual(
            generic.any_caller_spec(unit(("m", "Mapping")), generic.Fns()), (False, WHY)
        )
        fns = generic.Fns()
        fns.unrolled = ({"where": "1:2", "function": "f", "iterations": 3},)
        self.assertEqual(
            generic.any_caller_spec(unit(), fns),
            (
                False,
                "unrolled loops: their spec is connected for the fixed caller only",
            ),
        )

    def test_fixed_route_keeps_the_fixed_frame(self):
        ex = shape()["excluded"]
        self.assertIn(CALLS_FIXED, ex)
        self.assertFalse(any(e.startswith("callers:") for e in ex))

    def test_valid_calls(self):
        self.assertIn(VALID, shape()["excluded"])
        self.assertIn(VALID, shape(3845403)["excluded"])

    def test_record_environment(self):
        self.assertEqual(generic.ENVIRONMENT_ANY, ENV_ANY)
        self.assertEqual(
            generic.ENVIRONMENT,
            "one frame, caller 0x2000, contract at 0x1000, the block and transaction of "
            "Target.message (fixed, not quantified)",
        )
        src = (HERE / "generic.py").read_text()
        i = src.index('            record["caller"] = caller\n')
        self.assertIn('record["environment"] = ENVIRONMENT_ANY', src[i : i + 120])


class Claim(unittest.TestCase):
    """The record's one-line claim (record.json claim) on each caller route."""

    def test_claims(self):
        self.assertEqual(
            generic.claim("0x2000", None),
            "equivalence and specification in the fixed frame (caller 0x2000)",
        )
        self.assertEqual(
            generic.claim("any", (False, generic.NO_EVERY_CALLER_SPEC)),
            "equivalence for every admitted caller (below 2^160, other than the contract); "
            "specification only in the fixed frame (caller 0x2000)",
        )
        self.assertEqual(
            generic.claim("any", (True, None)),
            "equivalence and specification for every admitted caller (below 2^160, other than "
            "the contract)",
        )


class HeadlineReplay(unittest.TestCase):
    """A record whose end-to-end theorems are the generic headline needs the kernel replay of the
    headline's closure, in full, bound to endToEnd : HeadlineStatement."""

    NS = "Certified.foo.Final"

    def rec(self, **rp):
        full = {
            "theorem": f"{self.NS}.endToEnd",
            "statement": f"{self.NS}.HeadlineStatement",
            "closure": 10,
            "replayed_count": 10,
            "trusted_count": 0,
            "unaccounted": [],
            "statement_sha256": "1" * 64,
            "closure_sha256": "2" * 64,
        }
        return {
            "end_to_end": f"proved (generic, from {self.NS}.final): {self.NS}.headline, {self.NS}.nonVacuous",
            "headline_replay": dict(full, **rp),
        }

    def test_full_replay_accepted(self):
        self.assertIsNone(generic.headline_replay_problem(self.rec(), "foo"))

    def test_other_end_to_end_needs_none(self):
        for e2e in ("not proved", "proved (contract-specific): Foo.headline"):
            self.assertIsNone(
                generic.headline_replay_problem({"end_to_end": e2e}, "foo"), e2e
            )

    def test_refusals(self):
        missing = dict(self.rec(), headline_replay=None)
        for why, rec in (
            ("missing", missing),
            ("other theorem", self.rec(theorem=f"{self.NS}.final")),
            ("other statement", self.rec(statement=f"{self.NS}.Statement")),
            ("partial", self.rec(replayed_count=9)),
            ("trusted", self.rec(trusted_count=1)),
            ("unaccounted", self.rec(unaccounted=["x"])),
            ("no statement digest", self.rec(statement_sha256=None)),
            ("short statement digest", self.rec(statement_sha256="1" * 63)),
            ("no closure digest", self.rec(closure_sha256=None)),
            ("upper-case closure digest", self.rec(closure_sha256="A" * 64)),
        ):
            self.assertIsNotNone(generic.headline_replay_problem(rec, "foo"), why)

    def test_scripts_certify_replays_the_headline(self):
        self.assertIn(
            '"$certify_bin" replay "$name.Headline" "Certified.$name.Final.endToEnd" \\\n'
            '            "Certified.$name.Final.HeadlineStatement"',
            CERTIFY,
        )
        self.assertIn('"headline_replay": headline_replay,', CERTIFY)


class Certify(unittest.TestCase):
    """scripts/certify's statuses and caveats, pinned in its source."""

    def test_assumptions_open(self):
        self.assertIn(ASSUMED, CERTIFY)
        self.assertIn('if expected else "none beyond the statement\'s scope"', CERTIFY)

    def test_caveat(self):
        self.assertIn(CAVEAT, CERTIFY)
        self.assertIn("Expected assumed, OPEN", CERTIFY)

    def test_status_environment(self):
        for part in (
            '"caller quantified (every caller below 2^160 other than the contract) for the any-caller "',
            '"conjuncts; the contract address, block and transaction fixed; the Expected conjunct uses "',
            '"the fixed frame caller 0x2000, contract 0x1000"',
        ):
            self.assertIn(part, CERTIFY)
        self.assertEqual(
            "".join(
                p.strip('"')
                for p in (
                    "caller quantified (every caller below 2^160 other than the contract) for the any-caller ",
                    "conjuncts; the contract address, block and transaction fixed; the Expected conjunct uses ",
                    "the fixed frame caller 0x2000, contract 0x1000",
                )
            ),
            ENV_ANY,
        )
        self.assertIn(
            'any(e.startswith("callers: ") for e in final["excluded"])', CERTIFY
        )


if __name__ == "__main__":
    unittest.main()
