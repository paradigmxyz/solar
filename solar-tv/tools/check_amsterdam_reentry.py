"""Check emitted Amsterdam reentry against captured MIR and Rust replay."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import digest
from check_amsterdam_messages import FORK, account, meter_term, replay
from check_backend_entry import bindings
from check_payload_reentry import FIXTURE, OWNER, SELECTOR, TARGET, child_code
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import amsterdam_storage, native, source_mir, type_prune, world

MODULE = "SolarTV.MIR.Transforms.AmsterdamCaller"
TIMEOUT = 240
FUEL = 256
RESERVOIR = 270_000


def fixture(directory, solar, payload, value, gas, rollback):
    directory.mkdir()
    request = directory / "world.json"
    calldata = payload.to_bytes(32, "big") + value.to_bytes(32, "big")
    request.write_text(
        json.dumps(
            {
                "version": 1,
                "gas": gas,
                "calldata": "0x" + calldata.hex(),
                "accounts": [
                    account(OWNER, balance=100),
                    account(TARGET, code=child_code(rollback).hex()),
                ],
            }
        )
        + "\n"
    )
    return world.read(request, solar, "exact")


def lean_case(model, catalog, mir, image, state):
    return (
        f"import {MODULE}\nimport SolarTV.EVMIR.State.Observe\n"
        + bindings(model, catalog, image, mir, fork=FORK)
        + f"""
open MIR.AmsterdamCaller
open EVM.Transaction.Reservoir (Meter)

def env : World.Environment := {world.environment_expression(state)}
def cfg : EVM.State.Config :=
  {{fork := .amsterdam, opcodes := prices, root := env.address,
    block := {world.context_expression(state)}}}
def accounts : List Account := {world.accounts_expression(state, image)}
def journal : Journal :=
  ⟨accounts,accounts,[{",".join(world.warm_addresses(state, FORK))}],[],[],0⟩
def mirCfg : MIR.State.Config :=
  {{fork := .amsterdam, environment := env, context := cfg.block, entry := true,
    available := (List.range 256).filter (fun op => (available cfg op).available)}}
def initial : MIR.State.Frame := {{world := journal,memory := [],arguments := []}}
def meter : Meter := ⟨{state["gas"]},{RESERVOIR},0,0⟩
def child : ChildMIR := ⟨{OWNER},{OWNER},{list(SELECTOR)},image,functions,entry,{FUEL}⟩
def check := checkRoot mirCfg functions entry {FUEL} initial cfg image {FUEL} meter .standard [child]
"""
    )


def certify(directory, source, observed, payload, *, reached):
    expected_child = f"[⟨2,.success,{payload}⟩]" if reached else "[]"
    return checked_module(
        directory,
        "Certificate",
        source
        + f"""
structure ChildObservation where
  depth : Nat
  stop : EVM.State.Stop
  pendingSlot : Word
  deriving DecidableEq

def childObservation (child : CheckedChild) : ChildObservation :=
  ⟨child.trace.entry.frame.environment.depth,child.logical.stop,
    slotsRead (account child.logical.world {OWNER}).storage 7⟩

def snapshot (receipt : Receipt) : EVM.State.Observation × Meter × List ChildObservation :=
  ⟨EVM.State.observe cfg .exact receipt.outcome.result,receipt.outcome.meter,
    receipt.children.map childObservation⟩

theorem matchesRust :
    check.toOption.map snapshot =
      some ⟨{amsterdam_storage.expected_observation(observed)}, {meter_term(observed[-1])},
        {expected_child}⟩ := by decide +kernel

#print axioms matchesRust
#print axioms MIR.AmsterdamCaller.root_with_children_sound
#print axioms EVM.State.Amsterdam.CallerTrace.scan_run
#print axioms EVM.State.Amsterdam.CallerTrace.scan_children_sound
""",
        4,
        timeout=TIMEOUT,
        memory=6144,
    )


def slots(observed, address):
    return dict(next(row[4] for row in observed[4] if int(row[0]) == address))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    solar, executable, output = (
        path.resolve() for path in (args.solar, args.replay, args.output)
    )
    output.mkdir()
    compiled = output / "compile"
    compiled.mkdir()
    artifact, compiler = compile_fixture(str(solar), compiled, FIXTURE, fork=FORK)
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(compiled, "ValueReentry")
    model = type_prune.export(mir, str(executable), TIMEOUT)
    catalog = native.catalog(str(executable), TIMEOUT)

    results = {}
    for name, payload, value, gas, rollback, expected in (
        ("commit", 42, 7, 180_000, False, "success"),
        ("rollback", 55, 3, 180_000, True, "revert"),
        ("out-of-gas", 42, 7, 1, False, "out-of-gas"),
    ):
        directory = output / name
        state = fixture(directory, str(solar), payload, value, gas, rollback)
        observed = replay(executable, image, state, RESERVOIR)
        assert observed[0] == expected
        assert slots(observed, OWNER).get("7") == (
            str(payload) if expected == "success" else None
        )
        assert ("9" in slots(observed, TARGET)) == (expected == "success")
        kernel = certify(
            directory,
            lean_case(model, catalog, mir, image, state),
            observed,
            payload,
            reached=expected != "out-of-gas",
        )
        results[name] = {"rust": observed, "kernel": kernel}
        print(name, expected, flush=True)

    changed = output / "changed"
    changed.mkdir()
    source = changed / FIXTURE.name
    source.write_text(FIXTURE.read_text().replace("sstore(7,", "sstore(8,", 1))
    altered, _ = compile_fixture(str(solar), changed, source, fork=FORK)
    changed_image = bytes.fromhex(altered["bin-runtime"])
    assert changed_image != image
    state = fixture(changed / "validation", str(solar), 42, 7, 180_000, False)
    observed = replay(executable, changed_image, state, RESERVOIR)
    assert observed[0] == "success" and slots(observed, OWNER) == {"8": "42"}
    guard = checked_module(
        changed,
        "Reject",
        lean_case(model, catalog, mir, changed_image, state)
        + f"""
def staleImage := checkRoot mirCfg functions entry {FUEL} initial cfg image {FUEL} meter .standard
  [{{child with image := {list(image)}}}]

def rejection : Except String Receipt → Option String
  | .error reason => some reason
  | .ok _ => none

theorem rejectsWrongSlot : rejection check =
    some "Amsterdam local operands, opcode or journal differ from MIR" := by decide +kernel
theorem rejectsChangedImage : rejection staleImage =
    some "Amsterdam child image or entry frame differs from captured MIR" := by decide +kernel

#print axioms rejectsWrongSlot
#print axioms rejectsChangedImage
""",
        2,
        timeout=TIMEOUT,
        memory=6144,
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
                "cases": results,
                "changed": {
                    "runtime_sha256": digest(changed_image),
                    "rust": observed,
                    "kernel": guard,
                },
            },
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
