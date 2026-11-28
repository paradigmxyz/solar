"""Check both incoming paths to a shared compiler-emitted spill reload."""

import argparse
import json
from itertools import batched
from pathlib import Path

from check_abi_bytecode import ROOT, TIMEOUT, digest
from check_spill_layout import (
    ARGS,
    BINDERS,
    FORK,
    HEADER,
    MODULE,
    VALID,
    Store,
    Trace,
    captured_mir,
    compile_fixture,
    expected,
    group_source,
    image_source,
)
from validator import (
    audit,
    entry_proof,
    heap_entry,
    mir_state,
    native,
    type_prune,
    world,
)
from validator.check import build_model
from validator.common import Program

SOURCE = Path("solar-tv/examples/solidity/backend-placement/WideJoin.sol")
SELECTOR = 0xD28FD5C4
HELPER = 96
BRANCH = 122
JOIN = 136
CONTINUATION = 454
RETURN_SLOT = 0x540
ABI_ARGS = f"env journal (abiWord env) {CONTINUATION} (selectorWord env)"


def checked_module(directory, name, source, axioms=0, *, timeout=TIMEOUT, memory=2048):
    result = entry_proof.lean(
        directory, name, source, timeout, module=True, memory=memory
    )
    (directory / f"{name}.log").write_text(result.stdout + result.stderr)
    checked = entry_proof.success(result, name).splitlines()
    entry_proof.check_axioms(checked, axioms)
    return checked


def follow(trace, cut):
    while trace.pc != cut and len(trace.steps) < len(trace.image):
        trace.step()
    entry_proof.require(trace.pc == cut, f"spill trace did not reach {cut}")
    return trace


def groups(directory, previous, name, trace):
    names = []
    for index, steps in enumerate(batched(trace.steps, 24)):
        module = f"{name}Group{index}"
        source = group_source(previous, index, steps, trace)
        imports, _, body = source.partition("\n" + HEADER)
        checked_module(
            directory,
            module,
            f"{imports}\n{HEADER}\nnamespace {name}\n{body}\nend {name}\n",
        )
        names.append(f"group{index}")
        previous = module
    start = trace.steps[0][0]
    body = f"""import {previous}
{HEADER}
namespace {name}

theorem path {BINDERS} {trace.assumptions} :
    MeteredPrefix cfg journal (frame{start} {ARGS})
      journal {trace.frame()} {len(trace.steps)} {trace.gas} := by
  have path := group0 {ARGS} {trace.facts}
"""
    for group in names[1:]:
        body += f"  have path := path.append ({group} {ARGS} {trace.facts})\n"
    body += f"  exact path\nend {name}\n"
    checked_module(directory, name, body)


def suffix(image, opcodes, directory):
    # Both predecessors populate this same frame shape. Word 17 is the phi
    # result; all other argument positions retain their caller bindings.
    trace = Trace(
        image,
        opcodes,
        JOIN,
        [*(f"(args {i})" for i in range(3, 15)), "(args 1)", "(args 2)", "tag"],
    )
    start = [
        trace.put(slot, word, 1376)
        for slot, word in (
            (RETURN_SLOT, "ret"),
            (0x2C0, "(args 0)"),
            (0x2E0, "(args 15)"),
            (0x300, "(args 16)"),
            (0x320, "(args 17)"),
        )
    ]
    _, _, initial_slot = trace.load(RETURN_SLOT)
    start.append(initial_slot)
    trace.extent = 1376
    groups_source = f"""import SpillJoinImage
{HEADER}
namespace Shared

{chr(10).join(start)}

end Shared
"""
    checked_module(directory, "SpillJoinMemory", groups_source)
    follow(trace, "ret.toNat")
    groups(directory, "SpillJoinMemory", "Shared", trace)
    return trace


def predecessors(image, opcodes, directory):
    entry = follow(
        Trace(
            image,
            opcodes,
            0,
            [],
            selector=SELECTOR,
            branches={
                18: (True, "simp [selectorMatches, Evm.eq, selected]"),
            },
        ),
        HELPER,
    )
    groups(directory, "SpillJoinImage", "Entry", entry)
    incoming = {}
    for name, zero in (("Zero", True), ("Nonzero", False)):
        trace = follow(
            Trace(
                image,
                opcodes,
                HELPER,
                ["ret", *(f"(args {i})" for i in range(17)), "tag"],
                branches={
                    BRANCH: (zero, "simp [Evm.iszero, branchArg]"),
                },
                guard=(
                    f"(branchArg : args 0 {'=' if zero else '≠'} 0#256)",
                    "branchArg",
                ),
                static_jumps=frozenset({480} if zero else ()),
            ),
            JOIN,
        )
        entry_proof.require(
            trace.stores[:1] == [Store(RETURN_SLOT, "ret")],
            "the physical predecessors must spill the return address",
        )
        groups(directory, "SpillJoinImage", name, trace)
        incoming[name] = trace
    return entry, incoming


def join_source(entry, incoming, shared):
    zero, nonzero = incoming["Zero"], incoming["Nonzero"]
    product = ["(Evm.mul 2 (args 17))"]
    product.extend(
        f"(Evm.mul {i + 2} (Evm.add {i + 1} (args {16 - i})))" for i in range(1, 17)
    )
    reference = product[0]
    for term in product[1:]:
        reference = f"(Evm.xor {reference} {term})"
    exit_memory = f"Shared.memory{len(shared.stores)} (chosen args) ret"
    return f"""import Shared
import Zero
import Nonzero
import Entry
{HEADER}
namespace SpillJoin

def argsAtJoin (args : Nat → Word) (word : Word) (i : Nat) : Word :=
  if i = 17 then word else args i

def joinValue (args : Nat → Word) : Word :=
  if args 0 = 0#256 then Evm.add (args 16) 1 else Evm.add (args 16) 19

def chosen (args : Nat → Word) : Nat → Word := argsAtJoin args (joinValue args)

def result (args : Nat → Word) : Word := {reference}

def stepsToJoin (args : Nat → Word) : Nat :=
  if args 0 = 0#256 then {len(zero.steps)} else {len(nonzero.steps)}

def gasToJoin (args : Nat → Word) : Nat :=
  if args 0 = 0#256 then {zero.gas} else {nonzero.gas}

def resumed {BINDERS} : Frame :=
  ⟨env, image, ret.toNat, [result (chosen args), tag], {exit_memory}, [], 0⟩

theorem joined {BINDERS} :
    MeteredPrefix cfg journal (Zero.frame{HELPER} {ARGS}) journal
      (Shared.frame{JOIN} env journal (chosen args) ret tag)
      (stepsToJoin args) (gasToJoin args) := by
  by_cases branchArg : args 0 = 0#256
  · have path := Zero.path {ARGS} branchArg
    have merged : chosen args = argsAtJoin args (Evm.add (args 16) 1) := by
      simp [chosen,joinValue,branchArg]
    rw [merged]
    simp only [stepsToJoin, gasToJoin, ite_eq_left branchArg]
    exact path
  · have path := Nonzero.path {ARGS} branchArg
    have merged : chosen args = argsAtJoin args (Evm.add (args 16) 19) := by
      simp [chosen,joinValue,branchArg]
    rw [merged]
    simp only [stepsToJoin, gasToJoin, ite_eq_right branchArg]
    exact path

theorem incoming {BINDERS} :
    MeteredPrefix cfg journal (Zero.frame{HELPER} {ARGS}) journal
      (Shared.frame{JOIN} env journal (chosen args) ret tag)
      (stepsToJoin args) (gasToJoin args) ∧
    readWord (Shared.frame{JOIN} env journal (chosen args) ret tag).memory {RETURN_SLOT}
      = ret :=
  ⟨joined {ARGS}, Shared.readAt{JOIN} (chosen args) ret⟩

theorem returned {BINDERS} {VALID} :
    MeteredPrefix cfg journal (Zero.frame{HELPER} {ARGS}) journal (resumed {ARGS})
      (stepsToJoin args + {len(shared.steps)}) (gasToJoin args + {shared.gas}) := by
  have path := (joined {ARGS}).append
    (Shared.path env journal (chosen args) ret tag valid)
  have value (args : Nat → Word) : {shared.stack[0]} = result args := by
    simp only [result, Evm.add, Evm.mul, Evm.xor, BitVec.add_comm, BitVec.mul_comm, BitVec.xor_comm]
  simpa only [resumed, ← value (chosen args), Nat.add_assoc] using path

theorem abiThroughReturn (env : World.Environment) (journal : Journal)
    {entry.assumptions} :
    MeteredPrefix cfg journal ⟨env, image, 0, [], [], [], 0⟩ journal
      (resumed {ABI_ARGS})
      ({len(entry.steps)} + (stepsToJoin (abiWord env) + {len(shared.steps)}))
      ({entry.gas} + (gasToJoin (abiWord env) + {shared.gas})) :=
  (Entry.path {ABI_ARGS} noValue enough selected).append
    (returned {ABI_ARGS} (by decide +kernel))

theorem abiOutOfGas (env : World.Environment) (journal : Journal)
    {entry.assumptions} (fuel gas : Nat)
    (short : gas < {entry.gas} + (gasToJoin (abiWord env) + {shared.gas})) :
    ∃ spent ≤ {len(entry.steps)} + (stepsToJoin (abiWord env) + {len(shared.steps)}),
      EVM.State.execute (fuel + ({len(entry.steps)} + (stepsToJoin (abiWord env) + {len(shared.steps)})))
        cfg journal ⟨env, image, 0, [], [], [], gas⟩ = .ok ⟨.outOfGas, [], journal, 0, spent⟩ :=
  (abiThroughReturn env journal noValue enough selected).rollbackOutOfGas fuel gas short

#print axioms incoming
#print axioms abiThroughReturn
#print axioms abiOutOfGas
end SpillJoin
"""


def mir_source(model, catalog, entry, shared):
    (helper,) = [
        body["id"] for body in model["functions"] if body["return_buffer"] == "h"
    ]
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, opcodes) for body in model["functions"]
    )
    available = [
        row["opcode"] for row in catalog["evmir"] if row["forks"][FORK]["available"]
    ]
    return f"""import SpillJoinCertificate
import SolarTV.MIR.State.Normalize
{HEADER}
namespace JoinMIR

def functions : MIR.State.Functions := [{functions}]
def helper : Nat := {helper}
def config (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}}, available := {available}, entry := false}}
def initial (journal : Journal) (args : Nat → Word) : MIR.State.Frame :=
  {{world := journal, memory := [], arguments := (List.range 17).map
    (fun i => .scalar ⟨256,args i⟩)}}

theorem returnedWord (env : World.Environment) (journal : Journal) (args : Nat → Word) :
    (MIR.State.execute 100 (config env) functions helper (initial journal args)).map
      MIR.State.Result.completion = .ok (.returned [SpillJoin.result (SpillJoin.chosen args)]) := by
  change (MIR.State.conclude (config env) (initial journal args)
    (MIR.State.run 100 (config env) functions
      ⟨{{function := helper}}, [], initial journal args⟩)).map
      MIR.State.Result.completion = _
  by_cases branchArg : args 0 = 0#256 <;>
    conv =>
      lhs
      arg 2
      arg 3
      simp [↓MIR.State.reduceShapedRun, MIR.State.transition, MIR.State.advance,
        MIR.State.branch, MIR.State.enter, MIR.State.callSignature,
        MIR.State.put, List.filter, MIR.State.Scalar.ofWord, MIR.State.wordBits, MIR.State.widenBits,
        MIR.State.ValueType.width, MIR.State.ValueType.same, MIR.State.required,
        MIR.State.read, MIR.State.readBits, MIR.State.readValue,
        MIR.State.Value.word, ↓MIR.State.reduceFits, ↓MIR.State.reduceFlatten,
        ↓MIR.State.reduceFunction, MIR.State.start, MIR.State.typedWords,
        List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure,
        MIR.State.publishReturns, MIR.State.assignValue, MIR.State.effect, MIR.State.next,
        initial, config, helper, MIR.eval, MIR.compare, branchArg]
  all_goals
    simp [MIR.State.conclude, MIR.State.finish, config, Except.map, Bind.bind, Except.bind,
      Pure.pure, Except.pure, SpillJoin.result, SpillJoin.chosen, SpillJoin.argsAtJoin,
      SpillJoin.joinValue, branchArg, Evm.add, Evm.mul, Evm.xor,
      BitVec.add_comm, BitVec.mul_comm, BitVec.xor_comm]

theorem abiPlacement (env : World.Environment) (journal : Journal) {entry.assumptions} :
    ∃ word,
      (MIR.State.execute 100 (config env) functions helper (initial journal (abiWord env))).map
        MIR.State.Result.completion = .ok (.returned [word]) ∧
      MeteredPrefix cfg journal ⟨env, image, 0, [], [], [], 0⟩ journal
        {{SpillJoin.resumed {ABI_ARGS} with stack := [word, selectorWord env]}}
        ({len(entry.steps)} + (SpillJoin.stepsToJoin (abiWord env) + {len(shared.steps)}))
        ({entry.gas} + (SpillJoin.gasToJoin (abiWord env) + {shared.gas})) :=
  ⟨_, returnedWord env journal (abiWord env), SpillJoin.abiThroughReturn env journal noValue enough selected⟩

#print axioms abiPlacement
end JoinMIR
"""


def replay_paths(image, text, solar, replay, directory, entry, incoming, shared):
    path = directory / "world.json"
    path.write_text('{"version":1}')
    program = Program(
        ("world-entry", "mir"),
        [f"arg{i}" for i in range(17)],
        "",
        "",
        replay_ir=text,
        selector="h",
        evm_version=FORK,
        world=world.read(path, solar, None, kind="mir"),
    )
    (reload,) = (
        pc
        for pc, _, _, _ in shared.steps
        if image[pc] == 0x51 and image[pc - 3 : pc] == bytes.fromhex("610540")
    )
    reports = {}
    for name, first_arg in (("Zero", 0), ("Nonzero", 9)):
        words = [first_arg, *range(1, 17)]
        helper = expected(words)
        if first_arg:
            helper ^= ((words[-1] + 1) * 2) ^ ((words[-1] + 19) * 2)
        observations = native.replay(
            program, program, words, executable=replay, timeout=TIMEOUT
        )["observations"]
        mir = json.loads(observations[0])
        entry_proof.require(
            observations[0] == observations[1]
            and mir["outcome"] == "return"
            and list(map(int, mir["values"])) == [helper],
            f"Rust MIR disagrees on the {name.lower()} predecessor",
        )
        data = SELECTOR.to_bytes(4, "big") + b"".join(
            word.to_bytes(32, "big") for word in words
        )
        path.write_text(
            json.dumps({"version": 1, "calldata": "0x" + data.hex(), "gas": 100_000})
        )
        fixture = world.read(path, solar, "exact")

        def at(pc=None, gas=fixture["gas"], state=fixture):
            return heap_entry.observe(
                image, {**state, "gas": gas}, FORK, replay, TIMEOUT, pc=pc
            )

        join, reloaded, resumed = at(JOIN), at(reload), at(CONTINUATION)
        edge = entry.steps + incoming[name].steps
        prefix_pcs = [pc for pc, _, _, _ in edge]
        cost_to_join = entry.gas + incoming[name].gas
        cost = cost_to_join + shared.gas
        entry_proof.require(
            join["pcs"] == prefix_pcs
            and resumed["pcs"] == prefix_pcs + [pc for pc, _, _, _ in shared.steps]
            and join["gas"] == fixture["gas"] - cost_to_join
            and resumed["gas"] == fixture["gas"] - cost
            and list(map(int, resumed["stack"])) == [helper, SELECTOR],
            f"Rust bytecode disagrees on the {name.lower()} path, charge or resumed stack",
        )
        for stage in (join, reloaded):
            entry_proof.require(
                int.from_bytes(bytes(stage["memory"][RETURN_SLOT : RETURN_SLOT + 32]))
                == CONTINUATION,
                f"Rust lost the live return slot on the {name.lower()} predecessor",
            )
        result = at()
        entry_proof.require(
            result[:2] == ["success", list((helper + 1).to_bytes(32, "big"))]
            and at(CONTINUATION, cost)["gas"] == 0
            and at(gas=cost - 1)[:3] == ["out-of-gas", [], 0],
            f"Rust disagrees on the {name.lower()} exit or its gas boundary",
        )
        reports[name.lower()] = {
            "gas_to_join": cost_to_join,
            "gas_to_resume": cost,
            "steps_to_resume": len(prefix_pcs) + len(shared.steps),
            "join": join,
            "reload": reloaded,
            "resumed": resumed,
            "mir": mir,
            "result": result,
        }
    return reports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("solar", "replay", "output"):
        parser.add_argument(
            f"--{option}", required=True, type=lambda name: Path(name).resolve()
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    semantics = audit.semantics()
    contract, compiler = compile_fixture(str(args.solar), args.output, SOURCE)
    image = bytes.fromhex(contract["bin-runtime"])
    text = captured_mir(args.output, "WideJoin")
    catalog = native.catalog(args.replay, TIMEOUT)
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    for module in (MODULE, "SolarTV.MIR.State.Normalize"):
        entry_proof.success(build_model(TIMEOUT, module), module)
    checked_module(args.output, "SpillJoinImage", image_source(image, catalog))
    entry, incoming = predecessors(image, opcodes, args.output)
    shared = suffix(image, opcodes, args.output)
    axioms = checked_module(
        args.output, "SpillJoinCertificate", join_source(entry, incoming, shared), 3
    )
    model = type_prune.export(text, args.replay, TIMEOUT)
    axioms += checked_module(
        args.output,
        "SpillJoinMIR",
        mir_source(model, catalog, entry, shared),
        1,
        timeout=240,
        memory=4096,
    )
    replays = replay_paths(
        image, text, str(args.solar), args.replay, args.output, entry, incoming, shared
    )
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "compiler": compiler,
        "compiler_sha256": digest(args.solar.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "source_sha256": digest((ROOT / SOURCE).read_bytes()),
        "creation_sha256": digest(bytes.fromhex(contract["bin"])),
        "runtime_sha256": digest(image),
        "lowered_mir_sha256": digest(text.encode()),
        "captures_bytecode_neutral": True,
        "join_pc": JOIN,
        "return_slot": RETURN_SLOT,
        "continuation_pc": CONTINUATION,
        "shared_steps": len(shared.steps),
        "shared_gas": shared.gas,
        "axioms": axioms,
        "replays": replays,
    }
    (args.output / "report.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print("\n".join(axioms), flush=True)
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
