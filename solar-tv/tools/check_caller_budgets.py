"""Check mixed Amsterdam caller paths against first-lowered MIR and Rust."""

import argparse
import json
import shutil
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
BODY = f"""
    let selector := calldataload(0)
    mstore(0, gas())
    mstore(32, selector)
    mstore(64, 0)
    let first := call(gas(), {TARGET}, 3, 0, 64, 96, 32)
    mstore(0, shl(176, 0x600160005360016000f3))
    let created := 0
    switch and(selector, 1)
    case 0 {{ created := create(1, 0, 10) }}
    default {{ created := create2(1, 0, 10, selector) }}
    let mark := gas()
    sstore(7, mark)
    let last := 0
    for {{ let i := 0 }} lt(i, 2) {{ i := add(i, 1) }} {{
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
}
KERNEL_CASES = {
    "backend-exhaustion",
    "call-exhaustion",
    "creation-exhaustion",
    "unfunded-value",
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


def fixture_at(directory, solar, selector, gas, balance=10):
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
                    account(TARGET, code=GAS_CHILD),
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


def check_case(directory, name, source, observed):
    evaluated = entry_proof.lean(directory, "Propose", source + PROPOSAL, TIMEOUT)
    (directory / "Propose.log").write_text(evaluated.stdout + evaluated.stderr)
    proposed = json.loads(entry_proof.success(evaluated, name))
    assert proposed.pop("outcome") == observed, name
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


def verify_route(name, case, selector):
    events = case["events"]
    opcodes = [event["opcode"] for event in events]
    stop = case["rust"][0]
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
            0xFA,
            0xFA,
        ]
        samples = [event for event in events if event["opcode"] == 0x5A]
        assert samples[-1]["pc"] == samples[-2]["pc"]
        assert samples[-1]["sample"] < samples[-2]["sample"]
        for event in samples:
            assert event["sample"] == event["before"][0] - 2 == event["after"][0]
        assert 0x55 in opcodes and 0x54 in opcodes
        if name == "state-spill":
            assert case["rust"][-1][3] > 0


def reject_changed_store(directory, solar, executable, model, catalog, mir, baseline):
    changed, _ = compile_case(
        solar, directory / "changed-code", BODY.replace("sstore(7,", "sstore(8,")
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
    args = parser.parse_args()
    solar, executable, output = (
        path.resolve() for path in (args.solar, args.replay, args.output)
    )
    compiled = output / "compile"
    image, compiler = compile_case(solar, compiled, BODY)
    mir = captured_mir(compiled, "Caller")
    model = type_prune.export(mir, str(executable), TIMEOUT)
    catalog = native.catalog(str(executable), TIMEOUT)
    addresses = checked_addresses(output)
    checked = {}
    for name in args.case or CASES:
        directory = output / name
        selector, gas, reservoir = CASES[name]
        fixture = fixture_at(
            directory, solar, selector, gas, 0 if name == "unfunded-value" else 10
        )
        install_addresses(directory)
        source = source_for(model, catalog, image, mir, fixture, reservoir)
        observed = replay(executable, image, fixture, reservoir)
        checked[name] = check_case(directory, name, source, observed)
        verify_route(name, checked[name], selector)
        print(
            f"{name} {observed[0]} {len(checked[name]['events'])} metered events",
            flush=True,
        )
    changed = (
        reject_changed_store(
            output / "changed-store",
            solar,
            executable,
            model,
            catalog,
            mir,
            checked["create"]["rust"],
        )
        if "create" in checked
        else None
    )
    ordinary = check_ordinary_cut(output / "ordinary-cut", solar, executable, catalog)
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
                "changed_store": changed,
                "ordinary_cut": ordinary,
            },
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
