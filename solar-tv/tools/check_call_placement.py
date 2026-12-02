"""Check named argument and return placement across two emitted call sites."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, ROOT, TIMEOUT, digest, replay_mir
from check_internal_call_layout import compile_mir
from check_spill_join import checked_module, follow, groups
from check_spill_layout import ARGS, BINDERS, HEADER, Trace, image_source
from validator import (
    call_budget,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)

MODULE = "SolarTV.EVMIR.Transforms.CallPlacement"
SOURCE = ROOT / "solar-tv/examples/mir/return-buffers/multiple-sites.mir"
SAMPLES = (11, 22, 33, 44)


def call_sites(decoded):
    sites = []
    pcs = list(decoded)
    for push_ret, push_callee, jump in zip(pcs, pcs[1:], pcs[2:]):
        ret_op, resume = decoded[push_ret]
        callee_op, callee = decoded[push_callee]
        if (
            ret_op.startswith("push")
            and callee_op.startswith("push")
            and decoded[jump][0] == "jump"
            and decoded.get(resume) == ("jumpdest", None)
            and decoded.get(callee) == ("jumpdest", None)
        ):
            sites.append((push_ret, jump, callee, resume))
    assert len(sites) == 2 and sites[0][2] == sites[1][2]
    return sites


def lean_list(items):
    return "[" + ", ".join(map(str, items)) + "]"


def symbolic_window(directory, name, trace, seed, wanted, resume=None):
    groups(directory, "PlacementImage", name, trace)
    pcs = [pc for pc, _, _, _ in trace.steps]
    budget = trace.gas
    start = f"{{{name}.frame{pcs[0]} {ARGS} with gas := {budget}}}"
    finish = trace.steps[-1][2]
    atoms = [f".input {i}" for i in seed]
    if resume is not None:
        atoms.insert(0, f".literal {resume}")
    initial = f"PlacementFacts.seed {lean_list(atoms)}"
    steps = []
    for pc, fee, after_step, _ in trace.steps:
        steps.append(f"""  refine StackFrame.Path.step (cfg := cfg) (code := code)
    (before := {{{name}.frame{pc} {ARGS} with gas := {budget}}})
    (middle := {{({after_step} : Frame) with gas := {budget - fee}}})
    (world := journal) (world' := journal) rfl ?_ ?_
  · have debit := {name}.step{pc} {ARGS} {budget}
    rw [ite_eq_right (show ¬ {budget} < {fee} by decide)] at debit
    exact debit""")
        budget -= fee
    projection = (
        f"reached.arguments {lean_list(f'.input {i}' for i in wanted)}"
        if resume is None
        else f"reached.results .buffer {lean_list(f'.input {i}' for i in wanted)}"
    )
    sound = (
        "PlacementFacts.arguments_sound"
        if resume is None
        else "PlacementFacts.results_sound"
    )
    expected_words = lean_list(f"(args {i})" for i in wanted)
    scalars = lean_list(f"MIR.State.Value.scalar ⟨256,args {i}⟩" for i in wanted)
    if resume is None:
        mir_binding = f"""
theorem typed {BINDERS} : ∃ locations, checked = some locations ∧
    (readLocations {finish} locations).elim (.error "missing argument") Except.ok =
      ({scalars} : List MIR.State.Value).mapM MIR.State.Value.word := by
  obtain ⟨locations, selected, words⟩ := placed {ARGS}
  exact ⟨locations,selected,by rw [words] <;> rfl⟩
"""
    else:
        mir_binding = f"""
theorem typed {BINDERS} : ∃ locations, checked = some locations ∧
    logicalResultWords orderedReturns {scalars} =
      (readLocations {finish} locations).elim (.error "missing return") Except.ok := by
  obtain ⟨locations, selected, words⟩ := placed {ARGS}
  exact ⟨locations,selected,by rw [words] <;> rfl⟩
"""
    negative = ""
    if resume is not None:
        negative = f"""
theorem rejectsWrongOrder :
    (derivePlacement cfg code {lean_list(pcs)} initial).bind
      (fun facts => facts.results .buffer {lean_list(f".input {i}" for i in reversed(wanted))}) = none := by
  decide +kernel
#print axioms rejectsWrongOrder
"""
    source = f"""import {MODULE}
import {name}
import BoundPlacementMIR
{HEADER}
open EVM.InternalCallLayout {name}
namespace {name}Checked

def initial : PlacementFacts := {initial}
def checked : Option (List WordLocation) := do
  let reached ← derivePlacement cfg code {lean_list(pcs)} initial
  {projection}

theorem path {BINDERS} : StackFrame.Path cfg code {lean_list(pcs)}
    {start} {finish} := by
{chr(10).join(steps)}
  exact .nil _

theorem placed {BINDERS} : ∃ locations, checked = some locations ∧
    readLocations {finish} locations = some {expected_words} := by
  have scan : (derivePlacement cfg code {lean_list(pcs)} initial).isSome = true := by decide +kernel
  cases derived : derivePlacement cfg code {lean_list(pcs)} initial with
  | none => simp [derived] at scan
  | some reached =>
    have good : checked.isSome = true := by decide +kernel
    cases projected : checked with
    | none => simp [projected] at good
    | some locations =>
      refine ⟨locations,rfl,?_⟩
      have live : initial.matches args {start} := PlacementFacts.seed_matches _ _ _ [] rfl
      have reachedFacts := (derivePlacement_sound (path {ARGS}) args live derived).1
      have read := {sound} reachedFacts (by simpa [checked, derived] using projected)
      exact read

{mir_binding}
#print axioms typed
{negative}
end {name}Checked
"""
    return checked_module(
        directory, f"{name}Checked", source, 1 if resume is None else 2
    )


def check_overlapping_store(
    directory, trace, operands, resume, catalog, fixture, replay
):
    # Move one emitted store by one byte so it overlaps its original slot.
    pcs = [pc for pc, _, _, _ in trace.steps]
    store = next(i for i, pc in enumerate(pcs) if trace.image[pc] == 0x52)
    push = pcs[store - 1]
    assert 0x60 <= trace.image[push] <= 0x7F
    last = push + trace.image[push] - 0x5F
    assert last + 1 == pcs[store] and trace.image[last] % 32 == 0
    changed = (
        trace.image[:last] + bytes([trace.image[last] + 1]) + trace.image[last + 1 :]
    )
    atoms = lean_list([f".literal {resume}", *(f".input {i}" for i in operands)])
    source = f"""import {MODULE}
{image_source(changed, catalog)}
open EVM.InternalCallLayout

theorem overlappingStoreLosesPlacement :
    (derivePlacement cfg code {lean_list(pcs)} (PlacementFacts.seed {atoms})).bind
      (fun facts => facts.results .buffer {lean_list(f".input {i}" for i in operands)}) = none := by
  decide +kernel
#print axioms overlappingStoreLosesPlacement
"""
    axioms = checked_module(directory, "OverlappingCallSpill", source, 1)
    observed = heap_entry.observe(changed, fixture, FORK, replay, TIMEOUT)
    return {
        "runtime_sha256": digest(changed),
        "push_pc": push,
        "rust": observed,
        "axioms": axioms,
    }


def check_site(directory, index, site, image, opcodes, fixture, operands, replay):
    start, jump, callee, resume = site
    cut = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT, pc=start)
    assert cut["memory"] == []
    seed = [SAMPLES.index(int(word)) for word in cut["stack"]]
    transfer = Trace(
        image,
        opcodes,
        start,
        [f"(args {i})" for i in seed],
        guard=("", ""),
        static_jumps=frozenset([jump]),
    )
    follow(transfer, callee)
    assert transfer.stack == [str(resume), *(f"(args {i})" for i in operands)]
    incoming = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT, pc=callee)
    assert list(map(int, incoming["stack"])) == [
        resume,
        *(SAMPLES[i] for i in operands),
    ]
    entry = symbolic_window(directory, f"CallSite{index}", transfer, seed, operands)
    returning = Trace(
        image,
        opcodes,
        callee,
        transfer.stack.copy(),
        guard=("", ""),
        static_jumps=frozenset(pc for pc, byte in enumerate(image) if byte == 0x56),
    )
    # The helper returns to the literal carried from this call's PUSH.
    follow(returning, resume)
    resumed = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT, pc=resume)
    assert list(map(int, resumed["stack"])) == [SAMPLES[i] for i in operands]
    # This compiler publishes the buffer from the caller's continuation.
    while not returning.stores or returning.stores[-1].address != 32:
        returning.step()
    published = heap_entry.observe(
        image, fixture, FORK, replay, TIMEOUT, pc=returning.pc
    )
    assert list(map(int, published["stack"])) == [SAMPLES[operands[0]]]
    for store, operand in zip(returning.stores[:-1], operands[1:], strict=True):
        word = bytes(published["memory"][store.address : store.address + 32])
        assert int.from_bytes(word, "big") == SAMPLES[operand]
    result = symbolic_window(
        directory, f"ReturnSite{index}", returning, operands, operands, resume
    )
    return returning, {
        "start": start,
        "callee": callee,
        "resume": resume,
        "published": returning.pc,
        "operand_order": operands,
        "return_stores": [store.address for store in returning.stores],
        "axioms": entry + result,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument("--" + flag, required=True, type=Path)
    args = parser.parse_args()
    directory = args.output.resolve()
    directory.mkdir(parents=True)
    solar, replay = str(args.solar.resolve()), str(args.replay.resolve())
    compiler, artifact = compile_mir(solar, directory, SOURCE)
    image = bytes.fromhex(artifact["bin-runtime"])
    text = SOURCE.read_text()
    catalog = native.catalog(replay, TIMEOUT)
    model = type_prune.export(text, replay, TIMEOUT)
    operations = {row["name"]: row for row in catalog["evmir"]}
    functions = ",".join(
        mir_state.function_body(body, operations) for body in model["functions"]
    )
    (owner,) = (
        body["id"] for body in model["functions"] if body["return_buffer"] == "ordered"
    )
    checked_module(
        directory,
        "BoundPlacementMIR",
        f"""import {MODULE}
open SolarTV
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
{source_mir.binding(text, model)}
def orderedReturns : List MIR.State.ValueType :=
  ((MIR.State.function functions {owner}).toOption.map (·.returns)).getD []
theorem orderedShape : orderedReturns = [.word 256,.word 256,.word 256,.word 256] := rfl
""",
    )
    decoded = call_budget.decode_runtime(image, operations)
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    sites = call_sites(decoded)
    checked_module(directory, "PlacementImage", image_source(image, catalog))
    (exit_pc,) = (pc for pc, (op, _) in decoded.items() if op == "return")
    reports = []
    mutation = None
    for flag in (0, 1):
        words = SAMPLES if flag else SAMPLES[::-1]
        values = [flag, *SAMPLES]
        calldata = b"".join(word.to_bytes(32, "big") for word in values)
        path = directory / f"case-{flag}.json"
        path.write_text(json.dumps({"version": 1, "calldata": "0x" + calldata.hex()}))
        evm = world.read(path, solar, "exact")
        observed = heap_entry.observe(image, evm, FORK, replay, TIMEOUT)
        expected = b"".join(word.to_bytes(32, "big") for word in words)
        assert observed[:2] == ["success", list(expected)]
        reached = heap_entry.observe(image, evm, FORK, replay, TIMEOUT, pc=exit_pc)
        (target,) = (site for site in sites if site[0] in reached["pcs"])
        operands = [SAMPLES.index(word) for word in words]
        returning, placed = check_site(
            directory,
            flag,
            target,
            image,
            opcodes,
            evm,
            operands,
            replay,
        )
        if flag == 0:
            mutation = check_overlapping_store(
                directory, returning, operands, placed["resume"], catalog, evm, replay
            )
            assert mutation["rust"][:2] != observed[:2]
        pointer = placed["return_stores"][-1]
        assert pointer == 32
        base = min(placed["return_stores"][:-1]) - 32
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + calldata.hex(),
                    "mir_layout": {"functions": {"ordered": {"return_buffer": base}}},
                }
            )
        )
        mir = replay_mir(text, world.read(path, solar, None, kind="mir"), replay)
        assert [mir["outcome"], mir["data"]] == observed[:2]
        reports.append(
            {
                **placed,
                "lean_arity": len(words),
                "rust_mir": mir,
                "rust_bytecode": observed,
            }
        )
    assert len({report["start"] for report in reports}) == 2
    (directory / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": digest(Path(solar).read_bytes()),
                "replay_sha256": digest(Path(replay).read_bytes()),
                "mir_sha256": digest(text.encode()),
                "runtime_sha256": digest(image),
                "capture_neutral": True,
                "import_correspondence": source_mir.evidence(),
                "cases": reports,
                "overlapping_store": mutation,
            },
            indent=2,
        )
        + "\n"
    )
    print("Checked two emitted call sites and four-word returns", flush=True)


if __name__ == "__main__":
    main()
