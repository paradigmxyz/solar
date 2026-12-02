"""Check a decreasing internal call and its resumed MIR and bytecode frames."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import TIMEOUT, digest, replay_mir
from check_internal_call_layout import compile_mir
from check_spill_join import checked_module, follow
from check_spill_layout import BINDERS, FORK, HEADER, Trace, group_source, image_source
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model

MODULE = "SolarTV.MIR.Transforms.InternalCallComposition"
SOURCE = (
    Path(__file__).resolve().parents[1]
    / "examples/mir/return-buffers/changing-recursion.mir"
)
HELPER, BRANCH, OUTER, INNER, HALT = 7, 11, 18, 35, 24


class ActivationTrace(Trace):
    """Leave the older activations as a symbolic stack suffix."""

    @property
    def binders(self):
        return BINDERS.replace("(ret tag : Word)", "(ret : Word) (tag : List Word)")

    def frame(self):
        return (
            f"⟨env, image, {self.pc}, [{', '.join(self.stack)}] ++ tag, "
            f"{self.memory}, [], 0⟩"
        )

    def step_proof(self, pc, simp):
        return (
            f"simp [List.length_append, List.set, frame{pc}, {simp}]"
            " <;> first | rfl | (intro exceeds; omega)"
        )


def checked_paths(directory, image, catalog):
    checked_module(directory, "RecursionImage", image_source(image, catalog))
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    paths = {}
    for name, start, end, stack, take, jumps in (
        ("RootEnter", 0, HELPER, [], None, [6]),
        ("Base", HELPER, "ret.toNat", ["ret", "0"], False, []),
        ("Descend", HELPER, HELPER, ["ret", "(args 0)"], True, [34]),
        ("Resume", INNER, "ret.toNat", ["(args 1)", "ret", "(args 0)"], None, []),
        ("RootFinish", OUTER, HALT, ["(args 0)"], None, []),
    ):
        guard = ([], [])
        cls = Trace
        if name not in ("RootEnter", "RootFinish"):
            cls = ActivationTrace
            guard[0].append("(capacity : tag.length ≤ 1019)")
            guard[1].append("capacity")
        if end == "ret.toNat":
            guard[0].append("(valid : ret.toNat ∈ code.jumps 0)")
            guard[1].append("valid")
        if take:
            guard[0].append("(positive : args 0 ≠ 0)")
            guard[1].append("positive")
        branches = (
            {}
            if take is None
            else {BRANCH: (take, "exact positive" if take else "rfl")}
        )
        trace = cls(
            image,
            opcodes,
            start,
            stack,
            guard=tuple(map(" ".join, guard)),
            branches=branches,
            static_jumps=frozenset(jumps),
        )
        if start == end:
            trace.step()
        follow(trace, end)
        source = group_source("RecursionImage", 0, trace.steps, trace)
        imports, _, body = source.partition("\n" + HEADER)
        checked_module(
            directory,
            name,
            f"{imports}\n{HEADER}\nnamespace {name}\n{body}\nend {name}\n",
        )
        paths[name] = trace
    return paths


def checked_composition(directory, text, catalog, replay):
    model = type_prune.export(text, replay, TIMEOUT)
    operations = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, operations) for body in model["functions"]
    )
    header = f"""import {MODULE}
import SolarTV.EVMIR.State.BackendEntry
import RootEnter
import Base
import Descend
import Resume
import RootFinish
{HEADER}
set_option maxHeartbeats 10000000
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
{source_mir.binding(text, model)}
"""
    source = header + SOURCE.with_suffix(".lean").read_text()
    return checked_module(directory, "CheckedRecursion", source, 3, timeout=180)


def replay_cases(directory, solar, replay, text, image, paths):
    rows = []
    case_file = directory / "world.json"
    pcs = {name: [step[0] for step in trace.steps] for name, trace in paths.items()}
    for depth in (0, 1, 4, 12, 64, 126):
        calldata = "0x" + depth.to_bytes(32, "big").hex()
        case_file.write_text(json.dumps({"version": 1, "calldata": calldata}))
        fixture = world.read(case_file, solar, "exact")
        mir = replay_mir(text, world.read(case_file, solar, None, kind="mir"), replay)
        expected = list((7 + depth * (depth + 1) // 2).to_bytes(32, "big"))
        assert (mir["outcome"], mir["data"]) == ("success", expected)
        gas = 69 + 62 * depth
        funded = heap_entry.observe(
            image, {**fixture, "gas": gas}, FORK, replay, TIMEOUT
        )
        extra = heap_entry.observe(
            image, {**fixture, "gas": gas + 17}, FORK, replay, TIMEOUT
        )
        short = heap_entry.observe(
            image, {**fixture, "gas": gas - 1}, FORK, replay, TIMEOUT
        )
        assert funded[:3] == ["success", expected, 0]
        assert extra[:3] == ["success", expected, 17]
        assert short[:3] == ["out-of-gas", [], 0]
        route = (
            pcs["RootEnter"]
            + pcs["Descend"] * depth
            + pcs["Base"]
            + pcs["Resume"] * depth
        )
        # The pinned probe records at most 2,048 PCs. Terminal replay has no such cap.
        trace_checked = len(route) < 2048
        if trace_checked:
            reached = heap_entry.observe(
                image, {**fixture, "gas": gas}, FORK, replay, TIMEOUT, pc=OUTER
            )
            assert reached["pcs"] == route
            assert list(map(int, reached["stack"])) == [
                int.from_bytes(bytes(expected), "big")
            ]
        rows.append(
            {
                "depth": depth,
                "required_gas": gas,
                "trace_checked": trace_checked,
                "mir": mir,
                "exact": funded,
                "extra": extra,
                "short": short,
            }
        )
        print(f"depth {depth}: MIR and bytecode agree at {gas} gas", flush=True)
    return rows


def changed_continuation(directory, solar, replay, image):
    push = 30
    assert image[push : push + 2] == bytes([0x60, INNER])
    changed = image[: push + 1] + bytes([OUTER]) + image[push + 2 :]
    source = f"""import SolarTV.EVMIR.Transforms.CallDiscovery
open SolarTV EvmRules Execution EVM.State EVM.InternalCallLayout.CallDiscovery
{entry_proof.image_definitions(changed)}
theorem rejectsExpectedContinuation : callAt code {push} ≠ some ⟨{push},{HELPER},{INNER}⟩ :=
  by decide +kernel
theorem reachesDifferentContinuation : callAt code {push} = some ⟨{push},{HELPER},{OUTER}⟩ :=
  by decide +kernel
#print axioms rejectsExpectedContinuation
#print axioms reachesDifferentContinuation
"""
    axioms = checked_module(directory, "ChangedContinuation", source, 2)
    case_file = directory / "changed-world.json"
    case_file.write_text(
        json.dumps({"version": 1, "calldata": "0x" + (2).to_bytes(32, "big").hex()})
    )
    fixture = world.read(case_file, solar, "exact")
    original = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT)
    observed = heap_entry.observe(changed, fixture, FORK, replay, TIMEOUT)
    assert original[0] == observed[0] == "success" and original[1] != observed[1]
    assert int.from_bytes(bytes(observed[1]), "big") == 7
    return {
        "runtime_sha256": digest(changed),
        "axioms": axioms,
        "original": original,
        "changed": observed,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("solar", "replay", "output"):
        parser.add_argument(f"--{name}", required=True, type=Path)
    args = parser.parse_args()
    solar, replay, directory = (
        path.resolve() for path in (args.solar, args.replay, args.output)
    )
    directory.mkdir(parents=True)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    compiler, artifact = compile_mir(str(solar), directory, SOURCE)
    image = bytes.fromhex(artifact["bin-runtime"])
    catalog = native.catalog(str(replay), TIMEOUT)
    text = SOURCE.read_text()
    paths = checked_paths(directory, image, catalog)
    axioms = checked_composition(directory, text, catalog, str(replay))
    cases = replay_cases(directory, str(solar), str(replay), text, image, paths)
    mutation = changed_continuation(directory, str(solar), str(replay), image)
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(replay.read_bytes()),
        "runtime_sha256": digest(image),
        "mir_sha256": digest(text.encode()),
        "proof_sha256": digest((directory / "CheckedRecursion.lean").read_bytes()),
        "capture_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "axioms": axioms,
        "replays": cases,
        "changed_continuation": mutation,
    }
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
