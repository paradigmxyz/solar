"""Bind actual compiler relocation records to decoded PUSH operands."""

from __future__ import annotations

import argparse
import json
import re
from itertools import pairwise
from pathlib import Path

from check_abi_bytecode import FORK, TIMEOUT, digest
from check_spill_join import checked_module
from validator import entry_proof, evaluate, heap_entry, world
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.State.Relocations"
FILE = "Relocations.sol"
ADDRESS = int("1234567890abcdef1234567890abcdef12345678", 16)
REFERENCE_ADDRESS = ADDRESS ^ (1 << 159)
VALUE = int("7e01020304050607080910111213141516171819202122232425262728293031", 16)
SOURCE = f"""library Arithmetic {{
    function plusOne(uint256 value) external pure returns (uint256) {{
        return value + 1;
    }}
}}

contract LinkedCaller {{
    function f(uint256 value) external view returns (uint256) {{
        return Arithmetic.plusOne(value);
    }}
}}

contract ImmutableValue {{
    uint256 immutable saved;

    constructor() {{
        saved = {VALUE:#x};
    }}

    function read() external view returns (uint256) {{
        return saved;
    }}
}}
"""


def compile_pair(solar, directory, *, library=None):
    directory.mkdir()
    capture = directory / "captures"
    capture.mkdir()
    source = {
        "language": "Solidity",
        "sources": {FILE: {"content": SOURCE}},
        "settings": {
            "evmVersion": FORK,
            "metadata": {"appendCBOR": False},
            "outputSelection": {
                "*": {
                    "*": [
                        "abi",
                        "evm.methodIdentifiers",
                        "evm.bytecode.object",
                        "evm.bytecode.linkReferences",
                        "evm.deployedBytecode.object",
                        "evm.deployedBytecode.linkReferences",
                        "evm.deployedBytecode.immutableReferences",
                    ]
                }
            },
            "libraries": {FILE: {"Arithmetic": f"0x{library:040x}"}}
            if library is not None
            else {},
        },
    }
    plain, _ = evaluate.compile_input(solar, source, directory)
    checked, _ = evaluate.compile_input(solar, source, capture, capture=True)
    entry_proof.require(plain == checked, "capture changed ABI or compiled bytecode")
    return json.loads((directory / "baseline.json").read_text())["contracts"][FILE]


def sites(rows, expected_width):
    positions = []
    for row in rows:
        offset, width = row["start"], row["length"]
        if type(offset) is not int or offset <= 0 or width != expected_width:
            raise Unsupported("invalid compiler relocation range")
        positions.append((offset, width))
    positions.sort()
    if not positions or any(a + w > b for (a, w), (b, _) in pairwise(positions)):
        raise Unsupported("missing or overlapping compiler relocation ranges")
    return positions


def template(artifact, positions, *, placeholders):
    text = artifact["object"]
    if placeholders:
        for offset, width in positions:
            start, end = 2 * offset, 2 * (offset + width)
            if not re.fullmatch(r"__\$[0-9a-fA-F]{34}\$__", text[start:end]):
                raise Unsupported("library slot does not contain a link placeholder")
            text = text[:start] + "00" * width + text[end:]
    try:
        return bytes.fromhex(text)
    except ValueError as error:
        raise Unsupported("invalid bytecode outside relocation slots") from error


def certificate(name, raw, linked, positions, value):
    fields = ",".join(f"(⟨{start},{width}⟩,{value}#256)" for start, width in positions)
    start, width = positions[0]
    replaced = bytes([linked[0] ^ 1]) + linked[1:]
    return f"""
def {name}Template : List Byte := {list(raw)}
def {name}Linked : List Byte := {list(linked)}
def {name}Sites : List (Site × Word) := [{fields}]

theorem {name}Match : checkRelocations {name}Template {name}Linked {name}Sites = true := by
  decide +kernel

theorem {name}Operand (site : Site) (value : Word) (member : (site,value) ∈ {name}Sites) :
    Site.valid site {name}Template = true ∧ Site.valid site {name}Linked = true ∧
      pushValue {name}Linked site.pc site.width = value :=
  matchedOperand {name}Match member

theorem {name}RejectPayload :
    Site.read (⟨{start + 1},{width - 1}⟩ : Site) {name}Linked = none := by
  decide +kernel

theorem {name}RejectOpcode :
    checkRelocations {name}Template ({list(replaced)} : List Byte) {name}Sites = false := by
  decide +kernel

#print axioms {name}Operand
#print axioms {name}RejectPayload
#print axioms {name}RejectOpcode
"""


def patch_library(template, positions):
    patched = bytearray(template)
    for start, width in positions:
        patched[start : start + width] = ADDRESS.to_bytes(width)
    return bytes(patched)


def emitted_library_site(image, address):
    offsets = []
    pc = 0
    while pc < len(image):
        opcode = image[pc]
        width = opcode - 0x5F if 0x60 <= opcode <= 0x7F else 0
        end = pc + 1 + width
        entry_proof.require(end <= len(image), "truncated PUSH in linked image")
        if width == 20 and int.from_bytes(image[pc + 1 : end]) == address:
            offsets.append(pc + 1)
        pc = end
    entry_proof.require(len(offsets) == 1, "linked image needs one address operand")
    return offsets[0]


def replay_linked(output, solar, executable, init, runtime, library_init, selector):
    path = output / "library.world.json"
    path.write_text(json.dumps({"version": 1, "address": ADDRESS, "gas": 1000000}))
    state = world.read(path, str(solar), "exact")
    library = heap_entry.observe(library_init, state, FORK, executable, TIMEOUT)
    entry_proof.require(library[0] == "success", "library initialization failed")
    accounts = [{"address": ADDRESS, "code": "0x" + bytes(library[1]).hex()}]
    path.write_text(json.dumps({"version": 1, "gas": 1000000}))
    state = world.read(path, str(solar), "exact")
    for label, creation in init.items():
        deployed = heap_entry.observe(creation, state, FORK, executable, TIMEOUT)
        entry_proof.require(
            deployed[:2] == ["success", list(runtime[label])],
            f"{label} creation bytes returned a different library caller",
        )
    path.write_text(
        json.dumps(
            {
                "version": 1,
                "gas": 1000000,
                "accounts": accounts,
                "calldata": "0x" + selector + (41).to_bytes(32).hex(),
            }
        )
    )
    state = world.read(path, str(solar), "exact")
    results = {}
    for label, image in runtime.items():
        observed = heap_entry.observe(image, state, FORK, executable, TIMEOUT)
        entry_proof.require(
            observed[:2] == ["success", list((42).to_bytes(32))],
            f"{label} runtime did not call the linked library",
        )
        results[label] = observed
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(
            f"--{flag}", required=True, type=lambda path: Path(path).resolve()
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    unlinked = compile_pair(args.solar, args.output / "unlinked")
    linked = compile_pair(args.solar, args.output / "linked", library=ADDRESS)
    reference = compile_pair(
        args.solar, args.output / "linked-reference", library=REFERENCE_ADDRESS
    )
    entry_proof.require(
        unlinked["LinkedCaller"]["abi"]
        == linked["LinkedCaller"]["abi"]
        == reference["LinkedCaller"]["abi"],
        "library link settings changed the caller ABI",
    )
    source = f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.State.Relocations
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
"""
    images = {}
    linked_bytes = {}
    for role, field in (("runtime", "deployedBytecode"), ("creation", "bytecode")):
        original = unlinked["LinkedCaller"]["evm"][field]
        link_table = original["linkReferences"]
        entry_proof.require(
            set(link_table) == {FILE} and set(link_table[FILE]) == {"Arithmetic"},
            "unexpected linked symbols",
        )
        offsets = sites(link_table[FILE]["Arithmetic"], 20)
        baseline = template(original, offsets, placeholders=True)
        patched = patch_library(baseline, offsets)
        compiled = bytes.fromhex(linked["LinkedCaller"]["evm"][field]["object"])
        source += certificate(role, baseline, patched, offsets, ADDRESS)
        # Link-time scheduling can change the layout relative to the unlinked
        # image. Use another compiler emission as the linked layout reference.
        compiled_template = bytes.fromhex(
            reference["LinkedCaller"]["evm"][field]["object"]
        )
        compiled_offset = emitted_library_site(compiled_template, REFERENCE_ADDRESS)
        source += certificate(
            role + "Compiled",
            compiled_template,
            compiled,
            [(compiled_offset, 20)],
            ADDRESS,
        )
        linked_bytes[role] = {"assembly_linked": patched, "compiler_linked": compiled}
        images[role] = {
            "template_sha256": digest(baseline),
            "assembled_link_sha256": digest(patched),
            "compiler_linked_sha256": digest(compiled),
            "compiler_linked_reference_sha256": digest(compiled_template),
            "template_references": offsets,
            "compiler_linked_reference": compiled_offset,
            "predicted_address": f"0x{ADDRESS:040x}",
        }

    linked_replay = replay_linked(
        args.output,
        args.solar,
        args.replay,
        linked_bytes["creation"],
        linked_bytes["runtime"],
        bytes.fromhex(unlinked["Arithmetic"]["evm"]["bytecode"]["object"]),
        linked["LinkedCaller"]["evm"]["methodIdentifiers"]["f(uint256)"],
    )

    constant = unlinked["ImmutableValue"]["evm"]
    immutable = constant["deployedBytecode"]
    (refs,) = immutable["immutableReferences"].values()
    offsets = sites(refs, 32)
    baseline = template(immutable, offsets, placeholders=False)
    init = bytes.fromhex(constant["bytecode"]["object"])
    state = args.output / "world.json"
    state.write_text('{"version":1,"gas":1000000}')
    fixture = world.read(state, str(args.solar), "exact")
    deployed = heap_entry.observe(init, fixture, FORK, args.replay, TIMEOUT)
    entry_proof.require(
        deployed[0] == "success", "Rust creation replay did not return runtime bytes"
    )
    deployed_bytes = bytes(deployed[1])
    source += certificate("immutable", baseline, deployed_bytes, offsets, VALUE)
    axioms = checked_module(args.output, "EmittedRelocations", source, 15)

    selector = constant["methodIdentifiers"]["read()"]
    state.write_text(
        json.dumps({"version": 1, "gas": 1000000, "calldata": "0x" + selector})
    )
    observation = heap_entry.observe(
        deployed_bytes,
        world.read(state, str(args.solar), "exact"),
        FORK,
        args.replay,
        TIMEOUT,
    )
    entry_proof.require(
        observation[:2] == ["success", list(VALUE.to_bytes(32))],
        "deployed immutable getter does not return its construction value",
    )
    images["immutable"] = {
        "creation_sha256": digest(init),
        "template_sha256": digest(baseline),
        "deployed_sha256": digest(deployed_bytes),
        "references": offsets,
        "getter": observation,
    }
    report = {
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "source_sha256": digest(SOURCE.encode()),
        "abi_and_bytecode_capture_neutral": True,
        "images": images,
        "linked_rust_replay": linked_replay,
        "axioms": axioms,
        "remaining_trusted": {
            "artifact_identity": "compiler output selection and attribution of reference names",
            "deployed_image": "pinned Rust execution of the actual creation image",
            "model": "Lean bytecode decoder and PUSH operand semantics",
        },
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
