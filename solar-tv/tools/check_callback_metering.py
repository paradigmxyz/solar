"""Check the priced callback prefix and the emitted no-code revert."""

import argparse
import json
from pathlib import Path

from check_call_budget_profiles import BORROWER, fixtures
from check_callback_sample import SAMPLE_PCS, callback_route
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.Transforms.MeteredSample"
REVERT_PC = 0x74
PROBE = 500_000
HEADER = f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.MeteredSample
set_option autoImplicit false
set_option maxRecDepth 65536
set_option maxHeartbeats 12000000
set_option Elab.async false
"""


def source(sample_pc, call_pc, fallthrough, guard):
    return f"""
attribute [cbv_opaque] image

def toCall : List Nat := {fallthrough}
def toRevert : List Nat := {guard}

theorem callback (journal : Journal) (env : World.Environment) (stack : EVM.Stack)
    (memory returnData : List Byte) (gas probe work : Nat) (schedule : Plan)
    (space : stack.length < 1024)
    (checked : let before : Frame := ⟨env,image,{sample_pc},stack,memory,returnData,gas⟩
      plan tvWorldConfig code {call_pc} toCall journal
        {{(EVM.MessageBoundary.afterGas before) with gas := probe}} = some schedule) :
    let before : Frame := ⟨env,image,{sample_pc},stack,memory,returnData,gas⟩
    schedule.frame.pc = {call_pc} ∧
      if gas < 2+schedule.debit then
        ∃ result, run (work+toCall.length+1) tvWorldConfig journal before = .ok result ∧
          result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
      else
        run (work+toCall.length+1) tvWorldConfig journal before = (do
          let result ← run work tvWorldConfig schedule.journal
            {{schedule.frame with gas := gas-2-schedule.debit}}
          return {{result with work := result.work+toCall.length+1}}) :=
  run_exact tvWorldConfig code toCall {call_pc} journal _ schedule probe work rfl rfl
    (by change image[{sample_pc}]? = some 0x5a; decide +kernel)
    (by decide +kernel) space checked

theorem meteredGuard (journal : Journal) (env : World.Environment) (stack : EVM.Stack)
    (memory returnData : List Byte) (gas probe work : Nat) (schedule : Plan)
    (tail : EVM.Stack) (space : stack.length < 1024) (room : tail.length ≤ 1024)
    (shape : schedule.frame.stack = 0 :: 0 :: tail)
    (bounded : schedule.frame.memory.length ≤ 65536)
    (checked : let before : Frame := ⟨env,image,{sample_pc},stack,memory,returnData,gas⟩
      plan tvWorldConfig code {REVERT_PC} toRevert journal
        {{(EVM.MessageBoundary.afterGas before) with gas := probe}} = some schedule) :
    let before : Frame := ⟨env,image,{sample_pc},stack,memory,returnData,gas⟩
    if gas < 2+schedule.debit then
      ∃ result, run (work+1+toRevert.length+1) tvWorldConfig journal before = .ok result ∧
        result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else
      run (work+1+toRevert.length+1) tvWorldConfig journal before =
        .ok ⟨.reverted,[],schedule.journal,gas-2-schedule.debit,1+toRevert.length+1⟩ := by
  let before : Frame := ⟨env,image,{sample_pc},stack,memory,returnData,gas⟩
  obtain ⟨pc,codeEq,_⟩ := plan_sound tvWorldConfig code toRevert {REVERT_PC} journal
    {{(EVM.MessageBoundary.afterGas before) with gas := probe}} schedule rfl rfl checked
  have revertOpcode : schedule.frame.code[schedule.frame.pc]? = some 0xfd := by
    rw [pc, codeEq]
    change image[{REVERT_PC}]? = some 0xfd
    decide +kernel
  exact guard_exit tvWorldConfig code toRevert {REVERT_PC} journal before schedule probe work rfl rfl
    (by change image[{sample_pc}]? = some 0x5a; decide +kernel)
    (by decide +kernel) space checked
    (empty_revert tvWorldConfig schedule.journal schedule.frame tail revertOpcode
      (by decide +kernel) shape room bounded)

#print axioms callback
#print axioms meteredGuard
"""


def without_borrower(fixture):
    return {
        **fixture,
        "accounts": [
            {**account, "code": []}
            if int(account["address"]) == BORROWER[1]
            else account
            for account in fixture["accounts"]
        ],
    }


def measure(image, fixture, replay, sample_pc, target, route, reverts):
    def at(gas, pc=None):
        return heap_entry.observe(
            image, {**fixture, "gas": gas}, FORK, replay, 30, pc=pc
        )

    ample = fixture["gas"]
    sample = at(ample, sample_pc)
    reached = at(ample, target)
    assert reached["pcs"][-(len(route) + 1) :] == [sample_pc, *route]
    local = sample["gas"] - reached["gas"]
    prefix = ample - sample["gas"]
    boundary = prefix + local
    rows = []
    for budget in (prefix, prefix + 1, boundary - 1, boundary, boundary + 1, ample):
        start = at(budget, sample_pc)
        assert start["gas"] == budget - prefix
        if budget < boundary:
            try:
                at(budget, target)
            except Unsupported as error:
                assert "probe was not reached (OutOfGas)" in str(error), error
            else:
                raise AssertionError("underfunded callback prefix reached its target")
            assert at(budget)[:3] == ["out-of-gas", [], 0]
            gas_left = None
        else:
            end = at(budget, target)
            assert end["pcs"][-(len(route) + 1) :] == [sample_pc, *route]
            gas_left = end["gas"]
            assert gas_left == budget - boundary
            if reverts:
                assert end["stack"][:2] == ["0", "0"]
                assert at(budget)[:3] == ["revert", [], gas_left]
        rows.append(
            {"root_gas": budget, "sample_gas": start["gas"], "target_gas": gas_left}
        )
    return {
        "debit": local,
        "target": target,
        "threshold": boundary,
        "rows": rows,
    }, sample


def concrete_source(name, fixture, sample, sample_pc, label, target, debit):
    accounts = world.accounts_expression(fixture)
    warm = ", ".join(world.warm_addresses(fixture, FORK))
    env = world.environment_expression(fixture)
    stack = ", ".join(sample["stack"])
    return f"""
namespace {name}
def env : World.Environment := {env}
def accounts : List Account := {accounts}
def journal : Journal := ⟨accounts,accounts,[{warm}],[],[],0⟩
def before : Frame := ⟨env,image,{sample_pc},[{stack}],{sample["memory"]},
  {sample["returndata"]},{sample["gas"]}⟩

set_option cbv.maxSteps 5000000 in
theorem debit :
    (plan tvWorldConfig code {target} {label} journal
      {{(EVM.MessageBoundary.afterGas before) with gas := {PROBE}}}).map Plan.debit =
      some {debit - 2} := by first | decide +kernel | cbv
#print axioms debit
end {name}
"""


def check_side(args, side, capture, fixture):
    location = args.world / side.lower() / "combined.json"
    (compiled,) = json.loads(location.read_text())["contracts"].values()
    image = bytes.fromhex(compiled["bin-runtime"])
    fingerprint = digest(image)
    assert fingerprint == capture["runtime_sha256"]
    sample_pc = SAMPLE_PCS[side]
    call_pc = capture["calls"][1]["pc"]
    fallthrough = callback_route(image, sample_pc, call_pc)[1:]
    branch = next(i for i, pc in enumerate(fallthrough) if image[pc] == 0x57)
    assert image[fallthrough[branch] - 2 : fallthrough[branch]] == bytes([0x60, 0x71])
    assert image[0x71 : REVERT_PC + 1] == bytes.fromhex("5b5f5ffd")
    guard = [*fallthrough[: branch + 1], 0x71, 0x72, 0x73]

    lean = (
        HEADER
        + entry_proof.image_definitions(image)
        + world.configuration(str(args.compiler), FORK, fixture, 30, args.replay)
        + source(sample_pc, call_pc, fallthrough, guard)
    )
    rows = {}
    for label, variant in fixtures(fixture, False):
        for name, state, pcs, target in (
            ("Callback", variant, fallthrough, call_pc),
            ("Revert", without_borrower(variant), guard, REVERT_PC),
        ):
            row, sample = measure(
                image, state, args.replay, sample_pc, target, pcs, name == "Revert"
            )
            rows.setdefault(label, {})[name] = row
            if label == "amount37-bytes3":
                lean += concrete_source(
                    name,
                    state,
                    sample,
                    sample_pc,
                    "toCall" if name == "Callback" else "toRevert",
                    target,
                    row["debit"],
                )
    print(f"{side}: replayed both routes for {len(rows)} inputs", flush=True)
    result = entry_proof.lean(args.output, "MorphoMetered" + side, lean, TIMEOUT)
    (args.output / (side.lower() + ".log")).write_text(result.stdout + result.stderr)
    checked = entry_proof.success(result, side)
    entry_proof.check_axioms(checked.splitlines(), 4)
    print(checked, flush=True)
    return {
        "runtime_sha256": fingerprint,
        "proof_sha256": digest(lean.encode()),
        "sample_pc": sample_pc,
        "call_pc": call_pc,
        "routes": rows,
        "axioms": checked.splitlines(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("world", "output", "compiler", "replay"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    manifest = json.loads((args.world / "physical-calls.json").read_text())
    fixture = world.read(args.world / "world.json", str(args.compiler), "exact")
    results = {
        side: check_side(args, side, manifest[side.lower()], fixture)
        for side in SAMPLE_PCS
    }
    assert audit.semantics() == semantics
    report = {
        "semantics": semantics,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "fork": FORK,
        "runtimes": results,
    }
    (args.output / "callback-metering.json").write_text(
        json.dumps(report, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
