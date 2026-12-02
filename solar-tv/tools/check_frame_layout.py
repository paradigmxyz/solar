"""Check physical spill and heap invariants from entry on emitted bytecode."""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

from check_abi_bytecode import ROOT, TIMEOUT, digest, replay_mir
from check_spill_join import CONTINUATION, JOIN, RETURN_SLOT, SELECTOR, checked_module
from check_spill_layout import FORK, captured_mir, compile_fixture
from validator import audit, entry_proof, heap_entry, native, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.IndexedEntry"
FIXTURES = Path("solar-tv/examples/solidity/backend-placement")


@dataclass(frozen=True)
class Cut:
    pc: int
    offset: int
    value: int
    extent: int
    top: int | None = None


def bindings(image, catalog, final_pcs):
    code = entry_proof.image_definitions(image)
    rows = world.opcode_rows(catalog, FORK)
    return f"""import {MODULE}
import SolarTV.MIR.Transforms.FreshHeap
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State EVM.IndexedEntry
set_option Elab.async false
set_option maxRecDepth 65536
set_option maxHeartbeats 8000000
set_option linter.unusedSimpArgs false

{code}
def cfg : Config := {{fork := .cancun, opcodes := {rows}, root := 65536}}
def roots : List Point := [⟨0, [], some ⟨[], some 0⟩⟩]
def cuts : List Nat := {final_pcs}
"""


def propose(directory, bound):
    proposal = """
open Lean in
def serialize (p : Point) : Json :=
  Json.arr #[toJson p.pc, toJson (p.words.map (·.map BitVec.toNat)),
    toJson (p.knownSpills.map fun (addr,value) => (addr,value.toNat)), toJson p.extent]

#eval IO.println <| Lean.Json.compress <| Lean.Json.arr <|
  ((candidatesMerged code cfg true cuts roots).getD []).toArray.map serialize
"""
    result = entry_proof.lean(directory, "Proposal", bound + proposal, TIMEOUT)
    points = json.loads(entry_proof.success(result, "layout proposal"))
    assert points

    def optional(value):
        return "none" if value is None else f"some {int(value)}"

    rows = []
    for pc, words, slots, extent in points:
        stack = ", ".join(map(optional, words))
        spills = ", ".join(f"({int(offset)},{int(value)})" for offset, value in slots)
        rows.append(f"  ⟨{int(pc)}, [{stack}], some ⟨[{spills}], {optional(extent)}⟩⟩")
    return "[\n" + ",\n".join(rows) + "\n]"


def source(bound, points, cuts, *, heap=False):
    proof = (
        bound
        + f"\ndef seen : List Point := {points}\n"
        + """
theorem closed : Closed code cfg true cuts roots seen [] = true := by decide +kernel

theorem jumpInputs (opcode : Nat) (jump : isJump opcode = true) :
    0 < (available cfg opcode).inputs := by
  simp [isJump] at jump
  rcases jump with rfl | rfl <;> decide +kernel

theorem invariant (frame : Frame) (path : FramePrefix cfg (code.bytes ++ []) cuts roots frame) :
    ∃ point ∈ seen, point.matches frame :=
  reached code cfg [] true cuts roots seen [] (fun _ => rfl) closed jumpInputs frame path
"""
    )
    for cut in cuts:
        top_prop = "" if cut.top is None else f" ∧ frame.stack[0]? = some {cut.top}"
        top_predicate = (
            "" if cut.top is None else f" && p.words.word 0 == some {cut.top}"
        )
        if cut.top is None:
            top_check = "facts.2"
            top_proof = ""
        else:
            top_check = "facts.1.2"
            top_proof = "\n  exact matched.2.1 0 _ facts.2"
        proof += f"""
def at{cut.pc} (p : Point) : Bool :=
  (p.knownSpills.contains ({cut.offset},{cut.value}) && p.extent == some {cut.extent}){top_predicate}

theorem allAt{cut.pc} : (seen.filter (fun p => p.pc == {cut.pc})).length = 1 ∧
    seen.all (fun p => p.pc != {cut.pc} || at{cut.pc} p) = true := by decide +kernel

theorem placement{cut.pc} (frame : Frame) (path : FramePrefix cfg (code.bytes ++ []) cuts roots frame)
    (atPC : frame.pc = {cut.pc}) :
    readWord frame.memory {cut.offset} = {cut.value} ∧ frame.memory.length = {cut.extent}{top_prop} := by
  obtain ⟨p, present, matched⟩ := invariant frame path
  have here : p.pc = {cut.pc} := matched.1.symm.trans atPC
  have facts := List.all_eq_true.mp allAt{cut.pc}.2 p present
  simp [here, at{cut.pc}, Bool.and_eq_true] at facts
  refine ⟨(Point.liveSlot matched facts{".1.1" if cut.top is not None else ".1"}).1,
    Point.liveExtent matched {top_check}{", ?_" if cut.top is not None else ""}⟩{top_proof}

#print axioms placement{cut.pc}
"""
    if heap:
        proof += """
theorem heapPlacement (frame : Frame) (mir : MIR.State.Frame)
    (path : FramePrefix cfg (code.bytes ++ []) cuts roots frame) (atPC : frame.pc = 77) :
    MIR.FreshHeap.Contract {mir with memory := frame.memory} 160 64 := by
  obtain ⟨cursor, length, _⟩ := placement77 frame path atPC
  exact ⟨⟨by simp [length, memoryLimit], by simp [length]⟩, by simp [length],
    cursor, by decide, by decide, by decide⟩

def cleared (memory : List Byte) : List Byte :=
  writeBytes (writeBytes memory 64 (wordBytes 224) ++ List.replicate 128 0)
    160 (List.replicate 64 0)

theorem reservation (frame : Frame) (mir : MIR.State.Frame)
    (path : FramePrefix cfg (code.bytes ++ []) cuts roots frame) (atPC : frame.pc = 77) :
    MIR.State.allocate {mir with memory := frame.memory} 64 true true =
      .ok (.returned (some 160, {mir with memory := cleared frame.memory})) := by
  obtain ⟨cursor, length, _⟩ := placement77 frame path atPC
  have active : expand frame.memory 64 32 = .ok frame.memory :=
    MIR.FreshHeap.active_slot _ (by simp [length,memoryLimit]) (by simp [length]) (by simp [length])
  have sum : (160#256) + 64#256 = 224#256 := by decide +kernel
  have fits : ¬ ((224#256).toNat < (160#256).toNat ∨ (224#256).toNat > 2^64 - 1) :=
    by decide +kernel
  have fill : expand (writeBytes frame.memory 64 (wordBytes 224#256)) 160 64 =
      .ok (writeBytes frame.memory 64 (wordBytes 224#256) ++ List.replicate 128 0) := by
    simp [expand, requiredWords, memoryWords, length, memoryLimit]
  simp [MIR.State.allocate, cleared, active, cursor, sum, fits, fill,
    Bind.bind, Except.bind, Pure.pure, Except.pure]

#print axioms reservation
"""
    return proof


def replay_cuts(image, cuts, fixtures, replay):
    snapshots = []
    for fixture in fixtures:
        placed = []
        for cut in cuts:
            step = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT, pc=cut.pc)
            mem = step["memory"]
            assert len(mem) == cut.extent
            assert int.from_bytes(bytes(mem[cut.offset : cut.offset + 32])) == cut.value
            if cut.top is not None:
                assert int(step["stack"][0]) == cut.top
            placed.append({"pc": cut.pc, **step})
        result = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT)
        assert result[0] == "success"
        snapshots.append({"cuts": placed, "result": result})
    return snapshots


def fixtures(directory, solar, selector, arguments):
    path = directory / "world.json"
    for words in arguments:
        data = selector + b"".join(word.to_bytes(32, "big") for word in words)
        path.write_text(
            json.dumps({"version": 1, "calldata": "0x" + data.hex(), "gas": 100_000})
        )
        yield world.read(path, solar, "exact")


def emitted(name, args, catalog, cuts, paths, *, heap=False):
    directory = args.output / name
    directory.mkdir()
    solidity = FIXTURES / f"{name}.sol"
    contract, version = compile_fixture(str(args.solar), directory, solidity)
    image = bytes.fromhex(contract["bin-runtime"])
    bound = bindings(image, catalog, [cuts[-1].pc])
    proof = source(bound, propose(directory, bound), cuts, heap=heap)
    axioms = checked_module(
        directory, name, proof, len(cuts) + int(heap), timeout=240, memory=4096
    )
    inputs = list(fixtures(directory, str(args.solar), *paths))
    replays = replay_cuts(image, cuts, inputs, args.replay)
    mir_receipt = {}
    if heap:
        expected = [0] * 31 + [32] + [0] * 31 + [32] + [0] * 31 + [101]
        assert all(row["result"][1] == expected for row in replays)
        text = captured_mir(directory, name)
        mir_receipt["lowered_mir_sha256"] = digest(text.encode())
        for initial, row in zip(inputs, replays, strict=True):
            placed = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=33
            )
            assert placed["memory"] == [0] * 95 + [128]
            zeroed = heap_entry.observe(
                image, initial, FORK, args.replay, TIMEOUT, pc=110
            )
            assert zeroed["memory"][160:224] == [0] * 64
            mir_world = directory / "mir-world.json"
            mir_world.write_text(
                json.dumps(
                    {
                        "version": 1,
                        "calldata": "0x" + bytes(initial["calldata"]).hex(),
                        "memory": {
                            "data": "0x" + bytes(placed["memory"]).hex(),
                            "size": 96,
                        },
                    }
                )
            )
            mir = replay_mir(
                text,
                world.read(mir_world, str(args.solar), None, kind="mir"),
                args.replay,
            )
            assert mir["outcome"] == "success" and mir["data"] == expected
            row["mir"] = mir
            row["zeroed"] = zeroed
    else:
        assert [int.from_bytes(bytes(row["result"][1])) for row in replays] == [
            275,
            401,
        ]
    paths_to_join = [row["cuts"][0]["pcs"] for row in replays]
    assert paths_to_join[0] != paths_to_join[1]
    print(f"{name} checked", flush=True)
    return {
        "compiler": version,
        "source_sha256": digest((ROOT / solidity).read_bytes()),
        "creation_sha256": digest(bytes.fromhex(contract["bin"])),
        "runtime_sha256": digest(image),
        "proof_sha256": digest(proof.encode()),
        "captures_bytecode_neutral": True,
        "axioms": axioms,
        "replays": replays,
        **mir_receipt,
    }


def computed(args, catalog):
    directory = args.output / "Computed"
    directory.mkdir()
    # Load a jump address from calldata. Each destination stores its own
    # word before returning it, so both paths remain observable.
    image = bytes.fromhex("5f35565b60015f5260205ff35b60025f5260205ff3")
    cuts = [Cut(11, 0, 1, 32), Cut(20, 0, 2, 32)]
    bound = bindings(image, catalog, [cut.pc for cut in cuts])
    proof = source(bound, propose(directory, bound), cuts)
    proof += """
theorem incompleteImage : successors code cfg false ⟨2,[none],some ⟨[],some 0⟩⟩ = none := by decide +kernel
theorem overlappingStore :
    (spillMotion cfg 0 0x52 (fun _ => 0) [some 31,none] (some ⟨[(0,1),(32,2),(64,3)],some 96⟩)).2
      = some ⟨[(64,3)],some 96⟩ := by decide +kernel
#print axioms incompleteImage
#print axioms overlappingStore
"""
    axioms = checked_module(directory, "Computed", proof, len(cuts) + 2)
    rows = [
        replay_cuts(
            image,
            [cut],
            fixtures(directory, str(args.solar), b"", [(target,)]),
            args.replay,
        )[0]
        for cut, target in zip(cuts, (3, 12), strict=True)
    ]
    assert [int.from_bytes(bytes(row["result"][1])) for row in rows] == [1, 2]
    print("Computed checked", flush=True)
    return {
        "runtime_sha256": digest(image),
        "proof_sha256": digest(proof.encode()),
        "axioms": axioms,
        "replays": rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(
            f"--{flag}", required=True, type=lambda path: Path(path).resolve()
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    semantics = audit.semantics()
    catalog = native.catalog(args.replay, TIMEOUT)
    for module in (MODULE, "SolarTV.MIR.Transforms.FreshHeap"):
        entry_proof.success(build_model(TIMEOUT, module), module)
    spills = emitted(
        "WideJoin",
        args,
        catalog,
        [
            Cut(JOIN, RETURN_SLOT, CONTINUATION, 1376),
            Cut(453, RETURN_SLOT, CONTINUATION, 1376, CONTINUATION),
        ],
        (SELECTOR.to_bytes(4, "big"), [(n, *range(1, 17)) for n in (0, 9)]),
    )
    heap = emitted(
        "HeapJoin",
        args,
        catalog,
        [
            Cut(77, 64, 160, 96, 64),
            Cut(105, 64, 224, 96, 160),
        ],
        (bytes.fromhex("d1904af9"), [(0, 101), (1, 101)]),
        heap=True,
    )
    jumps = computed(args, catalog)
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "spills": spills,
        "heap": heap,
        "computed": jumps,
    }
    (args.output / "report.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
