"""Check a budget-dependent child at an emitted STATICCALL boundary."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, digest
from check_spill_join import checked_module
from check_spill_layout import compile_fixture
from validator import entry_proof, heap_entry, native, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.GasObserver"
TIMEOUT = 120
DESTINATION = 0x2222
CHILD = bytes.fromhex("5a5f52595ff3")
SOURCE = """contract Caller {
    fallback() external {
        assembly {
            if iszero(staticcall(gas(), 0x2222, 0, 0, 0, 32)) { revert(0, 0) }
            return(0, 32)
        }
    }
}
"""


def call_location(image):
    locations = []
    pc = 0
    while pc < len(image):
        opcode = image[pc]
        if opcode == 0xFA:
            locations.append(pc)
        pc += 1 + (opcode - 0x5F if 0x60 <= opcode <= 0x7F else 0)
    (pc,) = locations
    return pc


def bindings(catalog, fixture, image, pc, before):
    _, target, inp, ins, out, outs, *tail = map(int, before["stack"])
    return f"""import {MODULE}
open SolarTV EvmRules Execution EVM EVM.State EVM.FundedCallWindow EVM.CallBudgetProfile
set_option Elab.async false
set_option maxRecDepth 16384
set_option maxHeartbeats 4000000

def env : World.Environment := {world.environment_expression(fixture)}
def journal : Journal :=
  let accounts : List Account := {world.accounts_expression(fixture)}
  ⟨accounts, accounts, [{",".join(world.warm_addresses(fixture, FORK))}], [], [], 0⟩
def cfg : Config := {{fork := .cancun, root := env.address, opcodes := {world.opcode_rows(catalog, FORK)}}}
def code : List Byte := {list(image)}
def live : Frame := ⟨env, code, {pc}, [], {before["memory"]}, [], 0⟩
def operands : Operands := ⟨{target}, {inp}, {ins}, {out}, {outs}, {tail}⟩
def cut : PhysicalCall .staticcall := ⟨code, {pc}, by decide +kernel⟩
def grownInput : List Byte :=
  (expand live.memory operands.inputOffset.toNat operands.inputSize.toNat).toOption.getD []
def place : Placement cfg journal live operands .staticcall where
  base := 2600
  code := GasObserver.childCode operands.destination
  resolution := 0
  checkpoint := warmAddress journal operands.destination
  inputMemory := grownInput
  outputMemory := ((expand grownInput operands.outputOffset.toNat operands.outputSize.toNat).toOption).getD []
  fork := rfl
  gasSchema := by decide +kernel
  messageSchema := by decide +kernel
  space := by decide +kernel
  known := by decide +kernel
  resolve := by
    have binding : executionCode cfg.fork journal operands.destination =
        (GasObserver.childCode operands.destination, 0, warmAddress journal operands.destination) := rfl
    exact binding
  input := rfl
  output := rfl
  depth := by decide +kernel
theorem child : GasObserver.Site cfg env operands.destination where
  schema := ⟨by decide +kernel, by decide +kernel, by decide +kernel,
    by decide +kernel, by decide +kernel⟩
  known := by decide +kernel
  ordinary := rfl
  depth := by decide +kernel
def policy : BudgetedChild place (EVM.State.run 6 cfg) :=
  GasObserver.policy child (warmAddress place.checkpoint operands.destination)
    (readBytes place.outputMemory operands.inputOffset.toNat operands.inputSize.toNat) 0

theorem exactBoundary (requested : Word) (gas : Nat) :
    CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal (cut.frame live operands requested gas) =
      .ok (budgetedOutcome place cut requested gas policy.reply) :=
  call_budgeted place policy cut requested gas

def resumed (requested : Word) (gas : Nat) : Option (Nat × Word × List Byte) := do
  let .inr (_, frame) ← (CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal
    (cut.frame live operands requested gas)).toOption | none
  some (frame.gas, frame.stack.headD 0, frame.returnData)

#print axioms exactBoundary
"""


def replay_boundary(image, fixture, executable, pc, gas):
    state = {**fixture, "gas": gas}
    before = heap_entry.observe(image, state, FORK, executable, TIMEOUT, pc)
    after = heap_entry.observe(image, state, FORK, executable, TIMEOUT, pc + 1)
    result = heap_entry.observe(image, state, FORK, executable, TIMEOUT)
    entry_proof.require(
        result[:2] == ["success", after["returndata"]]
        and int(after["stack"][0]) == 1
        and after["pcs"] == [*before["pcs"], pc],
        "the funded observer must return through the exact call continuation",
    )
    # This child spends fourteen gas and returns the GAS sample as a word.
    sampled = int.from_bytes(bytes(after["returndata"]))
    requested = int(before["stack"][0])
    parent_balance = after["gas"] + 14
    forwarded = min(requested, parent_balance - parent_balance // 64)
    entry_proof.require(sampled + 2 == forwarded, "Rust used a different child budget")
    return {
        "entry_gas": gas,
        "before": before,
        "after": after,
        "charged_before_forwarding": before["gas"] - parent_balance,
        "forwarded": forwarded,
        "observed": sampled,
        "result": result,
    }


def replay_underfunded(image, fixture, executable, pc, paid):
    prefix = paid["entry_gas"] - paid["before"]["gas"]
    fee = paid["charged_before_forwarding"]
    rows = []
    for supplied in (10, 11):
        state = {**fixture, "gas": prefix + fee + supplied}
        before = heap_entry.observe(image, state, FORK, executable, TIMEOUT, pc)
        after = heap_entry.observe(image, state, FORK, executable, TIMEOUT, pc + 1)
        entry_proof.require(
            before["gas"] == fee + supplied
            and int(before["stack"][0]) == 14
            and after["gas"] == 0
            and int(after["stack"][0]) == 0
            and after["returndata"] == []
            and after["pcs"] == [*before["pcs"], pc],
            "the caller must resume after its gas-reading child exhausts",
        )
        rows.append({"forwarded": supplied, "before": before, "after": after})
    return rows


def certify(directory, catalog, fixture, image, pc, rows, short):
    source = bindings(catalog, fixture, image, pc, rows[0]["before"])
    for index, row in enumerate(rows):
        before, after = row["before"], row["after"]
        source += f"""
theorem replays{index} : resumed {before["stack"][0]} {before["gas"]} =
    some ({after["gas"]}, {after["stack"][0]}, {after["returndata"]}) := by decide +kernel

#print axioms replays{index}
"""
    if not short:
        source += f"""
def sampledCut : PhysicalCut .staticcall :=
  ⟨code, {pc - 1}, by decide +kernel, by decide +kernel⟩

theorem exactSample (gas : Nat) :
    (FundedCallWindow.execute cfg (EVM.State.run 6 cfg) journal
        (sampledCut.frame live operands gas)).map CallPolicy.observe =
      .ok (if gas < 2 then CallPolicy.exhausted journal
        else budgetedOutcome place cut (BitVec.ofNat 256 (gas-2)) (gas-2) policy.reply) :=
  sampled_budgeted place policy sampledCut gas

#print axioms exactSample
"""
    else:
        old, new = (row["before"]["gas"] for row in rows)
        source += f"""
theorem cappedPair : ∃ left right,
    CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal (cut.frame live operands 14 {old}) = .ok left ∧
    CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal (cut.frame live operands 14 {new}) = .ok right ∧
    Refines left right := by
  apply budgeted_pair place policy policy cut cut 14 14 {old} {new} ⟨14,14⟩ ⟨14,14⟩
  · decide +kernel
  · decide +kernel
  · rfl
  · rfl
  · exact ⟨rfl, rfl, rfl⟩
  · decide +kernel

#print axioms cappedPair
"""
        old_short, new_short = (row["before"]["gas"] for row in short)
        source += f"""
theorem exhaustedPair : ∃ left right,
    CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal (cut.frame live operands 14 {old_short}) = .ok left ∧
    CallBudgetProfile.call cfg (EVM.State.run 6 cfg) journal (cut.frame live operands 14 {new_short}) = .ok right ∧
    Refines left right := by
  apply budgeted_pair place policy policy cut cut 14 14 {old_short} {new_short} ⟨10,10⟩ ⟨11,11⟩
  · decide +kernel
  · decide +kernel
  · rfl
  · rfl
  · exact GasObserver.underfunded_related child _ _ 0 10 11 (by decide) (by decide)
  · decide +kernel

#print axioms exhaustedPair
"""
    return checked_module(
        directory, "Observer", source, 2 + len(rows) + bool(short), timeout=TIMEOUT
    )


def check_artifact(directory, catalog, solar, replay, *, sampled):
    directory.mkdir(parents=True)
    source = directory / "Caller.sol"
    source.write_text(SOURCE if sampled else SOURCE.replace("gas()", "14"))
    contract, compiler = compile_fixture(solar, directory, source)
    image = bytes.fromhex(contract["bin-runtime"])
    pc = call_location(image)
    receipts = []
    for warm in (False, True):
        folder = directory / ("warm" if warm else "cold")
        folder.mkdir()
        fixture_path = folder / "world.json"
        fixture_path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "accounts": [
                        {"address": DESTINATION, "code": "0x" + CHILD.hex()},
                    ],
                    "warm_addresses": [DESTINATION] if warm else [],
                }
            )
        )
        fixture = world.read(fixture_path, str(solar), "exact")
        rows = [
            replay_boundary(image, fixture, replay, pc, gas) for gas in (30000, 30016)
        ]
        entry_proof.require(
            (rows[0]["observed"] != rows[1]["observed"]) == sampled
            and rows[0]["before"]["stack"][1:] == rows[1]["before"]["stack"][1:]
            and rows[0]["before"]["memory"] == rows[1]["before"]["memory"],
            "the child result must vary only for the uncapped request",
        )
        short = (
            [] if sampled else replay_underfunded(image, fixture, replay, pc, rows[0])
        )
        axioms = certify(folder, catalog, fixture, image, pc, rows, short)
        receipts.append(
            {"warm": warm, "axioms": axioms, "replays": rows, "underfunded": short}
        )
    return {
        "compiler": compiler,
        "image_sha256": digest(image),
        "pc": pc,
        "checks": receipts,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    solar, replay, directory = (
        args.solar.resolve(),
        args.replay.resolve(),
        args.output.resolve(),
    )
    directory.mkdir(parents=True)
    catalog = native.catalog(replay, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    report = {
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(replay.read_bytes()),
        "sampled": check_artifact(
            directory / "gas", catalog, solar, replay, sampled=True
        ),
        "capped": check_artifact(
            directory / "cap", catalog, solar, replay, sampled=False
        ),
    }
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(directory / "report.json")


if __name__ == "__main__":
    main()
