#!/usr/bin/env python3
"""The envelope's `new`: memory allocation (`new T[](n)`, `new bytes(n)`, `new string(n)`) is
refused as `memory allocation`, not as creation; `new C()` is refused as CREATE and
`new C{salt: s}()` as CREATE2; a creation in the constructor is refused like any other and is
never creation-only. With SOLAR set, the facts export
(`-Zemit-certify-facts`) names the same features and details. Needs solc, no Lean.
Run: python3 tools/certify/test_creation_kinds.py"""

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
import generic

SOLC = pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"
SRC = HERE / "testdata" / "creation" / "Creation.sol"


@dataclasses.dataclass(frozen=True)
class Reason:
    """A reason of the envelope's `Blocked`, decoded once (its keys are closed)."""

    feature: str
    detail: str
    creation: bool

    @classmethod
    def decode(cls, r):
        extra = set(r) - {"feature", "where", "detail", "creation"}
        if extra:
            raise ValueError(f"unknown reason fields {sorted(extra)}")
        return cls(str(r["feature"]), str(r["detail"]), bool(r.get("creation", False)))

    def triple(self):
        return (self.feature, self.detail, self.creation)


@dataclasses.dataclass(frozen=True)
class Feature:
    """A feature of a `source_facts` document (solar-certify schema, closed:
    `solar_certify_schema::source::Feature` denies unknown fields)."""

    feature: str
    detail: str
    creation_only: bool

    FIELDS = frozenset({"feature", "span", "detail", "creation_only"})

    @classmethod
    def decode(cls, f):
        if set(f) != cls.FIELDS:
            raise ValueError(f"feature fields {sorted(f)} are not the schema's")
        if not isinstance(f["creation_only"], bool):
            raise ValueError("creation_only is not a boolean")
        return cls(str(f["feature"]), str(f["detail"]), f["creation_only"])

    def triple(self):
        return (self.feature, self.detail, self.creation_only)


def facts_features(path):
    """The features of the `source_facts` document at PATH, decoded through the document's
    envelope (kind, schema, version, body) and the body's `features` list."""
    doc = json.loads(pathlib.Path(path).read_text())
    if (
        set(doc) != {"body", "kind", "schema", "version"}
        or doc["kind"] != "source_facts"
    ):
        raise ValueError(f"{path}: not a source_facts document")
    return [Feature.decode(f) for f in doc["body"]["features"]]


def reasons(contract):
    """The envelope's blocked reasons for CONTRACT as (feature, detail, creation-only) triples, or
    the admitted (contract, runtime tier reasons) when it is admitted."""
    ast, contracts = generic.solc_ast(str(SOLC), SRC)
    try:
        _, fns, _ = generic.envelope(
            SRC.read_text(), ast, contracts, contract, None, False, False, []
        )
    except generic.Blocked as b:
        return [Reason.decode(r).triple() for r in b.reasons]
    return ("admitted", fns.runtime["why"] if getattr(fns, "runtime", None) else None)


@unittest.skipUnless(SOLC.exists(), f"no solc at {SOLC}")
class CreationKinds(unittest.TestCase):
    def test_allocation_refused_as_allocation(self):
        self.assertEqual(
            reasons("Allocates"),
            [
                (
                    "memory allocation",
                    "new uint256[] allocates memory; it creates no contract",
                    False,
                ),
                (
                    "memory allocation",
                    "new bytes allocates memory; it creates no contract",
                    False,
                ),
                (
                    "memory allocation",
                    "new string allocates memory; it creates no contract",
                    False,
                ),
            ],
        )

    def test_create_refused(self):
        self.assertEqual(
            reasons("Creates"),
            [("contract creation", "new Child creates a contract (CREATE)", False)],
        )

    def test_create2_refused(self):
        self.assertEqual(
            reasons("Creates2"),
            [
                (
                    "contract creation",
                    "new Child{salt: ...} creates a contract (CREATE2)",
                    False,
                )
            ],
        )

    def test_constructor_creation_refused(self):
        """A creation only the constructor runs is still refused, and not creation-only: the
        reachability walk cannot rule out a runtime path to it."""
        self.assertEqual(
            reasons("Made"),
            [("contract creation", "new Child creates a contract (CREATE)", False)],
        )


@unittest.skipUnless(SOLC.exists() and os.environ.get("SOLAR"), "needs solc and SOLAR")
class FactsParity(unittest.TestCase):
    def test_export_names_the_same_features(self):
        with tempfile.TemporaryDirectory() as d:
            subprocess.run(
                [
                    os.environ["SOLAR"],
                    str(SRC),
                    "--emit=bin",
                    f"-Zemit-certify-facts={d}",
                ],
                check=True,
                capture_output=True,
            )
            for contract in ("Allocates", "Creates", "Creates2", "Made"):
                got = [
                    f.triple()
                    for f in facts_features(
                        pathlib.Path(d) / contract / "source_facts.json"
                    )
                    if f.feature in ("memory allocation", "contract creation")
                ]
                ast, contracts = generic.solc_ast(str(SOLC), SRC)
                try:
                    generic.envelope(
                        SRC.read_text(),
                        ast,
                        contracts,
                        contract,
                        None,
                        False,
                        False,
                        [],
                    )
                    want = None
                except generic.Blocked as b:
                    want = [
                        r.triple()
                        for r in map(Reason.decode, b.reasons)
                        if r.feature in ("memory allocation", "contract creation")
                    ]
                self.assertEqual(got, want, contract)


if __name__ == "__main__":
    unittest.main()
