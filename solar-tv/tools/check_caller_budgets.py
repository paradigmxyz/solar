"""Check mixed Amsterdam caller paths against first-lowered MIR and Rust."""

import argparse
import json
import shutil
from itertools import pairwise
from pathlib import Path

from check_abi_bytecode import digest
from check_amsterdam_messages import (
    FORK,
    GAS_CHILD,
    ROOT,
    TARGET,
    account,
    compile_case,
    meter_term,
    replay,
)
from check_backend_entry import bindings
from check_caller_cuts import certify as certify_cuts
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import (
    amsterdam_storage,
    entry_proof,
    heap_entry,
    native,
    source_mir,
    type_prune,
    world,
)

MODULE = "SolarTV.MIR.Transforms.AmsterdamCaller"
TIMEOUT = 240
FUEL = 512
# Empty calldata takes REVERT. Nonempty calldata reaches the existing gas child.
EMPTY_REVERT_CHILD = "366007575f5ffd5b" + GAS_CHILD


def caller_body(loop_bound, call_value):
    return f"""
    let selector := calldataload(0)
    mstore(0, gas())
    mstore(32, selector)
    mstore(64, 0)
    let first := call(gas(), {TARGET}, {call_value}, 0, 64, 96, 32)
    mstore(0, shl(176, 0x600160005360016000f3))
    let created := 0
    switch and(selector, 1)
    case 0 {{ created := create(1, 0, 10) }}
    default {{ created := create2(1, 0, 10, selector) }}
    let mark := gas()
    sstore(7, mark)
    let last := 0
    for {{ let i := 0 }} lt(i, {loop_bound}) {{ i := add(i, 1) }} {{
        last := staticcall(gas(), {TARGET}, 0, 0, 128, 32)
    }}
    mstore(0, first)
    mstore(32, created)
    mstore(64, sload(7))
    mstore(160, last)
    if shr(1, selector) {{ revert(0, 192) }}
    return(0, 192)
"""


CASES = {
    "backend-exhaustion": (0, 1, 350_000),
    "call-exhaustion": (0, 5_000, 350_000),
    "creation-exhaustion": (1, 60_000, 0),
    "create": (0, 160_000, 350_000),
    "create2": (1, 160_000, 350_000),
    "state-spill": (1, 155_000, 200_000),
    "revert": (2, 160_000, 350_000),
    "unfunded-value": (0, 160_000, 350_000),
    "static-revert": (0, 160_000, 350_000),
}
KERNEL_CASES = {
    "backend-exhaustion",
    "call-exhaustion",
    "creation-exhaustion",
    "unfunded-value",
    "entry-boundary",
}


def checked_addresses(directory):
    # The replay world starts existing accounts at nonce one.
    nonce = 1
    header = f"""import {MODULE}
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State Lean
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
namespace CallerAddresses
def initcode : List Byte := [96,1,96,0,83,96,1,96,0,243]
"""
    proposal = entry_proof.lean(
        directory,
        "ProposeAddresses",
        header
        + f"""
#eval IO.println (Json.compress (toJson [(Keccak.hash initcode).toNat,
    (createAddress {ROOT} {nonce}).toNat,(create2Address {ROOT} 1 initcode).toNat]))
end CallerAddresses
""",
        TIMEOUT,
    )
    hashed, plain, salted = json.loads(
        entry_proof.success(proposal, "creation addresses")
    )
    axioms = checked_module(
        directory,
        "CheckedCreationAddresses",
        header
        + f"""
theorem hashChecked : Keccak.hash initcode = {hashed} := by decide +kernel
theorem plainChecked : createAddress {ROOT} {nonce} = {plain} := by decide +kernel
theorem saltedChecked : create2Address {ROOT} 1 initcode = {salted} := by
  unfold create2Address
  rw [hashChecked]
  decide +kernel

def plain (owner : Address) (nonce : Nat) : Address :=
  if owner = {ROOT} ∧ nonce = {nonce} then {plain} else createAddress owner nonce
def salted (owner : Address) (salt : Word) (code : List Byte) : Address :=
  if owner = {ROOT} ∧ salt = 1 ∧ code = initcode then {salted} else create2Address owner salt code

def cache : Amsterdam.CreationAddresses where
  plain := plain
  salted := salted
  plain_eq := by
    funext owner nonce
    unfold plain
    split
    · rename_i present
      rcases present with ⟨rfl,rfl⟩
      exact plainChecked.symm
    · rfl
  salted_eq := by
    funext owner salt code
    unfold salted
    split
    · rename_i present
      rcases present with ⟨rfl,rfl,rfl⟩
      exact saltedChecked.symm
    · rfl

#print axioms cache
end CallerAddresses
""",
        1,
        timeout=TIMEOUT,
        memory=6144,
    )
    return {"create": plain, "create2": salted, "axioms": axioms}


def fixture_at(directory, solar, selector, gas, balance=10, *, child_code=GAS_CHILD):
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / "world.json"
    path.write_text(
        json.dumps(
            {
                "version": 1,
                "gas": gas,
                "calldata": "0x" + selector.to_bytes(32, "big").hex(),
                "accounts": [
                    account(ROOT, balance=balance),
                    account(TARGET, code=child_code),
                ],
            }
        )
    )
    return world.read(path, str(solar), "exact")


def source_for(model, catalog, image, mir, fixture, reservoir):
    return (
        f"import {MODULE}\nimport SolarTV.EVMIR.State.Observe\nimport CheckedCreationAddresses\n"
        + bindings(model, catalog, image, mir, fork=FORK)
        + f"""
open MIR.AmsterdamCaller
open EVM.Transaction.Reservoir (Meter)

def env : World.Environment := {world.environment_expression(fixture)}
def cfg : EVM.State.Config :=
  {{fork := .amsterdam, opcodes := prices, root := env.address,
    block := {world.context_expression(fixture)}}}
def accounts : List Account := {world.accounts_expression(fixture, image)}
def journal : Journal := ⟨accounts,accounts,[{",".join(world.warm_addresses(fixture, FORK))}],[],[],0⟩
def mirCfg : MIR.State.Config :=
  {{fork := cfg.fork, environment := env, context := cfg.block, entry := true,
    available := ((List.range 256).filter fun op => (available cfg op).available)}}
def initial : MIR.State.Frame := {{world := journal, memory := [], arguments := []}}
def paired (execution reservoir : Nat) := checkRoot mirCfg functions entry {FUEL} initial
  cfg image {FUEL} ⟨execution,reservoir,0,0⟩ CallerAddresses.cache
def current := paired {fixture["gas"]} {reservoir}
"""
    )


PROPOSAL = """
def meterJson (meter : Meter) : Json :=
  toJson ([meter.execution,meter.reservoir,meter.stateSpent,meter.stateSpilled] : List Int)

def eventJson (event : Binding) : Json := Json.mkObj [
  ("function",toJson event.function),("block",toJson event.block),("instruction",toJson event.instruction),
  ("pc",toJson event.pc),("opcode",toJson event.opcode),
  ("before",meterJson event.before),("after",meterJson event.after),
  ("child",toJson (event.child.map meterJson)),("sample",toJson (event.sample.map BitVec.toNat))]

#eval do
  let receipt ← match current with
    | .error reason => throw (IO.userError reason)
    | .ok receipt => pure receipt
  let observed := (EVM.State.observe cfg .exact receipt.outcome.result).jsonFields
  IO.println <| Json.compress <| Json.mkObj [
    ("events",toJson (receipt.events.map eventJson)),
    ("exhaustion",toJson receipt.exhaustion),
    ("outcome",.arr (observed.push (meterJson receipt.outcome.meter)))]
"""


def optional(value, render=str):
    if value is None:
        return "none"
    return f"(some {render(value)})"


def event_term(event):
    fields = [
        str(event[key]) for key in ("function", "block", "instruction", "pc", "opcode")
    ]
    fields += [
        meter_term(event["before"]),
        meter_term(event["after"]),
        optional(event["child"], meter_term),
        optional(event["sample"]),
    ]
    return "⟨" + ",".join(fields) + "⟩"


def certify_message_boundary(directory, source, event, index):
    opcode, pc = event["opcode"], event["pc"]
    count, membership = {
        0xF0: (3, "Or.inl rfl"),
        0xF5: (4, "Or.inr rfl"),
        0xF1: (7, "Or.inl rfl"),
        0xF2: (7, "Or.inr (Or.inl rfl)"),
        0xF4: (6, "Or.inr (Or.inr (Or.inl rfl))"),
        0xFA: (6, "Or.inr (Or.inr (Or.inr rfl))"),
    }[opcode]
    call = opcode in {0xF1, 0xF2, 0xF4, 0xFA}
    boundary = "Call" if call else "Creation"
    lemma = "call_boundary" if call else "creation_boundary"
    request = " (request : Word)" if call else ""
    decoded_request = "some request" if call else "none"
    requested = "requested" if call else "_"
    require_request = (
        '      let gas ← MIR.State.required requested "missing explicit MIR call request"\n'
        if call
        else ""
    )
    actual_words = "request :: words" if call else "words"
    logical_words = "gas :: operands" if call else "operands"
    request_argument = "request " if call else ""
    return checked_module(
        directory,
        f"{boundary}Boundary{index}",
        source
        + f"""
def pickedOperands : Option (List MIR.State.Operand) := do
  let fn ← (MIR.State.function functions {event["function"]}).toOption
  let block ← fn.blocks[{event["block"]}]?
  if {event["instruction"]} < block.phis.length then none else do
    let inst ← block.instructions[{event["instruction"]} - block.phis.length]?
    match inst.operation with
    | .external (.raw opcode) => if opcode = {opcode} then some inst.operands else none
    | _ => none

theorem found{boundary} : pickedOperands.isSome = true := by decide +kernel

def capturedOperands := pickedOperands.getD []
def atMessage (frame : Frame) : Frame := {{frame with code := image, pc := {pc}}}

theorem paired{boundary} (mir prepared : MIR.State.Frame) (frame : Frame)
    (physicalWorld : Journal) (meter : Meter){request} (words : List Word)
    (decoded : MIR.State.messageArguments mirCfg mir (.raw {opcode}) capturedOperands =
      .ok ({opcode},words,prepared,{decoded_request}))
    (depth : {count} ≤ frame.stack.length) (height : frame.stack.length ≤ 1024)
    (operands : {actual_words} = frame.stack.take {count}) (environment : mirCfg.environment = frame.environment)
    (journal : prepared.world = physicalWorld) (memory : prepared.memory = frame.memory)
    (returnData : prepared.returnData = frame.returnData) :
    EVM.State.Amsterdam.MessageAgreement cfg
      (EVM.State.Amsterdam.instruction cfg physicalWorld (atMessage frame) meter) (do
      let (opcode,operands,next,{requested}) ← MIR.State.messageArguments mirCfg mir (.raw {opcode}) capturedOperands
{require_request}      EVM.State.Amsterdam.instruction cfg next.world
        {{environment := mirCfg.environment, code := [BitVec.ofNat 8 opcode],
          stack := {logical_words}, memory := next.memory, returnData := next.returnData, gas := meter.execution}}
        meter) :=
  EVM.State.Amsterdam.MessageAgreement.of_boundary cfg _ _
    (MIR.AmsterdamCaller.{lemma} mirCfg cfg mir prepared (.raw {opcode}) capturedOperands words {opcode}
      ⟨physicalWorld,atMessage frame,meter⟩ {request_argument}({membership}) decoded
      rfl rfl rfl depth height operands environment journal memory returnData)

#print axioms found{boundary}
#print axioms paired{boundary}
""",
        2,
        timeout=TIMEOUT,
        memory=6144,
    )


def message_sites(events, opcodes):
    return {
        tuple(
            event[key] for key in ("function", "block", "instruction", "pc", "opcode")
        ): event
        for event in events
        if event["opcode"] in opcodes
    }


def check_case(directory, name, source, observed):
    evaluated = entry_proof.lean(directory, "Propose", source + PROPOSAL, TIMEOUT)
    (directory / "Propose.log").write_text(evaluated.stdout + evaluated.stderr)
    proposed = json.loads(entry_proof.success(evaluated, name))
    assert proposed.pop("outcome") == observed, name
    sites = message_sites(proposed["events"], (0xF0, 0xF5))
    if sites:
        proposed["symbolic_creation_boundaries"] = [
            {
                "site": site,
                "axioms": certify_message_boundary(directory, source, event, index),
            }
            for index, (site, event) in enumerate(sites.items())
        ]
    if name not in KERNEL_CASES:
        # The full funded routes exceed the kernel's regression budget. Keep
        # the executable comparison and record its evidence without a proof.
        return {**proposed, "rust": observed, "kernel": None}
    rows = ",".join(map(event_term, proposed["events"]))
    axioms = checked_module(
        directory,
        "Certificate",
        source
        + f"""
structure Snapshot where
  observation : EVM.State.Observation
  meter : Meter
  events : List Binding
  exhaustion : Option Nat
  deriving DecidableEq

def snapshot (receipt : Receipt) : Snapshot :=
  ⟨EVM.State.observe cfg .exact receipt.outcome.result,receipt.outcome.meter,
    receipt.events,receipt.exhaustion⟩

theorem agreesWithRust :
    current.toOption.map snapshot =
      some ⟨{amsterdam_storage.expected_observation(observed)}, {meter_term(observed[-1])},
        [{rows}], {optional(proposed["exhaustion"])}⟩ := by
  decide +kernel

#print axioms agreesWithRust
#print axioms MIR.AmsterdamCaller.root_sound
#print axioms EVM.State.Amsterdam.CallerTrace.scan_execute
#print axioms EVM.State.Amsterdam.CallerTrace.gas_sample
#print axioms EVM.State.Amsterdam.split_saturated
#print axioms MIR.AmsterdamEntry.sameChild_run
""",
        6,
        timeout=TIMEOUT,
        memory=6144,
    )
    return {**proposed, "rust": observed, "kernel": axioms}


def root_storage_word(observed, slot):
    slots = next(
        row[4] for row in observed[4] if amsterdam_storage.natural(row[0]) == ROOT
    )
    return next(
        (
            amsterdam_storage.natural(word)
            for key, word in slots
            if amsterdam_storage.natural(key) == slot
        ),
        0,
    )


def verify_route(name, case, selector, cuts, loop_bound):
    events = case["events"]
    opcodes = [event["opcode"] for event in events]
    stop = case["rust"][0]
    creation_cut = cuts["paths"]["chooseCreation"][
        "taken" if selector % 2 else "fallthrough"
    ]
    for event in events:
        if event["opcode"] in {0xF0, 0xF5}:
            assert event["pc"] == creation_cut["pcs"][-1]
    if name == "backend-exhaustion":
        assert stop == "out-of-gas" and case["exhaustion"] is not None
    elif name.endswith("exhaustion"):
        assert stop == "out-of-gas"
        assert opcodes[-1] == (0xF1 if name == "call-exhaustion" else 0xF5)
    else:
        assert stop == ("revert" if name == "revert" else "success")
        assert [op for op in opcodes if op in {0xF0, 0xF1, 0xF5, 0xFA}] == [
            0xF1,
            0xF5 if selector % 2 else 0xF0,
            *([0xFA] * loop_bound),
        ]
        samples = [event for event in events if event["opcode"] == 0x5A]
        calls = [event for event in events if event["opcode"] == 0xFA]
        loop_samples = samples[-loop_bound:]
        continuation = cuts["creation_continuation"]
        creation = next(event for event in events if event["opcode"] in {0xF0, 0xF5})
        mark = samples[-loop_bound - 1]
        store = next(event for event in events if event["opcode"] == 0x55)
        phases = (
            (creation, mark, continuation["create2" if selector % 2 else "create"]),
            (mark, store, continuation["store"]),
            (store, loop_samples[0], continuation["first_iteration"]),
        )
        for previous, following, prefix in phases:
            assert following["pc"] == prefix["pcs"][-1]
            assert (
                following["before"][0]
                == previous["after"][0] - prefix["execution_charge"]
            )
            assert following["before"][1:] == previous["after"][1:]
        assert calls[0]["pc"] == continuation["first_iteration"]["call"]
        first_loop = continuation["first_iteration"]["mir"]
        for event, operation in ((loop_samples[0], "gas"), (calls[0], "call")):
            assert event["function"] == first_loop["function"]
            assert event["block"] == first_loop["block"]
            assert event["instruction"] == first_loop[operation]
        assert root_storage_word(case["rust"], continuation["store"]["slot"]) == (
            0 if stop == "revert" else mark["sample"]
        )
        backedge = cuts["paths"]["repeatCall"]["taken"]
        for sample, call in zip(loop_samples, calls, strict=True):
            assert sample["pc"] == backedge["pcs"][-1]
            assert call["pc"] + 1 == cuts["loop_reply"]["resume_pc"]
            assert sample["after"] == call["before"]
        for call, (prior, sample) in zip(
            calls[:-1], pairwise(loop_samples), strict=True
        ):
            assert (
                sample["before"][0] == call["after"][0] - backedge["execution_charge"]
            )
            assert sample["before"][1:] == call["after"][1:]
            assert sample["sample"] < prior["sample"]
        for event in samples:
            assert event["sample"] == event["before"][0] - 2 == event["after"][0]
        assert 0x55 in opcodes and 0x54 in opcodes
        output = cuts["output_tail"]
        load = next(event for event in events if event["opcode"] == 0x54)
        exit_charge = cuts["paths"]["repeatCall"]["fallthrough"]["execution_charge"]
        assert load["pc"] == output["before_load"][-1]
        assert (
            load["before"][0]
            == calls[-1]["after"][0] - exit_charge - output["before_charge"]
        )
        assert load["before"][1:] == load["after"][1:] == calls[-1]["after"][1:]
        data = bytes(case["rust"][1])
        offset = output["loaded_output_offset"]
        assert int.from_bytes(data[offset : offset + 32], "big") == mark["sample"]
        if name == "state-spill":
            assert case["rust"][-1][3] > 0
        if name == "static-revert":
            data = bytes(case["rust"][1])
            assert all(call["child"] is not None for call in calls)
            assert len(data) == 192
            assert int.from_bytes(data[:32], "big") == 1
            assert int.from_bytes(data[160:], "big") == 0


def check_entry_budgets(
    directory, solar, executable, image, model, catalog, mir, entry
):
    directory.mkdir()
    install_addresses(directory)
    samples = (entry["first_gas"], entry["second_gas"])
    call = entry["call"]
    budgets = [
        samples[0]["debit_so_far"] - 1,
        samples[0]["debit_so_far"] + 1,
        call["debit_so_far"] - 1,
        call["debit_so_far"],
    ]
    reservoir = CASES["create"][2]
    results = []
    for gas in budgets:
        output = directory / str(gas)
        fixture = fixture_at(output, solar, (1 << 180) + 7, gas)
        install_addresses(output)
        source = source_for(model, catalog, image, mir, fixture, reservoir)
        observed = replay(executable, image, fixture, reservoir)
        result = check_case(output, "entry-boundary", source, observed)
        expected = [
            (
                sample["pc"],
                gas - sample["debit_so_far"] - 2
                if gas >= sample["debit_so_far"] + 2
                else None,
            )
            for sample in samples
            if gas >= sample["debit_so_far"]
        ]
        reached = [
            (event["pc"], event["sample"])
            for event in result["events"]
            if event["opcode"] == 0x5A
        ]
        calls = [event["pc"] for event in result["events"] if event["opcode"] == 0xF1]
        assert reached == expected
        assert calls == ([call["pc"]] if gas >= call["debit_so_far"] else [])
        assert result["rust"][0] == "out-of-gas"
        results.append({"gas": gas, **result})
    print(f"entry boundaries {', '.join(map(str, budgets))} gas", flush=True)
    return results


def check_loop_budgets(
    directory, solar, executable, image, model, catalog, mir, cuts, create, iteration
):
    directory.mkdir()
    install_addresses(directory)
    continuation = cuts["creation_continuation"]
    first = continuation["first_iteration"]
    before_sample = first if iteration == 0 else cuts["paths"]["repeatCall"]["taken"]
    gas_pc = before_sample["pcs"][-1]
    call_pc = first["call"]
    sample = [event for event in create["events"] if event["pc"] == gas_pc][iteration]
    selector, funded, reservoir = CASES["create"]
    at_sample = funded - sample["before"][0]
    results = []
    for gas in (at_sample - 1, at_sample + 1, at_sample + 2):
        output = directory / str(gas)
        fixture = fixture_at(output, solar, selector, gas)
        install_addresses(output)
        source = source_for(model, catalog, image, mir, fixture, reservoir)
        observed = replay(executable, image, fixture, reservoir)
        result = check_case(output, "loop-boundary", source, observed)
        events = result["events"]
        assert any(event["opcode"] == 0x55 for event in events)
        samples = [event["sample"] for event in events if event["pc"] == gas_pc][
            iteration:
        ]
        called = sum(event["pc"] == call_pc for event in events) > iteration
        if gas < at_sample:
            assert not samples and not called
            assert result["exhaustion"] in before_sample["pcs"][:-1]
        elif gas < at_sample + 2:
            assert samples == [None] and not called
        else:
            assert samples == [0] and called
        assert observed[0] == "out-of-gas"
        assert root_storage_word(observed, continuation["store"]["slot"]) == 0
        results.append({"gas": gas, **result})
    print(
        f"loop iteration {iteration + 1} boundaries {', '.join(str(row['gas']) for row in results)} gas",
        flush=True,
    )
    return results


def check_output_budgets(
    directory, solar, executable, image, model, catalog, mir, output_tail, create
):
    directory.mkdir()
    install_addresses(directory)
    selector, funded, reservoir = CASES["create"]
    load_pc = output_tail["before_load"][-1]
    load = next(event for event in create["events"] if event["pc"] == load_pc)
    at_load = funded - load["after"][0]
    at_terminal = at_load + output_tail["after_charge"]
    results = []
    budgets = (at_load - 1, at_load, at_terminal - 1, at_terminal)
    for gas in budgets:
        output = directory / str(gas)
        fixture = fixture_at(output, solar, selector, gas)
        install_addresses(output)
        source = source_for(model, catalog, image, mir, fixture, reservoir)
        observed = replay(executable, image, fixture, reservoir)
        result = check_case(output, "output-boundary", source, observed)
        assert observed[0] == "out-of-gas"
        read = next(event for event in result["events"] if event["opcode"] == 0x54)
        assert read["pc"] == load_pc
        assert read["before"][0] == load["before"][0] - (funded - gas)
        assert read["before"][1:] == read["after"][1:]
        if gas < at_load:
            assert result["exhaustion"] is None
            assert read["before"] == read["after"]
        else:
            assert read["after"][0] == gas - at_load
            assert (
                result["exhaustion"]
                == {
                    at_load: output_tail["after_load"][0],
                    at_terminal - 1: output_tail["after_load"][-2],
                    at_terminal: output_tail["after_load"][-1],
                }[gas]
            )
        assert root_storage_word(observed, output_tail["slot"]) == 0
        results.append({"gas": gas, **result})
    print(f"output boundaries {', '.join(map(str, budgets))} gas", flush=True)
    return results


def check_terminal_budgets(
    directory, solar, executable, image, model, catalog, mir, cuts
):
    directory.mkdir()
    install_addresses(directory)
    records = {}
    _, ceiling, reservoir = CASES["create"]

    def at(fixture, gas):
        return replay(executable, image, {**fixture, "gas": gas}, reservoir)

    for selector, stop, arm in ((0, "success", "returns"), (2, "revert", "reverts")):
        fixture = fixture_at(directory / stop, solar, selector, ceiling)
        low, high = 1, ceiling
        assert at(fixture, low)[0] == "out-of-gas" and at(fixture, high)[0] == stop
        while high - low > 1:
            mid = (low + high) // 2
            observed = at(fixture, mid)[0]
            if observed == stop:
                high = mid
            else:
                assert observed == "out-of-gas"
                low = mid

        adjacent = []
        for gas in (low, high):
            output = directory / f"{stop}-{gas}"
            input_fixture = fixture_at(output, solar, selector, gas)
            install_addresses(output)
            source = source_for(model, catalog, image, mir, input_fixture, reservoir)
            adjacent.append(
                check_case(output, "terminal-boundary", source, at(fixture, gas))
            )

        short, funded = adjacent
        assert short["rust"][0] == "out-of-gas"
        assert short["exhaustion"] in cuts["terminal"]["paths"][arm]["pcs"][:-1]
        assert funded["rust"][0] == stop and funded["exhaustion"] is None
        assert len(funded["rust"][1]) == cuts["terminal"]["size"]
        records[stop] = {
            "short": {"gas": low, **short},
            "funded": {"gas": high, **funded},
        }
        print(
            f"terminal {stop} {low}/{high} gas at PC {short['exhaustion']}", flush=True
        )
    return records


def reject_changed_store(
    directory, solar, executable, model, catalog, mir, baseline, body
):
    changed, _ = compile_case(
        solar, directory / "changed-code", body.replace("sstore(7,", "sstore(8,")
    )
    fixture = fixture_at(directory, solar, 0, 160_000)
    install_addresses(directory)
    source = source_for(model, catalog, changed, mir, fixture, 350_000)
    observed = replay(executable, changed, fixture, 350_000)
    assert observed[0] == baseline[0] == "success" and observed[1] != baseline[1]

    def slots(result):
        return next(
            row[4] for row in result[4] if amsterdam_storage.natural(row[0]) == ROOT
        )

    assert [amsterdam_storage.natural(key) for key, _ in slots(baseline)] == [7]
    assert [amsterdam_storage.natural(key) for key, _ in slots(observed)] == [8]
    rejected = entry_proof.lean(
        directory,
        "ChangedStore",
        source
        + '#eval IO.println (match current with | .error reason => reason | .ok _ => "")\n',
        TIMEOUT,
    )
    diagnostic = entry_proof.success(rejected, "changed store").strip()
    assert diagnostic == "Amsterdam local operands, opcode or journal differ from MIR"
    return {"runtime_sha256": digest(changed), "rust": observed, "rejected": diagnostic}


def install_addresses(directory):
    name = "CheckedCreationAddresses.olean"
    shutil.copyfile(directory.parent / name, directory / name)


def check_ordinary_cut(directory, solar, executable, catalog):
    directory.mkdir(parents=True)
    solidity = directory / "Caller.sol"
    solidity.write_text(
        "contract Caller { fallback() external { assembly { mstore(0, gas()) return(0, 32) } } }"
    )
    artifact, _ = compile_fixture(str(solar), directory, solidity, fork="cancun")
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(directory, "Caller")
    model = type_prune.export(mir, str(executable), TIMEOUT)
    fixture = fixture_at(directory, solar, 0, 0)
    source = (
        "import SolarTV.MIR.Transforms.PricedEntry\n"
        + bindings(model, catalog, image, mir, fork="cancun")
        + f"""
open MIR.PricedEntry

def env : World.Environment := {world.environment_expression(fixture)}
def cfg : EVM.State.Config := {{fork := .cancun, opcodes := prices, root := env.address}}
def accounts : List Account := {world.accounts_expression(fixture, image)}
def journal : Journal := ⟨accounts,accounts,[{",".join(world.warm_addresses(fixture, "cancun"))}],[],[],0⟩
def mirCfg : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := cfg.block, entry := true,
    available := ((List.range 256).filter fun op => (available cfg op).available)}}
def initial : MIR.State.Frame := {{world := journal,memory := [],arguments := []}}
def metered (gas : Nat) :=
  EVM.State.GasTrace.toBoundary cfg (image.length+1) 128 journal (rootFrame mirCfg image gas)
def cutAfterSample (gas : Nat) : Bool :=
  (metered gas).toOption.any fun trace => backendExhaustion trace &&
    (schedule trace.debits).length == 1
"""
    )
    proposal = entry_proof.lean(
        directory,
        "ProposeOrdinary",
        source
        + "#eval IO.println (toJson ((List.range 128).find? cutAfterSample)).compress\n",
        TIMEOUT,
    )
    gas = json.loads(entry_proof.success(proposal, "ordinary gas cut"))
    assert gas is not None
    observed = heap_entry.observe(
        image, {**fixture, "gas": gas}, "cancun", str(executable), TIMEOUT
    )
    assert observed[:3] == ["out-of-gas", [], 0]
    axioms = checked_module(
        directory,
        "OrdinaryCut",
        source
        + f"""
theorem afterSample :
    cutAfterSample {gas} = true ∧
      (checkRoot mirCfg functions entry 128 initial cfg image 128 {gas}).toOption.map
        (fun r => (r.result.stop,r.result.gas,r.samples.length,r.result.world)) =
        some (.outOfGas,0,1,journal) := by decide +kernel
#print axioms afterSample
#print axioms MIR.PricedEntry.root_sound
""",
        2,
        timeout=TIMEOUT,
    )
    return {
        "gas": gas,
        "rust": observed,
        "axioms": axioms,
        "runtime_sha256": digest(image),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    parser.add_argument("--case", action="append", choices=CASES)
    parser.add_argument("--loop-bound", choices=(2, 3, 4, 5), default=2, type=int)
    parser.add_argument("--call-value", choices=range(1, 10), default=3, type=int)
    args = parser.parse_args()
    solar, executable, output = (
        path.resolve() for path in (args.solar, args.replay, args.output)
    )
    compiled = output / "compile"
    body = caller_body(args.loop_bound, args.call_value)
    image, compiler = compile_case(solar, compiled, body)
    mir = captured_mir(compiled, "Caller")
    model = type_prune.export(mir, str(executable), TIMEOUT)
    catalog = native.catalog(str(executable), TIMEOUT)
    addresses = checked_addresses(output)
    cuts_directory = output / "cuts"
    selector, gas, reservoir = CASES["create"]
    cuts_fixture = fixture_at(cuts_directory, solar, selector, gas)
    install_addresses(cuts_directory)
    cuts_source = source_for(model, catalog, image, mir, cuts_fixture, reservoir)
    cuts = certify_cuts(cuts_directory, image, model, catalog, cuts_source)
    checked = {}
    for name in args.case or CASES:
        directory = output / name
        selector, gas, reservoir = CASES[name]
        fixture = fixture_at(
            directory,
            solar,
            selector,
            gas,
            0 if name == "unfunded-value" else 10,
            child_code=EMPTY_REVERT_CHILD if name == "static-revert" else GAS_CHILD,
        )
        install_addresses(directory)
        source = source_for(model, catalog, image, mir, fixture, reservoir)
        observed = replay(executable, image, fixture, reservoir)
        checked[name] = check_case(directory, name, source, observed)
        verify_route(name, checked[name], selector, cuts, args.loop_bound)
        print(
            f"{name} {observed[0]} {len(checked[name]['events'])} metered events",
            flush=True,
        )
    calls = message_sites(
        (event for case in checked.values() for event in case["events"]),
        (0xF1, 0xF2, 0xF4, 0xFA),
    )
    call_boundaries = [
        {
            "site": site,
            "axioms": certify_message_boundary(
                cuts_directory, cuts_source, event, index
            ),
        }
        for index, (site, event) in enumerate(calls.items())
    ]
    changed = (
        reject_changed_store(
            output / "changed-store",
            solar,
            executable,
            model,
            catalog,
            mir,
            checked["create"]["rust"],
            body,
        )
        if "create" in checked
        else None
    )
    ordinary = check_ordinary_cut(output / "ordinary-cut", solar, executable, catalog)
    terminal_budgets = (
        check_terminal_budgets(
            output / "terminal-budgets",
            solar,
            executable,
            image,
            model,
            catalog,
            mir,
            cuts,
        )
        if not args.case
        else None
    )
    entry_budgets = (
        check_entry_budgets(
            output / "entry-budgets",
            solar,
            executable,
            image,
            model,
            catalog,
            mir,
            cuts["entry"],
        )
        if not args.case
        else None
    )
    loop_budgets = (
        [
            check_loop_budgets(
                output / folder,
                solar,
                executable,
                image,
                model,
                catalog,
                mir,
                cuts,
                checked["create"],
                iteration,
            )
            for iteration, folder in (
                (0, "after-store-budgets"),
                (args.loop_bound - 1, "repeat-loop-budgets"),
            )
        ]
        if not args.case
        else [None, None]
    )
    output_budgets = (
        check_output_budgets(
            output / "output-budgets",
            solar,
            executable,
            image,
            model,
            catalog,
            mir,
            cuts["output_tail"],
            checked["create"],
        )
        if not args.case
        else None
    )
    (output / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": digest(solar.read_bytes()),
                "replay_sha256": digest(executable.read_bytes()),
                "runtime_sha256": digest(image),
                "mir_sha256": digest(mir.encode()),
                "capture_neutral": True,
                "import_correspondence": source_mir.evidence(),
                "checked_addresses": addresses,
                "cases": checked,
                "loop_bound": args.loop_bound,
                "call_value": args.call_value,
                "symbolic_cuts": cuts,
                "symbolic_call_boundaries": call_boundaries,
                "terminal_budgets": terminal_budgets,
                "entry_budgets": entry_budgets,
                "first_loop_budgets": loop_budgets[0],
                "repeat_loop_budgets": loop_budgets[1],
                "output_budgets": output_budgets,
                "changed_store": changed,
                "ordinary_cut": ordinary,
            },
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
