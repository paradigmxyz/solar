"""Check independent MIR/EVM IR tables and their finalized runtime layout."""

import argparse
import json
import re
from pathlib import Path

from check_abi_bytecode import ROOT, TIMEOUT, digest
from check_amsterdam_messages import replay as replay_frame
from check_amsterdam_stateful import RESERVOIR, Scenario, frame_world, slots
from check_amsterdam_stateful import ROOT as ROOT_ACCOUNT
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import (
    artifact_layout,
    correspondence,
    entry_proof,
    mir_state,
    native,
    source_evm,
    source_identity,
    source_mir,
    type_prune,
)
from validator.call_budget import decode_runtime
from validator.check import build_model, run

STATEFUL = ROOT / "solar-tv/examples/solidity/corpus/AmsterdamStateful.sol"
GRAPH = "SolarTV.EVMIR.SourceGraph"
IMPORTS = f"import {artifact_layout.MODULE}\nimport {GRAPH}\n"
SCOPE = """
open SolarTV EvmRules Execution
open EVM.ArtifactLayout
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 4000000
"""


def finalized_capture(directory, solar, file, name, artifact, fork, optimization):
    result = run(
        [
            solar,
            file,
            "-j1",
            f"-O{optimization}",
            f"--evm-version={fork}",
            "--emit=abi,bin,bin-runtime",
            "-Zdump=evm-ir-runtime",
        ],
        ROOT,
        TIMEOUT,
    )
    output = entry_proof.success(result, "compiler EVM IR and runtime dump")
    lines = output.splitlines(keepends=True)
    (encoded,) = [line for line in lines if line.startswith('{"contracts":')]
    same = json.loads(encoded)["contracts"]
    (captured,) = [row for key, row in same.items() if key.rsplit(":", 1)[-1] == name]
    entry_proof.require(artifact == captured, "EVM IR dump changed compiler output")
    dump = "".join(line for line in lines if line != encoded)
    sections = re.split(r"(?m)^; === (.*) \(runtime\) ===\n", dump)
    (text,) = [
        body
        for key, body in zip(sections[1::2], sections[2::2], strict=True)
        if key.rsplit(":", 1)[-1] == name
    ]
    (directory / "finalized.evmir").write_text(text)
    return text


def graph_source(text, catalog, fork, replay):
    decoded = source_evm.source_graph(text, "bb0")
    model = correspondence.export(text, "bb0", fork, replay, TIMEOUT)
    imported = source_identity.render(model, catalog, fork, "bb0", interactions=True)
    return f"""
def finalizedSource : EVM.SourceGraph.Program := {decoded}
def finalizedExport : EVM.SourceGraph.Program := {imported}
theorem evm_import_bound : finalizedExport = finalizedSource := rfl
#print axioms evm_import_bound
"""


def changed_byte(image, pc, before, after):
    entry_proof.require(image[pc] == before, "unexpected bytecode control opcode")
    return image[:pc] + bytes([after]) + image[pc + 1 :]


def layout_source(text, changed, image_name, catalog, fork):
    parts = artifact_layout.render(text, catalog, fork)
    mutated = artifact_layout.render(
        artifact_layout.moved_reference(text), catalog, fork
    )
    return f"""
def finalizedParts : List Part := {parts}
def changedPlacement : List Part := {mutated}
def changedRuntime : List Byte := {list(changed)}

theorem layout_bound : (assemble finalizedParts).map Prod.fst = some {image_name} := by decide +kernel
theorem rejects_placement : (assemble changedPlacement).map Prod.fst ≠ some {image_name} := by decide +kernel
theorem rejects_bytecode : (assemble finalizedParts).map Prod.fst ≠ some changedRuntime := by decide +kernel

#print axioms layout_bound
#print axioms rejects_placement
#print axioms rejects_bytecode
"""


def mutation_source(mir, model, old, new, projection):
    entry_proof.require(mir.count(old) == 1, "missing or ambiguous MIR mutation site")
    table, _ = source_mir.table(mir.replace(old, new), model)
    return f"""
def changedFunctions : MIR.State.Functions := {table}
def selectedOperands (functions : MIR.State.Functions) :=
  functions.flatMap fun (_, body) => body.blocks.flatMap fun block =>
    block.instructions.filterMap fun inst => {projection}
theorem rejects_mir : functions ≠ changedFunctions := by
  intro same
  exact (by decide +kernel : selectedOperands functions ≠ selectedOperands changedFunctions)
    (congrArg selectedOperands same)
#print axioms rejects_mir
"""


def abi_source(model):
    entry = next(
        body for body in model["functions"] if body["id"] == model["dispatch_entry"]
    )
    switch = entry["blocks"][0]["terminator"]
    entry_proof.require(
        switch["kind"] == "switch", "expected a lowered ABI selector switch"
    )
    logical = [
        (int(key["value"]), entry["blocks"][target]["terminator"]["function"])
        for key, target in switch["cases"]
    ]
    expected = ",".join(f"({selector},{callee})" for selector, callee in logical)
    return f"""
def logicalRoutes : List (Nat × Nat) := [{expected}]
def physicalRoutes : List (Nat × Nat) := (abiCases code.bytes).getD []

theorem mir_routes_bound : mirCases sourceFunctions entry = some logicalRoutes := by decide +kernel
theorem abi_routes_bound : abiCases code.bytes = some physicalRoutes ∧
    physicalRoutes.map Prod.fst = logicalRoutes.map Prod.fst ∧
    physicalRoutes.all (fun route => (code.jumps 0).contains route.2) = true := by decide +kernel

#print axioms mir_routes_bound
#print axioms abi_routes_bound
"""


def stateful_source(mir, model, text, image, changed, catalog, replay):
    definitions = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, definitions) for body in model["functions"]
    )
    return (
        IMPORTS
        + SCOPE
        + f"""
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
def image : List Byte := {list(image)}
"""
        + source_mir.binding(mir, model)
        + """
#print axioms sourceFunctions_bound
#print axioms sourceEntry_bound
"""
        + graph_source(text, definitions, "amsterdam", replay)
        + layout_source(text, changed, "image", definitions, "amsterdam")
        + mutation_source(
            mir,
            model,
            "sstore 0,",
            "sstore 1,",
            "match inst.operation, inst.operands with\n"
            "    | .storage false true, key :: _ => some (match key.atom with\n"
            "        | .constant value => some value.word\n"
            "        | _ => none)\n"
            "    | _, _ => none",
        )
    )


def stateful_replay(args, image, changed):
    child_folder = args.output / "Child"
    child_folder.mkdir()
    child, _ = compile_fixture(
        args.solar,
        child_folder,
        STATEFUL,
        fork="amsterdam",
        contract_name="AmsterdamStatefulChild",
    )
    scenario = Scenario(0, 1, 0, 0, 0)
    state = frame_world(
        args.output,
        args,
        (image, bytes.fromhex(child["bin-runtime"])),
        scenario,
        400_000,
    )
    original = replay_frame(args.replay, image, state, RESERVOIR)
    control = replay_frame(args.replay, changed, state, RESERVOIR)
    entry_proof.require(
        original[:2] == ["success", scenario.returned(11, 1)]
        and slots(original, ROOT_ACCOUNT) == {0: 11}
        and control[:2] == ["success", scenario.returned(10, 1)]
        and slots(control, ROOT_ACCOUNT) == {0: 10},
        "Amsterdam replay did not reproduce the changed persistent write",
    )
    return {"original": original, "changed_runtime": control}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("solar", "replay", "output"):
        parser.add_argument(
            f"--{arg}", type=lambda path: Path(path).resolve(), required=True
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    name, fork = "AmsterdamStateful", "amsterdam"
    artifact, compiler = compile_fixture(
        args.solar, args.output, STATEFUL, fork=fork, contract_name=name
    )
    text = finalized_capture(
        args.output, args.solar, STATEFUL, name, artifact, fork, "none"
    )
    mir = captured_mir(args.output, name)
    image = bytes.fromhex(artifact["bin-runtime"])
    model = type_prune.export(mir, args.replay, TIMEOUT)
    catalog = native.catalog(args.replay, TIMEOUT)
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    (store_pc,) = [
        pc for pc, (op, _) in decode_runtime(image, opcodes).items() if op == "sstore"
    ]
    changed = changed_byte(image, store_pc, 0x55, 0x5D)
    for module in (artifact_layout.MODULE, GRAPH):
        entry_proof.success(build_model(TIMEOUT, module), module)
    source = stateful_source(mir, model, text, image, changed, catalog, args.replay)
    axioms = checked_module(args.output, "StatefulImport", source, 7, memory=4096)
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "source_sha256": digest(STATEFUL.read_bytes()),
        "mir_sha256": digest(mir.encode()),
        "evmir_sha256": digest(text.encode()),
        "runtime_sha256": digest(image),
        "creation_sha256": digest(bytes.fromhex(artifact["bin"])),
        "changed_runtime_sha256": digest(changed),
        "changed_runtime_pc": store_pc,
        "capture_neutral": True,
        "kernel_axioms": axioms,
        "rust_replay": stateful_replay(args, image, changed),
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(
        f"{name}: checked independent stateful imports and finalized layout", flush=True
    )


if __name__ == "__main__":
    main()
