"""Bind priced Amsterdam CALL and CREATE sites to MIR and pinned EVM replay."""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

from check_abi_bytecode import digest
from check_backend_entry import bindings
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import (
    amsterdam_storage,
    entry_proof,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model
from validator.common import Program

FORK = "amsterdam"
MODULE = "SolarTV.MIR.Transforms.AmsterdamEntry"
TIMEOUT = 180
FUEL = 256
ROOT = 65536
TARGET = 0x2222
GRANDCHILD = 0x3333
GAS_CHILD = "5a5f5260205ff3"
REFILL_INIT = "60015f555f5f555f5f5360015ff3"
REVERT_DATA = "60ab5f5360015ffd"


def account(address, *, code="", balance=0):
    return {"address": address, "code": "0x" + code, "balance": balance}


@dataclass(frozen=True)
class Case:
    name: str
    opcode: str
    body: str
    gas: int
    reservoir: int
    accounts: tuple = ()
    warm: tuple = ()
    stop: str = "success"
    child_stop: str | None = "success"
    child_state: int | None = None
    deposit_stop: str | None = None
    stipend: int = 0


def call_body(opcode, *, value=0, prepare=""):
    amount = f"{value}, " if opcode in {"call", "callcode"} else ""
    return f"""
            {prepare}
            mstore(0, 0xaabb)
            mstore(64, 0)
            let ok := {opcode}(gas(), {TARGET}, {amount}0, 64, 96, 32)
            mstore(0, ok)
            return(0, 128)
"""


def create_body(opcode, initcode, *, salt=17, copy_revert=True):
    size = len(bytes.fromhex(initcode))
    salt_arg = f", {salt}" if opcode == "create2" else ""
    suffix = "return(0, 32)"
    if copy_revert:
        suffix = """
            let size := returndatasize()
            returndatacopy(32, 0, size)
            return(0, add(32, size))
"""
    return f"""
            mstore(64, 0)
            mstore(0, shl({256 - size * 8}, 0x{initcode}))
            let child := {opcode}(3, 0, {size}{salt_arg})
            mstore(0, child)
            {suffix}
"""


def cases():
    yield Case(
        "call-reservation-spill",
        "call",
        call_body("call", value=3),
        20_000,
        181_000,
        child_state=0,
        stipend=2300,
    )
    yield Case(
        "call-reservation-short",
        "call",
        call_body("call", value=3),
        20_000,
        170_000,
        stop="out-of-gas",
        child_stop=None,
    )
    yield Case(
        "call-execution-short",
        "call",
        call_body("call", value=3),
        600,
        300_000,
        stop="out-of-gas",
        child_stop=None,
    )
    yield Case(
        "call-insufficient-balance",
        "call",
        call_body("call", value=20),
        20_000,
        181_000,
        child_stop=None,
    )
    for opcode in ("call", "callcode", "delegatecall", "staticcall"):
        yield Case(
            f"{opcode}-cap",
            opcode,
            call_body(opcode, value=3 if opcode == "call" else 0),
            40_000,
            200_000,
            (account(TARGET, code=GAS_CHILD),),
            (TARGET,) if opcode == "staticcall" else (),
            child_state=0,
            stipend=2300 if opcode == "call" else 0,
        )
    yield Case(
        "call-parent-revert",
        "call",
        call_body("call", value=3).replace("return(0, 128)", "revert(0, 128)"),
        20_000,
        181_000,
        stop="revert",
        child_state=0,
        stipend=2300,
    )
    # The root's slot creation partially spills into execution gas. The
    # delegated child clears it, then its child creates another slot and reverts.
    clear_and_call = "5f5f55" + "5f5f5f5f61" + f"{GRANDCHILD:04x}" + "5af450"
    for stop, tail in (("success", "00"), ("revert", REVERT_DATA), ("exception", "fe")):
        yield Case(
            f"delegatecall-refill-{stop}",
            "delegatecall",
            call_body("delegatecall", prepare="sstore(0, 1)"),
            190_000,
            50_000,
            (
                account(TARGET, code=clear_and_call + tail),
                account(GRANDCHILD, code="60026001555f5ffd"),
            ),
            child_stop=stop,
            child_state=-97_920,
        )
    for opcode in ("create", "create2"):
        yield Case(
            f"{opcode}-refill-and-deposit",
            opcode,
            create_body(opcode, REFILL_INIT),
            110_000,
            200_000,
            child_state=0,
            deposit_stop="success",
        )
        yield Case(
            f"{opcode}-revert",
            opcode,
            create_body(opcode, REVERT_DATA),
            40_000,
            200_000,
            child_stop="revert",
            child_state=0,
            deposit_stop="revert",
        )
        yield Case(
            f"{opcode}-deposit-halt",
            opcode,
            create_body(opcode, "5f5f5360015ff3", copy_revert=False),
            13_400,
            183_600,
            child_state=0,
            deposit_stop="out-of-gas",
        )
        yield Case(
            f"{opcode}-reservation-short",
            opcode,
            create_body(opcode, "5f5f5360015ff3"),
            15_000,
            170_000,
            stop="out-of-gas",
            child_stop=None,
        )
    yield Case(
        "create2-nested-call-revert",
        "create2",
        create_body("create2", "5f5f5f5f5f6122225af1505f5f5360015ff3"),
        110_000,
        220_000,
        (account(TARGET, code="60015f555f5ffd"),),
        child_state=0,
        deposit_stop="success",
    )


def compile_case(solar, directory, body):
    directory.mkdir(parents=True)
    source = directory / "Caller.sol"
    source.write_text(
        "contract Caller { fallback() external { assembly {\n" + body + "} } }\n"
    )
    contract, compiler = compile_fixture(str(solar), directory, source, fork=FORK)
    return bytes.fromhex(contract["bin-runtime"]), compiler


def lean_sources(model, catalog, image, mir, fixture, case):
    warm_addresses = ",".join(world.warm_addresses(fixture, FORK))
    return (
        f"import {MODULE}\nimport SolarTV.EVMIR.State.Observe\n"
        + bindings(model, catalog, image, mir, fork=FORK)
        + f"""
open MIR.AmsterdamEntry
open EVM.Transaction.Reservoir (Meter)

def env : World.Environment := {world.environment_expression(fixture)}
def cfg : EVM.State.Config :=
  {{fork := .amsterdam, opcodes := prices, root := env.address, block := {world.context_expression(fixture)}}}
def accounts : List Account := {world.accounts_expression(fixture, image)}
def journal : Journal := ⟨accounts,accounts,[{warm_addresses}],[],[],0⟩
def mirCfg : MIR.State.Config :=
  {{fork := cfg.fork, environment := env, context := cfg.block, entry := true,
    available := ((List.range 256).filter fun op => (available cfg op).available)}}
def initial : MIR.State.Frame := {{world := journal, memory := [], arguments := []}}
def meter : Meter := ⟨{case.gas},{case.reservoir},0,0⟩
def paired := checkRoot mirCfg functions entry {FUEL} initial cfg image {FUEL} meter
"""
    )


PROPOSE = """
def meterJson (meter : Meter) : Json :=
  toJson ([meter.execution,meter.reservoir,meter.stateSpent,meter.stateSpilled] : List Int)

def stopName : EVM.State.Stop → String
  | .success => "success" | .reverted => "revert" | .outOfGas => "out-of-gas" | .exception => "exception"

#eval do
  let receipt ← match paired with
    | .error reason => throw (IO.userError reason)
    | .ok receipt => pure receipt
  let cut := receipt.binding
  let nested := cut.nested.map fun (child : Nested) => Json.mkObj [
    ("reserved",toJson child.gas.reservation),
    ("retained",meterJson child.gas.parent),
    ("supplied",meterJson child.gas.child),
    ("stop",toJson (stopName child.outcome.result.stop)),
    ("raw",meterJson child.outcome.meter),
    ("deposit_stop",toJson (child.deposited.map (fun (r : Amsterdam.Outcome) => stopName r.result.stop))),
    ("deposited",toJson (child.deposited.map (fun (r : Amsterdam.Outcome) => meterJson r.meter)))]
  IO.println <| Json.compress <| Json.mkObj [
    ("opcode",toJson cut.opcode),
    ("pc",toJson cut.pc),
    ("before",meterJson cut.before),
    ("after",meterJson cut.after),
    ("samples",toJson (cut.samples.map fun (row : MIR.PricedEntry.Sample) =>
      [row.function,row.block,row.instruction,row.pc,row.gasBefore])),
    ("nested",toJson nested)]
"""


def replay(executable, image, fixture, reservoir):
    program = Program(
        ("world-entry", "evmir"), [], "", "", evm_version=FORK, world=fixture
    )
    return amsterdam_storage.replay_frame(
        program, image, reservoir, [], str(executable), TIMEOUT
    )


def meter_term(values):
    return "⟨" + ",".join(map(str, values)) + "⟩"


def stop_term(stop):
    return {
        "success": ".success",
        "revert": ".reverted",
        "out-of-gas": ".outOfGas",
        "exception": ".exception",
    }[stop]


def certify(directory, source, observed, proposed):
    expected = amsterdam_storage.expected_observation(observed)
    child = proposed["nested"]
    nested = "none"
    if child is not None:
        deposit = "none"
        if child["deposit_stop"] is not None:
            deposit = f"some ({stop_term(child['deposit_stop'])},{meter_term(child['deposited'])})"
        nested = (
            f"some ⟨{child['reserved']},{meter_term(child['retained'])},"
            f"{meter_term(child['supplied'])},{stop_term(child['stop'])},"
            f"{meter_term(child['raw'])},{deposit}⟩"
        )
    return checked_module(
        directory,
        "Certificate",
        source
        + f"""
structure ChildMeters where
  reservation : Nat
  retained : Meter
  supplied : Meter
  stop : EVM.State.Stop
  raw : Meter
  deposit : Option (EVM.State.Stop × Meter)
  deriving DecidableEq

def childMeters (child : Nested) : ChildMeters :=
  ⟨child.gas.reservation,child.gas.parent,child.gas.child,child.outcome.result.stop,
    child.outcome.meter,child.deposited.map fun outcome => (outcome.result.stop,outcome.meter)⟩

structure Snapshot where
  observation : EVM.State.Observation
  terminal : Meter
  before : Meter
  after : Meter
  child : Option ChildMeters
  deriving DecidableEq

def snapshot (receipt : Receipt) : Snapshot :=
  ⟨EVM.State.observe cfg .exact receipt.outcome.result,receipt.outcome.meter,
    receipt.binding.before,receipt.binding.after,receipt.binding.nested.map childMeters⟩

theorem agreesWithReplay :
    paired.toOption.map snapshot =
      some ⟨{expected},{meter_term(observed[-1])},{meter_term(proposed["before"])},
        {meter_term(proposed["after"])},{nested}⟩ := by decide +kernel

#print axioms agreesWithReplay
#print axioms MIR.AmsterdamEntry.root_sound
#print axioms EVM.State.Amsterdam.split_exact
#print axioms EVM.State.Amsterdam.Child.finish_checkpoint
""",
        4,
        timeout=TIMEOUT,
        memory=6144,
    )


def validate_case(case, proposed, observed):
    entry_proof.require(
        observed[0] == case.stop, f"unexpected root stop for {case.name}"
    )
    nested = proposed["nested"]
    if case.child_stop is None:
        entry_proof.require(nested is None, "a rejected message ran a child")
        if case.stop == "success":
            entry_proof.require(
                observed[-1][1:] == [case.reservoir, 0, 0]
                and observed[1][:32] == [0] * 32
                and not observed[5],
                "a rejected value transfer must release the reservation and return zero",
            )
            return
        entry_proof.require(
            observed[-1] == [0, case.reservoir, 0, 0], "root rollback differs"
        )
        return
    entry_proof.require(
        nested is not None
        and nested["stop"] == case.child_stop
        and nested["raw"][2] == case.child_state
        and nested["deposit_stop"] == case.deposit_stop,
        f"unexpected nested settlement for {case.name}",
    )
    retained, supplied = nested["retained"], nested["supplied"]
    affordable = retained[0] + supplied[0] - case.stipend
    entry_proof.require(
        supplied == [affordable - affordable // 64 + case.stipend, retained[1], 0, 0],
        "forwarding must use execution gas after reservation and start a fresh ledger",
    )
    if case.name == "call-reservation-spill":
        entry_proof.require(
            nested["reserved"] == 183_600 and observed[-1][1:] == [0, 183_600, 2600],
            "a value call must spill the shortfall into execution gas",
        )
    if case.name.endswith("-cap"):
        entry_proof.require(
            int.from_bytes(bytes(observed[1][96:128]), "big") == supplied[0] - 2,
            "independent child GAS differs from the forwarded execution budget",
        )
    if case.name == "call-parent-revert":
        entry_proof.require(
            observed[-1][1:] == [case.reservoir, 0, 0] and not observed[5],
            "reverting caller must restore its reservation and discard transfer logs",
        )
    if case.deposit_stop == "success":
        entry_proof.require(
            nested["reserved"] == 183_600
            and nested["deposited"][2] == 1530
            and observed[-1][1:] == [case.reservoir - 185_130, 185_130, 0],
            "deployment must deposit code in the state meter after the initcode refill",
        )
    if case.deposit_stop in {"revert", "out-of-gas"}:
        entry_proof.require(
            observed[-1][1:] == [case.reservoir, 0, 0],
            "failed deployment must return the account reservation",
        )


def mutation(solar, executable, output, catalog, case, fixture, model, mir, observed):
    body = {
        "call-reservation-spill": call_body("call", value=4),
        "create2-refill-and-deposit": create_body("create2", REFILL_INIT, salt=18),
    }.get(case.name)
    if body is None:
        return None
    image, _ = compile_case(solar, output, body)
    source = lean_sources(model, catalog, image, mir, fixture, case)
    axioms = checked_module(
        output,
        "ChangedRequest",
        source
        + """
def rejection : Option String :=
  match paired with
  | .ok _ => none
  | .error reason => some reason

theorem rejectsChangedRequest :
    rejection = some "Amsterdam physical message operands or journal differ from MIR" := by
  decide +kernel
#print axioms rejectsChangedRequest
""",
        1,
        timeout=TIMEOUT,
        memory=6144,
    )
    changed = replay(executable, image, fixture, case.reservoir)
    entry_proof.require(
        changed[0] == observed[0] and changed[4] != observed[4],
        "changed request must alter the independently replayed account state",
    )
    return {"runtime_sha256": digest(image), "rust": changed, "axioms": axioms}


def check_case(solar, executable, output, catalog, case):
    image, compiler = compile_case(solar, output, case.body)
    mir = captured_mir(output, "Caller")
    model = type_prune.export(mir, str(executable), TIMEOUT)
    request = output / "world.json"
    request.write_text(
        json.dumps(
            {
                "version": 1,
                "gas": case.gas,
                "accounts": [account(ROOT, balance=10), *case.accounts],
                "warm_addresses": list(case.warm),
            }
        )
    )
    fixture = world.read(request, str(solar), "exact")
    source = lean_sources(model, catalog, image, mir, fixture, case)
    result = entry_proof.lean(output, "Propose", source + PROPOSE, TIMEOUT)
    (output / "Propose.log").write_text(result.stdout + result.stderr)
    proposed = json.loads(entry_proof.success(result, case.name))
    observed = replay(executable, image, fixture, case.reservoir)
    validate_case(case, proposed, observed)
    axioms = certify(output, source, observed, proposed)
    changed = mutation(
        solar,
        executable,
        output / "changed",
        catalog,
        case,
        fixture,
        model,
        mir,
        observed,
    )
    print(f"{case.name} {case.stop} {observed[-1]}", flush=True)
    return {
        "compiler": compiler,
        "opcode": case.opcode,
        "runtime_sha256": digest(image),
        "mir_sha256": digest(mir.encode()),
        "world_sha256": digest(request.read_bytes()),
        "initial_meter": [case.gas, case.reservoir, 0, 0],
        "binding": proposed,
        "rust": observed,
        "axioms": axioms,
        "changed_request": changed,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    available = {case.name: case for case in cases()}
    parser.add_argument("--case", action="append", choices=available)
    args = parser.parse_args()
    solar, executable, output = (
        args.solar.resolve(),
        args.replay.resolve(),
        args.output.resolve(),
    )
    catalog = native.catalog(str(executable), TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    checked = {
        name: check_case(solar, executable, output / name, catalog, available[name])
        for name in args.case or available
    }
    (output / "report.json").write_text(
        json.dumps(
            {
                "compiler_sha256": digest(solar.read_bytes()),
                "replay_sha256": digest(executable.read_bytes()),
                "capture_neutral": True,
                "import_correspondence": source_mir.evidence(),
                "cases": checked,
            },
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
