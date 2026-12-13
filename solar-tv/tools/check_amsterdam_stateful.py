"""Check compiled sibling calls, a storage loop and an overlapping copy in Amsterdam."""

import argparse
import json
import os
import subprocess
from dataclasses import dataclass
from pathlib import Path

from check_abi_bytecode import digest
from check_amsterdam_messages import FORK, replay
from check_spill_join import checked_module
from check_spill_layout import compile_fixture
from validator import amsterdam_storage, entry_proof, evaluate, transaction, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.State.Transactions.Stateful"
TRACE = "SolarTV.EVMIR.State.Transactions.CallerTrace"
SOURCE = (
    Path(__file__).resolve().parents[1]
    / "examples/solidity/corpus/AmsterdamStateful.sol"
)
TIMEOUT = 360
ROOT, SENDER, CHILD, BENEFICIARY, OTHER = range(65536, 65541)
RESERVOIR = 50_000
SLOT_GAS = 97_920
BALANCE = 10**12


@dataclass(frozen=True)
class Scenario:
    mode: int
    count: int
    destination: int
    source: int
    length: int
    target: int = CHILD
    key: int = 0
    value: int = 42

    def calldata(self):
        return "0x" + "".join(
            f"{word:064x}"
            for word in (
                self.target,
                self.key,
                self.value,
                self.mode,
                self.count,
                self.destination,
                self.source,
                self.length,
            )
        )

    def returned(self, counter, cleared):
        memory = bytearray(
            counter.to_bytes(32, "big") + cleared.to_bytes(32, "big") + bytes(32)
        )
        memory.extend(
            bytes(
                max(0, max(self.destination, self.source) + self.length - len(memory))
            )
        )
        memory[self.destination : self.destination + self.length] = memory[
            self.source : self.source + self.length
        ]
        return list(memory[:64])


def encode_address(address):
    return f"0x{address:040x}"


def account(address, image=b"", *, balance=0, storage=()):
    return {
        "address": encode_address(address),
        "nonce": int(bool(image)),
        "balance": hex(balance),
        "code": "0x" + image.hex(),
        "storage": [[hex(key), hex(value)] for key, value in storage],
    }


def block_world(images):
    return [
        account(ROOT, images[0], storage=[(0, 10)]),
        account(SENDER, balance=BALANCE),
        account(CHILD, images[1]),
        account(OTHER, images[1], storage=[(0, 99)]),
    ]


def frame_world(directory, args, images, scenario, gas):
    path = directory / "world.json"
    accounts = block_world(images)
    accounts[0]["code"] = "0x"
    path.write_text(
        json.dumps(
            {
                "version": 1,
                "address": ROOT,
                "calldata": scenario.calldata(),
                "gas": gas,
                "accounts": [
                    {**row, "storage": dict(row["storage"])} for row in accounts
                ],
            }
        )
    )
    return world.read(path, str(args.solar), "exact")


def case_trace(scenario):
    first_spill = SLOT_GAS - RESERVOIR
    reverted = scenario.mode == 1
    rows = [
        f"⟨.success,{SLOT_GAS},{first_spill},0,{first_spill},0⟩",
        (
            f"⟨{'.reverted' if reverted else '.success'},-{SLOT_GAS},0,{SLOT_GAS},"
            f"{first_spill if reverted else 0},{0 if reverted else RESERVOIR}⟩"
        ),
    ]
    counter = list(range(11, 11 + scenario.count))
    return f"""
open EVM.State.Amsterdam EVM.State.Amsterdam.CallerTrace

structure ChildGas where
  stop : EVM.State.Stop
  stateSpent : Int
  spilled : Nat
  reservoir : Nat
  parentSpilled : Nat
  parentReservoir : Nat
  deriving DecidableEq

def trace := scan tvWorldConfig (fuel := 512) ⟨initial,frame,⟨frame.gas,{RESERVOIR},0,0⟩⟩

def childGas (report : Report) : List ChildGas := report.events.filterMap fun event =>
  match event.effect with
  | .resumed resumed (some (_, child)) => some
      ⟨child.result.stop,child.meter.stateSpent,child.meter.stateSpilled,child.meter.reservoir,
        resumed.meter.stateSpilled,resumed.meter.reservoir⟩
  | _ => none

def counterWrites (report : Report) : List Word := report.events.filterMap fun event =>
  if event.before.opcode != 0x55 then none else
  match event.effect with
  | .resumed resumed _ => some (slotsRead (account resumed.world frame.environment.address).storage 0)
  | _ => none

theorem spillAndRefill : trace.toOption.map (fun report => (childGas report,counterWrites report)) =
    some ([{",".join(rows)}],{counter}) := by decide +kernel

#print axioms spillAndRefill
#print axioms scan_execute
"""


def slots(observation, owner):
    return {
        int(key, 0): int(value, 0)
        for address, _, _, _, rows in observation[4]
        if int(address, 0) == owner
        for key, value in rows
    }


def frame_case(args, images, name, scenario, gas, expected, *, trace=False):
    directory = args.output / name
    directory.mkdir()
    state = frame_world(directory, args, images, scenario, gas)
    actual = replay(args.replay, images[0], state, RESERVOIR)
    assert actual[:2] == expected
    if trace:
        committed = scenario.mode != 2
        assert slots(actual, ROOT) == {0: 10 + (scenario.count if committed else 0)}
        assert slots(actual, CHILD) == (
            {scenario.key: scenario.value} if scenario.mode == 1 else {}
        )
        assert slots(actual, OTHER) == {0: 99}
        assert actual[-1][1:] == (
            [0, SLOT_GAS, SLOT_GAS - RESERVOIR]
            if scenario.mode == 1
            else [RESERVOIR, 0, 0]
        )
    cfg = world.configuration(str(args.solar), FORK, state, TIMEOUT, str(args.replay))
    source = amsterdam_storage.source(list(images[0]), state, RESERVOIR, actual, cfg)
    if trace:
        source = f"import {TRACE}\nimport {MODULE}\n" + source + case_trace(scenario)
    axioms = checked_module(
        directory, "Frame", source, 3 if trace else 1, timeout=TIMEOUT, memory=6144
    )
    print(name, actual[0], actual[-1], flush=True)
    return {
        "calldata": scenario.calldata(),
        "starting_gas": gas,
        "rust": actual,
        "axioms": axioms,
    }


def rust_transaction(executable, request):
    result = subprocess.run(
        [str(executable), "--transaction"],
        input=json.dumps(request),
        text=True,
        capture_output=True,
        timeout=TIMEOUT,
        check=False,
    )
    report = json.loads(entry_proof.success(result, "Amsterdam block probe"))
    entry_proof.require(
        report.get("status") == "ok" and report.get("version") == 1, str(report)
    )
    return report["observation"]


def envelope(nonce, data, value=0):
    return {
        "sender": encode_address(SENDER),
        "tx": {
            "chainId": "0x1",
            "nonce": hex(nonce),
            "gas": hex(2**24 + RESERVOIR),
            "maxFeePerGas": "0x8",
            "maxPriorityFeePerGas": "0x2",
            "to": encode_address(ROOT),
            "value": hex(value),
            "input": data,
            "accessList": [],
        },
    }


def block_request(accounts, transactions, *, extra_inspect=()):
    return {
        "kind": "amsterdam_dynamic_fee_block",
        "block_gas_limit": 30_000_000,
        "header_gas_used": 0,
        "base_fee": "0x3",
        "beneficiary": encode_address(BENEFICIARY),
        "accounts": accounts,
        "inspect": list(
            map(encode_address, (SENDER, ROOT, *extra_inspect, BENEFICIARY))
        ),
        "transactions": transactions,
    }


def certify_block(args, directory, request):
    preview = rust_transaction(args.replay, request)
    assert preview["admitted"]
    for field in (
        "state_root",
        "receipts_root",
        "logs_bloom",
        "withdrawals_root",
        "blob_gas_used",
    ):
        request["header_" + field] = preview[field]
    request["header_gas_used"] = preview["header_gas_used"]
    (directory / "block.json").write_text(json.dumps(request, indent=2) + "\n")
    report = transaction.check(request, str(args.solar), TIMEOUT)
    assert report["observation"]["header_matches"]
    return report


def block_case(args, images, scenarios):
    transactions = [
        envelope(nonce, case.calldata()) for nonce, case in enumerate(scenarios)
    ]
    request = block_request(
        block_world(images), transactions, extra_inspect=(CHILD, OTHER)
    )
    report = certify_block(args, args.output, request)
    observed = report["observation"]
    assert observed["state_gas"] == SLOT_GAS
    receipts = observed["receipts"]
    assert [row["stop"] for row in receipts] == ["success", "success", "revert"]
    assert [row["state_gas"] for row in receipts] == [0, SLOT_GAS, 0]
    assert [len(row["logs"]) for row in receipts] == [3, 2, 0]
    assert [row["output"] for row in receipts] == [
        scenarios[0].returned(13, 1),
        scenarios[1].returned(15, 0),
        scenarios[2].returned(16, 1),
    ]
    accounts = observed["accounts"]
    receipt_gas = observed["cumulative_gas"]
    assert accounts[0][0] == 3 and int(accounts[0][1], 0) == BALANCE - 5 * receipt_gas
    assert int(accounts[-1][1], 0) == 2 * receipt_gas
    assert [
        {int(key, 0): int(value, 0) for key, value in row[3]} for row in accounts[1:4]
    ] == [
        {0: 15},
        {scenarios[1].key: scenarios[1].value},
        {0: 99},
    ]
    rejected = {**request, "block_gas_limit": 2**24 + RESERVOIR - 1}
    (args.output / "short-block.json").write_text(json.dumps(rejected, indent=2) + "\n")
    short = transaction.check(rejected, str(args.solar), TIMEOUT)
    assert short["observation"] == {"admitted": False}

    transaction_request = (
        {
            key: request[key]
            for key in (
                "block_gas_limit",
                "base_fee",
                "beneficiary",
                "accounts",
                "inspect",
            )
        }
        | transactions[0]
        | {"kind": "amsterdam_dynamic_fee"}
    )
    (args.output / "transaction.json").write_text(
        json.dumps(transaction_request, indent=2) + "\n"
    )
    settled = transaction.check(transaction_request, str(args.solar), TIMEOUT)
    receipt = settled["observation"]
    assert receipt["stop"] == "success" and receipt["state_gas"] == 0
    assert receipt["gas_used"] == receipts[0]["gas_used"]
    return {"admitted": report, "short": short, "standalone": settled}


def weth_block(args):
    directory = args.output / "solady-weth"
    directory.mkdir()
    manifest = json.loads((evaluate.TV / "evaluation.json").read_text())
    case = next(row for row in manifest["cases"] if row["name"] == "solady-weth")
    source = evaluate.inputs(case)
    source["settings"]["evmVersion"] = FORK
    (directory / "input.json").write_text(json.dumps(source, indent=2) + "\n")
    baseline, _ = evaluate.compile_input(str(args.solar), source, directory)
    capture, _ = evaluate.compile_input(
        str(args.solar), source, directory, capture=True
    )
    entry_proof.require(
        baseline == capture, "capture changed the compiled WETH artifact"
    )
    compiled = json.loads((directory / "baseline.json").read_text())
    image = bytes.fromhex(
        compiled["contracts"][case["source"]][case["contract"]]["evm"][
            "deployedBytecode"
        ]["object"]
    )
    withdraw = "0x2e1a7d4d" + f"{7:064x}"
    request = block_request(
        [account(ROOT, image), account(SENDER, balance=BALANCE)],
        [
            envelope(0, "0x", value=7),
            envelope(1, withdraw),
            envelope(2, withdraw),
        ],
    )
    block = certify_block(args, directory, request)
    observed = block["observation"]
    receipts = observed["receipts"]
    assert [row["stop"] for row in receipts] == ["success", "success", "revert"]
    assert [row["state_gas"] for row in receipts] == [2 * SLOT_GAS, 0, 0]
    eth_log = encode_address(2**160 - 2)
    token_log = encode_address(ROOT)
    assert [
        [(log[0], int.from_bytes(bytes(log[2]), "big")) for log in row["logs"]]
        for row in receipts
    ] == [[(eth_log, 7), (token_log, 7)], [(token_log, 7), (eth_log, 7)], []]
    sender, weth, beneficiary = observed["accounts"]
    assert (
        sender[0] == 3 and int(sender[1], 0) == BALANCE - 5 * observed["cumulative_gas"]
    )
    assert int(weth[1], 0) == 0 and weth[3] == []
    assert int(beneficiary[1], 0) == 2 * observed["cumulative_gas"]
    return {
        "archive_sha256": case["sha256"],
        "compiler_input_sha256": digest(evaluate.stable(source)),
        "runtime_sha256": digest(image),
        "capture_neutral": True,
        "block": block,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(f"--{flag}", required=True, type=Path)
    args = parser.parse_args()
    for flag in ("solar", "replay", "output"):
        setattr(args, flag, getattr(args, flag).resolve())
    args.output.mkdir(parents=True)
    os.environ["SOLAR_TV_REPLAY"] = str(args.replay)
    for module in (MODULE, TRACE):
        entry_proof.success(build_model(TIMEOUT, module), module)
    laws = checked_module(
        args.output,
        "StatefulLaws",
        f"""import {MODULE}
open SolarTV.EVM.State.Amsterdam.Stateful
#print axioms bump_instruction
#print axioms carriedCounter
#print axioms otherCell
#print axioms copyWindow
#print axioms mirCopy
#print axioms evmCopy
#print axioms nestedCounter
#print axioms siblingRefill
""",
        8,
    )
    images = []
    for name in ("AmsterdamStateful", "AmsterdamStatefulChild"):
        directory = args.output / name
        directory.mkdir()
        artifact, compiler = compile_fixture(
            str(args.solar), directory, SOURCE, fork=FORK, contract_name=name
        )
        images.append(bytes.fromhex(artifact["bin-runtime"]))
    scenarios = [
        Scenario(0, 3, 1, 0, 63, target=CHILD + 2**160),
        Scenario(1, 2, 0, 1, 63),
        Scenario(2, 1, 16, 16, 32),
    ]
    cases = {}
    for name, scenario, stop in zip(
        ("repay", "child-revert", "root-revert"),
        scenarios,
        ("success", "success", "revert"),
        strict=True,
    ):
        cases[name] = frame_case(
            args,
            images,
            name,
            scenario,
            400_000,
            [stop, scenario.returned(10 + scenario.count, int(scenario.mode != 1))],
            trace=True,
        )
    cases["exhausted"] = frame_case(
        args, images, "exhausted", scenarios[0], 1, ["out-of-gas", []]
    )
    growing = Scenario(0, 0, 48, 63, 63)
    cases["grow-copy"] = frame_case(
        args,
        images,
        "grow-copy",
        growing,
        400_000,
        ["success", growing.returned(10, 1)],
        trace=True,
    )
    print("Checking Amsterdam transactions and block commitments", flush=True)
    block = block_case(args, images, scenarios)
    print("Checking the pinned Solady WETH block", flush=True)
    weth = weth_block(args)
    report = {
        "compiler": compiler,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "source_sha256": digest(SOURCE.read_bytes()),
        "runtime_sha256": [digest(image) for image in images],
        "capture_neutral": True,
        "symbolic_axioms": laws,
        "frames": cases,
        "block": block,
        "solady_weth": weth,
    }
    path = args.output / "report.json"
    path.write_text(json.dumps(report, indent=2) + "\n")
    print(path)


if __name__ == "__main__":
    main()
