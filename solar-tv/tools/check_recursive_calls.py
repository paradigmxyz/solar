"""Check a decreasing internal call and its resumed MIR and bytecode frames."""

import argparse
import json
from dataclasses import asdict, dataclass
from pathlib import Path

from check_abi_bytecode import TIMEOUT, digest, replay_mir
from check_internal_call_layout import compile_mir
from check_recursive_shape import infer_unit_rank, rank_source, recursive_sites, unique
from check_spill_join import checked_module, follow
from check_spill_layout import (
    ARGS,
    BINDERS,
    FORK,
    HEADER,
    Trace,
    group_source,
    image_source,
)
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.call_budget import decode_runtime
from validator.check import build_model

MODULE = "SolarTV.MIR.Transforms.InternalCallComposition"
SOURCE = (
    Path(__file__).resolve().parents[1]
    / "examples/mir/return-buffers/changing-recursion.mir"
)


@dataclass(frozen=True)
class Transfer:
    key: int
    width: int
    jump: int
    target: int
    continuation: int


@dataclass(frozen=True)
class Layout:
    root: Transfer
    recursive: Transfer
    branch: int
    halt: int


def discover_layout(image, catalog):
    decoded = decode_runtime(image, {row["name"]: row for row in catalog["evmir"]})
    points = list(decoded)
    transfers = []
    for key, target, jump in zip(points, points[1:], points[2:]):
        continuation = decoded[key][1]
        callee = decoded[target][1]
        if (
            decoded[jump][0] == "jump"
            and decoded.get(continuation, (None,))[0] == "jumpdest"
            and decoded.get(callee, (None,))[0] == "jumpdest"
        ):
            transfers.append(
                Transfer(key, target - key - 1, jump, callee, continuation)
            )
    root = unique(
        (site for site in transfers if site.jump < site.target),
        "cannot derive the root transfer into the recursive helper",
    )
    nested = unique(
        (
            site
            for site in transfers
            if site.target == root.target and site.key > site.target
        ),
        "cannot derive the emitted recursive transfer",
    )
    branch = unique(
        (
            pc
            for pc, (name, _) in decoded.items()
            if name == "jumpi" and root.target < pc < root.continuation
        ),
        "cannot derive the recursive entry guard",
    )
    halt = unique(
        (
            pc
            for pc, (name, _) in decoded.items()
            if name == "return" and root.continuation < pc < nested.key
        ),
        "cannot derive the ABI return",
    )
    return Layout(root, nested, branch, halt)


def recurrence(model):
    outer, recursive = recursive_sites(model)
    helper = unique(
        (body for body in model["functions"] if body["id"] == recursive.function),
        "missing recursive function body",
    )
    rank = infer_unit_rank(helper, recursive)
    entry_proof.require(
        rank.argument == 0 and len(helper["params"]) == 1,
        "expected one decreasing word argument",
    )
    base = helper["blocks"][rank.base]["terminator"]
    entry_proof.require(
        base["kind"] == "return"
        and len(base["args"]) == 1
        and base["args"][0]["kind"] == "constant",
        "expected a literal base return",
    )
    return outer, recursive, rank, int(base["args"][0]["value"])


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


def checked_paths(directory, image, catalog, layout):
    checked_module(directory, "RecursionImage", image_source(image, catalog))
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    paths = {}
    helper = layout.root.target
    for name, start, end, stack, take, jumps in (
        ("RootEnter", 0, helper, [], None, [layout.root.jump]),
        ("Base", helper, "ret.toNat", ["ret", "0"], False, []),
        ("Descend", helper, helper, ["ret", "(args 0)"], True, [layout.recursive.jump]),
        (
            "Resume",
            layout.recursive.continuation,
            "ret.toNat",
            ["(args 1)", "ret", "(args 0)"],
            None,
            [],
        ),
        ("RootFinish", layout.root.continuation, layout.halt, ["(args 0)"], None, []),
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
            else {layout.branch: (take, "exact positive" if take else "rfl")}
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
        initial = trace.frame()
        if start == end:
            trace.step()
        follow(trace, end)
        source = group_source("RecursionImage", 0, trace.steps, trace)
        imports, _, body = source.partition("\n" + HEADER)
        checked_module(
            directory,
            name,
            f"""{imports}
{HEADER}
namespace {name}
{body}
theorem initialFrame {trace.binders} : frame{start} {ARGS} = {initial} := rfl
end {name}
""",
        )
        paths[name] = trace
    return paths


def checked_composition(directory, text, catalog, model, layout, recursive, rank, base):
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
abbrev helperPC : Nat := {layout.root.target}
abbrev haltPC : Nat := {layout.halt}
abbrev outerPC : Nat := {layout.root.continuation}
abbrev outerAddress : Word := {layout.root.continuation}
abbrev recursiveAddress : Word := {layout.recursive.continuation}
abbrev baseWord : Word := {base}
"""
    source = (
        header
        + rank_source(recursive, rank, "functions")
        + SOURCE.with_suffix(".lean").read_text()
    )
    return checked_module(directory, "CheckedRecursion", source, 6, timeout=180)


def replay_cases(directory, solar, replay, text, image, paths, layout, base):
    rows = []
    case_file = directory / "world.json"
    pcs = {name: [step[0] for step in trace.steps] for name, trace in paths.items()}
    for depth in (0, 1, 4, 12, 64, 126):
        calldata = "0x" + depth.to_bytes(32, "big").hex()
        case_file.write_text(json.dumps({"version": 1, "calldata": calldata}))
        fixture = world.read(case_file, solar, "exact")
        mir = replay_mir(text, world.read(case_file, solar, None, kind="mir"), replay)
        expected = list(
            ((base + depth * (depth + 1) // 2) % (2**256)).to_bytes(32, "big")
        )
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
                image,
                {**fixture, "gas": gas},
                FORK,
                replay,
                TIMEOUT,
                pc=layout.root.continuation,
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


def changed_continuation(directory, solar, replay, image, layout, base):
    site = layout.recursive
    outer = layout.root.continuation
    start = site.key + 1
    changed = (
        image[:start] + outer.to_bytes(site.width, "big") + image[start + site.width :]
    )
    source = f"""import SolarTV.EVMIR.Transforms.CallDiscovery
open SolarTV EvmRules Execution EVM.State EVM.InternalCallLayout.CallDiscovery
{entry_proof.image_definitions(changed)}
theorem rejectsExpectedContinuation : callAt code {site.key} ≠ some ⟨{site.key},{site.target},{site.continuation}⟩ :=
  by decide +kernel
theorem reachesDifferentContinuation : callAt code {site.key} = some ⟨{site.key},{site.target},{outer}⟩ :=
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
    assert int.from_bytes(bytes(observed[1]), "big") == base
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
    parser.add_argument("--source", type=Path, default=SOURCE)
    args = parser.parse_args()
    solar, replay, directory = (
        path.resolve() for path in (args.solar, args.replay, args.output)
    )
    directory.mkdir(parents=True)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    compiler, artifact = compile_mir(str(solar), directory, args.source.resolve())
    image = bytes.fromhex(artifact["bin-runtime"])
    catalog = native.catalog(str(replay), TIMEOUT)
    text = args.source.read_text()
    model = type_prune.export(text, str(replay), TIMEOUT)
    layout = discover_layout(image, catalog)
    outer, recursive, rank, base = recurrence(model)
    paths = checked_paths(directory, image, catalog, layout)
    axioms = checked_composition(
        directory, text, catalog, model, layout, recursive, rank, base
    )
    cases = replay_cases(
        directory, str(solar), str(replay), text, image, paths, layout, base
    )
    mutation = changed_continuation(
        directory, str(solar), str(replay), image, layout, base
    )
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
        "layout": asdict(layout),
        "mir_calls": {"outer": asdict(outer), "recursive": asdict(recursive)},
        "rank": asdict(rank),
        "replays": cases,
        "changed_continuation": mutation,
    }
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
