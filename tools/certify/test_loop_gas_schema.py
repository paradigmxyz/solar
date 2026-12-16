"""Tests of the strict JSON dataclasses (tools/certify/loop_gas_schema.py).

python3 tools/certify/test_loop_gas_schema.py
"""

import dataclasses
import json
import pathlib
import sys
import unittest
from typing import Any, Literal

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import loop_gas_schema as schema
from loop_gas_schema import ABSENT, Absent, SchemaError, dump, parse


@dataclasses.dataclass
class Inner:
    a: int
    b: str | None = None


@dataclasses.dataclass
class Outer:
    kind: Literal["x", "y"]
    inner: Inner
    items: list[int] = dataclasses.field(default_factory=list)
    note: str | Absent = ABSENT
    renamed: int | Absent = dataclasses.field(
        metadata={"json": "per-call"}, default=ABSENT
    )
    any_: Any = dataclasses.field(metadata={"json": "any"}, default=ABSENT)


@dataclasses.dataclass
class View:
    OPEN = True
    a: int
    extra: dict = dataclasses.field(default_factory=dict)


class Parse(unittest.TestCase):
    def test_passes_and_round_trips(self):
        d = {
            "kind": "x",
            "inner": {"a": 1, "b": None},
            "items": [1, 2],
            "per-call": 3,
            "any": {"z": [1]},
        }
        o = parse(Outer, d, "doc")
        self.assertEqual(
            (o.inner.a, o.items, o.renamed, o.note), (1, [1, 2], 3, ABSENT)
        )
        self.assertEqual(json.dumps(dump(o)), json.dumps(d))

    def test_unknown_key(self):
        with self.assertRaisesRegex(SchemaError, r"^doc\.inner: unknown key 'c'$"):
            parse(Outer, {"kind": "x", "inner": {"a": 1, "c": 2}}, "doc")

    def test_wrong_type(self):
        for d, msg in (
            (
                {"kind": "x", "inner": {"a": "1"}},
                r"^doc\.inner\.a: expected an integer, not a string$",
            ),
            (
                {"kind": "x", "inner": {"a": True}},
                r"^doc\.inner\.a: expected an integer, not a boolean$",
            ),
            ({"kind": "z", "inner": {"a": 1}}, r"^doc\.kind: expected one of"),
            (
                {"kind": "x", "inner": {"a": 1}, "items": [1, "2"]},
                r"^doc\.items\[1\]: expected an integer",
            ),
            (
                {"kind": "x", "inner": {"a": 1}, "note": None},
                r"^doc\.note: expected a string, not null$",
            ),
            (
                {"kind": "x", "inner": {"a": 1, "b": 2}},
                r"^doc\.inner\.b: expected a string or null, not an integer$",
            ),
        ):
            with self.subTest(msg), self.assertRaisesRegex(SchemaError, msg):
                parse(Outer, d, "doc")

    def test_missing(self):
        with self.assertRaisesRegex(SchemaError, r"^doc: missing key 'inner'$"):
            parse(Outer, {"kind": "x"}, "doc")

    def test_raw_and_present_keys(self):
        d = {"inner": {"a": 1}, "kind": "y", "note": "n"}
        o = parse(Outer, d, "doc")
        self.assertIs(schema.raw(o), d)
        self.assertEqual(schema.present_keys(o), ["inner", "kind", "note"])
        self.assertEqual(schema.present_keys(o.inner), ["a"])

    def test_union_names(self):
        with self.assertRaisesRegex(
            SchemaError, r"^doc.l: expected an array or null, not a string$"
        ):
            schema.parse_as(dict[str, list[int] | None], {"l": "x"}, "doc")

    def test_open_view_keeps_the_rest(self):
        v = parse(View, {"a": 1, "z": 2}, "doc")
        self.assertEqual(v.extra, {"z": 2})
        self.assertEqual(dump(v), {"a": 1, "z": 2})


if __name__ == "__main__":
    unittest.main()
