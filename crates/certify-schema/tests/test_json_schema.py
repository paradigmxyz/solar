"""The committed JSON Schemas of version 2.7 refuse what the readers refuse of a
`certify_request`: one of 2.6 that names a `creation_code`, which 2.7 adds, and one that
names two; and every fixture of the current version holds."""

import copy
import json
import unittest
from pathlib import Path

from jsonschema import Draft202012Validator
from jsonschema.protocols import Validator

CRATE = Path(__file__).resolve().parent.parent
SCHEMAS = [
    CRATE / "schema" / "solar-certify.schema.json",
    CRATE / "schema" / "history" / "2.7.schema.json",
]
FIXTURES = CRATE / "tests" / "fixtures"


def load(path: Path) -> dict:
    return json.loads(path.read_text())


def creation_refs(doc: dict) -> list[dict]:
    return [d for d in doc["body"]["documents"] if d["kind"] == "creation_code"]


def validators() -> list[tuple[str, Validator]]:
    return [(path.name, Draft202012Validator(load(path))) for path in SCHEMAS]


class JsonSchemaTest(unittest.TestCase):
    def test_every_fixture_holds(self):
        for schema, v in validators():
            for path in sorted(FIXTURES.glob("*.json")):
                with self.subTest(schema=schema, fixture=path.name):
                    self.assertTrue(v.is_valid(load(path)))

    def test_a_2_6_request_names_no_creation_code(self):
        named = load(FIXTURES / "certify_request_creation_code.json")
        self.assertEqual(named["version"], "2.7")
        self.assertEqual(len(creation_refs(named)), 1)
        old = copy.deepcopy(named)
        old["version"] = "2.6"
        for schema, v in validators():
            with self.subTest(schema=schema):
                self.assertTrue(v.is_valid(named))
                self.assertFalse(v.is_valid(old))

    def test_a_request_names_at_most_one_creation_code(self):
        two = load(FIXTURES / "certify_request_creation_code.json")
        again = dict(creation_refs(two)[0], path="again.json")
        two["body"]["documents"].append(again)
        for schema, v in validators():
            with self.subTest(schema=schema):
                self.assertFalse(v.is_valid(two))

    def test_a_request_without_creation_code_holds_at_2_6_and_2_7(self):
        plain = load(FIXTURES / "certify_request.json")
        self.assertEqual(creation_refs(plain), [])
        for version in ["2.6", "2.7"]:
            plain["version"] = version
            for schema, v in validators():
                with self.subTest(schema=schema, version=version):
                    self.assertTrue(v.is_valid(plain))


if __name__ == "__main__":
    unittest.main()
