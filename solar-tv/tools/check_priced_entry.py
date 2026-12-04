"""Derive and verify root MIR gas inputs from emitted value-bearing CALLs."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, digest
from check_backend_entry import bindings, setup
from check_budgeted_call import CHILD, DESTINATION
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import entry_proof, heap_entry, native, source_mir, type_prune, world
from validator.check import build_model
from validator.common import Program

MODULE = "SolarTV.MIR.Transforms.PricedEntry"
TIMEOUT = 120
FUEL = 128
SOURCE = """contract Caller {
    fallback() external {
        assembly {
            mstore(0, 0xaabb)
            let requested := gas()
            if iszero(call(requested, 0x2222, 3, 0, 64, 96, 32)) { revert(0, 0) }
            return(96, 32)
        }
    }
}
"""


def source_bindings(model, catalog, image, fixture, mir):
    return (
        f"import {MODULE}\n"
        + bindings(model, catalog, image, mir)
        + setup(fixture)
        + f"""
open SolarTV.MIR.PricedEntry
open EVM.State.GasTrace (toBoundary)

def initial : MIR.State.Frame := {{world := journal, memory := [], arguments := []}}
def traced (gas : Nat) :=
  toBoundary cfg (image.length+1) {FUEL} journal (rootFrame mirCfg image gas)
def paired (gas : Nat) :=
  checkRoot mirCfg functions entry {FUEL} initial cfg image {FUEL} gas
"""
    )


def propose(directory, source, gas):
    lean = f"""
#eval do
  let .ok trace := traced {gas} | throw (IO.userError "physical trace rejected")
  let result ← match paired {gas} with
    | .error reason => throw (IO.userError reason)
    | .ok receipt => pure receipt
  let outcome := match result.result.stop with
    | .success => "success" | .reverted => "revert"
    | .outOfGas => "out-of-gas" | .exception => "exception"
  let messages := trace.debits.filter fun (row : GasTrace.Debit) => callOp row.opcode.toNat
  let creations := trace.debits.filter fun (row : GasTrace.Debit) => creationOp row.opcode.toNat
  IO.println <| Json.compress <| Json.mkObj [
    ("status", toJson outcome),
    ("data", toJson (result.result.data.map BitVec.toNat)),
    ("gas", toJson result.result.gas),
    ("refund", toJson result.result.world.refund),
    ("samples", toJson (result.samples.map fun (row : Sample) =>
      [row.function,row.block,row.instruction,row.pc,row.gasBefore])),
    ("budgets", toJson result.budgets),
    ("returned", toJson result.returned),
    ("effects", toJson ((trace.debits.filter fun (row : GasTrace.Debit) => row.state.isSome).map fun (row : GasTrace.Debit) =>
      [row.pc,row.opcode.toNat,row.before,row.after])),
    ("calls", Json.arr (messages.map (fun (row : GasTrace.Debit) =>
      Json.mkObj [
        ("pc", toJson row.pc),
        ("after", toJson row.after),
        ("preparation", toJson (row.call.map fun (call : GasTrace.CallEvent) => row.before-call.prepared)),
        ("forwarded", toJson (row.message.map GasTrace.MessageDebit.supplied)),
        ("charged", toJson (row.message.map GasTrace.MessageDebit.charged)),
        ("unused", toJson (row.message.map GasTrace.MessageDebit.returned))] )).toArray),
    ("creations", Json.arr (creations.map (fun (row : GasTrace.Debit) =>
      let event : Option GasTrace.CreationEvent :=
        match row.state with | some (.creation event) => some event | _ => none
      Json.mkObj [
        ("pc", toJson row.pc),
        ("opcode", toJson row.opcode.toNat),
        ("before", toJson row.before),
        ("after", toJson row.after),
        ("prepared", toJson (event.map GasTrace.CreationEvent.prepared)),
        ("forwarded", toJson (event.bind GasTrace.CreationEvent.forwarded)),
        ("result", toJson (event.map fun (created : GasTrace.CreationEvent) => toString created.result.toNat)),
        ("data", toJson (event.map fun (created : GasTrace.CreationEvent) => created.data.map BitVec.toNat))])).toArray)]
"""
    result = entry_proof.lean(directory, f"Propose{gas}", source + lean, TIMEOUT)
    (directory / f"Propose{gas}.log").write_text(result.stdout + result.stderr)
    return json.loads(entry_proof.success(result, "priced direct MIR"))


def certify(directory, source, gas, *, memory=2048):
    proof = f"""
def proposed := (paired {gas}).toOption
theorem existsReceipt : proposed.isSome = true := by decide +kernel
def receipt : Receipt := proposed.get existsReceipt
theorem checked : paired {gas} = .ok receipt := by
  have extracted : proposed = some receipt := (Option.some_get existsReceipt).symm
  cases result : paired {gas} <;>
    simp [proposed, result, Except.toOption] at extracted ⊢ <;> exact extracted

theorem emitted :
    (EVM.State.execute {FUEL} cfg journal (rootFrame mirCfg image {gas})).map
      (fun result => {{result with work := 0}}) = .ok receipt.result :=
  root_sound mirCfg functions entry {FUEL} initial cfg image {FUEL} {gas} receipt checked

#print axioms emitted
"""
    return checked_module(
        directory, f"Verify{gas}", source + proof, 1, timeout=TIMEOUT, memory=memory
    )


def replay_terminal(image, fixture, gas, witness, executable):
    physical = heap_entry.observe(
        image, {**fixture, "gas": gas}, FORK, executable, TIMEOUT
    )
    entry_proof.require(
        physical[:4] == [witness[key] for key in ("status", "data", "gas", "refund")],
        "Rust EVM terminal gas or data differs",
    )
    return physical


def replay_root(mir, model, image, fixture, gas, witness, executable):
    declarations = {fn["id"]: fn["return_buffer"] for fn in model["functions"]}
    samples = [
        {
            "function": declarations[function],
            "block": block,
            "instruction": instruction,
            "gas": before,
        }
        for function, block, instruction, _, before in witness["samples"]
    ]
    state = {
        **fixture,
        "gas": None,
        "gas_policy": None,
        "message_gas": witness["budgets"],
        "memory": {"size": 0, "data": []},
    }
    program = Program(
        ("world-entry", "mir"),
        [],
        "",
        "",
        replay_ir=mir,
        selector="entry",
        evm_version=FORK,
        world=state,
    )
    replayed = native.replay(
        program,
        program,
        [],
        executable=executable,
        timeout=TIMEOUT,
        mir_gas_samples=samples,
    )
    before, after = map(json.loads, replayed["observations"])
    entry_proof.require(before == after, "Rust direct MIR replay is unstable")
    physical = replay_terminal(image, fixture, gas, witness, executable)
    entry_proof.require(
        [
            before["outcome"],
            before["data"],
            [account[:5] for account in before["accounts"]],
            before["logs"],
        ]
        == [physical[0], physical[1], physical[4], physical[5]]
        and before["message_gas"] == witness["returned"],
        "Rust MIR and emitted observations differ",
    )
    return {"mir": before, "evm": physical}, samples


def replay(mir, model, image, fixture, gas, witness, executable):
    root, samples = replay_root(mir, model, image, fixture, gas, witness, executable)
    if not witness["calls"]:
        return root
    (call,) = witness["calls"]
    funded = call["preparation"] is not None
    physical_fixture = {**fixture, "gas": gas}
    before_call = heap_entry.observe(
        image, physical_fixture, FORK, executable, TIMEOUT, pc=call["pc"]
    )
    entry_proof.require(
        before_call["samples"] == [sample["gas"] for sample in samples]
        and before_call["gas"] == witness["budgets"][0]
        and len(before_call["memory"]) == 32,
        "independent physical GAS or pre-call frame differs",
    )
    after_call = None
    if funded:
        after_call = heap_entry.observe(
            image, physical_fixture, FORK, executable, TIMEOUT, pc=call["pc"] + 1
        )
        entry_proof.require(
            after_call["gas"] == call["after"] == witness["returned"][0]
            and len(after_call["memory"]) == 128,
            "independent resumed gas or memory differs",
        )
        parent = before_call["gas"] - call["preparation"]
        if call["forwarded"] is None:
            entry_proof.require(
                int(after_call["stack"][0]) == 0
                and not after_call["returndata"]
                and after_call["gas"] == parent + 2300,
                "the rejected value call must return the unused stipend",
            )
        else:
            charged = min(int(before_call["stack"][0]), parent - parent // 64)
            forwarded = charged + 2300
            entry_proof.require(
                call["charged"] == charged
                and call["forwarded"] == forwarded
                and int.from_bytes(bytes(after_call["returndata"])) == forwarded - 2
                and call["unused"] == forwarded - 14,
                "independent EIP-150 forwarding or returned child gas differs",
            )
    return {**root, "call": before_call, "resumed": after_call}


def mutation(output, solar, executable, model, catalog, fixture, good, mir):
    output.mkdir()
    solidity = output / "Caller.sol"
    solidity.write_text(SOURCE.replace("0x2222, 3,", "0x2222, 4,"))
    artifact, _ = compile_fixture(solar, output, solidity)
    changed = bytes.fromhex(artifact["bin-runtime"])
    source = source_bindings(model, catalog, changed, fixture, mir)
    proof = """
def rejection : Option String :=
  match paired 50000 with
  | .ok _ => none
  | .error reason => some reason

theorem changedRequest : rejection = some "physical message request or preparation differs from MIR" := by
  decide +kernel

#print axioms changedRequest
"""
    axioms = checked_module(
        output, "ChangedRequest", source + proof, 1, timeout=TIMEOUT
    )
    evm = heap_entry.observe(
        changed, {**fixture, "gas": 50000}, FORK, executable, TIMEOUT
    )
    entry_proof.require(
        evm[:4] == good[:4]
        and evm[4] != good[4]
        and evm[5] == good[5]
        and next(account for account in evm[4] if int(account[0]) == DESTINATION)[2]
        == "4",
        "the mutated call must change the actual transfer at the same gas and output",
    )
    return {"runtime_sha256": digest(changed), "evm": evm, "axioms": axioms}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    solar, executable, output = (
        args.solar.resolve(),
        args.replay.resolve(),
        args.output.resolve(),
    )
    output.mkdir(parents=True)
    solidity = output / "Caller.sol"
    solidity.write_text(SOURCE)
    artifact, compiler = compile_fixture(solar, output, solidity)
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(output, "Caller")
    model = type_prune.export(mir, executable, TIMEOUT)
    catalog = native.catalog(executable, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    records = {}
    for label, balance, warm in (
        ("cold", 10, False),
        ("warm", 10, True),
        ("rejected", 2, False),
    ):
        folder = output / label
        folder.mkdir()
        path = folder / "world.json"
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "accounts": [
                        {"address": 65536, "balance": balance},
                        {"address": DESTINATION, "code": "0x" + CHILD.hex()},
                    ],
                    "warm_addresses": [DESTINATION] if warm else [],
                }
            )
        )
        fixture = world.read(path, str(solar), "exact")
        source = source_bindings(model, catalog, image, fixture, mir)
        gas = 50000
        funded = propose(folder, source, gas)
        rows = [(gas, funded)]
        if label == "cold":
            (incoming,) = funded["budgets"]
            (call,) = funded["calls"]
            (sample,) = funded["samples"]
            gas_floor = gas - sample[-1]
            floor = gas - incoming + call["preparation"]
            entry_proof.require(
                call["preparation"] == 2600 + 9000 + 3 + 6
                and call["forwarded"] == call["charged"] + 2300
                and call["forwarded"] - call["unused"] == 14,
                "expected a cold value charge, two memory legs and a returned stipend",
            )
            for remaining in (0, 1):
                budget = gas_floor + remaining
                observed = propose(folder, source, budget)
                entry_proof.require(
                    observed["status"] == "out-of-gas"
                    and observed["samples"] == [[*sample[:-1], remaining]]
                    and not observed["calls"],
                    "GAS must exhaust before the caller issues its message",
                )
                rows.append((budget, observed))
            for budget in (floor - 7, floor - 1):
                observed = propose(folder, source, budget)
                entry_proof.require(
                    observed["status"] == "out-of-gas" and not observed["returned"],
                    "the caller must exhaust before either unpaid expansion",
                )
                rows.append((budget, observed))
        records[label] = []
        for budget, observed in rows:
            axioms = certify(folder, source, budget)
            rust = replay(mir, model, image, fixture, budget, observed, executable)
            records[label].append(
                {"entry_gas": budget, "lean": observed, "rust": rust, "axioms": axioms}
            )
            print(f"{label} {budget} {observed['status']}", flush=True)
    cold_fee = records["cold"][0]["lean"]["calls"][0]["preparation"]
    warm_fee = records["warm"][0]["lean"]["calls"][0]["preparation"]
    entry_proof.require(cold_fee - warm_fee == 2500, "expected a warm account discount")
    cold = world.read(output / "cold" / "world.json", str(solar), "exact")
    changed = mutation(
        output / "mutation",
        solar,
        executable,
        model,
        catalog,
        cold,
        records["cold"][0]["rust"]["evm"],
        mir,
    )
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(executable.read_bytes()),
        "runtime_sha256": digest(image),
        "creation_sha256": digest(bytes.fromhex(artifact["bin"])),
        "lowered_mir_sha256": digest(mir.encode()),
        "abi_and_bytecode_capture_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "checks": records,
        "changed_value": changed,
    }
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
