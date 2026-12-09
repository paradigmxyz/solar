"""Generate a symbolic ABI-to-runtime certificate from compiler artifacts."""

from __future__ import annotations

import argparse
import json
import re
from dataclasses import dataclass, replace
from pathlib import Path

from check_abi_bytecode import FORK, ROOT, SELECTOR, TIMEOUT, digest, replay_mir
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    mir_symbolic,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.State.SymbolicEntry"
FIXTURES = ROOT / "solar-tv/examples/solidity/abi-bytecode"
BINARY = {
    1: "add",
    2: "mul",
    3: "sub",
    16: "lt",
    17: "gt",
    20: "eq",
    22: "and",
    23: "or",
    24: "xor",
    27: "shl",
    28: "shr",
}
HEADER = """open SolarTV EvmRules Execution EVM.State EVM.State.BudgetedPath
open EVM.State.SymbolicEntry
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 6000000
set_option linter.unusedSimpArgs false

def physical (env : World.Environment) (pc : Nat) (stack : List Word)
    (memory : List Byte) : Frame := ⟨env,code.bytes,pc,stack,memory,[],0⟩
"""
GUARDS = (
    "Evm.eq, Evm.sub, Evm.lt, Evm.gt, Evm.iszero, Evm.or, Evm.shr, "
    "BitVec.or_eq_zero_iff, highAddressBits, subZero, ultFalse, BitVec.ult_iff_toNat_lt"
)


def literal(value):
    return f"{value}#256"


def constant(term):
    if not term.endswith("#256") or not term[:-4].isdecimal():
        raise Unsupported("symbolic offset or jump target")
    return int(term[:-4])


@dataclass(frozen=True)
class Frame:
    pc: int
    stack: tuple[str, ...] = ()
    stored: str | None = None

    def memory(self):
        return f"(wordBytes {self.stored})" if self.stored else "[]"

    def lean(self):
        return f"physical env {self.pc} [{', '.join(self.stack)}] {self.memory()}"


@dataclass
class Step:
    before: Frame
    after: Frame
    opcode: int
    cost: int
    schema: tuple
    condition: str | None = None
    taken: bool = False


@dataclass
class Exit:
    frame: Frame
    opcode: int
    stop: str
    data: str


@dataclass
class Branch:
    condition: str
    zero: Route
    nonzero: Route


@dataclass
class Route:
    steps: list[Step]
    end: Exit | Branch | Frame


def trace(image, catalog, start, visited=frozenset(), *, cuts=frozenset(), slot=None):
    steps = []
    at = start
    while True:
        if steps and at.pc in cuts:
            return Route(steps, at)
        if at.pc in visited or at.pc >= len(image):
            raise Unsupported("symbolic ABI path has a cycle or leaves the image")
        visited = visited | {at.pc}
        opcode = image[at.pc]
        row = catalog[opcode]
        inputs, outputs = row["stack"]
        pricing = row["forks"][FORK]
        cost = pricing["base_gas"]
        schema = (cost, pricing["dynamic_gas"], inputs, outputs)
        next_pc = at.pc + 1
        stack = list(at.stack)
        stored = at.stored
        entry_proof.require(len(stack) >= inputs, "symbolic path stack underflow")
        if 0x60 <= opcode <= 0x7F:
            next_pc += opcode - 0x5F
            stack.insert(0, literal(int.from_bytes(image[at.pc + 1 : next_pc])))
        elif 0x80 <= opcode <= 0x8F:
            stack.insert(0, stack[opcode - 0x80])
        elif 0x90 <= opcode <= 0x9F:
            index = opcode - 0x8F
            stack[0], stack[index] = stack[index], stack[0]
        elif opcode == 0x5F:
            stack.insert(0, literal(0))
        elif opcode == 0x5B:
            pass
        elif opcode == 0x50:
            stack.pop(0)
        elif opcode == 0x34:
            stack.insert(0, "env.value")
        elif opcode == 0x35:
            stack[0] = f"(readWord env.input {constant(stack[0])})"
        elif opcode == 0x36:
            stack.insert(0, "(BitVec.ofNat 256 env.input.length)")
        elif opcode in BINARY:
            stack[:2] = [f"(Evm.{BINARY[opcode]} {stack[0]} {stack[1]})"]
        elif opcode == 0x15:
            stack[0] = f"(Evm.iszero {stack[0]})"
        elif opcode in (0x56, 0x57):
            target = constant(stack.pop(0))
            if opcode == 0x57:
                condition = stack.pop(0)
                zero = Frame(next_pc, tuple(stack), stored)
                nonzero = replace(zero, pc=target)
                left = (
                    Route([], zero)
                    if zero.pc in cuts
                    else trace(image, catalog, zero, visited, cuts=cuts, slot=slot)
                )
                right = (
                    Route([], nonzero)
                    if nonzero.pc in cuts
                    else trace(image, catalog, nonzero, visited, cuts=cuts, slot=slot)
                )
                left.steps.insert(0, Step(at, zero, opcode, cost, schema, condition))
                right.steps.insert(
                    0, Step(at, nonzero, opcode, cost, schema, condition, True)
                )
                return Route(steps, Branch(condition, left, right))
            next_pc = target
        elif opcode in (0x51, 0x52):
            if constant(stack.pop(0)) != 0:
                raise Unsupported("symbolic scratch access needs offset zero")
            if opcode == 0x51:
                if stored is None:
                    raise Unsupported("symbolic scratch load needs an active word")
                stack.insert(0, stored)
            else:
                cost += 3 if stored is None else 0
                stored = stack.pop(0)
        elif opcode in (0x54, 0x55) and slot is not None:
            entry_proof.require(
                constant(stack.pop(0)) == slot, "different storage slot"
            )
            if opcode == 0x54:
                stack.insert(0, "seen")
            else:
                stack.pop(0)
        elif opcode in (0xF3, 0xFD):
            offset, size = map(constant, stack[:2])
            if offset != 0 or size not in (0, 32) or size == 32 and stored is None:
                raise Unsupported("symbolic ABI exit needs an active scratch interval")
            data = f"(wordBytes {stored})" if size else "[]"
            return Route(
                steps,
                Exit(at, opcode, "success" if opcode == 0xF3 else "reverted", data),
            )
        elif opcode == 0:
            return Route(steps, Exit(at, opcode, "success", "[]"))
        else:
            raise Unsupported(f"opcode {opcode:#x} at PC {at.pc} in symbolic ABI path")
        next_frame = Frame(next_pc, tuple(stack), stored)
        steps.append(Step(at, next_frame, opcode, cost, schema))
        at = next_frame


def step_proof(number, step, parameters=""):
    op = step.opcode
    schema = ", ".join(map(str, step.schema))
    facts = [
        "physical",
        "schema",
        "fork",
        "instructionWithImage",
        "imageSize",
        "Fork.atLeast",
        "pureOp",
        "EVM.step",
        "next",
        "Bind.bind",
        "Except.bind",
    ]
    checks = []
    if 0x60 <= op <= 0x7F:
        immediate = constant(step.after.stack[0])
        checks.append(
            f"  have immediate : code.immediate {step.before.pc} {op - 0x5F} = {immediate}#256 := rfl"
        )
        facts.append("immediate")
    if op == 0x56 or step.taken:
        checks.append(
            f"  have destination : {step.after.pc} ∈ code.jumps 0 := by decide +kernel"
        )
        facts.append("destination")
    if step.condition:
        facts.append("branch")
    if op in (0x51, 0x52):
        facts += [
            "withMemory",
            "memoryCharge",
            "memoryCost",
            "requiredWords",
            "memoryWords",
            "wordBytes_length",
            "expandWord",
            "loadWord",
            "show expand [] 0 32 = .ok (List.replicate 32 0#8) from rfl",
            "storeWord (List.replicate 32 0#8) _ (by decide)",
            "storeWord (wordBytes _) _ (wordBytes_length _)",
        ]
    assumption = ""
    if step.condition:
        relation = "≠" if step.taken else "="
        assumption = f" (branch : {step.condition} {relation} 0#256)"
    return f"""theorem step{number}
    (env : World.Environment) (journal : Journal){parameters}{assumption} (gas : Nat) :
    instruction cfg journal {{({step.before.lean()}) with gas}} =
      if gas < {step.cost} then stepExhausted journal
      else .ok (.next journal {{({step.after.lean()}) with gas := gas-{step.cost}}}) := by
  have schema : available cfg {op} = ⟨true, {schema}⟩ := by decide +kernel
{chr(10).join(checks)}
  refine CodeChunks.meteredStep _ _ _ code _ _ {op} {step.cost} rfl rfl ?_ gas
  intro balance
  simp [{", ".join(facts)}] <;> rfl
"""


def terminal_proof(frame, exit):
    op = exit.opcode
    schema = "0,0,0,0" if op == 0 else "0,0,2,0"
    return f"""  refine Checked.halt (by decide) ?_
  intro balance
  change instruction cfg journal {{({frame.lean()}) with gas := balance, code := code.bytes}} = _
  refine (code.instruction_eq cfg journal {{({frame.lean()}) with gas := balance}}).trans ?_
  have opcode : code.get? {frame.pc} = some {op} := rfl
  have schema : available cfg {op} = ⟨true,{schema}⟩ := by decide +kernel
  simp [physical, instructionWithImage, imageSize, opcode, schema, fork, Fork.atLeast,
    pureOp, Exit.result, withMemory, memoryCharge, memoryCost, requiredWords, memoryWords,
    expandWord, readWordBytes, wordBytes_length,
    show expand [] 0 0 = .ok [] from rfl, Bind.bind, Except.bind,
    Pure.pure, Except.pure] <;> rfl"""


def leaves(path, stack=(), hypotheses=()):
    stack += tuple(path.steps)
    if isinstance(path.end, Exit):
        yield stack, hypotheses, path.end
    else:
        cond = path.end.condition
        yield from leaves(path.end.zero, stack, (*hypotheses, (cond, False)))
        yield from leaves(path.end.nonzero, stack, (*hypotheses, (cond, True)))


def costs(steps, *, terminal=True):
    debits = [f"⟨{step.cost},{step.cost}⟩" for step in steps]
    if terminal:
        debits.append("⟨0,0⟩")
    return "[" + ",".join(debits) + "]"


def fees(path, steps=()):
    steps += tuple(path.steps)
    if isinstance(path.end, Exit):
        return costs(steps)
    branch = path.end
    return f"(if {branch.condition} = 0#256 then {fees(branch.zero, steps)} else {fees(branch.nonzero, steps)})"


def choose(path, leaf):
    if isinstance(path.end, Exit):
        return leaf(path.end)
    branch = path.end
    return (
        f"(if {branch.condition} = 0#256 then {choose(branch.zero, leaf)} "
        f"else {choose(branch.nonzero, leaf)})"
    )


def branches(path, count, leaf, level=0, indent="  "):
    if isinstance(path.end, Exit):
        names = [f"h{i}" for i in range(level)]
        return "".join(
            indent + line + "\n" for line in leaf(next(count), names).splitlines()
        )
    branch = path.end
    children = (
        branches(child, count, leaf, level + 1, indent + "  ")
        for child in (branch.zero, branch.nonzero)
    )
    return (
        indent
        + f"by_cases h{level} : {branch.condition} = 0#256\n"
        + "".join(indent + "· " + child[len(indent) + 2 :] for child in children)
    )


def backend_leaf(index, names):
    facts = ", ".join(["fees", *names, "ite_true", "ite_false"])
    args = " ".join(names)
    return f"""simpa only [{facts}] using
  (compose (path{index} env journal {args}) (runMir env journal)
    (mir{index} env journal {args}) work fuel gas (by decide +kernel))"""


def observes(tree, paths, run_name, proof_prefix, theorem):
    def observation_leaf(index, names):
        facts = ", ".join(["terminal", *names, "ite_true", "ite_false"])
        args = " ".join(names)
        return f"simpa only [{facts}] using {proof_prefix}{index} env journal {args}"

    return f"""
theorem {theorem} (env : World.Environment) (journal : Journal) :
    BackendEntry.observeMir ({run_name} env journal) = some (terminal env journal) := by
{branches(tree, iter(range(len(paths))), observation_leaf)}
"""


def mir_leaf(proof_name, run_name, entry_name, hypotheses, exit):
    hyp = " ".join(
        f"(h{n} : {cond} {'≠' if take else '='} 0#256)"
        for n, (cond, take) in enumerate(hypotheses)
    )
    exit_expr = f"⟨.{exit.stop},{exit.data},journal⟩"
    normalize = mir_symbolic.step_definitions().replace(
        "↓MIR.State.reduceRun", "↓MIR.State.reduceShapedRun"
    )
    for term in (
        "Execution.expand",
        "Execution.requiredWords",
        "Execution.memoryWords",
    ):
        normalize = normalize.replace(f"{term}, ", "")
    simplify = f"""-List.reduceReplicate, {run_name}, mirCfg, mirFrame, {entry_name},
BackendEntry.observeMir, BackendEntry.funded, settle, Exit.result,
    {normalize}, ↓MIR.State.reduceOpcode, Evm.add, Evm.sub, Evm.xor, BitVec.add_comm,
    BitVec.xor_comm, highAddressBits, ultFalse,
show expand [] 0 0 = .ok [] from rfl,
show expand [] 0 32 = .ok (List.replicate 32 0#8) from rfl,
storeScratch, expandScratch, expandWord, readWordBytes, Except.toOption, Option.bind"""
    guard_names = " ".join(f"h{i}" for i in range(len(hypotheses)))
    normalize_guards = (
        f"  try simp [{GUARDS}] at {guard_names}\n" if guard_names else ""
    )
    return f"""
theorem {proof_name} (env : World.Environment) (journal : Journal) {hyp} :
    BackendEntry.observeMir ({run_name} env journal) =
      some (BackendEntry.funded journal {exit_expr}) := by
{normalize_guards}  simp [*, {simplify}]
  iterate 5
    all_goals
      try
        split_mir_guard
        all_goals
          first
          | (exfalso; assumption)
          | omega
          | simp [*, {simplify}]
  all_goals try
    simp only [Decidable.imp_iff_not_or, Nat.not_le, or_assoc, or_left_comm, or_comm] at *
    simp [*, {simplify}, Decidable.imp_iff_not_or, Nat.not_le, or_assoc, or_left_comm, or_comm]
  all_goals try simp [expandScratch, storeScratch, expandWord, MIR.State.conclude, readWordBytes, Except.toOption]
  all_goals first | (exfalso; assumption) | omega
"""


def compile_proof(image, model, catalog, mir):
    prices = world.opcode_rows(catalog, FORK)
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    definitions = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, definitions) for body in model["functions"]
    )
    tree = trace(image, opcodes, Frame(0))
    paths = list(leaves(tree))
    work = max(len(steps) + 1 for steps, _, _ in paths)
    source = (
        f"import {MODULE}\nopen SolarTV\n"
        + entry_proof.image_definitions(image)
        + HEADER
        + f"""
def cfg : Config := {{fork := .cancun, opcodes := {prices}, root := 65536}}
theorem imageSize : code.size = {len(image)} := rfl
theorem fork : cfg.fork = .cancun := rfl
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
def mirCfg (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}},
    available := {[op for op, row in opcodes.items() if row["forks"][FORK]["available"]]}, entry := true}}
def mirFrame (journal : Journal) : MIR.State.Frame :=
  {{world := journal, memory := [], arguments := []}}
def runMir (env : World.Environment) (journal : Journal) : MIR.State.Run :=
  MIR.State.execute 128 (mirCfg env) functions entry (mirFrame journal)
"""
    )
    source += source_mir.binding(mir, model)
    names = {}
    for steps, _, _ in paths:
        for step in steps:
            shape = step.before, step.after, step.taken
            if shape not in names:
                names[shape] = len(names)
                source += step_proof(names[shape], step)
    for index, (steps, hypotheses, exit) in enumerate(paths):
        hyp = " ".join(
            f"(h{n} : {cond} {'≠' if take else '='} 0#256)"
            for n, (cond, take) in enumerate(hypotheses)
        )
        exit_expr = f"⟨.{exit.stop},{exit.data},journal⟩"
        source += f"""
theorem path{index} (env : World.Environment) (journal : Journal) {hyp} :
    Checked cfg journal (physical env 0 [] []) {costs(steps)} {exit_expr} := by
"""
        for step in steps:
            name = f"step{names[step.before, step.after, step.taken]} env journal"
            if step.condition:
                name += f" h{hypotheses.index((step.condition, step.taken))}"
            source += f"  apply Checked.next (by decide) ({name})\n"
        source += terminal_proof(exit.frame, exit) + "\n"
        source += mir_leaf(f"mir{index}", "runMir", "entry", hypotheses, exit)
    source += f"""
def fees (env : World.Environment) : List Debit := {fees(tree)}
def work : Nat := {work}

theorem backend (env : World.Environment) (journal : Journal) (fuel gas : Nat) :
    (EVM.State.execute (fuel+work) cfg journal {{(physical env 0 [] []) with gas}}).map
      (fun result => {{result with work := 0}}) =
      BackendEntry.metered journal (fees env) (runMir env journal) gas := by
{branches(tree, iter(range(len(paths))), backend_leaf)}
#print axioms backend
"""
    terminal = choose(
        tree,
        lambda exit: (
            f"(BackendEntry.funded journal ⟨.{exit.stop},{exit.data},journal⟩)"
        ),
    )
    source += f"\ndef terminal (env : World.Environment) (journal : Journal) : Exit := {terminal}\n"
    source += observes(tree, paths, "runMir", "mir", "firstObserves")
    return source, tree, paths, work


def word(value):
    return value.to_bytes(32, "big")


def inputs(name):
    payload = word(97)
    yield "unknown-selector", b"\xff" * 4, "revert", b""
    yield "empty", b"", "revert", b""
    yield "short-head", SELECTOR + word(1) + payload[:-1], "revert", b""
    yield "dirty-bool", SELECTOR + word(2) + payload, "revert", b""
    yield "false", SELECTOR + word(0) + payload, "revert", b""
    yield "echo", SELECTOR + word(1) + payload + b"trailing", "success", payload
    if name == "Routes":
        plus_one = bytes.fromhex("f31264bb")
        yield "short-address", plus_one + word(4)[:-1], "revert", b""
        yield "dirty-address", plus_one + word(1 << 160), "revert", b""
        yield "increment", plus_one + word((1 << 160) - 1), "success", word(1 << 160)
    if name == "AdapterRoutes":
        address = bytes.fromhex("a75967e4")
        difference = bytes.fromhex("a95cb7f7")
        exclusive = bytes.fromhex("d8ec574c")
        yield "address", address + word((1 << 160) - 1), "success", word(1 << 160)
        yield "dirty-address", address + word(1 << 160), "revert", b""
        yield "difference", difference + word(3) + word(7), "success", word(2**256 - 4)
        yield "xor", exclusive + word(0x12) + word(0xF0), "success", word(0xE2)
        yield "short-xor", exclusive + word(0x12) + word(0xF0)[:-1], "revert", b""


def replay_inputs(directory, name, solar, replay, text, image, *, measure=None):
    cases = []
    proposal = "import SymbolicAbi\nimport Lean.Data.Json\nopen SolarTV EvmRules Execution EVM.State Lean\n"
    for label, data, status, output in inputs(name):
        path = directory / f"{label}.world.json"
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + data.hex(),
                    "accounts": [{"address": 65536, "storage": {"7": "42"}}],
                }
            )
        )
        fixture = world.read(path, str(solar), "exact")
        cases.append((path, fixture, label, status, list(output)))
        proposal += f"#eval IO.println (toJson (BudgetedPath.required (fees ({world.environment_expression(fixture)})))).compress\n"
    budgets = (
        measure(proposal)
        if measure
        else entry_proof.success(
            entry_proof.lean(directory, "ReplayBudgets", proposal, TIMEOUT),
            "symbolic ABI budgets",
        )
    ).splitlines()
    records = {}
    for debit, (path, fixture, label, status, data) in zip(
        map(int, budgets), cases, strict=True
    ):
        mir = replay_mir(text, world.read(path, str(solar), None, kind="mir"), replay)
        entry_proof.require(
            [mir["outcome"], mir["data"]] == [status, data], f"{label} MIR observation"
        )
        accounts = [account[:5] for account in mir["accounts"]]
        runs = {}
        for gas in (debit - 1, debit, debit + 7):
            raw = heap_entry.observe(
                image, {**fixture, "gas": gas}, FORK, replay, TIMEOUT
            )
            expected = (
                ["out-of-gas", [], 0] if gas < debit else [status, data, gas - debit]
            )
            entry_proof.require(
                raw == [*expected, 0, accounts, mir["logs"]],
                f"{label} runtime at gas {gas}",
            )
            runs[gas] = raw
        records[label] = {"required": debit, "mir": mir, "runtime": runs}
    return records


def value_replay(directory, solar, replay, image, *, payable="f31264bb"):
    # Forward one wei, preserve the child's flag and return one word of its data.
    wrapper = bytes.fromhex("365f5f3760206080365f6001620222225af160605260406060f3")
    cases = (
        ("nonpayable-value", SELECTOR + word(1) + word(97), 0, 0),
        ("payable-value", bytes.fromhex(payable) + word(9), 1, 10),
    )
    records = {}
    for label, calldata, flag, output in cases:
        path = directory / f"{label}.world.json"
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "gas": 50_000,
                    "calldata": "0x" + calldata.hex(),
                    "accounts": [
                        {"address": 65536, "balance": 2},
                        {"address": 0x22222, "code": "0x" + image.hex()},
                    ],
                }
            )
        )
        fixture = world.read(path, str(solar), "exact")
        raw = heap_entry.observe(wrapper, fixture, FORK, replay, TIMEOUT)
        balances = {int(a[0]): int(a[2]) for a in raw[4]}
        entry_proof.require(
            raw[:2] == ["success", list(word(flag) + word(output))]
            and balances[65536] == 2 - flag
            and balances[0x22222] == flag,
            f"unexpected value-bearing call behavior for {label}",
        )
        records[label] = raw
    return records


def changed_return(directory, solar, replay, image, model, catalog, mir, paths, echo):
    changed = bytearray(image)
    for _, _, exit in paths:
        if exit.opcode == 0xF3:
            changed[exit.frame.pc] = 0xFD
    changed = bytes(changed)
    source, _, _, _ = compile_proof(changed, model, catalog, mir)
    result = entry_proof.lean(directory, "ChangedReturn", source, TIMEOUT)
    log = result.stdout + result.stderr
    (directory / "ChangedReturn.log").write_text(log)
    failure_lines = [
        int(line) for line in re.findall(r"ChangedReturn\.lean:(\d+):\d+: error:", log)
    ]
    declarations = source.splitlines()
    entry_proof.require(
        result.returncode != 0
        and failure_lines
        and all(
            next(
                declaration
                for declaration in reversed(declarations[:line])
                if declaration.startswith("theorem ")
            ).startswith("theorem mir")
            for line in failure_lines
        ),
        "changed return must fail MIR correspondence",
    )
    fixture = world.read(directory / "echo.world.json", str(solar), "exact")
    gas = echo["required"] + 7
    raw = heap_entry.observe(changed, {**fixture, "gas": gas}, FORK, replay, TIMEOUT)
    good = echo["runtime"][gas]
    entry_proof.require(raw == ["revert", *good[1:]], "changed return replay")
    return {"runtime_sha256": digest(changed), "entry_gas": gas, "runtime": raw}


def lowered_passes(directory, module, first):
    pairs = {}
    for manifest in (directory / "captures" / "captures").glob("mir*/regions.jsonl"):
        (row, *_) = map(json.loads, manifest.read_text().splitlines())
        if (
            row["module"] != module
            or row["target"] != FORK
            or row["status"] != "captured"
        ):
            continue
        before = manifest.with_name("before.mir").read_text()
        if "@phase lowered" not in before.splitlines():
            continue
        after = manifest.with_name("after.mir").read_text()
        entry_proof.require(
            before not in pairs and "@phase lowered" in after.splitlines(),
            "ambiguous or non-lowered pass pair",
        )
        pairs[before] = row["pass"], after
    chain = []
    current = first
    while current in pairs:
        name, after = pairs.pop(current)
        chain.append((name, current, after))
        current = after
    entry_proof.require(chain and not pairs, "incomplete lowered pass chain")
    entry_proof.require(
        chain[-1][0] == "lower-evm-shaped",
        "lowered pass chain ends before lower-evm-shaped",
    )
    return chain


def compose_passes(
    directory, module, first, tree, paths, catalog, solar, replay, replays
):
    chain = lowered_passes(directory, module, first)
    definitions = {op["name"]: op for op in catalog["evmir"]}
    previous_module, previous_run, previous_observes, previous_backend = (
        "SymbolicAbi",
        "runMir",
        "firstObserves",
        "backend",
    )
    reports = []
    for index, (name, before, after) in enumerate(chain, 1):
        model = type_prune.export(after, replay, TIMEOUT)
        tables = ",\n".join(
            mir_state.function_body(body, definitions) for body in model["functions"]
        )
        selected = f"entryAfter{index}"
        run_name = f"runAfter{index}"
        proof_prefix = f"observes{index}Path"
        observation = f"observesAfter{index}"
        backend = f"backendAfter{index}"
        source = f"""import {previous_module}
open SolarTV EvmRules Execution EVM.State EVM.State.BudgetedPath EVM.State.SymbolicEntry
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 6000000
set_option linter.unusedSimpArgs false

def functionsAfter{index} : MIR.State.Functions := [{tables}]
def {selected} : Nat := {model["dispatch_entry"]}
def {run_name} (env : World.Environment) (journal : Journal) : MIR.State.Run :=
  MIR.State.execute 128 (mirCfg env) functionsAfter{index} {selected} (mirFrame journal)
"""
        source += source_mir.binding(
            after,
            model,
            functions=f"functionsAfter{index}",
            entry=selected,
            label=f"sourceAfter{index}",
        )
        source += "".join(
            mir_leaf(f"{proof_prefix}{leaf}", run_name, selected, hypotheses, exit)
            for leaf, (_, hypotheses, exit) in enumerate(paths)
        )
        source += observes(tree, paths, run_name, proof_prefix, observation)
        source += f"""
theorem pass{index} (env : World.Environment) (journal : Journal) :
    BackendEntry.observeMir ({previous_run} env journal) =
      BackendEntry.observeMir ({run_name} env journal) := by
  rw [{previous_observes}, {observation}]

theorem {backend} (env : World.Environment) (journal : Journal) (fuel gas : Nat) :
    (EVM.State.execute (fuel+work) cfg journal {{(physical env 0 [] []) with gas}}).map
      (fun result => {{result with work := 0}}) =
      BackendEntry.metered journal (fees env) ({run_name} env journal) gas := by
  rw [{previous_backend}]
  unfold BackendEntry.metered
  rw [pass{index}]

#print axioms pass{index}
#print axioms {backend}
"""
        previous_module = f"LoweredPass{index}"
        axioms = checked_module(directory, previous_module, source, 2)
        reports.append(
            {
                "pass": name,
                "before_sha256": digest(before.encode()),
                "after_sha256": digest(after.encode()),
                "proof": f"{previous_module}.lean",
                "import_correspondence": source_mir.evidence(f"sourceAfter{index}"),
                "axioms": axioms,
            }
        )
        previous_run, previous_observes, previous_backend = (
            run_name,
            observation,
            backend,
        )
    final = chain[-1][2]
    for label, observations in replays.items():
        fixture = world.read(
            directory / f"{label}.world.json", str(solar), None, kind="mir"
        )
        observed = replay_mir(final, fixture, replay)
        entry_proof.require(
            observed == observations["mir"], f"{label} final lowered MIR replay"
        )
    return reports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument(
            f"--{flag}", required=True, type=lambda path: Path(path).resolve()
        )
    parser.add_argument("--fixture", choices=("Entry", "Routes"))
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    catalog = native.catalog(args.replay, TIMEOUT)
    for name in (args.fixture,) if args.fixture else ("Entry", "Routes"):
        directory = args.output / name
        directory.mkdir()
        fixture = FIXTURES / f"{name}.sol"
        artifact, compiler = compile_fixture(
            args.solar, directory, fixture, optimization="gas"
        )
        image = bytes.fromhex(artifact["bin-runtime"])
        mir = captured_mir(directory, name)
        model = type_prune.export(mir, args.replay, TIMEOUT)
        source, tree, paths, work = compile_proof(image, model, catalog, mir)
        axioms = checked_module(directory, "SymbolicAbi", source, 1)
        replays = replay_inputs(directory, name, args.solar, args.replay, mir, image)
        values = (
            value_replay(directory, args.solar, args.replay, image)
            if name == "Routes"
            else {}
        )
        mutation = (
            changed_return(
                directory,
                args.solar,
                args.replay,
                image,
                model,
                catalog,
                mir,
                paths,
                replays["echo"],
            )
            if name == "Routes"
            else None
        )
        passes = compose_passes(
            directory, name, mir, tree, paths, catalog, args.solar, args.replay, replays
        )
        report = {
            "compiler": compiler,
            "compiler_sha256": digest(args.solar.read_bytes()),
            "replay_sha256": digest(args.replay.read_bytes()),
            "source_sha256": digest(fixture.read_bytes()),
            "runtime_sha256": digest(image),
            "creation_sha256": digest(bytes.fromhex(artifact["bin"])),
            "lowered_mir_sha256": digest(mir.encode()),
            "abi_and_bytecode_capture_neutral": True,
            "import_correspondence": source_mir.evidence(),
            "paths": len(paths),
            "work": work,
            "axioms": axioms,
            "replays": replays,
            "value_replays": values,
            "changed_return": mutation,
            "lowered_passes": passes,
            "final_mir_replays": len(replays),
        }
        (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        print(
            f"{name}: {len(paths)} symbolic paths, {len(passes)} composed MIR passes, "
            f"{len(replays) * 3 + len(values)} Rust bytecode replays",
            flush=True,
        )


if __name__ == "__main__":
    main()
