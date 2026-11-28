"""Certify Morpho's non-adjacent GAS-to-CALL stack flow and replay it in Rust."""

import argparse
import json
from pathlib import Path

from check_call_budget_profiles import (
    BORROWER,
    HEADER,
    fixtures,
    memory_charge,
    profile_source,
    replay_profile,
)
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.SampledRequest"
PAIR_MODULE = "SolarTV.EVMIR.Transforms.FlashCallbackPair"
SAMPLE_PCS = {"Before": 6572, "After": 6397}
STEPS = 64


def source_for_side(side, sample_pc, call_pc):
    return f"""
theorem carried{side} :
    SampledRequest.project tvWorldConfig {side}.code {STEPS} {sample_pc + 1} 0 =
      some ({call_pc},0) := by decide +kernel

theorem callback{side} (start sampledWorld endWorld : Journal)
    (before sampled last : Frame) (request offset size : Word) (tail : EVM.Stack)
    (inputMemory outputMemory : List Byte) (fuel : Nat)
    (beforeImage : before.code = {side}.image) (samplePc : before.pc = {sample_pc})
    (sampleRoom : before.stack.length < 1024) (gasWord : before.gas < 2^256)
    (executed : instruction tvWorldConfig start before = .ok (.next sampledWorld sampled))
    (trace : SampledRequest.Fallthrough tvWorldConfig {side}.code
      {STEPS} sampledWorld sampled endWorld last)
    (shape : last.stack = request :: 8738 :: 0 :: offset :: size :: 0 :: 0 :: tail)
    (room : tail.length+6 < 1024) (depth : last.environment.depth < 1024)
    (codeEq : (account endWorld 8738).code = [0])
    (input : expand last.memory offset.toNat size.toNat = .ok inputMemory)
    (output : expand inputMemory 0 0 = .ok outputMemory) :
    let place := Callback.placement (journal := endWorld) (live := last)
      (inputOffset := offset) (inputSize := size) (outputOffset := 0) (outputSize := 0)
      (tail := tail) (inputMemory := inputMemory) (outputMemory := outputMemory)
      (room := room) (depth := depth) (codeEq := codeEq) (input := input) (output := output)
    let cut := Callback.Callback{side}
    let request := BitVec.ofNat 256 (before.gas-2)
    let reply : MessageOutcome := ⟨1,[],warmAddress (warmAddress endWorld 8738) 8738,0,1⟩
    CallBudgetProfile.call tvWorldConfig (run (fuel+6) tvWorldConfig) endWorld last =
      .ok (CallBudgetProfile.outcome place cut request last.gas 0 reply) ∧
      min request.toNat (cap (last.gas-place.debit)) = cap (last.gas-place.debit) := by
  have fetched : {side}.code.get? before.pc = some 0x5a := by
    rw [samplePc]
    decide +kernel
  obtain ⟨pc,word,image,gas⟩ := SampledRequest.reaches tvWorldConfig {side}.code {STEPS} {call_pc}
    start sampledWorld endWorld before sampled last beforeImage fetched
    (by decide +kernel) sampleRoom executed trace (by rw [samplePc]; exact carried{side})
  dsimp only
  refine ⟨SampledRequest.call_after_sample _ (Callback.policyFor (journal := endWorld)
    (live := last) (inputOffset := offset) (inputSize := size) (outputOffset := 0) (outputSize := 0)
    (tail := tail) (inputMemory := inputMemory) (outputMemory := outputMemory)
    (room := room) (depth := depth) (codeEq := codeEq) (input := input) (output := output)
    (fuel := fuel)) Callback.Callback{side} request _ image pc shape word, ?_⟩
  exact SampledRequest.forwarded_cap _ _ _ gasWord gas
#print axioms callback{side}
"""


def paired_source(call_pcs):
    before, after = (SAMPLE_PCS[side] for side in ("Before", "After"))
    old_call, new_call = (call_pcs[side] for side in ("Before", "After"))
    return f"""
namespace Paired
open FallthroughPricing FlashCallbackPair MIR.CallHandoff

def reflected := Tape.bind Before.code After.code {old_call} {new_call} {STEPS} {before + 1} {after + 1}
theorem binds : reflected.isSome = true := by decide +kernel
def tape := reflected.get binds

def discover (journal : Journal) (start : Frame) (probe : Nat) :=
  tape.replay tvWorldConfig rfl journal (probeFrame start probe) 0

theorem returned (journal : Journal) (start : Frame) (probe : Nat)
    (checked : FallthroughPricing.Prefix tvWorldConfig Before.code After.code journal
       (probeFrame start probe) {before + 1} {after + 1} {old_call} {new_call} {STEPS} 0)
    (top : checked.lastSlot = 0) (request : Request) (tail : EVM.Stack)
    (sampleRoom : start.stack.length < 1024)
    (shape : checked.last.stack = request.gas :: (request.args ++ tail))
    (room : tail.length ≤ 1017) (depth : checked.last.environment.depth < 1024)
    (input : expand checked.last.memory request.offset.toNat request.length.toNat = .ok checked.last.memory)
    (output : expand checked.last.memory 0 0 = .ok checked.last.memory)
    (child : (destination request checked.journal).bytes = [0])
    (ordinary : precompile .cancun (request.destination.setWidth 160) = false) :
    let world := entered request checked.journal
    let parent := resumed checked.last tail
    let cost := 2+(checked.debit+charge tvWorldConfig request checked.journal)
    SuccessBudget.Path tvWorldConfig journal (relocate start Before.image {before}) world
       (relocate parent Before.image {old_call + 1}) {STEPS + 3} 0 cost cost ∧
    SuccessBudget.Path tvWorldConfig journal (relocate start After.image {after}) world
       (relocate parent After.image {new_call + 1}) {STEPS + 3} 0 cost cost :=
  throughStop (oldSample := {before}) (newSample := {after}) checked top request tail
    rfl rfl (by decide +kernel) (by decide +kernel) (by decide +kernel)
    (by decide +kernel) (by decide +kernel) (by decide +kernel) (by decide +kernel)
    sampleRoom shape room depth input output child ordinary

#print axioms binds
#print axioms returned
end Paired
"""


def replay_paired_callback(images, call_pcs, fixture, replay):
    """Compare the physical prefix and resumed parent across the emitted images."""
    cuts = {}
    for side, image in images.items():
        pcs = (SAMPLE_PCS[side], call_pcs[side], call_pcs[side] + 1)
        start, call, resumed = [
            heap_entry.observe(image, fixture, FORK, replay, 30, pc=pc) for pc in pcs
        ]
        assert int(call["stack"][0]) == start["gas"] - 2
        cuts[side] = (start, call, resumed)

    before, after = (cuts[side] for side in ("Before", "After"))
    for index in range(3):
        for field in ("memory", "returndata"):
            assert before[index][field] == after[index][field]
        skip = int(index == 1)
        assert before[index]["stack"][skip:] == after[index]["stack"][skip:]
    before_debit = before[0]["gas"] - before[2]["gas"]
    after_debit = after[0]["gas"] - after[2]["gas"]
    assert before_debit == after_debit
    return {
        "debit": before_debit,
        "sampled_words": [int(cut[1]["stack"][0]) for cut in (before, after)],
        "copy_bytes": int(before[1]["stack"][4]),
    }


def changed_slot_control(image, fixture, replay, gas_pc, call_pc):
    changed = bytearray(image)
    assert changed[call_pc - 1] == 0x96
    changed[call_pc - 1] = 0x95

    def observe(code, pc):
        return heap_entry.observe(code, fixture, FORK, replay, 30, pc=pc)

    original_sample = observe(image, gas_pc)["gas"] - 2
    changed_sample = observe(changed, gas_pc)["gas"] - 2
    original_word = int(observe(image, call_pc)["stack"][0])
    changed_word = int(observe(changed, call_pc)["stack"][0])
    assert (
        original_word == original_sample == changed_sample
        and changed_word != changed_sample
    )
    return bytes(changed[gas_pc : call_pc + 1]), {
        "pc": call_pc - 1,
        "original_opcode": "SWAP7",
        "changed_opcode": "SWAP6",
        "original_word": original_word,
        "changed_word": changed_word,
    }


def callback_route(image, sample_pc, call_pc):
    pcs = []
    pc = sample_pc
    for _ in range(STEPS + 1):
        pcs.append(pc)
        opcode = image[pc]
        pc += 1 + (opcode - 0x5F if 0x60 <= opcode <= 0x7F else 0)
    assert pc == call_pc
    return pcs


def forwarded_control(image, fixture, replay, call_pc):
    # Read the actual child balance without changing the callback's ABI.
    # GAS; PUSH0; MSTORE; PUSH1 32; PUSH0; RETURN.
    probe = list(bytes.fromhex("5a5f5260205ff3"))
    fixture = {
        **fixture,
        "accounts": [
            {**account, "code": probe}
            if int(account["address"]) == BORROWER[1]
            else account
            for account in fixture["accounts"]
        ],
    }
    before = heap_entry.observe(image, fixture, FORK, replay, 30, pc=call_pc)
    after = heap_entry.observe(image, fixture, FORK, replay, 30, pc=call_pc + 1)
    request, address, value, offset, size, out, count = map(int, before["stack"][:7])
    assert (address, value, out, count) == (BORROWER[1], 0, 0, 0)
    memory_fee, _ = memory_charge(before["memory"], offset, size)
    available = before["gas"] - 100 - memory_fee
    forwarded = available - available // 64
    assert request >= forwarded and after["stack"][0] == "1"
    assert after["returndata"] == list((forwarded - 2).to_bytes(32, "big"))
    return {
        "requested": request,
        "after_caller_charges": available,
        "forwarded": forwarded,
        "child_gas_sample": forwarded - 2,
    }


def check(args):
    manifest = json.loads((args.world / "physical-calls.json").read_text())
    fixture = world.read(args.world / "world.json", str(args.compiler), "exact")
    configuration = world.configuration(
        str(args.compiler), FORK, fixture, 30, args.replay
    )
    source = (
        f"import {MODULE}\nimport {PAIR_MODULE}\n"
        + HEADER
        + "open SolarTV.EVM\n"
        + configuration
    )
    images, call_pcs, slices = {}, {}, {}
    for side, sample_pc in SAMPLE_PCS.items():
        capture = manifest[side.lower()]
        (compiled,) = json.loads(
            (args.world / side.lower() / "combined.json").read_text()
        )["contracts"].values()
        image = bytes.fromhex(compiled["bin-runtime"])
        assert digest(image) == capture["runtime_sha256"]
        images[side] = image
        pc = capture["calls"][1]["pc"]
        call_pcs[side] = pc
        slices[side] = image[sample_pc : pc + 1]
        source += (
            f"namespace {side}\n{entry_proof.image_definitions(image)}end {side}\n"
        )
    assert slices["Before"] == slices["After"]

    source += profile_source("Callback", BORROWER, call_pcs, False)
    source += paired_source(call_pcs)
    for side, sample_pc in SAMPLE_PCS.items():
        source += source_for_side(side, sample_pc, call_pcs[side])
    changed, negative = changed_slot_control(
        images["Before"], fixture, args.replay, SAMPLE_PCS["Before"], call_pcs["Before"]
    )
    source += f"""
namespace Changed
{entry_proof.image_definitions(changed)}
theorem rejects :
    SampledRequest.project tvWorldConfig code {STEPS} 1 0 ≠ some ({len(changed) - 1},0) := by
  decide +kernel
theorem rejectsPaired :
    (FallthroughPricing.Tape.bind Before.code code {call_pcs["Before"]} {len(changed) - 1}
      {STEPS} {SAMPLE_PCS["Before"] + 1} 1).isSome = false := by decide +kernel
#print axioms rejects
#print axioms rejectsPaired
end Changed
"""
    verdict = entry_proof.lean(args.output, "MorphoSampledRequest", source, TIMEOUT)
    (args.output / "lean.log").write_text(verdict.stdout + verdict.stderr)
    checked = entry_proof.success(verdict, "Morpho callback GAS flow")
    entry_proof.check_axioms(checked.splitlines(), 7)
    print(checked, flush=True)
    routes = {
        side: callback_route(image, SAMPLE_PCS[side], call_pcs[side])
        for side, image in images.items()
    }
    profiles = {}
    paired = {}
    for label, variant in fixtures(fixture, False):
        profiles[label] = {}
        paired[label] = replay_paired_callback(images, call_pcs, variant, args.replay)
        for side, pc in call_pcs.items():
            profile = replay_profile(
                images[side],
                variant,
                args.replay,
                pc,
                BORROWER,
                False,
                sample_pc=SAMPLE_PCS[side],
            )
            for row in profile["rows"]:
                at_call = heap_entry.observe(
                    images[side],
                    {**variant, "gas": row["entry_gas"]},
                    FORK,
                    args.replay,
                    30,
                    pc=pc,
                )
                assert at_call["pcs"][-len(routes[side]) :] == routes[side]
            profiles[label][side] = profile
    return {
        "sample_pcs": SAMPLE_PCS,
        "call_pcs": call_pcs,
        "instructions_between": STEPS,
        "fallthrough_pcs": routes,
        "runtime_sha256": {side: digest(image) for side, image in images.items()},
        "slice_sha256": digest(slices["Before"]),
        "mutated_slice_sha256": digest(changed),
        "proof_sha256": digest(source.encode()),
        "axioms": checked.splitlines(),
        "rust": profiles,
        "paired_replay": paired,
        "changed_slot": negative,
        "forwarded_control": {
            side: forwarded_control(image, fixture, args.replay, call_pcs[side])
            for side, image in images.items()
        },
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
    entry_proof.success(build_model(TIMEOUT, PAIR_MODULE), PAIR_MODULE)
    report = {
        "semantics": semantics,
        "fork": FORK,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "callback": check(args),
    }
    assert audit.semantics() == semantics
    (args.output / "callback-sample.json").write_text(
        json.dumps(report, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
