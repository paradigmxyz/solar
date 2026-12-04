"""Certify compiler-emitted ABI entry paths against the first lowered MIR."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, ROOT, digest, replay_mir
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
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

MODULE = "SolarTV.EVMIR.State.BackendEntry"
TIMEOUT = 240
LIMIT = 8192
SEGMENT_STEPS = 8
DECLARATIONS_PER_MODULE = 16
RUST_PROBE_STEPS = 2048


def bindings(model, catalog, image, mir, *, selected=None, fork=FORK):
    definitions = {op["name"]: op for op in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, definitions) for body in model["functions"]
    )
    return (
        proof_header(MODULE)
        + f"""
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
def image : List Byte := {list(image)}
def prices : List Opcode := {world.opcode_rows(catalog, fork)}
"""
        + source_mir.binding(mir, model, selected=selected)
    )


def proof_header(module):
    return f"""import {module}
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State BackendEntry BudgetedPath
open Lean

set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
"""


def setup(fixture):
    return f"""
def env : World.Environment := {world.environment_expression(fixture)}
def blockContext : Execution.Block := {world.context_expression(fixture)}
def cfg : Config := {{fork := .cancun, opcodes := prices, root := env.address, block := blockContext}}
def accounts : List Account := {world.accounts_expression(fixture)}
def journal : Journal :=
  {{accounts, original := accounts, warmAddresses := [{",".join(world.warm_addresses(fixture, FORK))}],
    warmSlots := []}}
def frame : Frame := {{environment := env, code := image, gas := 0}}
def mirCfg : MIR.State.Config :=
  {{fork := cfg.fork, environment := env, context := cfg.block,
    available := ((List.range 256).filter fun op => (available cfg op).available), entry := true}}
def runMir (memory : List Byte) :=
  MIR.State.execute {LIMIT} mirCfg functions entry {{world := journal, memory, arguments := []}}
"""


REPORT = f"""
def cutJson (cut : ExactPath.Cut) : Json :=
  Json.arr #[toJson cut.pc, toJson cut.opcode, toJson cut.next,
    toJson (cut.beforeStack.map BitVec.toNat), toJson (cut.afterStack.map BitVec.toNat),
    toJson cut.beforeExtent, toJson cut.extent, toJson (cut.memoryWord.map BitVec.toNat)]

def frameJson (frame : Frame) : Json := Json.mkObj [
  ("pc", toJson frame.pc),
  ("stack", toJson (frame.stack.map BitVec.toNat)),
  ("memory", toJson (frame.memory.map BitVec.toNat)),
  ("returndata", toJson (frame.returnData.map BitVec.toNat)),
  ("gas", toJson frame.gas)]

#eval do
  let mut cursor := frame
  let mut state := journal
  let mut segments := #[]
  let mut debits := []
  let mut heap := none
  for _ in [:({LIMIT} / {SEGMENT_STEPS})] do
    let some slice := ExactPath.walk cfg {SEGMENT_STEPS} state cursor |
      throw (IO.userError "no supported physical execution")
    let next := match slice.endpoint with
      | .resume _ after => frameJson after
      | .halt _ => Json.null
    let fields := slice.debits.map fun (d : Debit) => [d.minimum, d.cost]
    segments := segments.push (Json.mkObj [
      ("next", next), ("debits", toJson fields), ("cuts", toJson (slice.cuts.map cutJson)),
      ("bootstrap", toJson (slice.initialHeap.map (List.map BitVec.toNat)))])
    debits := debits ++ slice.debits
    heap := heap.or slice.initialHeap
    match slice.endpoint with
    | .resume world after =>
      cursor := after
      state := world
    | .halt exit =>
      let some memory := entryMemory heap | throw (IO.userError "unrecognized heap bootstrap")
      let some mir := observeMir (runMir memory) | throw (IO.userError "unsupported MIR execution")
      unless mir = funded journal exit do
        throw (IO.userError "MIR completion, data or journal differs from bytecode")
      IO.println <| Json.compress <| Json.mkObj [
        ("required", toJson (required debits)),
        ("charged", toJson (charged debits)),
        ("steps", toJson debits.length),
        ("memory", toJson (memory.map BitVec.toNat)),
        ("status", toJson (if mir.stop = Stop.success then "success" else "revert")),
        ("data", toJson (mir.data.map BitVec.toNat)),
        ("segments", Json.arr segments)]
      return
  throw (IO.userError "physical evaluation work limit")
"""


def option(value):
    return "none" if value is None else f"(some {value})"


def segment_proof(observed):
    declarations = []
    segments = observed["segments"]
    declarations.extend(
        [
            f"def terminal : Exit := ⟨.{'success' if observed['status'] == 'success' else 'reverted'}, {observed['data']}, journal⟩",
            "abbrev frame0 := frame",
        ]
    )
    for i, part in enumerate(segments):
        frame = part["next"]
        if frame is None:
            endpoint = ".halt terminal"
        else:
            declarations.append(
                f"""def frame{i + 1} : Frame :=
  ⟨env, image, {frame["pc"]}, {frame["stack"]}, {frame["memory"]}, {frame["returndata"]}, {frame["gas"]}⟩"""
            )
            endpoint = f".resume journal frame{i + 1}"
        debits = ", ".join(f"⟨{minimum}, {cost}⟩" for minimum, cost in part["debits"])
        cuts = ",\n  ".join(
            f"⟨{pc}, {opcode}, {next_pc}, {before}, {after}, {before_len}, {after_len}, {option(word)}⟩"
            for pc, opcode, next_pc, before, after, before_len, after_len, word in part[
                "cuts"
            ]
        )
        declarations.append(
            f"""def segment{i} : ExactPath.Segment :=
  ⟨[{debits}], {endpoint}, [{cuts}], {option(part["bootstrap"])}⟩
theorem steps{i} : ExactPath.walk cfg {SEGMENT_STEPS} journal frame{i} = some segment{i} := by decide +kernel
theorem check{i} : segment{i}.Checked cfg journal frame{i} :=
  ExactPath.checked cfg rfl {SEGMENT_STEPS} journal frame{i} segment{i} steps{i}"""
        )
    steps = declarations
    declarations = []
    for i in reversed(range(len(segments))):
        if i == len(segments) - 1:
            debits = f"segment{i}.debits"
            proof = f"check{i}"
        else:
            debits = f"segment{i}.debits ++ debits{i + 1}"
            proof = f"check{i} path{i + 1}"
        declarations.append(
            f"""def debits{i} := {debits}
theorem path{i} : Checked cfg journal frame{i} debits{i} terminal := {proof}"""
        )
    names = ", ".join(f"segment{i}.initialHeap" for i in range(len(segments)))
    declarations.append(
        f"""
def memory : List Byte := {observed["memory"]}
theorem bootstrap : entryMemory (([{names}] : List (Option (List Byte))).findSome? id) =
    some memory := by decide +kernel
theorem observes : observeMir (runMir memory) = some (funded journal terminal) := by decide +kernel
theorem gasBoundary : required debits0 = {observed["required"]} ∧
    charged debits0 = {observed["charged"]} := by decide +kernel

theorem abiToBytecode (fuel gas : Nat) :
    (EVM.State.execute (fuel + debits0.length) cfg journal {{frame with gas}}).map
      (fun result => {{result with work := 0}}) = metered journal debits0 (runMir memory) gas :=
  compose path0 (runMir memory) observes fuel gas

#print axioms abiToBytecode
#print axioms bootstrap
#print axioms gasBoundary
"""
    )
    return steps, "\n\n".join(declarations)


def propose(directory, source):
    proposal = entry_proof.lean(
        directory, "Propose", source + REPORT, TIMEOUT, memory=4096
    )
    (directory / "Propose.log").write_text(proposal.stdout + proposal.stderr)
    return proposal


def certify(directory, source):
    proposal = propose(directory, source)
    observed = json.loads(entry_proof.success(proposal, "physical and MIR execution"))
    steps, proof = segment_proof(observed)
    header = source
    for start in range(0, len(steps), DECLARATIONS_PER_MODULE):
        group = steps[start : start + DECLARATIONS_PER_MODULE]
        module = f"Trace{start // DECLARATIONS_PER_MODULE}"
        checked_module(
            directory,
            module,
            header + "\n" + "\n\n".join(group),
            timeout=TIMEOUT,
            memory=4096,
        )
        header = proof_header(module)
    observed["theorems"] = checked_module(
        directory, "Certificate", header + "\n" + proof, 3, timeout=TIMEOUT, memory=4096
    )
    return observed


def replay_cuts(image, fixture, cuts, executable):
    """Check every distinct PC on a path, via the Rust interpreter's PC probe."""
    seen = set()
    count = 0
    for pc, opcode, next_pc, before, after, before_len, after_len, word in cuts:
        if pc in seen:
            continue
        seen.add(pc)
        probed = heap_entry.observe(image, fixture, FORK, executable, TIMEOUT, pc=pc)
        entry_proof.require(
            list(map(int, probed["stack"])) == before
            and len(probed["memory"]) == before_len,
            f"Rust pre-state differs at PC {pc}",
        )
        # A PC probe returns the first visit. Two adjacent probes establish the
        # intervening transition only when that successor's first visit is here.
        if next_pc == pc or next_pc in probed["pcs"]:
            continue
        successor = heap_entry.observe(
            image, fixture, FORK, executable, TIMEOUT, pc=next_pc
        )
        entry_proof.require(
            successor["pcs"] == [*probed["pcs"], pc]
            and list(map(int, successor["stack"])) == after
            and len(successor["memory"]) == after_len,
            f"Rust post-state differs at PC {pc}",
        )
        if word is not None:
            entry_proof.require(
                opcode in (0x51, 0x52)
                and int.from_bytes(
                    bytes(successor["memory"][before[0] : before[0] + 32]), "big"
                )
                == word,
                f"Rust memory word differs at PC {pc}",
            )
        count += 1
    return count


def replay(fixture_path, args, mir, image, physical):
    seed = json.loads(fixture_path.read_text())
    fixture = world.read(fixture_path, str(args.solar), "exact")

    memory = physical["memory"]
    if memory:
        seed["memory"] = {"data": "0x" + bytes(memory).hex(), "size": len(memory)}
    mir_fixture = fixture_path.with_name("mir-world.json")
    mir_fixture.write_text(json.dumps(seed))
    reference = replay_mir(
        mir, world.read(mir_fixture, str(args.solar), None, kind="mir"), args.replay
    )
    entry_proof.require(
        [reference["outcome"], reference["data"]]
        == [physical["status"], physical["data"]],
        "Rust MIR differs from Lean",
    )
    # Raw runtime replay omits the installed root code from its observation.
    accounts = [
        [
            *account[:3],
            [] if account[0] == fixture["address"] else account[3],
            account[4],
        ]
        for account in reference["accounts"]
    ]
    required = physical["required"]
    charged = physical["charged"]
    results = {}
    for gas in sorted({max(required - 1, 0), required, required + 17}):
        observed = heap_entry.observe(
            image, {**fixture, "gas": gas}, FORK, args.replay, TIMEOUT
        )
        expected = (
            ["out-of-gas", [], 0]
            if gas < required
            else [physical["status"], physical["data"], gas - charged]
        )
        entry_proof.require(
            observed == [*expected, 0, accounts, reference["logs"]],
            f"Rust bytecode replay differs at gas {gas}",
        )
        results[gas] = observed
    # The raw replay checks the exit regardless of the inspector's PC limit.
    probe_cuts = []
    end = 0
    for segment in physical["segments"]:
        end += len(segment["debits"])
        if end >= RUST_PROBE_STEPS:
            break
        probe_cuts.extend(segment["cuts"])
    cuts = replay_cuts(
        image, {**fixture, "gas": required + 17}, probe_cuts, args.replay
    )
    return {"mir": reference, "bytecode": results, "replayed_cuts": cuts}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--solar", required=True, type=Path)
    parser.add_argument("--replay", required=True, type=Path)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--contract", required=True)
    parser.add_argument(
        "--optimization", choices=("none", "gas", "size"), default="none"
    )
    parser.add_argument(
        "--calldata",
        required=True,
        action="append",
        type=lambda value: bytes.fromhex(value.removeprefix("0x")),
    )
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True)
    args.solar = args.solar.resolve()
    args.replay = args.replay.resolve()
    source = (ROOT / args.source).resolve()
    contract, version = compile_fixture(
        args.solar,
        args.output,
        source,
        optimization=args.optimization,
        contract_name=args.contract,
    )
    mir = captured_mir(args.output, args.contract)
    image = bytes.fromhex(contract["bin-runtime"])
    catalog = native.catalog(args.replay, TIMEOUT)
    model = type_prune.export(mir, args.replay, TIMEOUT)
    common = bindings(model, catalog, image, mir)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    report = {
        "compiler": version,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "source_sha256": digest(source.read_bytes()),
        "abi_sha256": digest(json.dumps(contract["abi"], sort_keys=True).encode()),
        "lowered_mir_sha256": digest(mir.encode()),
        "creation_sha256": digest(bytes.fromhex(contract["bin"])),
        "runtime_sha256": digest(image),
        "captures_bytecode_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "cases": [],
    }
    for index, calldata in enumerate(args.calldata):
        directory = args.output / f"case{index}"
        directory.mkdir()
        fixture_path = directory / "world.json"
        fixture_path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + calldata.hex(),
                    "accounts": [{"address": 65536, "storage": {"7": "42"}}],
                }
            )
        )
        fixture = world.read(fixture_path, str(args.solar), "exact")
        physical = certify(directory, common + setup(fixture))
        report["cases"].append(
            {
                "calldata": calldata.hex(),
                "lean": physical,
                "rust": replay(fixture_path, args, mir, image, physical),
            }
        )
        print(f"{args.contract} case {index} checked", flush=True)
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
