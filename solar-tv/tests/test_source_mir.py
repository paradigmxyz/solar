"""The source binding checks the exact typed table passed to execution."""

import copy
import tempfile
import unittest
from pathlib import Path

from test_cli import ROOT, SOLAR
from validator import entry_proof, mir_state, native, source_mir, type_prune
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.MIR.State.Interpreter"
SOURCE = """@module Binding
@phase lowered
fn @entry() [entry] {
  bb0:
    v0 = calldataload 0
    v1 = icall @save, v0
    v2 = ne v1, 0
    jumpi v2, bb1, bb2
  bb1:
    mstore 0, v1
    returndata 0, 32
  bb2:
    revert 0, 0
}
fn @save(arg0: i256) -> i256 {
  bb0:
    v0 = sload arg0
    v1 = sub v0, 1
    sstore arg0, v1
    ret v1
}
"""


class SourceMirTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.replay = str(Path(SOLAR).with_name("solar-tv-replay"))
        cls.catalog = {
            row["name"]: row for row in native.catalog(cls.replay, 60)["evmir"]
        }
        entry_proof.success(build_model(120, MODULE), MODULE)

    def kernel(self, source, model, changes=()):
        def functions(name, bodies, catalog):
            rows = ",\n".join(mir_state.function_body(row, catalog) for row in bodies)
            return f"def {name} : MIR.State.Functions := [{rows}]\n"

        text = f"import {MODULE}\nopen SolarTV\n"
        text += functions("functions", model["functions"], self.catalog)
        dispatch = model["dispatch_entry"]
        entry = "entry" if dispatch is not None else None
        if entry:
            text += f"def entry : Nat := {dispatch}\n"
        text += source_mir.binding(source, model, entry=entry)
        for index, (rows, catalog) in enumerate(changes):
            name = f"altered{index}"
            text += functions(name, rows, catalog)
            text += f"""example : True := by
  fail_if_success have checked : {name} = sourceFunctions := rfl
  trivial
"""
        if entry:
            text += f"""example : True := by
  fail_if_success have checked : entry = {dispatch + 1} := rfl
  trivial
"""
        with tempfile.TemporaryDirectory() as tmp:
            result = entry_proof.lean(Path(tmp), "Binding", text, 120)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_lowered_return_abi_binds_ordered_components(self):
        source = (
            ROOT / "examples/mir/return-buffers/dispatch-recursive.mir"
        ).read_text()
        model = type_prune.export(source, self.replay, 60)
        altered = copy.deepcopy(model["functions"])
        altered[2]["blocks"][0]["terminator"]["args"].reverse()
        self.kernel(source, model, [(altered, self.catalog)])

    def test_changed_execution_tables_are_rejected(self):
        model = type_prune.export(SOURCE, self.replay, 60)

        def modified(change):
            rows = copy.deepcopy(model["functions"])
            change(rows)
            return rows, self.catalog

        def change_order(rows):
            rows[1]["blocks"][0]["instructions"][2]["operation"]["args"].reverse()

        def change_branch(rows):
            rows[0]["blocks"][0]["terminator"]["then"] = 2

        def change_callee(rows):
            rows[0]["blocks"][0]["instructions"][1]["operation"]["function"] = 0

        def change_width(rows):
            rows[1]["params"][0]["bits"] = 160

        def change_id(rows):
            rows[1]["id"] = 3

        bad_schema = {
            **self.catalog,
            "sload": {**self.catalog["sload"], "opcode": 0x55},
        }
        self.kernel(
            SOURCE,
            model,
            [
                *(
                    modified(change)
                    for change in (
                        change_order,
                        change_branch,
                        change_callee,
                        change_width,
                        change_id,
                    )
                ),
                (model["functions"], bad_schema),
            ],
        )

    def test_slice_and_nested_aggregate_tables(self):
        for name in ("slices", "aggregate-returns"):
            with self.subTest(name=name):
                text = (ROOT / "examples" / "mir" / name / "before.mir").read_text()
                self.kernel(text, type_prune.export(text, self.replay, 60))

    def test_address_type_comes_from_instruction_annotation(self):
        for phase, annotation, result in (
            ("semantic", "", "i160"),
            ("lowered", ": i256", "i256"),
        ):
            with self.subTest(result=result):
                text = f"""@module Binding
@phase {phase}
fn @who() -> {result} {{
  bb0:
    v0{annotation} = caller
    ret v0
}}
"""
                self.kernel(text, type_prune.export(text, self.replay, 60))

    def test_malformed_source_and_duplicate_renaming_fail_closed(self):
        model = type_prune.export(SOURCE, self.replay, 60)
        for text in (
            SOURCE.replace("jumpi v2, bb1", "jumpi v2, bb9"),
            SOURCE.replace(
                "sstore arg0, v1", "sstore arg0, v1 !metadata(deferred_alloc)"
            ),
            SOURCE.replace("sstore arg0, v1", "sstore arg0, i256 junk 7"),
        ):
            with self.subTest(text=text), self.assertRaises(Unsupported):
                source_mir.binding(text, model)
        rows = model["functions"][1]["blocks"][0]["instructions"]
        rows[1]["result"] = rows[0]["result"]
        with self.assertRaisesRegex(Unsupported, "injective"):
            source_mir.binding(SOURCE, model)
