"""Check emitted permit success, invalid signature, and short recovery."""

import argparse
import json
from pathlib import Path

from check_call_budget_profiles import fixtures
from check_callback_metering import PROBE
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.PermitRecovery"
REVERT = 125
HEADER = f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.MeteredSample EVM.PermitRecovery EVM
set_option autoImplicit false
set_option quotPrecheck false
set_option maxRecDepth 65536
set_option maxHeartbeats 12000000
set_option Elab.async false
"""


def source(sample, pre_route, post_route):
    return f"""
attribute [cbv_opaque] image

def toRecovery : List Nat := {pre_route}
def toRevert : List Nat := {post_route}

theorem abi_invalid_permit (journal : Journal) (environment : World.Environment)
    (owner spender : Address) (value deadline : Word) (v : BitVec 8) (r s : Word)
    (probe gas fuel : Nat) (entryPlan failedPlan returnPlan : Plan)
    (site : Site tvWorldConfig entryPlan.journal entryPlan.frame)
    (resultTail : EVM.Stack)
    (checkedEntry : plan tvWorldConfig code {sample} toRecovery journal
      ⟨{{environment with input := calldata owner spender value deadline v r s}},image,0,[],[],[],probe⟩
      = some entryPlan)
    (checkedFailure : plan tvWorldConfig code {REVERT} toRevert
      (warmAddress entryPlan.journal 1) site.failed = some failedPlan)
    (checkedReturn : plan tvWorldConfig code {REVERT} toRevert
      (warmAddress entryPlan.journal 1) site.returned = some returnPlan)
    (failedCost : 47 < failedPlan.debit)
    (shape : returnPlan.frame.stack = 28 :: 4 :: resultTail)
    (room : resultTail.length ≤ 1024)
    (mem : expand returnPlan.frame.memory 28 4 = .ok returnPlan.frame.memory)
    (data : readBytes returnPlan.frame.memory 28 4 = [0xdd,0xaf,0xba,0xef])
    (word : gas < 2^256) :
    let start : Frame :=
      ⟨{{environment with input := calldata owner spender value deadline v r s}},image,0,[],[],[],gas⟩
    let execution := run (fuel+1+toRevert.length+2+toRecovery.length) tvWorldConfig journal start
    let minimum := 2+site.fee+3047
    let total := 2+site.fee+3000+returnPlan.debit
    if gas < entryPlan.debit+max minimum total then FlashEntry.OutOfGas execution
    else execution = .ok ⟨.reverted,[0xdd,0xaf,0xba,0xef],returnPlan.journal,
      gas-(entryPlan.debit+total),1+toRevert.length+2+toRecovery.length⟩ := by
  let start : Frame :=
    ⟨{{environment with input := calldata owner spender value deadline v r s}},image,0,[],[],[],probe⟩
  obtain ⟨_,found,entry⟩ := plan_sound tvWorldConfig code toRecovery {sample}
    journal start entryPlan rfl rfl checkedEntry
  have failImage : site.failed.code = image := found
  have returnImage : site.returned.code = image := found
  obtain ⟨_,_,failure⟩ := plan_sound tvWorldConfig code toRevert {REVERT}
    (warmAddress entryPlan.journal 1) site.failed failedPlan rfl failImage checkedFailure
  obtain ⟨pc,imageEq,revertPath⟩ := plan_sound tvWorldConfig code toRevert {REVERT}
    (warmAddress entryPlan.journal 1) site.returned returnPlan rfl returnImage checkedReturn
  have opcode : returnPlan.frame.code[returnPlan.frame.pc]? = some 0xfd := by
    rw [imageEq,returnImage,pc]; decide +kernel
  exact at_entry entry site failure failedCost fuel gas word (FlashEntry.Segment.metered revertPath)
    ⟨.reverted,[0xdd,0xaf,0xba,0xef],returnPlan.journal,0,0⟩
    (invalid_revert tvWorldConfig returnPlan.journal returnPlan.frame resultTail opcode
      (by decide +kernel) shape room mem data) (by omega)
#print axioms abi_invalid_permit
"""


def success_source(sample, route):
    stores, stop, paths = route
    first, second = stores
    definitions = "\n".join(
        f"def {name} : List Nat := {pcs}"
        for name, pcs in zip(("toNonce", "toAllowance", "toStop"), paths, strict=True)
    )
    return f"""
{definitions}

section Success
variable (journal : Journal) (environment : World.Environment)
variable (owner spender : Address) (value deadline : Word) (v : BitVec 8) (r s : Word)
variable (probe gas fuel : Nat) (entryPlan failedPlan noncePlan allowancePlan exitPlan : Plan)
variable (site : Site tvWorldConfig entryPlan.journal entryPlan.frame)
variable (nonce : Store tvWorldConfig noncePlan.journal noncePlan.frame code)
variable (allowance : Store tvWorldConfig allowancePlan.journal allowancePlan.frame code)
local notation "start" =>
  (⟨{{environment with input := calldata owner spender value deadline v r s}},image,0,[],[],[],probe⟩ : Frame)
local notation "afterRecovery" => (gas-entryPlan.debit-(2+site.fee+3000))
local notation "nonceGas" => (afterRecovery-noncePlan.debit)
local notation "allowanceGas" => (nonceGas-nonce.debit nonceGas-allowancePlan.debit)
local notation "tailDebit" =>
  (noncePlan.debit+(nonce.debit nonceGas+(allowancePlan.debit+(allowance.debit allowanceGas+exitPlan.debit))))
local notation "tailSteps" => ((((toStop.length+1)+toAllowance.length)+1)+toNonce.length)

theorem abi_valid_permit
    (checkedEntry : plan tvWorldConfig code {sample} toRecovery journal start = some entryPlan)
    (checkedFailure : plan tvWorldConfig code {REVERT} toRevert
      (warmAddress entryPlan.journal 1) site.failed = some failedPlan)
    (checkedNonce : plan tvWorldConfig code {first} toNonce
      (warmAddress entryPlan.journal 1) site.returned = some noncePlan)
    (checkedAllowance : plan tvWorldConfig code {second} toAllowance
      nonce.journalAfter nonce.frameAfter = some allowancePlan)
    (checkedExit : plan tvWorldConfig code {stop} toStop
      allowance.journalAfter allowance.frameAfter = some exitPlan)
    (failedCost : 47 < failedPlan.debit) (room : exitPlan.frame.stack.length ≤ 1024)
    (word : gas < 2^256) :
    let execution := run (fuel+1+tailSteps+2+toRecovery.length) tvWorldConfig journal {{start with gas}}
    let minimum := 2+site.fee+3047
    let total := 2+site.fee+3000+tailDebit
    if gas < entryPlan.debit+max minimum total then FlashEntry.OutOfGas execution
    else execution = .ok ⟨.success,[],exitPlan.journal,gas-(entryPlan.debit+total),
      1+tailSteps+2+toRecovery.length⟩ := by
  obtain ⟨_,entryImage,entry⟩ := plan_sound tvWorldConfig code toRecovery {sample}
    journal start entryPlan rfl rfl checkedEntry
  have failImage : site.failed.code = image := entryImage
  have returnImage : site.returned.code = image := entryImage
  obtain ⟨_,_,failure⟩ := plan_sound tvWorldConfig code toRevert {REVERT}
    (warmAddress entryPlan.journal 1) site.failed failedPlan rfl failImage checkedFailure
  obtain ⟨_,nonceImage,beforeNonce⟩ := plan_sound tvWorldConfig code toNonce {first}
    (warmAddress entryPlan.journal 1) site.returned noncePlan rfl returnImage checkedNonce
  have afterNonceImage : nonce.frameAfter.code = image := nonceImage.trans returnImage
  obtain ⟨_,allowanceImage,beforeAllowance⟩ := plan_sound tvWorldConfig code toAllowance {second}
    nonce.journalAfter nonce.frameAfter allowancePlan rfl afterNonceImage checkedAllowance
  have afterAllowanceImage : allowance.frameAfter.code = image := allowanceImage.trans afterNonceImage
  obtain ⟨stopPc,stopImage,finishing⟩ := plan_sound tvWorldConfig code toStop {stop}
    allowance.journalAfter allowance.frameAfter exitPlan rfl afterAllowanceImage checkedExit
  have opcode : exitPlan.frame.code[exitPlan.frame.pc]? = some 0 := by
    rw [stopImage,afterAllowanceImage,stopPc]; decide +kernel
  have tailPath := (FlashEntry.Segment.metered beforeNonce).append
    ((nonce.segment nonceGas).append ((FlashEntry.Segment.metered beforeAllowance).append
      ((allowance.segment allowanceGas).append (FlashEntry.Segment.metered finishing))))
  exact at_entry entry site failure failedCost fuel gas word tailPath
    ⟨.success,[],exitPlan.journal,0,0⟩
    (EVM.FlashRepayment.stop tvWorldConfig exitPlan.journal exitPlan.frame opcode (by decide +kernel) room)
    (by decide +kernel)
#print axioms abi_valid_permit
end Success
"""


def snapshot(name, fixture, state, pc, debit):
    return f"""
namespace {name}
def env : World.Environment := {world.environment_expression(fixture)}
def accounts : List Account := {world.accounts_expression(fixture)}
def journal : Journal := ⟨accounts,accounts,[{", ".join(world.warm_addresses(fixture, FORK))}],[],[],0⟩
def frame : Frame := ⟨env,image,{pc},[{", ".join(state["stack"])}],
  {state["memory"]},{state["returndata"]},{PROBE}⟩
set_option cbv.maxSteps 5000000 in
theorem debit :
    (plan tvWorldConfig code {REVERT} toRevert journal frame).map Plan.debit = some {debit} := by
  first | decide +kernel | cbv
#print axioms debit
end {name}
"""


def signed_snapshot(fixture, sample, stores, stop, cuts, charges, storage, log):
    first, second = stores
    address, topics, data = log
    returned, allowance = cuts
    nonce_route_debit, allowance_debit, nonce_debit = charges
    return f"""
namespace SignedSuccess
def env : World.Environment := {world.environment_expression(fixture)}
def accounts : List Account := {world.accounts_expression(fixture)}
def journal : Journal := ⟨accounts,accounts,[{", ".join(world.warm_addresses(fixture, FORK))}],
  [(env.address,{storage[0][0]})],[],0⟩
def returned : Frame := ⟨env,image,{sample + 2},[{", ".join(returned["stack"])}],
  {returned["memory"]},{returned["returndata"]},{PROBE}⟩
def allowance : Frame := ⟨env,image,{second},[{", ".join(allowance["stack"])}],
  {allowance["memory"]},{allowance["returndata"]},{PROBE}⟩

def store (world : Journal) (frame : Frame) : Option (Journal × Frame) :=
  match instructionWithImage tvWorldConfig world frame code.size ((code.get? frame.pc).getD 0)
    (code.immediate frame.pc) (fun target => (code.jumps 0).contains target.toNat) with
  | .ok (.next updated nextFrame) => some (updated, nextFrame)
  | _ => none

def observe : Option (Nat × Nat × Nat × List Word × List World.Log) := do
  let nonce ← plan tvWorldConfig code {first} toNonce journal returned
  let (afterNonce, nextNonce) ← store nonce.journal nonce.frame
  let (afterAllowance, nextAllowance) ← store afterNonce allowance
  let final ← plan tvWorldConfig code {stop} toStop afterAllowance nextAllowance
  let slots := (account final.journal env.address).storage
  return (nonce.debit,nonce.frame.gas-nextNonce.gas,allowance.gas-final.frame.gas,
    [{", ".join(f"slotsRead slots {key}" for key, _ in storage)}],final.journal.logs)

set_option cbv.maxSteps 5000000 in
theorem agrees :
    observe = some ({nonce_route_debit},{nonce_debit},{allowance_debit},[{", ".join(value for _, value in storage)}],
      [⟨{address},[{", ".join(topics)}],{data}⟩]) := by
  first | decide +kernel | cbv
#print axioms agrees
end SignedSuccess
"""


def inspect(image, sample, variant, replay, valid):
    ample = variant["gas"]

    def at(pc, gas=ample):
        return heap_entry.observe(
            image, {**variant, "gas": gas}, FORK, replay, 30, pc=pc
        )

    entry = at(sample)
    cost = ample - entry["gas"]
    funding = cost + 3149
    short = at(sample + 2, funding - 1)
    assert short["gas"] == 47 and short["stack"][0] == "0" and not short["returndata"]
    assert at(None, funding - 1)[:3] == ["out-of-gas", [], 0]
    assert at(sample + 2, funding)["stack"][0] == "1"
    if valid:
        result = at(None)
        assert result[:2] == ["success", []]
        stop = {1542: 1617, 1473: 1549}[sample]
        end = at(stop)
        returned = at(sample + 2)
        route = end["pcs"][end["pcs"].index(sample + 1) + 1 :]
        indexes = [i for i, pc in enumerate(route) if image[pc] == 0x55]
        first, second = indexes
        nonce, after_nonce, allowance = [
            at(route[i]) for i in (first, first + 1, second)
        ]
        threshold = ample - result[2]
        tail_debit = returned["gas"] - end["gas"]
        assert threshold == cost + 3102 + tail_debit
        (storage,) = (row[4] for row in result[4] if row[0] == variant["address"])
        slots = dict(storage)
        nonce_slot, allowance_slot = nonce["stack"][0], allowance["stack"][0]
        storage = [(slot, slots[slot]) for slot in (nonce_slot, allowance_slot)]
        (log,) = result[5]
        for gas in range(threshold - 1, threshold + 2):
            expected = (
                ["out-of-gas", [], 0]
                if gas < threshold
                else ["success", [], gas - threshold]
            )
            assert at(None, gas)[:3] == expected
        return {
            "funding": funding,
            "success": threshold,
            "entry_debit": cost,
            "tail_debit": tail_debit,
            "stores": [route[first], route[second]],
            "stop": stop,
        }, (
            [route[first], route[second]],
            stop,
            [route[:first], route[first + 1 : second], route[second + 1 :]],
            short,
            (returned, allowance),
            (
                returned["gas"] - nonce["gas"],
                allowance["gas"] - end["gas"],
                nonce["gas"] - after_nonce["gas"],
            ),
            storage,
            log,
        )
    funded = at(sample + 2)
    end = at(REVERT)
    assert end["stack"][:2] == ["28", "4"]
    assert end["memory"][28:32] == [0xDD, 0xAF, 0xBA, 0xEF]
    mid = end["pcs"][end["pcs"].index(sample + 1) + 1 :]
    debit = funded["gas"] - end["gas"]
    assert debit == 51
    threshold = cost + 3102 + debit
    for gas in range(funding - 2, threshold + 2):
        expected = (
            ["out-of-gas", [], 0]
            if gas < threshold
            else [
                "revert",
                [0xDD, 0xAF, 0xBA, 0xEF],
                gas - threshold,
            ]
        )
        assert at(None, gas)[:3] == expected
    return {"funding": funding, "invalid_revert": threshold, "suffix": debit}, (
        entry["pcs"],
        mid,
        short,
        funded,
        debit,
    )


def check(args, side, image, sample, fixture):
    rows = {}
    for name, variant in fixtures(fixture, True):
        row, evidence = inspect(
            image, sample, variant, args.replay, name == "signed-permit"
        )
        rows[name] = row
        if name == "v27-r0-s1":
            pre, post, fail, ret, debit = evidence
            body = source(sample, pre, post)
            body += snapshot("ShortRecovery", variant, fail, sample + 2, debit)
            body += snapshot("FundedRecovery", variant, ret, sample + 2, debit)
        if name == "signed-permit":
            stores, stop, paths, short, returned, charges, storage, log = evidence
            success = success_source(sample, (stores, stop, paths))
            success += snapshot("SignedShortRecovery", variant, short, sample + 2, 51)
            success += signed_snapshot(
                variant, sample, stores, stop, returned, charges, storage, log
            )
    lean = (
        HEADER
        + entry_proof.image_definitions(image)
        + world.configuration(str(args.compiler), FORK, fixture, 30, args.replay)
        + body
        + success
    )
    result = entry_proof.lean(args.output, "PermitAbi" + side.title(), lean, TIMEOUT)
    (args.output / f"{side}.log").write_text(result.stdout + result.stderr)
    checked = entry_proof.success(result, side)
    entry_proof.check_axioms(checked.splitlines(), 6)
    print(checked, flush=True)
    return {
        "proof_sha256": digest(lean.encode()),
        "runtime_sha256": digest(image),
        "replays": rows,
        "axioms": checked.splitlines(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("world", "output", "compiler", "replay"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    fixture = world.read(args.world / "world.json", str(args.compiler), "exact")
    manifest = json.loads((args.world / "physical-calls.json").read_text())
    images = {}
    checks = {}
    for side, capture in manifest.items():
        if (
            side in {"", ".", ".."}
            or "/" in side
            or "\\" in side
            or Path(side).is_absolute()
        ):
            raise SystemExit(f"invalid permit manifest side {side!r}")
        (contract,) = json.loads((args.world / side / "combined.json").read_text())[
            "contracts"
        ].values()
        image = bytes.fromhex(contract["bin-runtime"])
        assert digest(image) == capture["runtime_sha256"]
        images[side] = image
        checks[side] = check(args, side, image, capture["calls"][0]["pc"] - 1, fixture)
    pairs = {}
    signed = None
    for name, variant in fixtures(fixture, True):
        old = checks["before"]["replays"][name]["funding"]
        new = checks["after"]["replays"][name]["funding"]
        rows = []
        for gas in range(new, old):
            state = {**variant, "gas": gas}
            a, b = [
                heap_entry.observe(images[side], state, FORK, args.replay, 30)
                for side in ("before", "after")
            ]
            assert a[:3] == ["out-of-gas", [], 0]
            rows.append({"gas": gas, "source": a[:3], "candidate": b[:3]})
        pairs[name] = rows
        if name == "signed-permit":
            threshold = checks["before"]["replays"][name]["success"]
            a, b = [
                heap_entry.observe(
                    images[side], {**variant, "gas": threshold}, FORK, args.replay, 30
                )
                for side in ("before", "after")
            ]
            assert a[:2] == b[:2] == ["success", []]
            assert a[3:] == b[3:] and a[2] == 0 and b[2] == 28
            signed = {"gas": threshold, "source": a, "candidate": b}
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "fork": FORK,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "runtimes": checks,
        "mixed_funding": pairs,
        "signed_observation": signed,
    }
    (args.output / "permit-abi.json").write_text(json.dumps(receipt, indent=2) + "\n")


if __name__ == "__main__":
    main()
