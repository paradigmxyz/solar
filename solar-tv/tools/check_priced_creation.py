"""Check emitted CREATE and CREATE2 against the captured lowered MIR and Rust."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, digest
from check_priced_entry import (
    MODULE,
    TIMEOUT,
    certify,
    propose,
    replay_root,
    source_bindings,
)
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import entry_proof, heap_entry, native, type_prune, world
from validator.check import build_model

PROOF_MEMORY = 6144

SOURCE = """contract Creator {{
    fallback() external {{
        assembly {{
            mstore(0, shl({shift}, {initcode}))
            let deployed := {call}
            mstore(32, deployed)
            return(32, 32)
        }}
    }}
}}
"""


def compile_case(solar, directory, opcode, initcode, *, value=3):
    directory.mkdir(parents=True)
    size = len(bytes.fromhex(initcode))
    salt = ", 17" if opcode == "create2" else ""
    path = directory / "Creator.sol"
    path.write_text(
        SOURCE.format(
            shift=256 - size * 8,
            initcode="0x" + initcode,
            call=f"{opcode}({value}, 0, {size}{salt})",
        )
    )
    artifact, compiler = compile_fixture(solar, directory, path)
    return bytes.fromhex(artifact["bin-runtime"]), compiler


def replay_creation(mir, model, image, fixture, gas, witness, executable):
    root, _ = replay_root(mir, model, image, fixture, gas, witness, executable)
    (creation,) = witness["creations"]
    physical = {**fixture, "gas": gas}
    pc = creation["pc"]
    before = heap_entry.observe(image, physical, FORK, executable, TIMEOUT, pc=pc)
    entry_proof.require(
        before["gas"] == creation["before"] and image[pc] == creation["opcode"],
        "independent pre-creation cut differs",
    )
    if creation["prepared"] is not None:
        after = heap_entry.observe(
            image, physical, FORK, executable, TIMEOUT, pc=pc + 1
        )
        entry_proof.require(
            after["gas"] == creation["after"]
            and after["stack"][0] == creation["result"]
            and after["returndata"] == creation["data"],
            "independent creation continuation differs",
        )
    return root


def check_case(solar, executable, output, catalog, opcode, name, initcode):
    image, compiler = compile_case(solar, output, opcode, initcode)
    mir = captured_mir(output, "Creator")
    model = type_prune.export(mir, executable, TIMEOUT)
    fixture_path = output / "world.json"
    fixture_path.write_text('{"version":1,"accounts":[{"address":65536,"balance":10}]}')
    fixture = world.read(fixture_path, str(solar), "exact")
    source = source_bindings(model, catalog, image, fixture, mir)
    funded = propose(output, source, 50000)
    (creation,) = funded["creations"]
    data = [0xAB] if name == "revert" else []
    fee = 32008 if opcode == "create2" else 32002
    prepared = creation["prepared"]
    entry_proof.require(
        funded["status"] == "success"
        and creation["before"] - prepared == fee
        and creation["forwarded"] == prepared - prepared // 64
        and (int(creation["result"]) != 0) == (name == "success")
        and creation["data"] == data
        and (
            name != "child-oog" or creation["after"] == prepared - creation["forwarded"]
        ),
        "creation charge, forwarding, result or revert payload differs",
    )
    checked = []
    budgets = [50000, 50000 - prepared - 1] if name == "success" else [50000]
    for gas in budgets:
        observed = funded if gas == 50000 else propose(output, source, gas)
        if gas != 50000:
            entry_proof.require(
                observed["status"] == "out-of-gas"
                and observed["creations"][0]["prepared"] is None,
                "unpaid creation must halt before running initcode",
            )
        axioms = certify(output, source, gas, memory=PROOF_MEMORY)
        rust = replay_creation(mir, model, image, fixture, gas, observed, executable)
        checked.append(
            {"entry_gas": gas, "lean": observed, "rust": rust, "axioms": axioms}
        )
        print(f"{opcode} {name} {gas} {observed['status']}", flush=True)

    if opcode == "create2" and name == "success":
        changed, _ = compile_case(solar, output / "changed", opcode, initcode, value=4)
        changed_source = source_bindings(model, catalog, changed, fixture, mir)
        checked_module(
            output,
            "ChangedCreationValue",
            changed_source
            + """
def rejection : Option String :=
  match paired 50000 with
  | .ok _ => none
  | .error reason => some reason

theorem rejected : rejection = some "physical creation salt or value differs from MIR" := by
  decide +kernel
#print axioms rejected
""",
            1,
            timeout=TIMEOUT,
            memory=PROOF_MEMORY,
        )
        physical = heap_entry.observe(
            changed, {**fixture, "gas": 50000}, FORK, executable, TIMEOUT
        )
        entry_proof.require(
            physical[:4] == checked[0]["rust"]["evm"][:4]
            and physical[4] != checked[0]["rust"]["evm"][4],
            "changed creation value must change independently replayed balances",
        )
    return {"compiler": compiler, "runtime_sha256": digest(image), "checks": checked}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    solar, executable, output = (
        args.solar.resolve(),
        args.replay.resolve(),
        args.output.resolve(),
    )
    catalog = native.catalog(executable, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    results = {
        f"{opcode}-{name}": check_case(
            solar,
            executable,
            output / f"{opcode}-{name}",
            catalog,
            opcode,
            name,
            initcode,
        )
        for opcode in ("create", "create2")
        for name, initcode in (
            ("success", "60016000f3"),
            ("revert", "60ab60005360016000fd"),
            ("child-oog", "600162ffff0052"),
        )
    }
    (output / "report.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
