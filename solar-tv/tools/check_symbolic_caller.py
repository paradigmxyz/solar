"""Prove the emitted ABI-to-CALL path with a symbolic output offset."""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

import check_priced_entry as priced
from check_spill_join import checked_module
from validator import caller_gas, entry_proof, heap_entry, native, type_prune, world
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.SymbolicCaller"
DESTINATION = 0x2222
PROBE = 1024
SOURCE = """contract Caller {
    fallback() external {
        assembly {
            if iszero(calldatasize()) { sstore(0, 1) stop() }
            mstore(64, 128)
            let ok := call(gas(), 0x2222, 0, 0, 0, calldataload(0), 32)
            if iszero(ok) { revert(0, 0) }
            stop()
        }
    }
}
"""


@dataclass(frozen=True)
class CallerPath:
    prefix: tuple[int, ...]
    gas_pc: int
    call_pc: int
    prefix_fee: int


def discover_path(directory, image, catalog, fixture):
    state = fixture_at(fixture, 42, PROBE, "00")
    trace = caller_gas.cancun_path_to_message(
        directory, image, catalog, state, priced.TIMEOUT
    )
    entry_proof.require(
        len(trace) >= 3 and trace[0].pc == 0, "caller path must start at PC zero"
    )
    prefix, sample, call = trace[:-2], trace[-2], trace[-1]
    entry_proof.require(
        sample.opcode == 0x5A and call.opcode == 0xF1,
        "the symbolic caller requires an adjacent GAS sample and CALL",
    )
    return CallerPath(
        tuple(row.pc for row in prefix), sample.pc, call.pc, PROBE - sample.before
    )


def symbolic_source(image, catalog, fixture, replay, path):
    route = [*path.prefix, path.gas_pc]
    pairs = []
    for pc in route:
        observed = [
            heap_entry.observe(
                image,
                fixture_at(fixture, offset, PROBE, "00"),
                priced.FORK,
                replay,
                priced.TIMEOUT,
                pc=pc,
            )
            for offset in (42, 77)
        ]
        left, right = observed
        assert left["gas"] == right["gas"] and left["memory"] == right["memory"]
        stack = []
        for a, b in zip(left["stack"], right["stack"], strict=True):
            if a == b:
                stack.append(a)
            else:
                assert (a, b) == ("42", "77")
                stack.append("readWord (wordBytes offset) 0")
        pairs.append((left, "[" + ",".join(stack) + "]"))
    frames = []
    steps = []
    terms = []
    for index, (pc, (value, stack)) in enumerate(zip(route, pairs, strict=True)):
        if value["memory"]:
            assert value["memory"] == [0] * 95 + [128]
        memory = "staged" if value["memory"] else "[]"
        frames.append(f"""
def stage{index} (offset : Word) : Frame :=
  {{abi offset with
    pc := {pc}
    stack := {stack}
    memory := {memory}
    gas := {value["gas"]}}}
""")
        if index == len(path.prefix):
            break
        fee = value["gas"] - pairs[index + 1][0]["gas"]
        next_pc = route[index + 1]
        proof = "rfl"
        if image[pc] == 0x52:
            proof = f"""
    have decoded : code.get? {pc} = some 0x52 := rfl
    have schema : available cfg 0x52 = ⟨true,3,0,2,0⟩ := rfl
    have signal : instructionWithImage cfg journal (stage{index} offset) code.size 0x52
        (code.immediate {pc}) (fun target => (code.jumps 0).contains target.toNat) =
        .ok (.next journal (stage{index + 1} offset)) := by
      simp [instructionWithImage, stage{index}, stage{index + 1}, abi, staged,
          show code.size = {len(image)} from rfl, schema, show cfg.fork = .cancun from rfl,
          Fork.atLeast, Fork.ordinal, pureOp, withMemory, expand, memoryCharge,
          memoryWords, memoryCost, requiredWords, memoryLimit, next, Bind.bind, Except.bind]
    simp only [EVM.MeteredSample.plan, decoded, Option.getD_some,
      show (stage{index} offset).pc = {pc} from rfl,
      show (stage{index + 1} offset).pc = {next_pc} from rfl,
      show PrefixPricing.admitted (0x52 : Byte).toNat = true by decide +kernel,
      ne_eq, not_true_eq_false, Bool.not_true, signal, Bind.bind, Option.bind, ite_true, Pure.pure]
    rfl
"""
        steps.append(f"""
theorem step{index} (journal : Journal) (offset : Word) :
    MeteredPrefix cfg journal (stage{index} offset) journal (stage{index + 1} offset) 1 {fee} := by
  have checked : EVM.MeteredSample.plan cfg code {next_pc} [{pc}] journal (stage{index} offset) =
      some ⟨journal,stage{index + 1} offset,{fee}⟩ := by {proof}
  exact (EVM.MeteredSample.plan_sound cfg code [{pc}] {next_pc} journal (stage{index} offset)
    ⟨journal,stage{index + 1} offset,{fee}⟩ rfl rfl checked).2.2
""")
        terms.append(f"(step{index} journal offset)")
    chain = terms[0]
    for term in terms[1:]:
        chain = f"({chain}).append {term}"
    return (
        f"import {MODULE}\n"
        "import SolarTV.EVMIR.Transforms.MeteredSample\n"
        "import SolarTV.EVMIR.State.SymbolicEntry\n"
        "open SolarTV EvmRules Execution EVM.State EVM.SymbolicCaller\n"
        "set_option Elab.async false\nset_option maxRecDepth 65536\n"
        "set_option linter.defProp false\n"
        + entry_proof.image_definitions(image)
        + f"""
def cfg : Config :=
  {{fork := .cancun, opcodes := {world.opcode_rows(catalog, priced.FORK)}, root := 65536}}
def baseEnv : World.Environment := {world.environment_expression(fixture)}
def abi (offset : Word) : Frame :=
  {{environment := {{baseEnv with input := wordBytes offset}},
    code := image, gas := {PROBE}}}
def staged : List Byte := writeBytes (List.replicate 96 0) 64 (wordBytes 128)
def cut (offset : Word) : Frame :=
  {{abi offset with
    pc := {path.gas_pc}
    stack := (site {DESTINATION} offset 32 []).stack .call
    memory := staged
    gas := {PROBE - path.prefix_fee}}}
"""
        + "".join(frames)
        + "attribute [local irreducible] readWord\n"
        + "".join(steps)
        + f"""

theorem checkedPrefix (journal : Journal) (offset : Word) :
    MeteredPrefix cfg journal (abi offset) journal (cut offset) {len(path.prefix)} {path.prefix_fee} := by
  have checked := {chain}
  rw [show stage{len(path.prefix)} offset = cut offset by
    simp only [stage{len(path.prefix)}, cut, SymbolicEntry.loadWord]
    rfl] at checked
  exact checked

def fromEntry (journal : Journal) (offset : Word) (fuel gas : Nat) :=
  run_from_entry (checkedPrefix journal offset) fuel gas {DESTINATION} offset 32 []
    rfl (by rfl) (by rfl) (by decide +kernel) (by decide +kernel)
    rfl (by change 6 < 1024; decide) (by change expand staged 0 0 = .ok staged; rfl)

def capAtEntry (journal : Journal) (offset : Word) (gas : Nat) (grown : List Byte)
    (payable : charge cfg journal (cut offset) {DESTINATION} offset 32 ≤ gas-{path.prefix_fee}-2)
    (expanded : expand staged offset.toNat 32 = .ok grown)
    (word : gas < 2^256) :=
  forwards cfg journal {{cut offset with gas := gas-{path.prefix_fee}}}
    {DESTINATION} offset 32 [] grown rfl rfl payable expanded
    (by change gas-{path.prefix_fee} < 2^256; omega) (by change 0 < 1024; decide)

def mirAtEntry (journal : Journal) (offset : Word) (gas : Nat) (grown : List Byte)
    (mirCfg : MIR.State.Config) (mir : MIR.State.Frame) (budgets : List Nat)
    (fork : mirCfg.fork = .cancun)
    (gasBefore : mirCfg.layout.gasBefore = some (gas-{path.prefix_fee}))
    (ledger : mirCfg.messageGas = some budgets)
    (selected : budgets[mir.messageGas.length]? = some (gas-{path.prefix_fee}-2))
    (sameWorld : mir.world = journal) (sameMemory : mir.memory = staged)
    (expanded : expand staged offset.toNat 32 = .ok grown)
    (samplePaid : 2 ≤ gas-{path.prefix_fee}) (word : gas < 2^256) :=
  mir_budgets cfg journal {{cut offset with gas := gas-{path.prefix_fee}}}
    {DESTINATION} offset 32 grown mirCfg mir budgets rfl fork gasBefore ledger selected
    sameWorld sameMemory (by change expand staged 0 0 = .ok staged; rfl) expanded samplePaid
    (by change gas-{path.prefix_fee} < 2^256; omega)

theorem unpaidAtEntry (journal : Journal) (offset : Word) (gas : Nat)
    (short : gas-{path.prefix_fee}-2 < charge cfg journal (cut offset) {DESTINATION} offset 32) :
    issue cfg journal {{cut offset with gas := gas-{path.prefix_fee}}} {DESTINATION} offset 32 [] =
      stepExhausted journal :=
  issue_unpaid _ _ _ _ _ _ _ rfl short

#print axioms fromEntry
#print axioms capAtEntry
#print axioms mirAtEntry
#print axioms unpaidAtEntry
"""
    )


def fixture_at(base, offset, gas, child):
    return {
        **base,
        "calldata": list(offset.to_bytes(32, "big")),
        "gas": gas,
        "accounts": [
            {**account, "code": list(bytes.fromhex(child))}
            if int(account["address"]) == DESTINATION
            else account
            for account in base["accounts"]
        ],
    }


def replay_cases(output, image, base, replay, path):
    echo = "5a5f5260205ff3"
    reenter = "5f5f5f5f5f620100005af150"
    cold_call = path.prefix_fee + 2 + 2600
    # At offset 4096, 129 active words cost 419 gas instead of 9.
    last_unpaid_expansion = cold_call + 419 - 9 - 1
    cases = [
        (0, path.prefix_fee - 1, "00", "out-of-gas", False),
        (0, path.prefix_fee + 1, "00", "out-of-gas", False),
        (0, cold_call - 1, "00", "out-of-gas", False),
        (0, cold_call, "00", "out-of-gas", False),
        (0, cold_call + 16, "00", "success", False),
        (0, last_unpaid_expansion, "00", "success", False),
        (4096, last_unpaid_expansion, "00", "out-of-gas", False),
        (1, 50000, echo, "success", False),
        (4096, 50000, echo, "success", False),
        (2**256 - 1, 50000, echo, "out-of-gas", False),
        (0, 50000, "5f5ffd", "revert", False),
        (0, 50000, reenter + "00", "success", True),
        (0, 50000, reenter + "5f5ffd", "revert", False),
    ]
    proofs = ["import SymbolicCallerImage", "open SolarTV EvmRules Execution EVM.State"]
    results = []
    for index, (offset, gas, child, stop, writes) in enumerate(cases):
        fixture = fixture_at(base, offset, gas, child)
        observed = heap_entry.observe(
            image, fixture, priced.FORK, replay, priced.TIMEOUT
        )
        owner = next(account for account in observed[4] if int(account[0]) == 65536)
        assert observed[0] == stop and (dict(owner[4]).get("0") == "1") == writes
        if gas >= path.prefix_fee + 2:
            before = heap_entry.observe(
                image, fixture, priced.FORK, replay, priced.TIMEOUT, pc=path.call_pc
            )
            assert before["gas"] == gas - path.prefix_fee - 2
            assert before["samples"] == [gas - path.prefix_fee]
            assert int(before["stack"][5]) == offset
        if child == echo and stop == "success":
            after = heap_entry.observe(
                image, fixture, priced.FORK, replay, priced.TIMEOUT, pc=path.call_pc + 1
            )
            words = (offset + 63) // 32
            growth = 3 * words + words * words // 512 - 9 if words > 3 else 0
            available = gas - path.prefix_fee - 2 - 2600 - growth
            assert (
                int.from_bytes(bytes(after["returndata"]), "big")
                == available - available // 64 - 2
            )
        accounts = world.accounts_expression(fixture, image)
        warm = ",".join(world.warm_addresses(fixture, priced.FORK))
        status = stop.replace("out-of-gas", "outOfGas").replace("revert", "reverted")
        proof = f"""
def accounts{index} : List Account := {accounts}
def journal{index} : Journal :=
  {{accounts := accounts{index}, original := accounts{index}, warmAddresses := [{warm}], warmSlots := []}}
theorem replay{index} :
    (execute 256 cfg journal{index} {{abi {offset} with gas := {gas}}}).toOption.map
      (fun result => (result.stop,result.data,result.gas,result.world.refund,
        slotsRead (account result.world 65536).storage 0)) =
    some (.{status},{observed[1]},{observed[2]},{observed[3]},{int(writes)}) := by decide +kernel
#print axioms replay{index}
"""
        proofs.append(proof)
        results.append(
            {"offset": str(offset), "gas": gas, "child": child, "rust": observed}
        )
    checked_module(
        output, "SymbolicCallerReplay", "\n".join(proofs), len(cases), timeout=120
    )
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument("--" + flag, type=Path, required=True)
    parser.add_argument(
        "--optimization", choices=("none", "gas", "size"), default="none"
    )
    args = parser.parse_args()
    solar, replay, output = (
        args.solar.resolve(),
        str(args.replay.resolve()),
        args.output.resolve(),
    )
    output.mkdir(parents=True)
    path = output / "Caller.sol"
    path.write_text(SOURCE)
    artifact, compiler = priced.compile_fixture(
        solar, output, path, optimization=args.optimization
    )
    image = bytes.fromhex(artifact["bin-runtime"])
    world_path = output / "world.json"
    world_path.write_text(
        json.dumps(
            {"version": 1, "accounts": [{"address": DESTINATION, "code": "0x00"}]}
        )
    )
    fixture = world.read(world_path, str(solar), "exact")
    catalog = native.catalog(replay, priced.TIMEOUT)
    entry_proof.success(build_model(priced.TIMEOUT, "SolarTV"), "SolarTV")
    caller_path = discover_path(output, image, catalog, fixture)
    axioms = checked_module(
        output,
        "SymbolicCallerImage",
        symbolic_source(image, catalog, fixture, replay, caller_path),
        4,
    )
    results = replay_cases(output, image, fixture, replay, caller_path)
    mir = priced.captured_mir(output, "Caller")
    model = type_prune.export(mir, replay, priced.TIMEOUT)
    same = fixture_at(fixture, 4096, 50000, "5a5f5260205ff3")
    source = priced.source_bindings(model, catalog, image, same, mir)
    witness = priced.propose(output, source, 50000)
    mir_axioms = priced.certify(output, source, 50000)
    mir_replay, _ = priced.replay_root(mir, model, image, same, 50000, witness, replay)
    (output / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": priced.digest(solar.read_bytes()),
                "replay_sha256": priced.digest(Path(replay).read_bytes()),
                "runtime_sha256": priced.digest(image),
                "mir_sha256": priced.digest(mir.encode()),
                "optimization": args.optimization,
                "entry_path": caller_path.prefix,
                "prefix_gas": caller_path.prefix_fee,
                "gas_pc": caller_path.gas_pc,
                "call_pc": caller_path.call_pc,
                "axioms": axioms,
                "cases": results,
                "lowered_mir": {
                    "lean": witness,
                    "rust": mir_replay,
                    "axioms": mir_axioms,
                },
            },
            indent=2,
        )
        + "\n"
    )
    print(
        f"Checked the symbolic caller path and {len(results)} Rust replays", flush=True
    )


if __name__ == "__main__":
    main()
