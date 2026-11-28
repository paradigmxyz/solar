"""Check emitted storage, memory overlays, refunds, logs and rollback."""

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
    replay_terminal,
    source_bindings,
)
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import entry_proof, heap_entry, native, source_mir, type_prune, world
from validator.check import build_model

SOURCE = """contract Stateful {
    fallback() external {
        assembly {
            let key := calldataload(0)
            let other := calldataload(32)
            sstore(key, 0)
            sstore(other, 9)
            tstore(key, 77)
            let temp := tload(other)
            let current := sload(key)
            mstore(0, shl(248, temp))
            mstore(1, shl(248, current))
            log1(0, 2, key)
            if calldataload(64) { revert(0, 2) }
            return(0, 2)
        }
    }
}
"""
GAS = 100_000


def word(value):
    return value.to_bytes(32, "big")


def fixture_for(directory, solar, other, revert):
    path = directory / "world.json"
    path.write_text(
        json.dumps(
            {
                "version": 1,
                "calldata": "0x" + (word(7) + word(other) + word(revert)).hex(),
                "accounts": [{"address": 65536, "storage": {"7": "42"}}],
            }
        )
    )
    return world.read(path, str(solar), "exact")


def check_result(physical, stop, slots, data, refund):
    entry_proof.require(
        physical[0] == stop and physical[1] == list(data) and physical[3] == refund,
        "unexpected termination, overlapping memory or refund",
    )
    account = next(account for account in physical[4] if int(account[0]) == 65536)
    entry_proof.require(
        {int(key): int(value) for key, value in account[4] if int(value)} == slots,
        "unexpected committed storage",
    )
    entry_proof.require(
        physical[5] == ([["65536", ["7"], list(data)]] if stop == "success" else []),
        "unexpected committed receipt logs",
    )


def check_mutation(directory, solar, executable, model, catalog, fixture, mir):
    directory.mkdir()
    solidity = directory / "Stateful.sol"
    solidity.write_text(SOURCE.replace("sstore(other, 9)", "sstore(other, 10)"))
    artifact, _ = compile_fixture(solar, directory, solidity)
    image = bytes.fromhex(artifact["bin-runtime"])
    source = source_bindings(model, catalog, image, fixture, mir)
    proof = f"""
def rejection : Option String :=
  match paired {GAS} with
  | .ok _ => none
  | .error reason => some reason

theorem changedStore : rejection = some "physical storage access differs from MIR" := by
  decide +kernel

#print axioms changedStore
"""
    axioms = checked_module(
        directory, "ChangedStore", source + proof, 1, timeout=TIMEOUT
    )
    physical = heap_entry.observe(
        image, {**fixture, "gas": GAS}, FORK, executable, TIMEOUT
    )
    check_result(physical, "success", {8: 10}, bytes(2), 4800)
    return {"runtime_sha256": digest(image), "evm": physical, "axioms": axioms}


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
    output.mkdir(parents=True)
    solidity = output / "Stateful.sol"
    solidity.write_text(SOURCE)
    artifact, compiler = compile_fixture(solar, output, solidity)
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(output, "Stateful")
    model = type_prune.export(mir, executable, TIMEOUT)
    catalog = native.catalog(executable, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    report = {}
    for label, other, revert in (
        ("alias", 7, False),
        ("disjoint", 8, False),
        ("revert", 8, True),
    ):
        directory = output / label
        directory.mkdir()
        fixture = fixture_for(directory, solar, other, revert)
        source = source_bindings(model, catalog, image, fixture, mir)
        witness = propose(directory, source, GAS)
        axioms = certify(directory, source, GAS)
        rust, _ = replay_root(mir, model, image, fixture, GAS, witness, executable)
        data = bytes([77, 9]) if other == 7 else bytes(2)
        stop = "revert" if revert else "success"
        slots = {7: 42} if revert else {7: 9} if other == 7 else {8: 9}
        refund = 4800 if label == "disjoint" else 0
        check_result(rust["evm"], stop, slots, data, refund)
        (load,) = [row for row in witness["effects"] if row[1] == 0x5C]
        after_load = heap_entry.observe(
            image, {**fixture, "gas": GAS}, FORK, executable, TIMEOUT, pc=load[0] + 1
        )
        entry_proof.require(
            int(after_load["stack"][0]) == (77 if other == 7 else 0)
            and after_load["gas"] == load[3],
            "independent transient load or debit differs",
        )
        rust["after_tload"] = after_load
        report[label] = {
            "entry_gas": GAS,
            "lean": witness,
            "rust": rust,
            "axioms": axioms,
        }
        print(f"{label} {GAS} {stop}", flush=True)
        if label == "disjoint":
            stores = [row for row in witness["effects"] if row[1] == 0x55]
            (log,) = [row for row in witness["effects"] if row[1] == 0xA1]
            for name, row in (("unpaid-store", stores[1]), ("unpaid-log", log)):
                pc, opcode, before, after = row
                price = before - after
                minimum = max(price, 2301) if opcode == 0x55 else price
                budget = GAS - before + minimum - 1
                halted = propose(directory, source, budget)
                entry_proof.require(
                    halted["effects"][-1][:2] == [pc, opcode],
                    "the emitted program must stop at the selected effect",
                )
                physical = replay_terminal(image, fixture, budget, halted, executable)
                check_result(physical, "out-of-gas", {7: 42}, b"", 0)
                report[name] = {
                    "entry_gas": budget,
                    "lean": halted,
                    "rust": physical,
                    "axioms": certify(directory, source, budget),
                }
                print(f"{name} {budget} out-of-gas", flush=True)
            report["mutation"] = check_mutation(
                output / "mutation", solar, executable, model, catalog, fixture, mir
            )
    result = {
        "compiler": compiler,
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(executable.read_bytes()),
        "runtime_sha256": digest(image),
        "creation_sha256": digest(bytes.fromhex(artifact["bin"])),
        "lowered_mir_sha256": digest(mir.encode()),
        "abi_and_bytecode_capture_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "checks": report,
    }
    (output / "report.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
