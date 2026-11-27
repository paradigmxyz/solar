"""Certify repayment and the parent exit from Morpho's callback return."""

import argparse
import json
from pathlib import Path

from check_call_budget_profiles import TOKEN, fixtures
from check_callback_metering import PROBE
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.FlashRepayment"
HEADER = f"""import {MODULE}
import SolarTV.EVMIR.Transforms.MeteredSample
open SolarTV EvmRules Execution EVM.State EVM.MeteredSample EVM.FlashRepayment MIR.CallHandoff
set_option autoImplicit false
set_option maxRecDepth 65536
set_option maxHeartbeats 12000000
set_option Elab.async false
"""


def source(callback_pc, repay_pc, stop_pc, pre_route, post_route):
    return f"""
attribute [cbv_opaque] image

def toRepayment : List Nat := {pre_route}
def toStop : List Nat := {post_route}

def tokenSite (journal : Journal) (frame : Frame) (offset size : Word) (tail : EVM.Stack)
    (imageEq : frame.code = image) (pc : frame.pc = {repay_pc})
    (shape : frame.stack = [13107,0,offset,size,0,0] ++ tail)
    (room : tail.length+6 < 1024) (depth : frame.environment.depth < 1024)
    (input : expand frame.memory offset.toNat size.toNat = .ok frame.memory)
    (output : expand frame.memory 0 0 = .ok frame.memory)
    (tokenCode : (account journal 13107).code = CallRefinement.returnTrueCode) :
    Site tvWorldConfig journal frame where
  request := ⟨0,13107,offset,size⟩
  tail := tail
  fork := rfl
  known := rfl
  gasSchema := by decide +kernel
  callSchema := by decide +kernel
  sizeSchema := by decide +kernel
  push := by decide +kernel
  zero := by decide +kernel
  store := by decide +kernel
  returnOp := by decide +kernel
  gasOp := by rw [imageEq,pc]; decide +kernel
  callOp := by rw [imageEq,pc]; decide +kernel
  sizeOp := by rw [imageEq,pc]; decide +kernel
  shape := shape
  room := room
  depth := depth
  input := input
  output := output
  code := tokenCode
  ordinary := by
    change precompile .cancun 13107 = false
    decide +kernel

theorem callback_exit (journal : Journal) (frame : Frame) (pre post : Plan)
    (checkedPre : plan tvWorldConfig code {repay_pc} toRepayment journal
      {{frame with pc := {callback_pc}, code := image}} = some pre)
    (site : Site tvWorldConfig pre.journal pre.frame)
    (checkedPost : plan tvWorldConfig code {stop_pc} toStop
      (entered site.request pre.journal) site.returned = some post)
    (room : post.frame.stack.length ≤ 1024)
    (fuel gas : Nat) (word : gas < 2^256) :
    let debit := pre.debit+site.debit+post.debit
    let execution := run (fuel+1+toStop.length+8+toRepayment.length)
      tvWorldConfig journal {{frame with pc := {callback_pc}, code := image, gas}}
    if gas < debit then
      ∃ result, execution = .ok result ∧ result.stop = .outOfGas ∧ result.data = [] ∧ result.gas = 0
    else
      execution = .ok ⟨.success,[],post.journal,gas-debit,1+toStop.length+8+toRepayment.length⟩ := by
  obtain ⟨_, repayImage, pricedPre⟩ := plan_sound tvWorldConfig code toRepayment
    {repay_pc} journal {{frame with pc := {callback_pc}, code := image}} pre rfl rfl checkedPre
  have returnedImage : site.returned.code = image := repayImage
  obtain ⟨stopPc, stopImage, pricedPost⟩ := plan_sound tvWorldConfig code toStop {stop_pc}
    (entered site.request pre.journal) site.returned post rfl returnedImage checkedPost
  have halt : post.frame.code[post.frame.pc]? = some 0 := by
    rw [stopPc, stopImage, returnedImage]
    decide +kernel
  exact parent_exit pricedPre site pricedPost
    (stop tvWorldConfig post.journal post.frame halt (by decide +kernel) room) fuel gas word

#print axioms tokenSite
#print axioms callback_exit
"""


def concrete(name, fixture, state, start, last, route, debit):
    warm = ", ".join(world.warm_addresses(fixture, FORK))
    return f"""
namespace {name}
def env : World.Environment := {world.environment_expression(fixture)}
def accounts : List Account := {world.accounts_expression(fixture)}
def journal : Journal := ⟨accounts,accounts,[13107,{warm}],[],[],0⟩
def frame : Frame := ⟨env,image,{start},[{", ".join(state["stack"])}],
  {state["memory"]},{state["returndata"]},{PROBE}⟩
set_option cbv.maxSteps 5000000 in
theorem debit :
    (plan tvWorldConfig code {last} {route} journal frame).map Plan.debit =
      some {debit} := by first | decide +kernel | cbv
#print axioms debit
end {name}
"""


def inspect_route(image, capture, fixture, replay):
    gas = fixture["gas"]

    def at(pc, balance=gas):
        return heap_entry.observe(
            image, {**fixture, "gas": balance}, FORK, replay, 30, pc=pc
        )

    callback = capture["calls"][1]["pc"]
    call = capture["calls"][2]["pc"]
    start, repay, returned = at(callback + 1), at(call - 1), at(call + 1)
    internal_return = int(returned["stack"][1])
    assert image[internal_return : internal_return + 2] == bytes([0x5B, 0])
    finish = internal_return + 1
    stop = at(finish)
    pre = repay["pcs"][repay["pcs"].index(callback) + 1 :]
    post = stop["pcs"][stop["pcs"].index(call) + 1 :]
    pre_debit, post_debit = start["gas"] - repay["gas"], returned["gas"] - stop["gas"]
    child_debit = repay["gas"] - returned["gas"]
    assert child_debit == 118
    expected_input = (
        bytes.fromhex("23b872dd")
        + int(fixture["caller"]).to_bytes(32, "big")
        + int(fixture["address"]).to_bytes(32, "big")
        + bytes(fixture["calldata"][36:68])
    )
    destination, value, offset, size, out, count = map(int, repay["stack"][:6])
    assert (destination, value, out, count) == (TOKEN[1], 0, 0, 0)
    assert bytes(repay["memory"][offset : offset + size]) == expected_input
    prefix = gas - start["gas"]
    threshold = prefix + pre_debit + child_debit + post_debit
    budgets = {
        prefix,
        prefix + pre_debit - 1,
        prefix + pre_debit,
        prefix + pre_debit + 101,
        prefix + pre_debit + 102,
        prefix + pre_debit + child_debit - 1,
        prefix + pre_debit + child_debit,
        threshold - 1,
        threshold,
        threshold + 1,
        gas,
    }
    rows = []
    for budget in sorted(budgets):
        first = at(callback + 1, budget)
        assert first["gas"] == budget - prefix
        result = at(None, budget)
        if budget < threshold:
            assert result[:3] == ["out-of-gas", [], 0] and result[-1] == []
        else:
            assert result[:3] == ["success", [], budget - threshold]
            assert result[3:] == at(None)[3:]
        if budget in (
            prefix + pre_debit + child_debit - 1,
            prefix + pre_debit + child_debit,
        ):
            ret = at(call + 1, budget)
            paid = budget == prefix + pre_debit + child_debit
            assert ret["stack"][0] == str(int(paid)) and ret["gas"] == 0
            assert ret["returndata"] == ([0] * 31 + [1] if paid else [])
        rows.append({"gas": budget, "status": result[0], "remaining": result[2]})
    return (
        {
            "start": callback + 1,
            "repayment_gas": call - 1,
            "stop": finish,
            "pre_route": pre,
            "post_route": post,
            "pre_debit": pre_debit,
            "repayment_debit": child_debit,
            "post_debit": post_debit,
            "root_threshold": threshold,
            "rust": rows,
        },
        start,
        returned,
    )


def check(args, side, capture, fixture):
    (compiled,) = json.loads((args.world / side / "combined.json").read_text())[
        "contracts"
    ].values()
    image = bytes.fromhex(compiled["bin-runtime"])
    runtime_hash = digest(image)
    assert runtime_hash == capture["runtime_sha256"]
    header = (
        HEADER
        + entry_proof.image_definitions(image)
        + world.configuration(str(args.compiler), FORK, fixture, 30, args.replay)
    )
    rows = {}
    for label, variant in fixtures(fixture, False):
        row, start, returned = inspect_route(image, capture, variant, args.replay)
        rows[label] = row
        if label == "amount37-bytes3":
            lean = header + source(
                row["start"],
                row["repayment_gas"],
                row["stop"],
                row["pre_route"],
                row["post_route"],
            )
            lean += concrete(
                "Preparation",
                variant,
                start,
                row["start"],
                row["repayment_gas"],
                "toRepayment",
                row["pre_debit"],
            )
            lean += concrete(
                "Exit",
                variant,
                returned,
                row["repayment_gas"] + 2,
                row["stop"],
                "toStop",
                row["post_debit"],
            )
    print(
        f"{side}: replayed {sum(len(row['rust']) for row in rows.values())} thresholds",
        flush=True,
    )
    result = entry_proof.lean(
        args.output, "MorphoRepayment" + side.title(), lean, TIMEOUT
    )
    (args.output / f"{side}.log").write_text(result.stdout + result.stderr)
    checked = entry_proof.success(result, side)
    entry_proof.check_axioms(checked.splitlines(), 4)
    print(checked, flush=True)
    return {
        "runtime_sha256": runtime_hash,
        "proof_sha256": digest(lean.encode()),
        "axioms": checked.splitlines(),
        "routes": rows,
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
    runtimes = {
        side: check(args, side, manifest[side], fixture) for side in ("before", "after")
    }
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "fork": FORK,
        "runtimes": runtimes,
    }
    (args.output / "flash-repayment.json").write_text(
        json.dumps(receipt, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
