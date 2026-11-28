"""Compose the pinned Morpho FlashLoan ABI path through all three calls."""

import argparse
import json
from pathlib import Path

import flash_route_pair
from check_call_budget_profiles import fixtures
from check_callback_metering import REVERT_PC, measure, without_borrower
from check_callback_sample import SAMPLE_PCS, callback_route
from check_flash_repayment import concrete, inspect_route
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.SuccessBudget"
HEADER = f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.MeteredSample EVM.FlashEntry MIR.CallHandoff
set_option autoImplicit false
set_option quotPrecheck false
set_option maxRecDepth 65536
set_option maxHeartbeats 16000000
set_option Elab.async false
"""


def source(first, sample, callback, repay, stop, routes):
    route_defs = "\n".join(
        f"def {name} : List Nat := {pcs}" for name, pcs in routes.items()
    )
    return f"""
attribute [cbv_opaque] image
{route_defs}

section Entry

variable (journal : Journal) (env : World.Environment)
variable (asset : Address) (amount : Word) (payload : List Byte) (probe gas : Nat)
variable (entryPlan samplePlan : Plan)
variable (transfer : EVM.FlashRepayment.Site tvWorldConfig entryPlan.journal entryPlan.frame)
local notation "start" => abiFrame image env asset amount payload probe

theorem throughAbi
    (checkedEntry : plan tvWorldConfig code {first} toTransfer journal start = some entryPlan)
    (checkedSample : plan tvWorldConfig code {sample} toSample (entered transfer.request entryPlan.journal)
       transfer.returned = some samplePlan)
    (word : gas < 2^256) :
    samplePlan.frame.pc = {sample} ∧ samplePlan.frame.code = image ∧
      Segment tvWorldConfig journal start samplePlan.journal samplePlan.frame gas
        ((toSample.length+8)+toTransfer.length) (entryPlan.debit+(transfer.debit+samplePlan.debit)) := by
  obtain ⟨_,imageEq,pre⟩ := plan_sound tvWorldConfig code toTransfer {first}
    journal start entryPlan rfl rfl checkedEntry
  have transferImage : transfer.returned.code = image := imageEq
  obtain ⟨samplePc,sampleImage,mid⟩ := plan_sound tvWorldConfig code toSample {sample}
    (entered transfer.request entryPlan.journal) transfer.returned samplePlan rfl transferImage checkedSample
  exact ⟨samplePc,sampleImage.trans transferImage,
    (Segment.metered pre).append ((Segment.token transfer (by omega)).append (Segment.metered mid))⟩

local notation "entryDebit" => entryPlan.debit+(transfer.debit+samplePlan.debit)
local notation "entryWork" => (toSample.length+8)+toTransfer.length
local notation "sampleFrame" => ({{(EVM.MessageBoundary.afterGas
    {{samplePlan.frame with gas := gas-entryDebit}}) with gas := probe}} : Frame)
variable (callPlan repayPlan exitPlan : Plan)
variable (request : Request) (tail : EVM.Stack)
variable (repayment : EVM.FlashRepayment.Site tvWorldConfig repayPlan.journal repayPlan.frame)
local notation "borrowReturn" => ({{callPlan.frame with pc := callPlan.frame.pc+1, stack := 1 :: tail, returnData := []}} : Frame)
local notation "borrowDebit" => charge tvWorldConfig request callPlan.journal
local notation "debit" => entryDebit+(2+(callPlan.debit+(borrowDebit+
    (repayPlan.debit+(repayment.debit+exitPlan.debit)))))
local notation "work" => (((((toStop.length+8)+toRepayment.length)+2)+toCallback.length)+1)+entryWork

theorem abi_success
    (checkedEntry : plan tvWorldConfig code {first} toTransfer journal start = some entryPlan)
    (checkedSample : plan tvWorldConfig code {sample} toSample (entered transfer.request entryPlan.journal)
       transfer.returned = some samplePlan)
    (checkedCall : plan tvWorldConfig code {callback} toCallback samplePlan.journal sampleFrame = some callPlan)
    (checkedRepay : plan tvWorldConfig code {repay} toRepayment
       (entered request callPlan.journal) borrowReturn = some repayPlan)
    (checkedExit : plan tvWorldConfig code {stop} toStop (entered repayment.request repayPlan.journal)
       repayment.returned = some exitPlan)
    (sampleRoom : samplePlan.frame.stack.length < 1024)
    (shape : callPlan.frame.stack = request.gas :: (request.args ++ tail))
    (caller : request.destination.setWidth 160 = 8738)
    (room : tail.length ≤ 1017) (depth : callPlan.frame.environment.depth < 1024)
    (input : expand callPlan.frame.memory request.offset.toNat request.length.toNat = .ok callPlan.frame.memory)
    (output : expand callPlan.frame.memory 0 0 = .ok callPlan.frame.memory)
    (borrower : (destination request callPlan.journal).bytes = [0])
    (exitRoom : exitPlan.frame.stack.length ≤ 1024) (word : gas < 2^256) (fuel : Nat) :
    let execution := run (fuel+1+work) tvWorldConfig journal {{start with gas}}
    if gas < debit then OutOfGas execution
    else execution = .ok ⟨.success,[],exitPlan.journal,gas-debit,1+work⟩ := by
  obtain ⟨samplePc,sampleImage,abi⟩ := throughAbi journal env asset amount payload probe gas
    entryPlan samplePlan transfer checkedEntry checkedSample word
  have sampleOpcode : samplePlan.frame.code[samplePlan.frame.pc]? = some 0x5a := by
    rw [sampleImage,samplePc]
    decide +kernel
  have sampleStep := Segment.sample tvWorldConfig samplePlan.journal samplePlan.frame
    (gas-entryDebit) probe sampleOpcode (by decide +kernel) sampleRoom
  have sampledImage : (sampleFrame).code = image := sampleImage
  obtain ⟨callPc,callImage,staged⟩ := plan_sound tvWorldConfig code toCallback {callback}
    samplePlan.journal sampleFrame callPlan rfl sampledImage checkedCall
  have callOpcode : callPlan.frame.code[callPlan.frame.pc]? = some 0xf1 := by
    rw [callImage,sampledImage,callPc]
    decide +kernel
  have ordinary : precompile tvWorldConfig.fork (request.destination.setWidth 160) = false := by
    rw [caller]; decide +kernel
  have borrowed := Segment.borrower tvWorldConfig callPlan.journal callPlan.frame request tail
    (gas-entryDebit-2-callPlan.debit) (by omega) rfl rfl
    (by decide +kernel) (by decide +kernel) callOpcode shape room depth input output borrower ordinary
  have borrowerImage : (borrowReturn).code = image := callImage.trans sampledImage
  obtain ⟨_,repayImage,encoded⟩ := plan_sound tvWorldConfig code toRepayment {repay}
    (entered request callPlan.journal) borrowReturn repayPlan rfl borrowerImage checkedRepay
  have returnedImage : repayment.returned.code = image := repayImage.trans borrowerImage
  obtain ⟨stopPc,stopImage,finishing⟩ := plan_sound tvWorldConfig code toStop {stop}
    (entered repayment.request repayPlan.journal) repayment.returned exitPlan rfl returnedImage checkedExit
  have stopOpcode : exitPlan.frame.code[exitPlan.frame.pc]? = some 0 := by
    rw [stopImage,returnedImage,stopPc]; decide +kernel
  have path := abi.append (sampleStep.append ((Segment.metered staged).append
    (borrowed.append ((Segment.metered encoded).append
      ((Segment.token repayment (by omega)).append (Segment.metered finishing))))))
  exact path.exit ⟨.success,[],exitPlan.journal,0,0⟩
    (EVM.FlashRepayment.stop tvWorldConfig exitPlan.journal exitPlan.frame
      stopOpcode (by decide +kernel) exitRoom) fuel

theorem abi_guard_revert (guardPlan : Plan) (revertTail : EVM.Stack)
    (checkedEntry : plan tvWorldConfig code {first} toTransfer journal start = some entryPlan)
    (checkedSample : plan tvWorldConfig code {sample} toSample (entered transfer.request entryPlan.journal)
       transfer.returned = some samplePlan)
    (checkedGuard : plan tvWorldConfig code {REVERT_PC} toGuard samplePlan.journal sampleFrame = some guardPlan)
    (sampleRoom : samplePlan.frame.stack.length < 1024)
    (shape : guardPlan.frame.stack = 0 :: 0 :: revertTail) (room : revertTail.length ≤ 1024)
    (bounded : guardPlan.frame.memory.length ≤ 65536) (word : gas < 2^256) (fuel : Nat) :
    let spent := entryDebit+(2+guardPlan.debit)
    let steps := (toGuard.length+1)+entryWork
    let execution := run (fuel+1+steps) tvWorldConfig journal {{start with gas}}
    if gas < spent then OutOfGas execution
    else execution = .ok ⟨.reverted,[],guardPlan.journal,gas-spent,1+steps⟩ := by
  obtain ⟨samplePc,sampleImage,abi⟩ := throughAbi journal env asset amount payload probe gas
    entryPlan samplePlan transfer checkedEntry checkedSample word
  have sampleOpcode : samplePlan.frame.code[samplePlan.frame.pc]? = some 0x5a := by
    rw [sampleImage,samplePc]; decide +kernel
  have sampledImage : (sampleFrame).code = image := sampleImage
  obtain ⟨guardPc,guardImage,priced⟩ := plan_sound tvWorldConfig code toGuard {REVERT_PC}
    samplePlan.journal sampleFrame guardPlan rfl sampledImage checkedGuard
  have guardOpcode : guardPlan.frame.code[guardPlan.frame.pc]? = some 0xfd := by
    rw [guardImage,sampledImage,guardPc]; decide +kernel
  have path := abi.append ((Segment.sample tvWorldConfig samplePlan.journal samplePlan.frame
    (gas-entryDebit) probe sampleOpcode (by decide +kernel) sampleRoom).append (Segment.metered priced))
  exact path.exit ⟨.reverted,[],guardPlan.journal,0,0⟩
    (empty_revert tvWorldConfig guardPlan.journal guardPlan.frame revertTail guardOpcode
      (by decide +kernel) shape room bounded) fuel

end Entry

#print axioms abi_success
#print axioms abi_guard_revert
"""


def success_profile(first, sample, callback, repay, stop):
    return f"""
section UniformSuccess
open EVM.SuccessBudget
variable (journal : Journal) (env : World.Environment)
variable (asset : Address) (amount : Word) (payload : List Byte) (probe : Nat)
variable (entryPlan samplePlan repayPlan exitPlan : Plan)
variable (transfer : EVM.FlashRepayment.Site tvWorldConfig entryPlan.journal entryPlan.frame)
variable (repayment : EVM.FlashRepayment.Site tvWorldConfig repayPlan.journal repayPlan.frame)
variable (callPlan : Word → Plan) (request : Request) (tail : EVM.Stack)
variable (returned : Frame) (callbackWorld : Journal) (callbackDebit : Nat)
local notation "start" => abiFrame image env asset amount payload probe
local notation "sampled[" word "]" =>
  ({{samplePlan.frame with
      pc := samplePlan.frame.pc+1, stack := word :: samplePlan.frame.stack, gas := probe}} : Frame)
local notation "resume[" word "]" =>
  ({{(callPlan word).frame with
      pc := (callPlan word).frame.pc+1, stack := 1 :: tail, returnData := []}} : Frame)

/-- Bind the symbolic callback word to the sampled operand. The ordinary
callback route must have a uniform charge and leave the same resumed parent. -/
def success_exit
    (checkedEntry : plan tvWorldConfig code {first} toTransfer journal start = some entryPlan)
    (checkedSample : plan tvWorldConfig code {sample} toSample (entered transfer.request entryPlan.journal)
       transfer.returned = some samplePlan)
    (callbackRoute : ∀ word : Word,
      plan tvWorldConfig code {callback} toCallback samplePlan.journal sampled[word] = some (callPlan word) ∧
      (callPlan word).frame.stack = word :: (request.args ++ tail) ∧
      (callPlan word).frame.environment.depth < 1024 ∧
      expand (callPlan word).frame.memory request.offset.toNat request.length.toNat =
        .ok (callPlan word).frame.memory ∧
      expand (callPlan word).frame.memory 0 0 = .ok (callPlan word).frame.memory ∧
      (destination request (callPlan word).journal).bytes = [0] ∧
      resume[word] = returned ∧ entered request (callPlan word).journal = callbackWorld ∧
      (callPlan word).debit + charge tvWorldConfig request (callPlan word).journal = callbackDebit)
    (checkedRepay : plan tvWorldConfig code {repay} toRepayment callbackWorld returned = some repayPlan)
    (checkedExit : plan tvWorldConfig code {stop} toStop (entered repayment.request repayPlan.journal)
       repayment.returned = some exitPlan)
    (caller : request.destination.setWidth 160 = 8738)
    (room : tail.length ≤ 1017) (sampleRoom : samplePlan.frame.stack.length < 1024)
    (exitRoom : exitPlan.frame.stack.length ≤ 1024) :
    Exit tvWorldConfig journal start := by
  obtain ⟨_,imageEq,entry⟩ := plan_sound tvWorldConfig code toTransfer {first}
    journal start entryPlan rfl rfl checkedEntry
  have transferImage : transfer.returned.code = image := imageEq
  obtain ⟨samplePc,sampleImage,mid⟩ := plan_sound tvWorldConfig code toSample {sample}
    (entered transfer.request entryPlan.journal) transfer.returned samplePlan rfl transferImage checkedSample
  have sampledImage (word : Word) : (sampled[word]).code = image := sampleImage.trans transferImage
  have returnedImage : returned.code = image := by
    obtain ⟨route,_,_,_,_,_,resumeEq,_,_⟩ := callbackRoute 0
    obtain ⟨_,fromSample,_⟩ := plan_sound tvWorldConfig code toCallback {callback}
      samplePlan.journal sampled[0] (callPlan 0) rfl (sampledImage 0) route
    exact (congrArg Frame.code resumeEq).symm.trans (fromSample.trans (sampledImage 0))
  obtain ⟨_,repayImage,encode⟩ := plan_sound tvWorldConfig code toRepayment {repay}
    callbackWorld returned repayPlan rfl returnedImage checkedRepay
  have repaymentImage : repayment.returned.code = image := repayImage.trans returnedImage
  obtain ⟨stopPc,stopImage,finish⟩ := plan_sound tvWorldConfig code toStop {stop}
    (entered repayment.request repayPlan.journal) repayment.returned exitPlan rfl repaymentImage checkedExit
  have stopOpcode : exitPlan.frame.code[exitPlan.frame.pc]? = some 0 := by
    rw [stopImage,repaymentImage,stopPc]; decide +kernel
  have sampleOpcode : samplePlan.frame.code[samplePlan.frame.pc]? = some 0x5a := by
    rw [sampleImage,transferImage,samplePc]; decide +kernel
  have ordinary : precompile tvWorldConfig.fork (request.destination.setWidth 160) = false := by
    rw [caller]; decide +kernel
  have callbackStep (word : Word) : Path tvWorldConfig samplePlan.journal sampled[word]
      callbackWorld returned (toCallback.length+2) (0+0) callbackDebit callbackDebit := by
    obtain ⟨route,shape,depth,input,output,child,after,worldEq,debit⟩ := callbackRoute word
    obtain ⟨callPc,callImage,priced⟩ := plan_sound tvWorldConfig code toCallback {callback}
      samplePlan.journal sampled[word] (callPlan word) rfl (sampledImage word) route
    have opcode : (callPlan word).frame.code[(callPlan word).frame.pc]? = some 0xf1 := by
      rw [callImage,sampledImage word,callPc]; decide +kernel
    have borrowed := Path.exactDebit fun gas bound =>
      Segment.borrower tvWorldConfig (callPlan word).journal (callPlan word).frame
        {{request with gas := word}} tail gas bound rfl rfl (by decide +kernel) (by decide +kernel)
        opcode shape room depth input output child ordinary
    have step := (Path.metered priced).appendExact borrowed
    change Path _ _ _ (entered request (callPlan word).journal) (resume[word])
      _ _ ((callPlan word).debit + charge tvWorldConfig request (callPlan word).journal)
      ((callPlan word).debit + charge tvWorldConfig request (callPlan word).journal) at step
    rw [after,worldEq,debit] at step
    exact step
  have firstCall := Path.exactDebit fun gas bound => Segment.token transfer (gas := gas) bound
  have lastCall := Path.exactDebit fun gas bound => Segment.token repayment (gas := gas) bound
  have callback := Path.afterSample (cfg := tvWorldConfig) probe sampleOpcode (by decide +kernel) sampleRoom callbackStep
  have metered := ((Path.metered entry).appendExact firstCall).appendExact
    ((Path.metered mid).appendExact (callback.appendExact
      ((Path.metered encode).appendExact (lastCall.appendExact (Path.metered finish)))))
  exact ⟨exitPlan.journal,exitPlan.frame,_,_,_,_,metered,
    EVM.FlashRepayment.stop tvWorldConfig exitPlan.journal exitPlan.frame
      stopOpcode (by decide +kernel) exitRoom⟩

#print axioms success_exit
end UniformSuccess
"""


def check(args, side, capture, fixture):
    (compiled,) = json.loads((args.world / side / "combined.json").read_text())[
        "contracts"
    ].values()
    image = bytes.fromhex(compiled["bin-runtime"])
    runtime_sha = digest(image)
    assert runtime_sha == capture["runtime_sha256"]
    sample = SAMPLE_PCS[side.title()]
    first, callback, repay = [r["pc"] for r in capture["calls"]]
    rows = {}
    for label, variant in fixtures(fixture, False):

        def probe(pc, state=variant):
            return heap_entry.observe(image, state, FORK, args.replay, 30, pc=pc)

        first_cut, first_return, sample_cut = (
            probe(first - 1),
            probe(first + 1),
            probe(sample),
        )
        entry = first_cut["pcs"]
        mid = sample_cut["pcs"][sample_cut["pcs"].index(first) + 1 :]
        assert first_cut["gas"] - first_return["gas"] == 118
        post, _, _ = inspect_route(image, capture, variant, args.replay)
        callback_route_pcs = callback_route(image, sample, callback)[1:]
        branch_i = next(
            i for i, pc in enumerate(callback_route_pcs) if image[pc] == 0x57
        )
        guard = [*callback_route_pcs[: branch_i + 1], 0x71, 0x72, 0x73]
        guard_report, _ = measure(
            image,
            without_borrower(variant),
            args.replay,
            sample,
            REVERT_PC,
            guard,
            True,
        )
        work = {
            "toTransfer": entry,
            "toSample": mid,
            "toCallback": callback_route_pcs,
            "toRepayment": post["pre_route"],
            "toStop": post["post_route"],
            "toGuard": guard,
        }
        taken, _ = measure(
            image, variant, args.replay, sample, callback, callback_route_pcs, False
        )
        entry_debit = variant["gas"] - sample_cut["gas"]
        cost = (
            entry_debit
            + taken["debit"]
            + 100
            + post["pre_debit"]
            + 118
            + post["post_debit"]
        )
        assert cost == post["root_threshold"]
        assert entry_debit + guard_report["debit"] == guard_report["threshold"]
        rows[label] = {
            "abi_prefix_debit": entry_debit,
            "success_threshold": cost,
            "guard_threshold": guard_report["threshold"],
            "repayment": post,
            "callback": taken,
            "guard": guard_report,
        }
        if label == "amount37-bytes3":
            body = source(first - 1, sample, callback, repay - 1, post["stop"], work)
            body += success_profile(
                first - 1, sample, callback, repay - 1, post["stop"]
            )
            warm = ", ".join(world.warm_addresses(variant, FORK))
            data = variant["calldata"]
            body += f"""
namespace AbiSnapshot
def env : World.Environment := {world.environment_expression(variant)}
def accounts : List Account := {world.accounts_expression(variant)}
def journal : Journal := ⟨accounts,accounts,[{warm}],[],[],0⟩
def frame : Frame := abiFrame image env {int.from_bytes(bytes(data[4:36]))}
  {int.from_bytes(bytes(data[36:68]))} {data[132:135]} {variant["gas"]}
set_option cbv.maxSteps 8000000 in
theorem debit :
    (plan tvWorldConfig code {first - 1} toTransfer journal frame).map Plan.debit =
      some {variant["gas"] - first_cut["gas"]} := by first | decide +kernel | cbv
#print axioms debit
end AbiSnapshot
"""
            body += concrete(
                "TransferReturn",
                variant,
                first_return,
                first + 1,
                sample,
                "toSample",
                first_return["gas"] - sample_cut["gas"],
            )
    lean = (
        HEADER
        + entry_proof.image_definitions(image)
        + world.configuration(str(args.compiler), FORK, fixture, 30, args.replay)
        + body
    )
    name = "FlashAbi" + side.title()
    verdict = entry_proof.lean(
        args.output, name, lean, TIMEOUT, module=True, namespace=side.title()
    )
    (args.output / f"{side}.log").write_text(verdict.stdout + verdict.stderr)
    checked = entry_proof.success(verdict, f"{side} ABI")
    entry_proof.check_axioms(checked.splitlines(), 5)
    print(f"{side}\n{checked}", flush=True)
    return (
        {
            "runtime_sha256": runtime_sha,
            "proof_sha256": digest((args.output / f"{name}.lean").read_bytes()),
            "replays": rows,
            "axioms": checked.splitlines(),
        },
        image,
        work,
    )


def paired_profile(directory):
    source = """
import FlashAbiBefore
import FlashAbiAfter
open SolarTV EvmRules Execution EVM.State EVM.FlashEntry EVM.SuccessBudget
set_option autoImplicit false

/-- Compare two successful schedules for the same symbolic ABI input.
Each emitted image supplies its own checked route and settled effects. -/
theorem flash_refines (before after : Journal) (env : World.Environment)
    (asset : Address) (amount : Word) (payload : List Byte) (probe : Nat)
    (old : Exit Before.tvWorldConfig before (abiFrame Before.image env asset amount payload probe))
    (new : Exit After.tvWorldConfig after (abiFrame After.image env asset amount payload probe))
    (earlier : new.minimum ≤ old.minimum) (cheaper : new.debit ≤ old.debit)
    (same : observe Before.tvWorldConfig .exact ⟨.success,[],finalize old.lastWorld,0,0⟩ =
      observe After.tvWorldConfig .exact ⟨.success,[],finalize new.lastWorld,0,0⟩)
    (oldFuel newFuel gas : Nat) (word : gas < 2^256) :
    equivalent Before.tvWorldConfig After.tvWorldConfig .refine
      (EVM.State.execute (oldFuel+(1+old.work+old.spare)) Before.tvWorldConfig before
        (abiFrame Before.image env asset amount payload gas))
      (EVM.State.execute (newFuel+(1+new.work+new.spare)) After.tvWorldConfig after
        (abiFrame After.image env asset amount payload gas)) :=
  old.refines new earlier cheaper same oldFuel newFuel gas word
#print axioms flash_refines
"""
    checked = entry_proof.lean(directory, "FlashAbiPair", source, TIMEOUT)
    (directory / "paired.log").write_text(checked.stdout + checked.stderr)
    axioms = entry_proof.success(checked, "paired FlashLoan profile").splitlines()
    entry_proof.check_axioms(axioms, 1)
    return {"proof_sha256": digest(source.encode()), "axioms": axioms}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("world", "output", "compiler", "replay"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    for model in (
        MODULE,
        flash_route_pair.MODULE,
        "SolarTV.EVMIR.Transforms.AbiRefinement",
    ):
        entry_proof.success(build_model(TIMEOUT, model), model)
    manifest = json.loads((args.world / "physical-calls.json").read_text())
    fixture = world.read(args.world / "world.json", str(args.compiler), "exact")
    runtimes, images, paths = {}, {}, {}
    for side in ("before", "after"):
        runtimes[side], images[side], paths[side] = check(
            args, side, manifest[side], fixture
        )
    receipt = {
        "semantics": semantics,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "fork": FORK,
        "runtimes": runtimes,
        "paired_profile": paired_profile(args.output),
        "symbolic_route": flash_route_pair.check(
            args, fixture, images, paths, runtimes
        ),
    }
    assert audit.semantics() == semantics
    (args.output / "flash-abi.json").write_text(json.dumps(receipt, indent=2) + "\n")


if __name__ == "__main__":
    main()
