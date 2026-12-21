"""Tests of each straight-line path's gas from the final EVM IR (tools/certify/gas_path.py).

  python3 tools/certify/test_gas_path.py

The case is w4 (set(v): x = v), whose final EVM IR is inlined below as solar exports it. Nothing
here is trusted: the numbers a module states from this tool are checked by the Lean kernel
(solidity-lean Verify/Gas/Path/W4Paths.lean against Verify/Gas/Path/W4.lean).

StageSchema refuses each object of the stage document with an unknown key and with a wrongly
typed field, and checks the message names the key. The tests build raw documents on purpose: they
are the parser's input.
"""

import copy
import dataclasses
import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import gas_path as m

W4 = json.loads(
    r"""{"schema":"solar-certify","version":"2.1","kind":"stage","body":{"contract":"Main","index":4,"pass":"cfg-simplify-early","program":{"evm":{"blocks":[{"instrs":[{"effect":{"arity":0,"effect":"callvalue"}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"effect":{"arity":1,"effect":"calldataload"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0xe0"}}}}}},{"op":{"op":{"stack":{"op":"shr"}}}},{"op":{"op":{"stack":{"op":{"dup":{"index":0}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x60fe47b1"}}}}}},{"op":{"op":{"stack":{"op":"sub"}}}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x24"}}}}}},{"op":{"op":{"stack":{"op":"calldatasize"}}}},{"op":{"op":{"stack":{"op":"lt"}}}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x4"}}}}}},{"effect":{"arity":1,"effect":"calldataload"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"effect":{"arity":2,"effect":"sstore"}},"stop"],"label":0},{"instrs":[{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},"revert"],"label":3}]}}}}"""
)


def w4():
    return m.Envelope.parse(W4).body.program


def program(raw_blocks):
    """A parsed Program from raw instruction lists, one block each."""
    return m.Program.parse(
        {"blocks": [{"label": n, "instrs": b} for n, b in enumerate(raw_blocks)]},
        "program",
    )


def push(v):
    return {"op": {"op": {"stack": {"op": {"push": {"value": hex(v)}}}}}}


SSTORE = {"effect": {"arity": 2, "effect": "sstore"}}
SLOAD = {"effect": {"arity": 1, "effect": "sload"}}
CDLOAD = {"effect": {"arity": 1, "effect": "calldataload"}}


class W4Paths(unittest.TestCase):
    def setUp(self):
        self.ps = m.paths(w4())

    def test_six_paths(self):
        got = sorted(
            (p.end, tuple(w.case for w in p.cases), p.required, p.charged)
            for p in self.ps
        )
        self.assertEqual(
            got,
            sorted(
                [
                    ("revert", (), 20, 20),
                    ("revert", (), 53, 53),
                    ("revert", (), 74, 74),
                    ("stop", ("noop",), 2378, 2277),
                    ("stop", ("fresh",), 22177, 22177),
                    ("stop", ("reset",), 5077, 5077),
                ]
            ),
        )

    def test_noop_sstore_debit_is_the_sentry(self):
        noop = next(p for p in self.ps if p.cases == [m.Write(0, "noop")])
        self.assertIn([2301, 2200], noop.debits)
        self.assertEqual(len(noop.debits), 22)
        self.assertEqual(sum(c for _, c in noop.debits[:20]), 77)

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

    def test_parsed_stage(self):
        e = m.Envelope.parse(W4)
        self.assertEqual(
            (e.version, e.body.contract, e.body.index, e.body.pass_, e.body.kind),
            ("2.1", "Main", 4, "cfg-simplify-early", "evm"),
        )
        self.assertEqual([b.label for b in e.body.program.blocks], [0, 3])
        self.assertEqual(e.body.program.blocks[0].instrs[1], m.Instr("jumpi", target=1))
        self.assertEqual(
            e.body.program.blocks[0].instrs[2],
            m.Instr("op", op=m.MemoryOp("stack", op=m.Op("push", value=0))),
        )


class Refusals(unittest.TestCase):
    """Each refusal with a mutation that bites and the passing case above (W4Paths)."""

    def test_sentry_ignored_changes_the_noop_numbers(self):
        # The control the kernel refuses: without the sentry the noop path claims 2277 = charged,
        # and the module it writes fails to compile against W4.lean (receipt control-driver).
        ps = m.paths(w4(), sentry=False)
        noop = next(p for p in ps if p.cases == [m.Write(0, "noop")])
        self.assertEqual((noop.required, noop.charged), (2277, 2277))
        self.assertIn("required o o = 2277", m.lean_check(ps, "Verify.Gas.Path.W4"))

    def test_loop_refused(self):
        p = w4()
        blocks = list(p.blocks)
        blocks[1] = m.Block(3, (m.Instr("jump", target=0),))
        with self.assertRaisesRegex(m.PathError, "a loop"):
            m.paths(m.Program(tuple(blocks)))

    def test_unfixed_slot_refused(self):
        b = [[push(0), CDLOAD, CDLOAD, SSTORE, "stop"]]
        with self.assertRaisesRegex(m.PathError, "slot no push fixes"):
            m.paths(program(b))

    def test_second_write_refused(self):
        b = [[push(1), push(0), SSTORE, push(2), push(0), SSTORE, "stop"]]
        with self.assertRaisesRegex(m.PathError, "written twice"):
            m.paths(program(b))

    def test_gas_opcode_refused(self):
        b = [[{"effect": {"arity": 0, "effect": "gas"}}, "stop"]]
        with self.assertRaisesRegex(m.PathError, "outside the straight-line fragment"):
            m.paths(program(b))

    def test_call_refused_by_kind(self):
        call = {"effect": {"arity": 7, "effect": {"call": {"kind": "staticcall"}}}}
        with self.assertRaisesRegex(
            m.PathError, "staticcall is outside the straight-line fragment"
        ):
            m.paths(program([[call, "stop"]]))

    def test_read_then_write_is_warm(self):
        b = [[push(0), SLOAD, push(7), push(0), SSTORE, "stop"]]
        got = {p.cases[0].case: (p.required, p.charged) for p in m.paths(program(b))}
        # 2 (PUSH0) + 2100 (cold SLOAD) + 3 + 2 then SSTORE warm: noop 100, fresh 20000, reset 2900.
        self.assertEqual(
            got,
            {
                "noop": (2107 + 2301, 2107 + 100),
                "fresh": (2107 + 20000, 2107 + 20000),
                "reset": (2107 + 2900, 2107 + 2900),
            },
        )

    def test_lean_check_needs_the_write_path(self):
        b = [[push(0), push(0), "revert"]]
        with self.assertRaisesRegex(m.PathError, "no single write path"):
            m.lean_check(m.paths(program(b)), "Verify.Gas.Path.W4")


def mutated(edit):
    """W4's document after edit(doc), a function that changes a deep copy in place."""
    doc = copy.deepcopy(W4)
    edit(doc)
    return doc


def body(doc):
    return doc["body"]


def evm(doc):
    return doc["body"]["program"]["evm"]


def instrs(doc):
    return evm(doc)["blocks"][0]["instrs"]


class StageSchema(unittest.TestCase):
    """Every object of the stage document is closed and typed: an unknown key and a wrongly typed
    field are each refused, with the message naming the key. The passing control is W4 itself
    (W4Paths.test_parsed_stage)."""

    def refused(self, edit, pattern):
        with self.assertRaisesRegex(m.SchemaError, pattern):
            m.Envelope.parse(mutated(edit))

    def test_envelope(self):
        self.refused(
            lambda d: d.update(extra=1), r"^error: stage: unknown key 'extra'$"
        )
        self.refused(
            lambda d: d.update(version=2.1),
            r"stage\.version: expected a string, got a number",
        )
        self.refused(
            lambda d: d.update(version="3.0"),
            r"stage\.version: no stage decoder at version '3\.0'",
        )
        self.refused(
            lambda d: d.update(schema="other"),
            r"stage\.schema: expected 'solar-certify'",
        )
        self.refused(lambda d: d.update(kind="cert"), r"stage\.kind: expected 'stage'")
        self.refused(lambda d: d.pop("body"), r"stage: missing key 'body'")

    def test_stage_versions(self):
        # solar writes stages at the schema's current version (2.6); the stage shape is the same
        # from 2.0 on.
        for v in ("2.0", "2.1", "2.2", "2.3", "2.4", "2.5", "2.6"):
            e = m.Envelope.parse(mutated(lambda d, v=v: d.update(version=v)))
            self.assertEqual((e.version, e.body.contract), (v, "Main"))
        self.refused(
            lambda d: d.update(version="2.7"),
            r"stage\.version: no stage decoder at version '2\.7' \(reads 2\.0, 2\.1, 2\.2, 2\.3, 2\.4, 2\.5, 2\.6\)",
        )

    def test_stage_body(self):
        self.refused(
            lambda d: body(d).update(notes=[]), r"stage\.body: unknown key 'notes'"
        )
        self.refused(
            lambda d: body(d).update(index="4"),
            r"stage\.body\.index: expected an integer, got a string",
        )
        self.refused(
            lambda d: body(d).update(index=True),
            r"stage\.body\.index: expected an integer, got a boolean",
        )
        self.refused(
            lambda d: body(d).update(contract=None),
            r"stage\.body\.contract: expected a string, got null",
        )

    def test_program(self):
        self.refused(
            lambda d: body(d).update(program={"wasm": {}}),
            r"stage\.body\.program: unknown variant 'wasm'",
        )
        self.refused(
            lambda d: body(d).update(program=[]),
            r"stage\.body\.program: expected a variant",
        )
        self.refused(
            lambda d: evm(d).update(entry=0),
            r"stage\.body\.program\.evm: unknown key 'entry'",
        )
        self.refused(
            lambda d: evm(d).update(blocks={}),
            r"stage\.body\.program\.evm\.blocks: expected a list",
        )
        with self.assertRaisesRegex(
            m.PathError, r"stage\.body\.program\.mir: a lowered MIR stage"
        ):
            m.Envelope.parse(mutated(lambda d: body(d).update(program={"mir": {}})))

    def test_block(self):
        self.refused(
            lambda d: evm(d)["blocks"][0].update(phis=[]),
            r"blocks\[0\]: unknown key 'phis'",
        )
        self.refused(
            lambda d: evm(d)["blocks"][1].update(label="3"),
            r"blocks\[1\]\.label: expected an integer",
        )

    def test_instr(self):
        self.refused(
            lambda d: instrs(d).__setitem__(1, {"jumpz": {"target": 1}}),
            r"instrs\[1\]: unknown variant 'jumpz'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(1, {"jumpi": {"target": "1"}}),
            r"instrs\[1\]\.jumpi\.target: expected an integer",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(1, {"jumpi": {"target": 1, "cond": 0}}),
            r"instrs\[1\]\.jumpi: unknown key 'cond'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(18, "halt"),
            r"instrs\[18\]: unknown variant 'halt'",
        )

    def test_memory_op(self):
        self.refused(
            lambda d: instrs(d).__setitem__(2, {"op": {"op": "stash"}}),
            r"instrs\[2\]\.op\.op: unknown variant 'stash'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                2, {"op": {"op": {"stack": {"op": "add"}, "x": 1}}}
            ),
            r"instrs\[2\]\.op\.op: expected a variant",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                2, {"op": {"op": {"stack": {"op": "add", "x": 1}}}}
            ),
            r"instrs\[2\]\.op\.op\.stack: unknown key 'x'",
        )

    def test_op(self):
        def at2(op):
            return lambda d: instrs(d).__setitem__(
                2, {"op": {"op": {"stack": {"op": op}}}}
            )

        self.refused(
            at2({"push": {"value": 7}}),
            r"stack\.op\.push\.value: expected a string, got an integer",
        )
        self.refused(
            at2({"push": {"value": "0x07"}}),
            r"stack\.op\.push\.value: '0x07' is not a 256-bit word",
        )
        self.refused(
            at2({"push": {"value": "0x" + "f" * 65}}),
            r"stack\.op\.push\.value: .* is not a 256-bit word",
        )
        self.refused(
            at2({"push": {"value": "0x0", "width": 1}}),
            r"stack\.op\.push: unknown key 'width'",
        )
        self.refused(
            at2({"dup": {"index": 300}}),
            r"stack\.op\.dup\.index: 300 is outside \[0, 255\]",
        )
        self.refused(
            at2({"exchange": {"first": 32, "second": 0}}),
            r"stack\.op\.exchange\.first: 32 is outside \[0, 31\]",
        )
        self.refused(at2("shrx"), r"stack\.op: unknown variant 'shrx'")

    def test_effect(self):
        self.refused(
            lambda d: instrs(d).__setitem__(
                17, {"effect": {"arity": "2", "effect": "sstore"}}
            ),
            r"instrs\[17\]\.effect\.arity: expected an integer",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                17, {"effect": {"arity": 2, "effect": "sstore", "slot": 0}}
            ),
            r"instrs\[17\]\.effect: unknown key 'slot'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                17, {"effect": {"arity": 2, "effect": "selfdestruct"}}
            ),
            r"instrs\[17\]\.effect\.effect: unknown variant 'selfdestruct'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                17, {"effect": {"arity": 2, "effect": {"log": {"topics": "3"}}}}
            ),
            r"effect\.effect\.log\.topics: expected an integer",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                17, {"effect": {"arity": 2, "effect": {"call": {"kind": "post"}}}}
            ),
            r"effect\.effect\.call\.kind: unknown variant 'post'",
        )
        self.refused(
            lambda d: instrs(d).__setitem__(
                17,
                {
                    "effect": {
                        "arity": 2,
                        "effect": {"immutable": {"id": 0, "bytes": 32, "read": "raw"}},
                    }
                },
            ),
            r"immutable\.read: unknown variant 'raw'",
        )

    def test_load_names_the_file(self):
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "Evm4.json").write_text(
                json.dumps(mutated(lambda x: x.update(extra=1)))
            )
            with self.assertRaisesRegex(
                m.SchemaError, r"Evm4\.json: unknown key 'extra'"
            ):
                m.load(d, "evm4")


# SelfBalance.bal() (return address(this).balance), the final EVM IR solar 698bec18 exports with
# -Ogas --evm-version osaka: SELFBALANCE is the environment read effect env {name: selfbalance}.
SELFBALANCE = json.loads(
    r"""{"schema":"solar-certify","version":"2.1","kind":"stage","body":{"contract":"SelfBalance","index":3,"pass":"cfg-simplify-early","program":{"evm":{"blocks":[{"instrs":[{"effect":{"arity":0,"effect":"callvalue"}},{"jumpi":{"target":1}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"effect":{"arity":1,"effect":"calldataload"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0xe0"}}}}}},{"op":{"op":{"stack":{"op":"shr"}}}},{"op":{"op":{"stack":{"op":{"dup":{"index":0}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x3d79d1c8"}}}}}},{"op":{"op":{"stack":{"op":"sub"}}}},{"jumpi":{"target":1}},{"effect":{"arity":0,"effect":{"env":{"name":"selfbalance"}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"op":{"op":"store"}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x20"}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},"ret"],"label":0},{"instrs":[{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},{"op":{"op":{"stack":{"op":{"push":{"value":"0x0"}}}}}},"revert"],"label":3}]}}}}"""
)


class Prices(unittest.TestCase):
    """The price table: SELFBALANCE priced at EthLib's FAST_STEP (5), the table read by the
    paths, and the Lean module that checks it against EthLib's step (price_check)."""

    def test_selfbalance_export_accepted_at_5(self):
        ps = m.paths(m.Envelope.parse(SELFBALANCE).body.program)
        ret = next(p for p in ps if p.end == "return")
        # CALLVALUE PUSH1 JUMPI PUSH0 CALLDATALOAD PUSH1 SHR DUP1 PUSH4 SUB PUSH1 JUMPI SELFBALANCE
        # PUSH0 MSTORE(3 + 3 memory) PUSH1 PUSH0 RETURN, by the bytes 34601a57...5ff3.
        self.assertEqual(ret.debits[12], [5, 5])
        self.assertEqual((ret.required, ret.charged), (66, 66))
        self.assertEqual(m.price("selfbalance"), 5)

    def test_env_read_by_name(self):
        e = m.Effect.parse({"env": {"name": "selfbalance"}}, "e")
        self.assertEqual(e.label, "selfbalance")

    def test_unpriced_env_read_refused(self):
        b = [[{"effect": {"arity": 1, "effect": {"env": {"name": "balance"}}}}, "stop"]]
        with self.assertRaisesRegex(
            m.PathError, "balance is outside the straight-line fragment"
        ):
            m.paths(program([[push(0)] + b[0]]))
        b = [[{"effect": {"arity": 0, "effect": {"env": {"name": "slotnum"}}}}, "stop"]]
        with self.assertRaisesRegex(m.PathError, "no gas rule for effect slotnum"):
            m.paths(program(b))

    def test_table_is_one_per_opcode(self):
        self.assertEqual(len({p.byte for p in m.PRICES}), len(m.PRICES))
        self.assertEqual(len(m.PRICE), len(m.PRICES))

    def test_price_check_states_every_entry(self):
        text = m.price_check()
        for p in m.PRICES:
            self.assertIn(f"theorem price_{p.name}", text)
        self.assertIn(
            "theorem price_selfbalance : probe [0x47] [] = some 5 := by decide +kernel",
            text,
        )
        self.assertIn(
            "theorem price_mstore_1024 : probe [0x52] [1024, 1] = some 104", text
        )
        self.assertIn("probeAt [0x55] [0, 5] 5 true 2300 = none", text)

    def test_price_check_follows_the_table(self):
        # The refusing control's input: an entry changed by one changes the number the module
        # states, which the kernel then refuses (receipts: price-check control).
        old = m.PRICE["selfbalance"]
        try:
            m.PRICE["selfbalance"] = dataclasses.replace(old, gas=old.gas + 1)
            idx = m.PRICES.index(old)
            m.PRICES = m.PRICES[:idx] + (m.PRICE["selfbalance"],) + m.PRICES[idx + 1 :]
            self.assertIn("probe [0x47] [] = some 6", m.price_check())
        finally:
            m.PRICE["selfbalance"] = old
            m.PRICES = m.PRICES[:idx] + (old,) + m.PRICES[idx + 1 :]


class Uniqueness(unittest.TestCase):
    """Paths are unique by key (branches, cases), and lean_check states one write path per case."""

    def test_w4_paths_are_unique(self):
        ps = m.paths(w4())
        self.assertEqual(len({m.path_key(p) for p in ps}), len(ps))

    def test_a_repeated_key_is_refused(self):
        ps = m.paths(w4())
        with self.assertRaisesRegex(m.PathError, "two paths share branches"):
            m.check_unique(ps + [ps[0]])

    def test_two_write_paths_with_one_case_are_refused(self):
        # CALLVALUE JUMPI to block 1; both blocks write slot 0 and stop: two noop paths.
        b = [
            [
                {"effect": {"arity": 0, "effect": "callvalue"}},
                {"jumpi": {"target": 1}},
                push(5),
                push(0),
                SSTORE,
                "stop",
            ],
            [push(6), push(0), SSTORE, "stop"],
        ]
        ps = m.paths(program(b))
        self.assertEqual(sum(p.cases == [m.Write(0, "noop")] for p in ps), 2)
        with self.assertRaisesRegex(m.PathError, "two write paths have case noop"):
            m.lean_check(ps, "Verify.Gas.Path.W4")


if __name__ == "__main__":
    unittest.main()
