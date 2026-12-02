"""Check compiler-emitted stack placement and spill lifetimes."""

import argparse
import json
from dataclasses import dataclass, field
from itertools import batched
from pathlib import Path

from check_abi_bytecode import ROOT, TIMEOUT, digest
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model, run
from validator.common import Program, Unsupported

SOURCE = Path("solar-tv/examples/solidity/backend-placement/Wide.sol")
MODULE = "SolarTV.EVMIR.Transforms.SpillLayout"
FORK = "cancun"
HELPER = 110
SPILL = 0x540
ENTRIES = ((0xD28FD5C4, 457, 1), (0x15E4A00C, 540, 2))
BINDERS = (
    "(env : World.Environment) (journal : Journal) (args : Nat → Word) (ret tag : Word)"
)
ARGS = "env journal args ret tag"


@dataclass(frozen=True)
class Store:
    address: int
    value: str


@dataclass
class Trace:
    """Propose frame changes. Each change will be checked by the kernel."""

    image: bytes
    opcodes: dict
    pc: int | str
    stack: list[str]
    stores: list[Store] = field(default_factory=list)
    extent: int = 0
    selector: int | None = None
    steps: list[tuple[int, int, str, str]] = field(default_factory=list)
    branches: dict[int, tuple[bool, str]] = field(default_factory=dict)
    guard: tuple[str, str] | None = None
    static_jumps: frozenset[int] = frozenset()

    @property
    def memory(self):
        return f"(memory{len(self.stores)} args ret)"

    @property
    def gas(self):
        return sum(cost for _, cost, _, _ in self.steps)

    @property
    def binders(self):
        return BINDERS

    def step_proof(self, pc, simp):
        return f"simp [frame{pc}, {simp}] <;> rfl"

    @property
    def assumptions(self):
        if self.guard is not None:
            return self.guard[0]
        if self.selector is None:
            return VALID
        return (
            "(noValue : env.value = 0#256) "
            "(enough : (BitVec.ofNat 256 env.input.length).ult 548#256 = false) "
            f"(selected : selectorWord env = {self.selector}#256)"
        )

    @property
    def facts(self):
        if self.guard is not None:
            return self.guard[1]
        return "valid" if self.selector is None else "noValue enough selected"

    def frame(self):
        return (
            f"⟨env, image, {self.pc}, [{', '.join(self.stack)}], {self.memory}, [], 0⟩"
        )

    def load(self, address):
        index = next(
            i
            for i, store in reversed(list(enumerate(self.stores, 1)))
            if store.address == address
        )
        word = self.stores[index - 1].value
        lemma = f"readAt{self.pc}"
        history = range(len(self.stores), index, -1)
        lines = [
            f"theorem {lemma} (args : Nat → Word) (ret : Word) :",
            f"    readWord {self.memory} {address} = {word} := by",
        ]
        for previous in history:
            lines += [
                f"  unfold memory{previous}",
                "  rw [read_put_disjoint _ _ _ _ _ (by decide)]",
            ]
        lines += [f"  unfold memory{index}", "  exact read_put _ _ _ _ (by decide)"]
        return word, f"{lemma} args ret", "\n".join(lines)

    def put(self, address, value, size):
        before = self.memory
        self.stores.append(Store(address, value))
        index = len(self.stores)
        return f"""def memory{index} (args : Nat → Word) (ret : Word) : List Byte :=
  put {before} {size} {address} {value}

@[simp] theorem length{index} (args : Nat → Word) (ret : Word) :
    {self.memory}.length = {size} :=
  length_put _ _ _ _ (by simp)"""

    def step(self):
        declarations = []
        pc, before, memory = self.pc, self.frame(), self.memory
        if not isinstance(pc, int) or not 0 <= pc < len(self.image):
            raise Unsupported("placement path leaves the emitted image")
        opcode = self.image[pc]
        row = self.opcodes[opcode]
        inputs, outputs = row["stack"]
        cost = row["forks"][FORK]["base_gas"]
        schema = f"⟨true, {cost}, 0, {inputs}, {outputs}⟩"
        self.pc += 1
        local = []
        simp = []
        if 0x60 <= opcode <= 0x7F:
            width = opcode - 0x5F
            self.pc += width
            value = int.from_bytes(self.image[pc + 1 : self.pc])
            local.append(f"  have imm : code.immediate {pc} {width} = {value} := rfl")
            self.stack.insert(0, str(value))
            simp.append("imm")
        elif 0x90 <= opcode <= 0x9F:
            index = opcode - 0x8F
            self.stack[0], self.stack[index] = self.stack[index], self.stack[0]
        elif 0x80 <= opcode <= 0x8F:
            self.stack.insert(0, self.stack[opcode - 0x80])
        elif opcode == 0x5B:
            pass
        elif opcode == 0x5F:
            self.stack.insert(0, "0")
        elif opcode == 0x50:
            self.stack.pop(0)
        elif opcode == 0x34:
            self.stack.insert(0, "env.value")
        elif opcode == 0x35:
            address = int(self.stack.pop(0))
            self.stack.insert(
                0,
                "(readWord env.input 0)"
                if address == 0
                else f"(abiWord env {(address - 4) // 32})",
            )
            simp.append("abiWord")
        elif opcode == 0x36:
            self.stack.insert(0, "(BitVec.ofNat 256 env.input.length)")
        elif opcode == 0x1C:
            self.stack[:2] = ["(selectorWord env)"]
        elif opcode in (0x10, 0x14, 0x17):
            operation = {0x10: "lt", 0x14: "eq", 0x17: "or"}[opcode]
            top, second, *rest = self.stack
            if opcode == 0x10 and second.isdecimal():
                second += "#256"
            term = f"(Evm.{operation} {top} {second})"
            if opcode == 0x14:
                term = f"(selectorMatches env {top}#256)"
            elif opcode == 0x17:
                term = "(entryRejected env)"
            self.stack = [term, *rest]
        elif opcode == 0x57:
            target, condition, *self.stack = self.stack
            take, proof = self.branches.get(
                pc,
                (
                    pc == (25 if self.selector == ENTRIES[1][0] else 35),
                    (
                        "simp [entryRejected, selectorMatches, Evm.eq, Evm.lt, Evm.or,"
                        " noValue, enough, selected]"
                    ),
                ),
            )
            if take:
                self.pc = int(target)
                local.append(
                    f"  have targetOK : {target} ∈ code.jumps 0 := by decide +kernel"
                )
                simp.append("targetOK")
            comparator = "≠" if take else "="
            local.append(f"  have branch : {condition} {comparator} 0#256 := by")
            local.append(f"    {proof}")
            simp.append("branch")
        elif opcode == 0x15:
            self.stack[0] = f"(Evm.iszero {self.stack[0]})"
        elif opcode in (0x01, 0x02, 0x03, 0x18):
            operation = {0x01: "add", 0x02: "mul", 0x03: "sub", 0x18: "xor"}[opcode]
            top, second, *rest = self.stack
            self.stack = [f"(Evm.{operation} {top} {second})", *rest]
        elif opcode in (0x51, 0x52):
            address = int(self.stack.pop(0))
            entry_proof.require(address % 32 == 0, "unaligned frame slot")
            size = max(address + 32, self.extent)
            cost += memory_cost(size) - memory_cost(self.extent)
            if opcode == 0x51:
                value, proof, source = self.load(address)
                declarations.append(source)
                entry_proof.require(
                    size == self.extent, "load expanded the spill arena"
                )
                simp.append(proof)
                self.stack.insert(0, value)
            else:
                value = self.stack.pop(0)
                declarations.append(self.put(address, value, size))
                simp.append(f"memory{len(self.stores)}")
            local += [
                f"  have grown : expand {memory} {address} 32 = .ok (pad {memory} {size}) := by",
                "    apply expand_at <;> simp [requiredWords, memoryWords]",
            ]
            simp += [
                "withMemory",
                "memoryCharge",
                "memoryCost",
                "requiredWords",
                "memoryWords",
                "grown",
                "Bind.bind",
                "Except.bind",
            ]
            if opcode == 0x51:
                simp.append("pad")
        elif opcode == 0x56:
            target = self.stack.pop(0)
            if target == "ret":
                self.pc = "ret.toNat"
                local.append(
                    "  have targetOK : ret.toNat ∈ code.jumps 0 := by simpa using valid"
                )
                simp.append("targetOK")
            else:
                entry_proof.require(
                    self.selector is not None or pc in self.static_jumps,
                    "return lost its live spill",
                )
                self.pc = int(target)
                local.append(
                    f"  have targetOK : {target} ∈ code.jumps 0 := by decide +kernel"
                )
                simp.append("targetOK")
        else:
            raise ValueError(f"unsupported helper opcode {opcode:#x} at {pc}")

        if opcode in (0x51, 0x52):
            self.extent = size
        wanted = ", ".join(
            [
                "instructionWithImage",
                "pureOp",
                "EVM.step",
                "imageSize",
                "schema",
                "fork",
                "next",
                *simp,
            ]
        )
        after = self.frame()
        declarations.append(f"""def frame{pc} {self.binders} : Frame := {before}

theorem step{pc} {self.binders}
    {self.assumptions} (gas : Nat) :
    instruction cfg journal {{frame{pc} {ARGS} with gas}} =
      if gas < {cost} then stepExhausted journal
      else .ok (.next journal ({{({after} : Frame) with gas := gas - {cost}}})) := by
  have schema : available cfg {int(opcode)} = {schema} := by decide +kernel
{chr(10).join(local)}
  refine CodeChunks.meteredStep _ _ _ code _ _ {opcode} {cost} rfl rfl ?_ gas
  intro balance
  {self.step_proof(pc, wanted)}""")
        self.steps.append((pc, cost, after, "\n\n".join(declarations)))


def memory_cost(extent):
    words = extent // 32
    return 3 * words + words * words // 512


def compile_fixture(
    solar,
    directory,
    source=SOURCE,
    *,
    optimization="none",
    contract_name=None,
    fork=FORK,
):
    args = [
        solar,
        source,
        "-j1",
        f"-O{optimization}",
        f"--evm-version={fork}",
        "--emit=abi,bin,bin-runtime",
    ]
    plain = json.loads(
        entry_proof.success(run(args, ROOT, TIMEOUT), "ordinary compiler")
    )
    captures = directory / "captures"
    captures.mkdir()
    traced = json.loads(
        entry_proof.success(
            run([*args, f"-Zsolar-tv={captures}", "-Zsolar-tv-capture"], ROOT, TIMEOUT),
            "capturing compiler",
        )
    )
    entry_proof.require(plain == traced, "capture changed ABI or bytecode")
    (contract,) = (
        artifact
        for name, artifact in plain["contracts"].items()
        if contract_name is None or name.rsplit(":", 1)[-1] == contract_name
    )
    return contract, plain["version"]


HEADER = """open SolarTV EvmRules Execution EVM.State EVM.SpillLayout
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 2000000
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
"""

VALID = "(valid : (code.jumps 0).contains ret.toNat = true)"


def image_source(image, catalog):
    return f"""import {MODULE}
{HEADER}
{entry_proof.image_definitions(image)}
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem fork : cfg.fork = .cancun := rfl
theorem imageSize : code.size = {len(image)} := rfl
def abiWord (env : World.Environment) (index : Nat) : Word := readWord env.input (4 + 32 * index)
def selectorWord (env : World.Environment) : Word := Evm.shr 224 (readWord env.input 0)
def selectorMatches (env : World.Environment) (selector : Word) : Word :=
  Evm.eq selector (selectorWord env)
def entryRejected (env : World.Environment) : Word :=
  Evm.or env.value (Evm.lt (BitVec.ofNat 256 env.input.length) 548)
def memory0 (_ : Nat → Word) (_ : Word) : List Byte := []
@[simp] theorem length0 (args : Nat → Word) (ret : Word) : (memory0 args ret).length = 0 := rfl
"""


def helper_trace(image, catalog):
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    trace = Trace(
        image, opcodes, HELPER, ["ret", *(f"(args {i})" for i in range(17)), "tag"]
    )
    while isinstance(trace.pc, int) and len(trace.steps) < len(image):
        trace.step()
    entry_proof.require(trace.pc == "ret.toNat", "helper lacks a checked exit")
    entry_proof.require(
        len(trace.stack) == 2 and trace.stack[-1] == "tag",
        "helper failed to preserve caller stack",
    )
    entry_proof.require(
        trace.stores[0] == Store(SPILL, "ret"), "missing physical return save"
    )
    return trace


def group_source(previous, index, steps, trace):
    start = steps[0][0]
    after = steps[-1][2]
    costs = [cost for _, cost, _, _ in steps]
    proof = "\n".join(
        f"  refine .step (rest := {sum(costs[i + 1 :])}) "
        f"(step{pc} {ARGS} {trace.facts}) ?_"
        for i, (pc, _, _, _) in enumerate(steps)
    )
    declarations = "\n\n".join(source for _, _, _, source in steps)
    return f"""import {previous}
{HEADER}
{declarations}

theorem group{index} {trace.binders} {trace.assumptions} :
    MeteredPrefix cfg journal (frame{start} {ARGS})
      journal {after} {len(steps)} {sum(costs)} := by
{proof}
  exact .done _ _
"""


def finish_source(previous, groups, trace):
    writes = [store.address for store in trace.stores]
    product = [
        f"(Evm.mul {i + 2} (Evm.add {i + 1} (args {16 - i})))" for i in range(17)
    ]
    reference = product[0]
    for term in product[1:]:
        reference = f"(Evm.xor {reference} {term})"
    prefix = "\n".join(
        f"  have path := path.append (group{i} {ARGS} valid)" for i in range(1, groups)
    )
    return f"""import {previous}
{HEADER}
def reference (args : Nat → Word) : Word := {reference}
def exitFrame {BINDERS} : Frame :=
  ⟨env, image, ret.toNat, [reference args, tag], {trace.memory}, [], 0⟩

theorem arena :
    ({writes} : List Nat).Nodup ∧
    ({writes} : List Nat).all (fun slot => slot % 32 == 0 && 704 ≤ slot && slot + 32 ≤ 1376) = true := by
  decide +kernel

theorem returned {BINDERS} {VALID} :
    MeteredPrefix cfg journal (frame{HELPER} {ARGS})
      journal (exitFrame {ARGS}) {len(trace.steps)} {trace.gas} := by
  have path := group0 {ARGS} valid
{prefix}
  have result : {trace.stack[0]} = reference args := by
    simp only [reference, Evm.add, Evm.mul, Evm.xor, BitVec.add_comm, BitVec.mul_comm, BitVec.xor_comm]
  simpa only [exitFrame, ← result] using path

#print axioms arena
#print axioms returned
"""


def certify(image, catalog, directory):
    trace = helper_trace(image, catalog)
    base = "SpillImage"
    entry_proof.success(
        entry_proof.lean(
            directory, base, image_source(image, catalog), TIMEOUT, module=True
        ),
        base,
    )
    previous = base
    for index, steps in enumerate(batched(trace.steps, 24)):
        group = f"SpillGroup{index}"
        entry_proof.success(
            entry_proof.lean(
                directory,
                group,
                group_source(previous, index, steps, trace),
                TIMEOUT,
                module=True,
            ),
            group,
        )
        previous = group
    finish = finish_source(previous, index + 1, trace)
    result = entry_proof.success(
        entry_proof.lean(directory, "SpillCertificate", finish, TIMEOUT, module=True),
        "helper placement",
    )
    entry_proof.check_axioms(result.splitlines(), 2)
    return trace, result.splitlines()


def certify_entry(image, catalog, directory, selector, continuation, name, helper):
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    trace = Trace(image, opcodes, 0, [], selector=selector)
    while trace.pc != HELPER and len(trace.steps) < len(image):
        trace.step()
    entry_proof.require(
        trace.pc == HELPER and not trace.stores, "invalid ABI entry cut"
    )
    previous = "SpillCertificate"
    for index, steps in enumerate(batched(trace.steps, 24)):
        group = f"{name}Group{index}"
        source = group_source(previous, index, steps, trace)
        imports, _, body = source.partition("\n" + HEADER)
        source = f"{imports}\n{HEADER}\nnamespace {name}\n{body}\nend {name}\n"
        entry_proof.success(
            entry_proof.lean(directory, group, source, TIMEOUT, module=True), group
        )
        previous = group
    prefix = "\n".join(
        f"  have path := path.append (group{i} {ARGS} {trace.facts})"
        for i in range(1, index + 1)
    )
    source = f"""import {previous}
{HEADER}

namespace {name}
theorem entryThroughReturn (env : World.Environment) (journal : Journal)
    {trace.assumptions} :
    MeteredPrefix cfg journal ⟨env, image, 0, [], [], [], 0⟩
      journal (exitFrame env journal (abiWord env) {continuation} (selectorWord env))
      {len(trace.steps) + len(helper.steps)} {trace.gas + helper.gas} := by
  let args := abiWord env
  let ret : Word := {continuation}
  let tag := selectorWord env
  have path := group0 {ARGS} {trace.facts}
{prefix}
  have valid : (code.jumps 0).contains ret.toNat = true := rfl
  exact path.append (returned {ARGS} valid)

#print axioms entryThroughReturn
end {name}
"""
    result = entry_proof.success(
        entry_proof.lean(directory, f"{name}Backend", source, TIMEOUT, module=True),
        f"{name} ABI entry to spilled return",
    )
    entry_proof.check_axioms(result.splitlines(), 1)
    return {
        "proof": result.strip(),
        "steps": len(trace.steps) + len(helper.steps),
        "gas": trace.gas + helper.gas,
    }


def captured_mir(directory, module="Wide"):
    (after,) = (
        manifest.with_name("after.mir")
        for manifest in (directory / "captures" / "captures").glob("*/regions.jsonl")
        if any(
            row["pass"] == "lower-evm-shaped"
            and row["module"] == module
            and row["status"] == "captured"
            for row in map(json.loads, manifest.read_text().splitlines())
        )
    )
    text = after.read_text()
    entry_proof.require(
        "@phase lowered" in text.splitlines()
        and "@phase lowered"
        not in after.with_name("before.mir").read_text().splitlines(),
        "capture is not the first lowered MIR",
    )
    return text


def mir_source(model, catalog, trace, text):
    (helper,) = (
        body["id"] for body in model["functions"] if body["return_buffer"] == "h"
    )
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, opcodes) for body in model["functions"]
    )
    return f"""import SpillCertificate
import SolarTV.MIR.State.Normalize
{HEADER}

namespace WideMIR
def functions : MIR.State.Functions := [{functions}]
def helper : Nat := {helper}
def dispatchEntry : Nat := {model["dispatch_entry"]}
{source_mir.binding(text, model, entry="dispatchEntry")}
def config (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}}, available := [1,2,24], entry := false}}
def initial (journal : Journal) (args : Nat → Word) : MIR.State.Frame :=
  {{world := journal, memory := [], arguments := (List.range 17).map
    (fun i => .scalar ⟨256,args i⟩)}}

theorem returnedWord (env : World.Environment) (journal : Journal) (args : Nat → Word) :
    (MIR.State.execute 80 (config env) functions helper (initial journal args)).map
      MIR.State.Result.completion = .ok (.returned [reference args]) := by
  change (MIR.State.conclude (config env) (initial journal args)
    (MIR.State.run 80 (config env) functions
      ⟨{{function := helper}}, [], initial journal args⟩)).map
      MIR.State.Result.completion = _
  conv =>
    lhs
    arg 2
    arg 3
    simp [↓MIR.State.reduceShapedRun, MIR.State.advance, MIR.State.branch,
      MIR.State.put, List.filter, MIR.State.Scalar.ofWord, MIR.State.wordBits, MIR.State.widenBits,
      MIR.State.ValueType.width, MIR.State.required, MIR.State.read, MIR.State.readValue,
      MIR.State.Value.word, ↓MIR.State.reduceFits, ↓MIR.State.reduceFlatten,
      ↓MIR.State.reduceFunction, MIR.State.start, MIR.State.typedWords,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure,
      initial, helper, MIR.eval]
    simp [MIR.State.transition, ↓MIR.State.reduceFunction, MIR.State.required,
      MIR.State.readValue, ↓MIR.State.reduceFits, MIR.State.callSignature,
      MIR.State.ValueType.same, MIR.State.start, MIR.State.typedWords, MIR.State.next, config,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure]
    simp [↓MIR.State.reduceShapedRun, MIR.State.advance, MIR.State.branch,
      MIR.State.put, List.filter, MIR.State.Scalar.ofWord, MIR.State.wordBits, MIR.State.widenBits,
      MIR.State.ValueType.width, MIR.State.required, MIR.State.read, MIR.State.readValue,
      MIR.State.Value.word, ↓MIR.State.reduceFits, ↓MIR.State.reduceFlatten,
      ↓MIR.State.reduceFunction, MIR.State.start, MIR.State.typedWords,
      MIR.State.publishReturns, MIR.State.assignValue, MIR.State.effect, MIR.State.next,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure,
      initial, helper, MIR.eval]
  simp [MIR.State.conclude, MIR.State.finish, config, reference, Except.map, Bind.bind, Except.bind, Pure.pure,
    Except.pure, Evm.add, Evm.mul, Evm.xor, BitVec.add_comm, BitVec.mul_comm, BitVec.xor_comm]

theorem helperPlacement {BINDERS} {VALID} :
    ∃ word,
      (MIR.State.execute 80 (config env) functions helper (initial journal args)).map
        MIR.State.Result.completion = .ok (.returned [word]) ∧
      MeteredPrefix cfg journal (frame{HELPER} {ARGS}) journal
        {{exitFrame {ARGS} with stack := [word, tag]}} {len(trace.steps)} {trace.gas} :=
  ⟨reference args, returnedWord env journal args, returned {ARGS} valid⟩

#print axioms helperPlacement
end WideMIR
"""


def certify_mir(text, catalog, replay, directory, trace):
    model = type_prune.export(text, replay, TIMEOUT)
    result = entry_proof.success(
        entry_proof.lean(
            directory,
            "SpillMIR",
            mir_source(model, catalog, trace, text),
            TIMEOUT,
            module=True,
        ),
        "first lowered MIR helper",
    )
    entry_proof.check_axioms(result.splitlines(), 1)
    return result.strip()


def expected(words):
    mask = (1 << 256) - 1
    result = 0
    for index, word in enumerate(reversed(words)):
        result ^= ((word + index + 1) * (index + 2)) & mask
    return result


def replay_placements(image, text, solar, replay, directory, entries):
    path = directory / "world.json"
    reports = {}
    # The final arithmetic argument occupies 0x520. Make it zero so a
    # changed continuation reload jumps to invalid PC zero.
    values = [(1 << 256) - 17, *range(1, 17)]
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
    observations = native.replay(
        program, program, values, executable=replay, timeout=TIMEOUT
    )["observations"]
    mir = json.loads(observations[0])
    entry_proof.require(
        observations[0] == observations[1]
        and mir["outcome"] == "return"
        and list(map(int, mir["values"])) == [expected(values)],
        "Rust disagrees with the lowered MIR result",
    )
    reload_push = image.index(bytes.fromhex("61054051"))
    altered = image[: reload_push + 2] + b"\x20" + image[reload_push + 3 :]
    for (selector, continuation, increment), entry in zip(
        ENTRIES, entries, strict=True
    ):
        raw = selector.to_bytes(4, "big") + b"".join(
            word.to_bytes(32, "big") for word in values
        )
        path.write_text(
            json.dumps({"version": 1, "calldata": "0x" + raw.hex(), "gas": 100_000})
        )
        initial = world.read(path, solar, "exact")
        at_helper = heap_entry.observe(image, initial, FORK, replay, TIMEOUT, pc=HELPER)
        at_reload = heap_entry.observe(
            image, initial, FORK, replay, TIMEOUT, pc=reload_push + 3
        )
        after_return = heap_entry.observe(
            image, initial, FORK, replay, TIMEOUT, pc=continuation
        )
        entry_proof.require(
            list(map(int, at_helper["stack"])) == [continuation, *values, selector]
            and list(map(int, after_return["stack"])) == [expected(values), selector],
            "Rust disagrees with the stack placement theorem",
        )
        entry_proof.require(
            int.from_bytes(bytes(at_reload["memory"][SPILL : SPILL + 32]))
            == continuation
            and len(at_reload["memory"]) == 1376
            and after_return["gas"] == initial["gas"] - entry["gas"],
            "Rust disagrees with the physical spill lifetime or charge",
        )
        result = heap_entry.observe(image, initial, FORK, replay, TIMEOUT)
        correct = (expected(values) + increment) % (1 << 256)
        entry_proof.require(
            result[:2] == ["success", list(correct.to_bytes(32, "big"))],
            "Rust disagrees with the caller result",
        )
        broke = heap_entry.observe(altered, initial, FORK, replay, TIMEOUT)
        entry_proof.require(broke[0] == "exception", "changed return still succeeds")
        at_limit = heap_entry.observe(
            image,
            {**initial, "gas": entry["gas"]},
            FORK,
            replay,
            TIMEOUT,
            pc=continuation,
        )
        below = heap_entry.observe(
            image, {**initial, "gas": entry["gas"] - 1}, FORK, replay, TIMEOUT
        )
        entry_proof.require(
            at_limit["gas"] == 0 and below[0] == "out-of-gas",
            "Rust disagrees with the return cut gas boundary",
        )
        reports[f"{selector:08x}"] = {
            **entry,
            "helper": at_helper,
            "reload": at_reload,
            "continuation": after_return,
            "receipt": result,
            "altered_receipt": broke,
        }
    return reports, altered, reload_push, mir


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--solar", required=True, type=Path)
    parser.add_argument("--replay", required=True, type=Path)
    parser.add_argument(
        "--output", required=True, type=Path, help="new evidence directory"
    )
    args = parser.parse_args()
    solar = args.solar.resolve()
    replay = args.replay.resolve()
    directory = args.output.resolve()
    directory.mkdir(parents=True)
    contract, version = compile_fixture(str(solar), directory)
    image = bytes.fromhex(contract["bin-runtime"])
    catalog = native.catalog(str(replay), TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    helper, axioms = certify(image, catalog, directory)
    mir = captured_mir(directory)
    mir_proof = certify_mir(mir, catalog, str(replay), directory, helper)
    entries = [
        certify_entry(image, catalog, directory, selector, continuation, name, helper)
        for (selector, continuation, _), name in zip(
            ENTRIES, ("EntryF", "EntryG"), strict=True
        )
    ]
    replays, altered, reload_push, mir_replay = replay_placements(
        image, mir, str(solar), str(replay), directory, entries
    )
    try:
        helper_trace(altered, catalog)
    except Unsupported as error:
        entry_proof.require("return lost its live spill" in str(error), str(error))
    else:
        raise Unsupported("changed reload unexpectedly kept the return certificate")
    report = {
        "compiler": version,
        "compiler_sha256": digest(solar.read_bytes()),
        "replay_sha256": digest(replay.read_bytes()),
        "source_sha256": digest((ROOT / SOURCE).read_bytes()),
        "creation_sha256": digest(bytes.fromhex(contract["bin"])),
        "runtime_sha256": digest(image),
        "captures_bytecode_neutral": True,
        "import_correspondence": source_mir.evidence(),
        "helper_steps": len(helper.steps),
        "helper_gas": helper.gas,
        "slots": [store.address for store in helper.stores],
        "return_slot": SPILL,
        "changed_reload_push": reload_push,
        "changed_runtime_sha256": digest(altered),
        "axioms": [*axioms, mir_proof],
        "lowered_mir_sha256": digest(mir.encode()),
        "entries": replays,
        "mir_replay": mir_replay,
    }
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(
        f"Checked {len(helper.steps)} helper steps, {len(helper.stores)} slots, and both ABI entries"
    )
    print(directory / "report.json")


if __name__ == "__main__":
    main()
