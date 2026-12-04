#!/usr/bin/env python3
"""The envelope on sources with several units: a named contract is certified beside its siblings
(contracts, interfaces, abstract contracts and libraries it never deploys or calls), the library and
free functions it runs inline are checked as its own code, and a contract that creates, embeds or
calls a sibling, or runs a public library function by DELEGATECALL, stays refused. Needs solc, no
Lean. Run: python3 tools/certify/test_sibling_code.py"""

import dataclasses
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import generic

SOLC = pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"
DATA = HERE / "testdata" / "siblings"


def envelope(src, contract, lifecycle=False):
    """The envelope's verdict on CONTRACT in SRC: (contract, fns) when admitted, else the blocked
    reasons as (feature, detail) pairs."""
    path = DATA / src
    ast, contracts = generic.solc_ast(str(SOLC), path)
    try:
        contract, fns, _ = generic.envelope(
            path.read_text(), ast, contracts, contract, None, False, lifecycle, []
        )
    except generic.Blocked as b:
        return [(r["feature"], r["detail"]) for r in b.reasons]
    return contract, [f["sig"] for f in fns]


@unittest.skipUnless(SOLC.exists(), f"no solc at {SOLC}")
class SiblingCode(unittest.TestCase):
    def test_target_beside_siblings_admitted(self):
        """Target takes an interface's enum, calls a library's internal function by name and through
        `using`, and a free function; the abstract contract, the other contract and the library's
        loop it never reaches are not its code."""
        self.assertEqual(
            envelope("Siblings.sol", "Target"),
            ("Target", ["kind(uint8)", "put(uint256)"]),
        )

    def test_reached_code_is_closed(self):
        """sibling_code returns exactly the inlined functions Target reaches."""
        path = DATA / "Siblings.sol"
        ast, _ = generic.solc_ast(str(SOLC), path)
        cdef = next(n for n in ast["nodes"] if n.get("name") == "Target")
        inline, delegate = generic.sibling_code(ast, cdef)
        self.assertEqual(
            sorted((u["name"] if u else "", n["name"]) for n, u in inline),
            [("", "inc"), ("Math", "twice")],
        )
        self.assertEqual(delegate, [])

    def test_sibling_with_loop_is_its_own_target(self):
        """The sibling Other has a loop: certifying Other meets it, certifying Target does not."""
        reasons = envelope("Siblings.sol", "Other")
        self.assertIn("loop", [f for f, _ in reasons])

    def test_unnamed_target_refused(self):
        """Without a named contract, several concrete contracts stay refused."""
        path = DATA / "Siblings.sol"
        ast, contracts = generic.solc_ast(str(SOLC), path)
        with self.assertRaises(generic.Blocked) as e:
            generic.envelope(path.read_text(), ast, contracts, None, None)
        self.assertEqual(
            [r["feature"] for r in e.exception.reasons], ["several contracts"]
        )

    def test_public_library_call_refused(self):
        """A public library function called from the contract runs by DELEGATECALL: refused as an
        external call. Called by name inside the library, it is an internal call: admitted."""
        reasons = envelope("DelegateLib.sol", "DelegateLib")
        self.assertEqual([f for f, _ in reasons], ["external call"])
        self.assertIn("Pub.f is a public library function", reasons[0][1])
        self.assertEqual(
            envelope("DelegateLib.sol", "InlineLib"), ("InlineLib", ["run(uint256)"])
        )

    def test_creating_or_calling_a_sibling_refused(self):
        """new, type(...).creationCode and a call through an interface stay refused."""
        self.assertEqual(
            [f for f, _ in envelope("CallsSibling.sol", "Creates")],
            ["contract creation"],
        )
        self.assertEqual(
            [f for f, _ in envelope("CallsSibling.sol", "Embeds")],
            ["contract creation"],
        )
        self.assertEqual(
            [f for f, _ in envelope("CallsSibling.sol", "Calls")], ["external call"]
        )

    def test_target_with_sibling_base_admitted(self):
        """A contract that inherits a sibling takes the inheritance route (linearization, Dispatch):
        the base is part of its code, walked as its own, rather than a sibling."""
        self.assertEqual(envelope("CallsSibling.sol", "Peer"), ("Peer", ["ping()"]))

    def test_base_reaches_inlined_code(self):
        """Inlined code a base runs is the derived contract's code too: Derived's base Base calls a
        library function with a loop, so certifying Derived meets the loop."""
        path = DATA / "BaseReaches.sol"
        ast, _ = generic.solc_ast(str(SOLC), path)
        cdef = next(n for n in ast["nodes"] if n.get("name") == "Derived")
        lin, why = generic.linearization(ast, cdef)
        self.assertIsNone(why)
        inline, _ = generic.sibling_code(ast, cdef, lin)
        self.assertEqual(
            [(u["name"], n["name"]) for n, u in inline], [("Spin", "spin")]
        )
        self.assertIn("loop", [f for f, _ in envelope("BaseReaches.sol", "Derived")])

    def test_inlined_code_meets_the_envelope(self):
        """What the contract reaches through inlined library code is checked as its own code: a loop
        two calls deep, inline assembly, recursion and an external call."""
        for contract, feature in (
            ("ReachesLoop", "loop"),
            ("ReachesAsm", "inline assembly"),
            ("ReachesRec", "recursion"),
            ("ReachesCall", "external call"),
        ):
            with self.subTest(contract):
                self.assertEqual(
                    [f for f, _ in envelope("LibInline.sol", contract)], [feature]
                )

    def test_inlined_loop_at_lifecycle(self):
        """At the lifecycle tier a loop in inlined code only runtime functions reach is opened, as the
        contract's own runtime loops are; one the constructor reaches through the library blocks."""
        self.assertEqual(
            envelope("LibInline.sol", "ReachesLoop", lifecycle=True),
            ("ReachesLoop", ["f(uint256)"]),
        )
        self.assertEqual(
            [f for f, _ in envelope("LibInline.sol", "CtorLoop", lifecycle=True)],
            ["loop"],
        )


class StatementBindsTarget(unittest.TestCase):
    def test_source_contract_is_the_exported_one(self):
        """final.py binds the export of --contract: a shape whose source contract is another unit of
        the source (a sibling) is refused, the same one is written."""
        from test_generic import expected_shape, final_py

        with tempfile.TemporaryDirectory() as t:
            code, err, _ = final_py(
                expected_shape(source_contract="C"), pathlib.Path(t)
            )
            self.assertEqual(code, 0, err)
        with tempfile.TemporaryDirectory() as t:
            code, err, _ = final_py(
                expected_shape(source_contract="Sibling"), pathlib.Path(t)
            )
            self.assertNotEqual(code, 0)
            self.assertIn("source_contract Sibling is not --contract C", err)


CLOSURE = HERE / "testdata" / "closure"


def closure_envelope(src, contract):
    """The blocked reasons of CONTRACT in testdata/closure/SRC, a source that imports others."""
    path = CLOSURE / src
    ast, contracts = generic.solc_ast(str(SOLC), path)
    with self_assert_blocked() as reasons:
        generic.envelope(
            path.read_text(), ast, contracts, contract, None, False, False, []
        )
    return reasons


class self_assert_blocked:
    """Collects a Blocked's reasons as (feature, detail) pairs; any other outcome fails."""

    def __enter__(self):
        self.reasons = []
        return self.reasons

    def __exit__(self, kind, value, tb):
        if kind is None:
            raise AssertionError("the envelope admitted a source with imports")
        if not issubclass(kind, generic.Blocked):
            return False
        self.reasons.extend((r["feature"], r["detail"]) for r in value.reasons)
        return True


@unittest.skipUnless(SOLC.exists(), f"no solc at {SOLC}")
class ClosureCode(unittest.TestCase):
    """The library and free functions a contract runs inline are its code wherever its import
    closure declares them, as solar's -Zemit-certify-facts reads them (crates/cli certify_facts)."""

    def test_imported_library_code_is_checked(self):
        """Top runs L's internal functions from Lib.sol: L's external call and assembly block it,
        beside the import itself, rather than being skipped as another file's code."""
        features = [f for f, _ in closure_envelope("Top.sol", "Top")]
        self.assertIn("imports", features)
        self.assertIn("external call", features)
        self.assertIn("inline assembly", features)

    def test_inlined_code_from_every_unit(self):
        """sibling_code finds L.f and L.g in Lib.sol, the closure's other unit."""
        ast, _ = generic.solc_ast(str(SOLC), CLOSURE / "Top.sol")
        cdef = next(n for n in ast["nodes"] if n.get("name") == "Top")
        inline, delegate = generic.sibling_code(ast, cdef)
        self.assertEqual(
            sorted((u["name"], n["name"]) for n, u in inline), [("L", "f"), ("L", "g")]
        )
        self.assertEqual(delegate, [])

    def test_shared_enum_name_is_refused(self):
        """Two enums of the closure are both `enum Kind` in the ABI: neither's word is bound."""
        reasons = closure_envelope("Twins.sol", "Twins")
        abi = sorted(d for f, d in reasons if f == "ABI types")
        self.assertEqual(len(abi), 2, reasons)
        self.assertTrue(all("enum Kind" in d for d in abi), abi)

    def test_imported_base_body_is_checked(self):
        """Derived's base Base2 is in base/Base2.sol: the linearization reads it from the closure,
        so its external call and assembly block Derived, each placed in Base2's own file."""
        reasons = closure_envelope("Derived.sol", "Derived")
        features = {f: d for f, d in reasons}
        self.assertIn("external call", features, reasons)
        self.assertIn("inline assembly", features, reasons)
        self.assertFalse(
            any("a base outside the source unit" in d for _, d in reasons), reasons
        )

    def test_imported_spans_name_their_file(self):
        """A node of an imported file is placed by its own file and line, not the entry's."""
        path = CLOSURE / "Derived.sol"
        ast, _ = generic.solc_ast(str(SOLC), path)
        base_file = next(
            u
            for u in generic.closure_units(ast)
            if u["absolutePath"].endswith("Base2.sol")
        )
        asm = next(
            n for n in generic.walk(base_file) if n.get("nodeType") == "InlineAssembly"
        )
        self.assertEqual(
            generic.line_of(path.read_text(), asm, ast.closure),
            "base/Base2.sol line 12",
        )
        top = next(n for n in ast["nodes"] if n.get("name") == "Derived")
        self.assertEqual(generic.line_of(path.read_text(), top, ast.closure), "line 6")

    def test_spans_survive_another_compile(self):
        """A node is placed by its own source even after solc_ast has read another closure."""
        path = CLOSURE / "Derived.sol"
        ast, _ = generic.solc_ast(str(SOLC), path)
        generic.solc_ast(str(SOLC), CLOSURE / "Top.sol")
        base_file = next(
            u
            for u in generic.closure_units(ast)
            if u["absolutePath"].endswith("Base2.sol")
        )
        asm = next(
            n for n in generic.walk(base_file) if n.get("nodeType") == "InlineAssembly"
        )
        self.assertEqual(
            generic.line_of(path.read_text(), asm, ast.closure),
            "base/Base2.sol line 12",
        )

    def test_spans_count_utf8_bytes(self):
        """solc's offsets are bytes: lines after multi-byte text are still right, in both files."""
        with tempfile.TemporaryDirectory() as t:
            d = pathlib.Path(t)
            head = "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.20;\n"
            (d / "U.sol").write_text(
                head
                + "// \u00fc\u00f1\u00ef\u00e7\u00f6d\u00e9 \u2713\u2713\u2713 " * 40
                + "\n"
                + "library U {\n    function g() internal view returns (uint256 r) {\n"
                + "        assembly { r := gas() }\n    }\n}\n"
            )
            (d / "T.sol").write_text(
                head
                + 'import {U} from "./U.sol";\n// \u2713\u2713\u2713\u2713\u2713\u2713\u2713\u2713\n'
                + "contract T {\n    function f() external view returns (uint256) { return U.g(); }\n}\n"
            )
            ast, _ = generic.solc_ast(str(SOLC), d / "T.sol")
            u = next(
                x for x in generic.closure_units(ast) if x["absolutePath"] == "U.sol"
            )
            asm = next(
                n for n in generic.walk(u) if n.get("nodeType") == "InlineAssembly"
            )
            self.assertEqual(
                generic.line_of((d / "T.sol").read_text(), asm, ast.closure),
                "U.sol line 6",
            )
            top = next(n for n in ast["nodes"] if n.get("name") == "T")
            self.assertEqual(
                generic.line_of((d / "T.sol").read_text(), top, ast.closure), "line 5"
            )

    def test_unrelated_shared_name_keeps_bases(self):
        """Two Twins elsewhere in the closure do not stop Mixed's imported base from being read."""
        reasons = closure_envelope("Mixed.sol", "Mixed")
        features = [f for f, _ in reasons]
        self.assertIn("external call", features, reasons)
        self.assertIn("inline assembly", features, reasons)
        self.assertFalse(any("share" in d for _, d in reasons), reasons)

    def test_shared_base_name_is_refused(self):
        """A base whose name another contract of the closure shares is refused, by name."""
        ast, _ = generic.solc_ast(str(SOLC), CLOSURE / "UsesTwin.sol")
        cdef = next(n for n in ast["nodes"] if n.get("name") == "UsesTwin")
        lin, why = generic.linearization(ast, cdef)
        self.assertIsNone(lin)
        self.assertIn("two contracts share the name Twin", why)

    def test_solc_output_is_decoded(self):
        """solc's output is decoded once into typed records: a source without an index and AST, or
        malformed diagnostics, fail the run rather than being read past."""
        with self.assertRaises(generic.Failed):
            generic.SolcOutput.parse({"sources": {"T.sol": {"ast": {}}}}, "T.sol")
        with self.assertRaises(generic.Failed):
            generic.SolcOutput.parse({"errors": [7], "sources": {}}, "T.sol")
        with self.assertRaises(generic.Failed):
            generic.SolcOutput.parse({"sources": {}}, "T.sol")
        out = generic.SolcOutput.parse(
            {"sources": {"T.sol": {"id": 0, "ast": {"nodes": []}}}}, "T.sol"
        )
        self.assertEqual(out.sources, {"T.sol": (0, {"nodes": []})})
        self.assertEqual(out.contracts, {})

    def test_spans_resolve_in_their_own_compile(self):
        """A node's src index names a source of its own compile: through another compile's closure
        the same index is that compile's source, so a span is resolved only with its own."""
        derived, _ = generic.solc_ast(str(SOLC), CLOSURE / "Derived.sol")
        top, _ = generic.solc_ast(str(SOLC), CLOSURE / "Top.sol")
        base_file = next(
            u
            for u in generic.closure_units(derived)
            if u["absolutePath"].endswith("Base2.sol")
        )
        asm = next(
            n for n in generic.walk(base_file) if n.get("nodeType") == "InlineAssembly"
        )
        text = (CLOSURE / "Derived.sol").read_text()
        self.assertEqual(
            generic.line_of(text, asm, derived.closure), "base/Base2.sol line 12"
        )
        self.assertNotEqual(
            generic.line_of(text, asm, top.closure), "base/Base2.sol line 12"
        )

    def test_unreadable_import_has_no_entry_line(self):
        """An imported source whose bytes cannot be read back is placed by its name and byte
        offset, never by a line of the entry file; a node of no source of the compile likewise."""
        path = CLOSURE / "Derived.sol"
        ast, _ = generic.solc_ast(str(SOLC), path)
        base = next(s for s in ast.closure.sources if s.name.endswith("Base2.sol"))
        asm = next(
            n for n in generic.walk(base.ast) if n.get("nodeType") == "InlineAssembly"
        )
        offset = generic.Src.of(asm).offset
        blind = generic.Closure(
            ast.closure.entry,
            tuple(
                dataclasses.replace(s, data=None) if s is base else s
                for s in ast.closure.sources
            ),
        )
        self.assertEqual(
            generic.line_of(path.read_text(), asm, blind),
            f"base/Base2.sol byte {offset}",
        )
        alien = {"src": f"{offset}:1:99"}
        self.assertEqual(
            generic.line_of(path.read_text(), alien, ast.closure),
            f"source 99 byte {offset}",
        )

    def test_crlf_entry_lines(self):
        """An entry with CRLF line endings is placed by the bytes solc read, not by its text with
        the line endings translated (which would shift every offset by one byte a line)."""
        with tempfile.TemporaryDirectory() as t:
            d = pathlib.Path(t)
            src = (
                "// SPDX-License-Identifier: MIT\r\npragma solidity ^0.8.20;\r\n"
                + "\r\n" * 40
                + "contract C {\r\n    function f() external view returns (uint256 r) {\r\n"
                + "assembly { r := gas() }\r\n    }\r\n}\r\n"
            )
            (d / "C.sol").write_bytes(src.encode())
            ast, _ = generic.solc_ast(str(SOLC), d / "C.sol")
            asm = next(
                n for n in generic.walk(ast) if n.get("nodeType") == "InlineAssembly"
            )
            self.assertEqual(
                generic.line_of((d / "C.sol").read_text(), asm, ast.closure), "line 45"
            )

    def test_malformed_contracts_fail(self):
        """A contracts field of solc's output that is not a map of maps fails the run."""
        ok = {"sources": {"T.sol": {"id": 0, "ast": {"nodes": []}}}}
        for contracts in ([], {"T.sol": []}, {"T.sol": {"T": 7}}):
            with self.assertRaises(generic.Failed):
                generic.SolcOutput.parse({**ok, "contracts": contracts}, "T.sol")


if __name__ == "__main__":
    unittest.main()
