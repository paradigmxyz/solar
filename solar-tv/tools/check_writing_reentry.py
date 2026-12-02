"""Connect a nested Morpho setFeeRecipient call to its first lowered MIR."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, digest
from check_backend_entry import bindings
from check_priced_entry import MODULE, TIMEOUT
from check_spill_join import checked_module
from check_spill_layout import captured_mir
from validator import (
    caller_entry,
    caller_replay,
    entry_proof,
    evaluate,
    heap_entry,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model

SELECTOR = bytes.fromhex("e74b981b")
RECIPIENT = 0xABCD
FUEL = 2048
MIR_FUEL = 128


def token_code(accepted):
    # Call setFeeRecipient(address) during transferFrom, save its success
    # flag in token storage, then return the chosen ERC-20 success word.
    return (
        b"\x63"
        + SELECTOR
        + bytes.fromhex("60e01b5f5261")
        + RECIPIENT.to_bytes(2, "big")
        + bytes.fromhex("6004525f5f60245f5f62")
        + caller_replay.MORPHO.to_bytes(3, "big")
        + bytes.fromhex(f"5af15f5560{int(accepted):02x}5f5260205ff3")
    )


def certificate(model, catalog, image, mir, bodies):
    return (
        f"import {MODULE}\nimport SolarTV.EVMIR.State.Observe\n"
        + bindings(model, catalog, image, mir, selected=bodies)
        + f"""
open SolarTV.MIR.PricedEntry
open EVM.State.Reentry

def selector : List Byte := {list(SELECTOR)}
def route (cfg : Config) : Route :=
  childRoute cfg {caller_replay.MORPHO} image selector functions entry {MIR_FUEL}

theorem nested (cfg : Config) (fuel : Nat) (world : Journal) (frame : Frame) :
    executeWith cfg (route cfg) fuel world frame = EVM.State.execute fuel cfg world frame :=
  execute_correspondence cfg (route cfg) (childRoute_sound cfg {caller_replay.MORPHO}
    image selector functions entry {MIR_FUEL}) fuel world frame

#print axioms nested
"""
    )


def replay_source(fixture):
    root = fixture["address"]
    warm = ",".join(world.warm_addresses(fixture, FORK))
    return f"""import WritingEntry
open SolarTV EvmRules Execution EVM.State EVM.State.Reentry
open SolarTV.MIR.PricedEntry Lean
set_option maxRecDepth 32768
def env : World.Environment := {world.environment_expression(fixture)}
def cfg : Config :=
  {{fork := .cancun, opcodes := prices, root := env.address, block := {world.context_expression(fixture)}}}
def accounts : List Account :=
  ({world.accounts_expression(fixture)} : List Account).map fun a =>
    if a.address = {root} then {{a with code := image}} else a
def journal : Journal := {{accounts, original := accounts, warmAddresses := [{warm}], warmSlots := []}}
def start : Frame := {{environment := env, code := image, gas := {fixture["gas"]}}}
def marked : Route := fun fuel next current frame =>
  (route cfg fuel next current frame).map fun selected => do
      let reply ← selected
      unless reply.stop == .success do throw "expected a successful nested setter"
      let recipient := slotsRead (account reply.world {root}).storage 1
      let fields := Json.mkObj [
        ("depth", toJson frame.environment.depth), ("caller", toJson frame.environment.caller.toNat),
        ("gas", toJson frame.gas), ("remaining", toJson reply.gas), ("recipient", toJson recipient.toNat),
        ("work", toJson reply.work), ("fuel", toJson fuel)]
      throw (Json.compress fields)

#eval do
  let .error admitted := executeWith cfg marked {FUEL} journal start |
    throw (IO.userError "nested MIR entry was not reached")
  let .ok entry := Json.parse admitted | throw (IO.userError admitted)
  let observed := EVM.State.describe cfg .exact (executeWith cfg (route cfg) {FUEL} journal start)
  IO.println <| Json.compress <| Json.arr #[entry,(Json.parse observed).toOption.getD Json.null]
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    solar, replay, output = (
        args.solar.resolve(),
        args.replay.resolve(),
        args.output.resolve(),
    )
    output.mkdir(parents=True)
    case = next(
        row
        for row in json.loads((evaluate.ROOT / "solar-tv/evaluation.json").read_text())[
            "cases"
        ]
        if row["name"] == "morpho-blue"
    )
    source = evaluate.inputs(case)
    baseline, _ = evaluate.compile_input(solar, source, output)
    captures = output / "captures"
    captures.mkdir()
    captured, _ = evaluate.compile_input(solar, source, captures, capture=True)
    entry_proof.require(baseline == captured, "capture changed the Morpho artifacts")
    artifact = json.loads((output / "baseline.json").read_text())
    image = bytes.fromhex(
        artifact["contracts"][case["source"]][case["contract"]]["evm"][
            "deployedBytecode"
        ]["object"]
    )
    mir = captured_mir(output, "Morpho")
    model = type_prune.export(mir, replay, TIMEOUT)
    bodies = {"entry", "setFeeRecipient", "revert_error"}
    model["functions"] = [
        fn for fn in model["functions"] if fn["return_buffer"] in bodies
    ]
    entry_proof.require(
        {fn["return_buffer"] for fn in model["functions"]} == bodies,
        "missing captured dispatch, setter or revert helper",
    )
    catalog = native.catalog(replay, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    axioms = checked_module(
        output, "WritingEntry", certificate(model, catalog, image, mir, bodies), 1
    )
    records = {}
    for accepted in (True, False):
        label = "commit" if accepted else "rollback"
        path = output / f"{label}.world.json"
        fixture = caller_entry.default_fixture("supplyCollateral", solar, TIMEOUT)
        fixture["accounts"][0]["storage"]["0"] = str(caller_replay.TOKEN)
        fixture["accounts"][1]["code"] = "0x" + token_code(accepted).hex()
        path.write_text(json.dumps(fixture))
        state = world.read(path, str(solar), "exact")
        result = entry_proof.lean(
            output, f"Replay{label}", replay_source(state), TIMEOUT
        )
        (output / f"{label}.log").write_text(result.stdout + result.stderr)
        admission, lean = json.loads(
            entry_proof.success(result, "writing Morpho reentry")
        )
        rust = heap_entry.observe(image, state, FORK, replay, TIMEOUT)
        entry_proof.require(lean == rust, "nested Lean and Rust receipts differ")
        storage = {int(row[0]): {int(k): int(v) for k, v in row[4]} for row in rust[4]}
        entry_proof.require(
            admission["depth"] == 2
            and admission["caller"] == caller_replay.TOKEN
            and admission["recipient"] == RECIPIENT
            and rust[0] == ("success" if accepted else "revert")
            and storage[caller_replay.MORPHO].get(1, 0)
            == (RECIPIENT if accepted else 0)
            and storage[caller_replay.TOKEN].get(0, 0) == int(accepted)
            and len(rust[5]) == (2 if accepted else 0),
            "expected a nested setter write followed by the selected outer settlement",
        )
        records[label] = {"admission": admission, "lean": lean, "rust": rust}
        print(f"{label} at depth {admission['depth']}: {rust[0]}", flush=True)
    report = {
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(replay.read_bytes()),
        "runtime_sha256": digest(image),
        "lowered_mir_sha256": digest(mir.encode()),
        "abi_and_bytecode_capture_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "axioms": axioms,
        "checks": records,
    }
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
