"""Check symbolic Cancun call profiles and independently replay their gas boundaries."""

import argparse
import json
from pathlib import Path

from check_funded_call_cuts import gas_sensitive_control
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.Transforms.CallBudgetProfile"
HEADER = f"""import {MODULE}
open SolarTV EvmRules Execution EVM.State EVM.FundedCallWindow EVM.CallBudgetProfile
set_option autoImplicit false
set_option quotPrecheck false
set_option maxRecDepth 16384
set_option maxHeartbeats 4000000
set_option Elab.async false
"""
RECOVERY = ("staticcall", 1, [], 3000)
TOKEN = ("call", 13107, list(bytes.fromhex("60015f5260205ff3")), 16)
BORROWER = ("call", 8738, [0], 0)
# Test key 1, nonce 0, value 19, deadline 1000, chain ID 1, WETH at 0x10000.
PERMIT_SIGNER = bytes.fromhex("7e5f4552091a69125d5dfcb7b8c2659029395bdf")
PERMIT_SIGNATURE = bytes.fromhex(
    "291c64518fcc85ade9792a818b2776ec49e0d82fd5cce71e2b6bdc9291be52c57"
    "ddc1de2391517965b0110f93f8c672354ca90c2fa78ad3773581fa07608bd46"
)


def fixtures(fixture, permit):
    calldata = fixture["calldata"]
    if permit:
        for v, r, s in ((27, 0, 1), (27, 1, 1), (28, 2, 9), (0, 1, 2)):
            fields = b"".join(word.to_bytes(32, "big") for word in (v, r, s))
            yield (
                f"v{v}-r{r}-s{s}",
                {**fixture, "calldata": calldata[:-96] + list(fields)},
            )
        valid = (
            bytes(calldata[:4])
            + PERMIT_SIGNER.rjust(32, b"\0")
            + bytes(calldata[36:68])
            + (19).to_bytes(32, "big")
            + bytes(calldata[100:132])
            + (28).to_bytes(32, "big")
            + PERMIT_SIGNATURE
        )
        yield "signed-permit", {**fixture, "calldata": list(valid)}
    else:
        for amount, payload in ((1, b""), (37, b"abc"), (257, bytes(range(65)))):
            length = len(payload)
            encoded = length.to_bytes(32, "big") + payload + bytes(-length % 32)
            data = calldata[:36] + list(amount.to_bytes(32, "big"))
            yield (
                f"amount{amount}-bytes{length}",
                {
                    **fixture,
                    "calldata": data + calldata[68:100] + list(encoded),
                },
            )


def cuts_source(name, pcs, sampled):
    cut_type = "PhysicalCut" if sampled else "PhysicalCall"
    fields = (
        "  gasOpcode := by decide +kernel\n  messageOpcode" if sampled else "  opcode"
    )
    return "".join(
        f"""def {name}{side} : {cut_type} kind where
  image := {side}.image
  pc := {pc}
{fields} := by decide +kernel
"""
        for side, pc in pcs.items()
    )


def profile_source(name, child, pcs, sampled):
    kind, destination, code, debit = child
    floor = 5 if kind == "staticcall" else 6
    child_input = "(readBytes outputMemory inputOffset.toNat inputSize.toNat)"
    operands = """(journal := journal) (live := live)
  (inputOffset := inputOffset) (inputSize := inputSize)
  (outputOffset := outputOffset) (outputSize := outputSize) (tail := tail)"""
    placement = (
        operands
        + """
  (inputMemory := inputMemory) (outputMemory := outputMemory)
  (room := room) (depth := depth) (codeEq := codeEq) (input := input) (output := output)"""
    )
    if child == RECOVERY:
        contract = f"""CallPolicy.recovery (run (fuel+6) tvWorldConfig) tvWorldConfig
    childJournal live.environment {child_input} rfl rfl depth"""
        reply = f"⟨1,Precompiles.Signatures.recover {child_input},childJournal,0,0⟩"
    elif child == TOKEN:
        contract = f"""CallPolicy.token tvWorldConfig childJournal live.environment {destination}
    {child_input} fuel rfl depth
    (by decide +kernel) (by decide +kernel) (by decide +kernel)
    (by decide +kernel) (by decide +kernel)"""
        reply = "⟨1,wordBytes 1,childJournal,0,6⟩"
    else:
        contract = f"""CallPolicy.borrower tvWorldConfig childJournal live.environment {destination}
    {child_input} (fuel+5) rfl depth (by decide +kernel) (by decide +kernel)"""
        reply = "⟨1,[],childJournal,0,1⟩"

    if sampled:
        evaluate = """def execution (cut : PhysicalCut kind) (gas : Nat) :=
  (EVM.FundedCallWindow.execute tvWorldConfig child journal (cut.frame live site gas)).map
    CallPolicy.observe
def expected (cut : PhysicalCut kind) (gas : Nat) :=
  if gas < 2 then CallPolicy.exhausted journal
  else outcome place ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
    (BitVec.ofNat 256 (gas-2)) (gas-2) DEBIT reply
"""
        proof = """theorem profile (cut : PhysicalCut kind) (gas : Nat) :
    observed cut gas = .ok (result cut gas) :=
  sampled_exact place policy cut gas

theorem budgetedProfile (cut : PhysicalCut kind) (gas : Nat) :
    observed cut gas = .ok (if gas < 2 then CallPolicy.exhausted journal
      else budgetedOutcome place ⟨cut.image,cut.pc+1,cut.messageOpcode⟩
        (BitVec.ofNat 256 (gas-2)) (gas-2) (policy).toBudgeted.reply) :=
  sampled_budgeted place (policy).toBudgeted cut gas
"""
        args = "(oldGas newGas : Nat)"
        cut_args = ("oldGas", "newGas")
        assumptions = f"""
    (word : newGas < 2^256)
    (funding : 2+(place).debit ≤ oldGas →
      (cap (oldGas-2-(place).debit) < {debit} ↔ cap (newGas-2-(place).debit) < {debit}))"""
        comparison = f"sampled_refines place {name}Before {name}After oldGas newGas {debit} reply more word funding"
    else:
        evaluate = """def execution (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :=
  call tvWorldConfig child journal (cut.frame live site requested gas)
def expected (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :=
  outcome place cut requested gas DEBIT reply
"""
        proof = """theorem profile (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :
    observed cut requested gas = .ok (result cut requested gas) :=
  call_exact place policy cut requested gas

theorem budgetedProfile (cut : PhysicalCall kind) (requested : Word) (gas : Nat) :
    observed cut requested gas =
      .ok (budgetedOutcome place cut requested gas (policy).toBudgeted.reply) :=
  call_budgeted place (policy).toBudgeted cut requested gas
"""
        args = "(oldRequest newRequest : Word) (oldGas newGas : Nat)"
        cut_args = ("oldRequest oldGas", "newRequest newGas")
        assumptions = ""
        comparison = f"zero_debit_refines place {name}Before {name}After oldRequest newRequest oldGas newGas reply more"
    return f"""
namespace {name}

def kind : Kind := .{kind}
{cuts_source(name, pcs, sampled)}
section
variable (journal : Journal) (live : Frame)
variable (inputOffset inputSize outputOffset outputSize : Word) (tail : EVM.Stack)
variable (inputMemory outputMemory : List Byte)
variable (room : tail.length+{floor} < 1024) (depth : live.environment.depth < 1024)
variable (codeEq : (account journal {destination}).code = {code})
variable (input : expand live.memory inputOffset.toNat inputSize.toNat = .ok inputMemory)
variable (output : expand inputMemory outputOffset.toNat outputSize.toNat = .ok outputMemory)
variable (fuel : Nat)

local notation "site" => (⟨{destination},inputOffset,inputSize,outputOffset,outputSize,tail⟩ : Operands)
local notation "child" => run (fuel+6) tvWorldConfig
local notation "entered" => warmAddress journal {destination}
local notation "childJournal" => warmAddress entered {destination}
local notation "reply" => ({reply} : MessageOutcome)

def placement : Placement tvWorldConfig journal live site kind where
  base := 2600
  code := ⟨{destination},{code},false⟩
  resolution := 0
  checkpoint := entered
  inputMemory := inputMemory
  outputMemory := outputMemory
  fork := rfl
  gasSchema := by decide +kernel
  messageSchema := by decide +kernel
  space := by simpa [Operands.stack, kind] using room
  known := by decide +kernel
  resolve := by
    change executionCode .cancun journal {destination} = _
    unfold executionCode
    rw [codeEq]
    rfl
  input := input
  output := output
  depth := depth

local notation "place" => placement {placement}

def policyFor : ChildContract place child :=
  {contract}

local notation "policy" => policyFor {placement} (fuel := fuel)

{evaluate.replace("DEBIT", str(debit))}
local notation "observed" => execution {operands} (fuel := fuel)
local notation "result" => expected {placement}
{proof}
local notation "checked" => profile {placement} (fuel := fuel)

include room depth codeEq input output in
theorem refinement {args} (more : oldGas ≤ newGas){assumptions} :
    ∃ old new,
      observed {name}Before {cut_args[0]} = .ok old ∧
      observed {name}After {cut_args[1]} = .ok new ∧ Refines old new := by
  refine ⟨result {name}Before {cut_args[0]}, result {name}After {cut_args[1]}, ?_, ?_, ?_⟩
  · exact checked {name}Before {cut_args[0]}
  · exact checked {name}After {cut_args[1]}
  · exact {comparison}

end
end {name}
#print axioms {name}.refinement
#print axioms {name}.budgetedProfile
"""


def callback_sample(pcs):
    return "".join(
        f"""theorem callbackGas{side} (journal : Journal) (live : Frame) (gas : Nat)
    (room : live.stack.length < 1024) :
    let frame := {{live with code := {side}.image, pc := {pc}, gas}}
    instruction tvWorldConfig journal frame =
      if gas < 2 then stepExhausted journal
      else .ok (.next journal (EVM.MessageBoundary.afterGas frame)) :=
  EVM.MessageBoundary.sample tvWorldConfig journal _
    (by change {side}.image[{pc}]? = some 0x5a; decide +kernel)
    (by decide +kernel) room
#print axioms callbackGas{side}
"""
        for side, pc in pcs.items()
    )


def memory_charge(memory, offset, size):
    old = len(memory) // 32
    new = max(old, (offset + size + 31) // 32) if size else old
    return 3 * (new - old) + new * new // 512 - old * old // 512, new * 32


def replay_profile(image, fixture, replay, pc, child, sampled, *, sample_pc=None):
    def at(budget, pc=None):
        return heap_entry.observe(
            image, {**fixture, "gas": budget}, FORK, replay, 30, pc
        )

    kind, address, _, debit = child
    ample = fixture["gas"]
    start = at(ample, pc)
    call_pc = pc + int(sampled)
    before = at(ample, call_pc)
    args = list(map(int, before["stack"]))
    assert args[1] == address
    if kind == "staticcall":
        skip = 6
    else:
        assert args[2] == 0
        skip = 7
    offset, size, out, count = args[skip - 4 : skip]
    in_fee, in_size = memory_charge(before["memory"], offset, size)
    out_fee, _ = memory_charge(bytes(in_size), out, count)
    # Cancun warm/cold costs for these exact executions. The borrower is the
    # transaction caller and repayment reuses the warmed token.
    access = 100
    fee = in_fee + out_fee + access
    prefix = ample - start["gas"]
    prelude = 2 if sampled else 0
    cap_floor = debit + ((debit - 1) // 63 if debit else 0)
    admission = prelude + fee + cap_floor
    samples = sorted(
        {
            0,
            1,
            2,
            prelude + fee - 1,
            prelude + fee,
            admission - 1,
            admission,
            admission + 1,
            start["gas"],
        }
    )
    rows = []
    paid_data = at(ample, call_pc + 1)["returndata"]
    staged = bytes(before["memory"][offset : offset + size]).ljust(size, b"\0")
    unreached = []
    for gas in samples:
        budget = prefix + gas
        try:
            reached = at(budget, pc)
        except Unsupported as error:
            if budget == ample or "probe was not reached (OutOfGas)" not in str(error):
                raise
            assert at(budget)[0] == "out-of-gas"
            unreached.append(budget)
            continue
        assert reached["gas"] == gas
        if gas < prelude + fee:
            try:
                at(budget, call_pc + 1)
            except Unsupported as error:
                if "probe was not reached (OutOfGas)" not in str(error):
                    raise
            else:
                raise AssertionError("unpaid parent resumed")
            rows.append(
                {
                    "entry_gas": budget,
                    "boundary_gas": gas,
                    "outcome": "parent-out-of-gas",
                }
            )
            continue

        before = at(budget, call_pc)
        request = int(before["stack"][0])
        assert list(map(int, before["stack"][1:skip])) == args[1:skip]
        if sampled:
            assert request == gas - 2
        if sample_pc is not None:
            earlier = at(budget, sample_pc)
            assert request == earlier["gas"] - 2
        available = gas - prelude - fee
        supplied = min(request, available - available // 64)
        paid = supplied >= debit
        after = at(budget, call_pc + 1)
        expected_data = paid_data if paid else []
        expected_memory = before["memory"] + [0] * (
            max(in_size, (out + count + 31) // 32 * 32 if count else 0)
            - len(before["memory"])
        )
        if count:
            expected_memory[out : out + len(expected_data[:count])] = expected_data[
                :count
            ]
        assert after["gas"] == available - (debit if paid else supplied), (pc, gas, fee)
        assert after["stack"] == [str(int(paid)), *before["stack"][skip:]]
        assert after["returndata"] == expected_data
        assert after["memory"] == expected_memory
        rows.append(
            {
                "entry_gas": budget,
                "boundary_gas": gas,
                "supplied": supplied,
                "requested": request,
                "gas_after": after["gas"],
                "returndata": expected_data,
                "outcome": "funded" if paid else "child-out-of-gas",
            }
        )
    assert rows and rows[-1]["outcome"] == "funded"
    return {
        "access": access,
        "memory_charge": fee - access,
        "staged": staged.hex(),
        "rows": rows,
        "unreached": unreached,
    }


def replay_root(images, fixture, replay, budgets, expected):
    def terminal(image, gas):
        return heap_entry.observe(image, {**fixture, "gas": gas}, FORK, replay, 30)

    # Locate each fixture's terminal transition and explicitly replay both
    # sides at every budget around it, including valid permit's storage writes.
    transitions = []
    for image in images:
        low, high = 0, fixture["gas"]
        assert terminal(image, low)[0] == "out-of-gas"
        assert terminal(image, high)[0] == expected
        while low + 1 < high:
            middle = (low + high) // 2
            if terminal(image, middle)[0] == expected:
                high = middle
            else:
                low = middle
        transitions.append(high)
    budgets.update(range(min(transitions) - 1, max(transitions) + 2))
    rows = []
    for gas in sorted(budgets):
        before, after = (terminal(image, gas) for image in images)
        if before[0] != "out-of-gas":
            assert before[:2] == after[:2] and before[3:] == after[3:]
            assert before[2] <= after[2]
        rows.append({"entry_gas": gas, "before": before[:3], "after": after[:3]})
    return rows, transitions


def check(args, case, permit):
    root = args.worlds / case
    manifest = json.loads((root / "physical-calls.json").read_text())
    fixture = world.read(root / "world.json", str(args.compiler), "exact")
    sites = (
        [("Permit", RECOVERY, True)]
        if permit
        else [
            ("Transfer", TOKEN, True),
            ("Callback", BORROWER, False),
            ("Repayment", TOKEN, True),
        ]
    )
    images, hashes = {}, {}
    source = HEADER + world.configuration(
        str(args.compiler), FORK, fixture, 30, args.replay
    )
    source += "#print axioms different_funding\n"
    for side in ("before", "after"):
        (compiled,) = json.loads((root / side / "combined.json").read_text())[
            "contracts"
        ].values()
        image = bytes.fromhex(compiled["bin-runtime"])
        hashes[side] = digest(image)
        assert hashes[side] == manifest[side]["runtime_sha256"]
        images[side.title()] = image
        source += f"namespace {side.title()}\n{entry_proof.image_definitions(image)}end {side.title()}\n"
    locations = {}
    for index, (name, child, sampled) in enumerate(sites):
        pcs = {
            side: manifest[side.lower()]["calls"][index]["pc"] - int(sampled)
            for side in images
        }
        locations[name] = pcs
        source += profile_source(name, child, pcs, sampled)
    sample_pcs = {} if permit else {"Before": 6572, "After": 6397}
    if sample_pcs:
        source += callback_sample(sample_pcs)
    checked = entry_proof.success(
        entry_proof.lean(args.output, case, source, TIMEOUT), case
    )
    entry_proof.check_axioms(checked.splitlines(), 1 + 2 * len(sites) + len(sample_pcs))
    print(f"{case}\n{checked}", flush=True)
    profiles = {}
    for label, variant in fixtures(fixture, permit):
        sites_report = {}
        budgets = {0, variant["gas"], *range(6000, 6501, 13)}
        for name, child, sampled in sites:
            site_report = {}
            for side, pc in locations[name].items():
                site_report[side] = replay_profile(
                    images[side],
                    variant,
                    args.replay,
                    pc,
                    child,
                    sampled,
                    sample_pc=sample_pcs.get(side) if name == "Callback" else None,
                )
                budgets.update(row["entry_gas"] for row in site_report[side]["rows"])
                budgets.update(site_report[side]["unreached"])
            before, after = site_report.values()
            assert before["staged"] == after["staged"]
            assert before["rows"][-1]["returndata"] == after["rows"][-1]["returndata"]
            staged = bytes.fromhex(before["staged"])
            abi = bytes(variant["calldata"])
            if name == "Permit":
                assert len(staged) == 128 and staged[-96:] == abi[-96:]
                if label == "signed-permit":
                    assert before["rows"][-1]["returndata"] == list(
                        PERMIT_SIGNER.rjust(32, b"\0")
                    )
            elif name == "Callback":
                assert (
                    staged
                    == bytes.fromhex("31f57072")
                    + abi[36:68]
                    + (64).to_bytes(32, "big")
                    + abi[100:]
                )
            else:
                assert staged[-32:] == abi[36:68]
            sites_report[name] = site_report
        expected = "revert" if permit and label != "signed-permit" else "success"
        root_rows, transitions = replay_root(
            images.values(), variant, args.replay, budgets, expected
        )
        profiles[label] = {
            "calldata": bytes(variant["calldata"]).hex(),
            "boundaries": sites_report,
            "root": root_rows,
            "terminal_transition": dict(zip(images, transitions, strict=True)),
        }
        print(f"{case} {label}: {len(budgets)} paired root replays", flush=True)
    return {
        "runtime_sha256": hashes,
        "world_sha256": digest((root / "world.json").read_bytes()),
        "capture_sha256": digest((root / "physical-calls.json").read_bytes()),
        "pcs": locations,
        "callback_gas_pcs": sample_pcs,
        "proof_sha256": digest(source.encode()),
        "axioms": checked.splitlines(),
        "profiles": profiles,
        "gas_sensitive_control": None
        if permit
        else gas_sensitive_control(fixture, images.values(), args.replay),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("worlds", "output", "compiler", "replay"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    checks = {
        case: check(args, case, permit)
        for case, permit in (
            ("solady-weth", True),
            ("morpho-blue", False),
        )
    }
    assert audit.semantics() == semantics
    report = {
        "semantics": semantics,
        "fork": FORK,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "checks": checks,
    }
    (args.output / "call-budget-profiles.json").write_text(
        json.dumps(report, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
