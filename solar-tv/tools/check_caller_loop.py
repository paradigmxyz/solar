"""Find and check both edges from a repeated STATICCALL in lowered MIR."""

import json
from dataclasses import dataclass

from validator.common import Unsupported


@dataclass(frozen=True)
class Value:
    bits: int
    term: str

    def widened(self, bits):
        if self.bits == bits:
            return self
        return Value(bits, f"({self.term}.setWidth {bits})")


@dataclass(frozen=True)
class Cursor:
    block: int
    instruction: int = 0
    entered: bool = False
    predecessor: int | None = None

    def next(self):
        return Cursor(self.block, self.instruction + 1, True, self.predecessor)

    def jump(self, block):
        return Cursor(block, predecessor=self.block)


@dataclass(frozen=True)
class Cut:
    cursor: Cursor
    locals: dict[int, Value]


def operand(item, locals):
    width = item["type"]["bits"]
    if item["kind"] == "constant":
        return Value(width, f"{int(item['value'])}#{width}")
    if item["kind"] == "local":
        value = locals.get(item["index"])
        if value is not None and value.bits == width:
            return value
    raise Unsupported("unsupported operand at the MIR call cut")


def result(inst, locals):
    op = inst["operation"]
    args = [operand(arg, locals) for arg in op["args"]]
    width = inst["type"]["bits"]
    match op["kind"], op.get("name"), args:
        case "word", _, [arg]:
            return arg.widened(width)
        case "opcode", "add", [a, b] if a.bits == b.bits == width:
            return Value(width, f"({a.term} + {b.term})")
        case "opcode", "lt", [a, b] if a.bits == b.bits and width == 1:
            return Value(width, f"(MIR.compare .lt {a.term} {b.term})")
        case "ne", _, [a, b] if width == 1:
            return Value(width, f"(if {a.term} = {b.term} then 0#1 else 1#1)")
    raise Unsupported("unsupported scalar instruction at the MIR call cut")


def put(locals, slot, value):
    return dict([(slot, value), *((k, v) for k, v in locals.items() if k != slot)])


def explore(blocks, entry, stops):
    def walk(cut, prefix, conditions):
        if len(prefix) >= 64 or any(old.cursor == cut.cursor for old, _ in prefix):
            raise Unsupported("cycle before the next MIR call cut")
        cursor, locals = cut.cursor, cut.locals.copy()
        block = blocks[cursor.block]
        if not cursor.entered:
            for phi in block["phis"]:
                (argument,) = [
                    passed
                    for origin, passed in phi["incoming"]
                    if origin == cursor.predecessor
                ]
                locals = put(locals, phi["result"], operand(argument, cut.locals))
            resume = Cursor(cursor.block, cursor.instruction, True, cursor.predecessor)
            return walk(
                Cut(resume, locals), [*prefix, (cut, len(block["phis"]))], conditions
            )
        if cursor.instruction < len(block["instructions"]):
            inst = block["instructions"][cursor.instruction]
            if inst["operation"].get("name") in stops:
                return [(prefix, cut, conditions)]
            locals = put(locals, inst["result"], result(inst, locals))
            return walk(Cut(cursor.next(), locals), [*prefix, (cut, 0)], conditions)
        term = block["terminator"]
        if term["kind"] == "jump":
            return walk(
                Cut(cursor.jump(term["target"]), locals),
                [*prefix, (cut, 0)],
                conditions,
            )
        if term["kind"] == "branch":
            guard = operand(term["args"][0], locals)
            return [
                route
                for edge, selected in (("then", True), ("else", False))
                for route in walk(
                    Cut(cursor.jump(term[edge]), locals),
                    [*prefix, (cut, 0)],
                    [*conditions, (guard, selected)],
                )
            ]
        raise Unsupported("MIR exited ahead of a requested call cut")

    return walk(entry, [], [])


def sites(block, name):
    return [
        (index, inst)
        for index, inst in enumerate(block["instructions"])
        if inst["operation"].get("name") == name
    ]


def widened_reply(block, position):
    instructions = block["instructions"]
    if position + 1 >= len(instructions):
        return None
    cast = instructions[position + 1]
    op = cast["operation"]
    if (
        op["kind"] == "word"
        and len(op["args"]) == 1
        and op["args"][0].get("index") == instructions[position]["result"]
        and cast["type"].get("bits") == 256
    ):
        return cast["result"]
    return None


def loop_entries(model):
    for fn in model["functions"]:
        blocks = fn["blocks"]
        first_calls = [
            widened_reply(block, pos)
            for block in blocks
            for pos, _ in sites(block, "call")
        ]
        if len(first_calls) != 1 or first_calls[0] is None:
            continue
        for header in blocks:
            edge = header["terminator"]
            if edge["kind"] != "branch":
                continue
            call_block = blocks[edge["then"]]
            calls, tests = sites(call_block, "staticcall"), sites(header, "lt")
            if len(calls) != 1 or len(tests) != 1:
                continue
            ((position, call),) = calls
            ((_, test),) = tests
            index, limit = test["operation"]["args"]
            if index["kind"] != "local" or limit["kind"] != "constant":
                continue
            reply = widened_reply(call_block, position)
            if reply is None:
                continue
            incoming = {phi["result"]: phi["incoming"] for phi in header["phis"]}
            for backedge, next_index in incoming.get(index["index"], []):
                if not any(
                    source == backedge and arg.get("index") == reply
                    for operands in incoming.values()
                    for source, arg in operands
                ):
                    continue
                for _, update in sites(blocks[backedge], "add"):
                    old, stride = update["operation"]["args"]
                    if (
                        update["result"] != next_index.get("index")
                        or old.get("index") != index["index"]
                        or stride["kind"] != "constant"
                    ):
                        continue
                    yield (
                        fn,
                        Cut(
                            Cursor(edge["then"], position + 1, True),
                            {
                                call["result"]: Value(1, "reply"),
                                index["index"]: Value(256, "index"),
                                first_calls[0]: Value(256, "first"),
                            },
                        ),
                        int(stride["value"]),
                        int(limit["value"]),
                    )


HEADER = """open SolarTV EvmRules Execution EVM.State
open MIR.State (Machine)
open MIR.CallerCut (observeNext)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace RepeatedMIR
theorem inCatalog (opcode : Nat) (within : opcode < 256)
    (listed : (available cfg opcode).available = true) : opcode ∈ mirCfg.available := by
  change opcode ∈ (List.range 256).filter (fun op => (available cfg op).available)
  exact List.mem_filter.mpr ⟨List.mem_range.mpr within,listed⟩
"""

VARIABLES = ("reply", "index", "first")
ARGS = "journal mem returndata " + " ".join(VARIABLES)
BINDERS = "(journal : Journal) (mem returndata : List Byte) (reply : BitVec 1) (index first : Word)"


def machine_source(name, function, cut, extra=""):
    cursor = cut.cursor
    locals = ",".join(
        f"({k},.scalar ⟨{v.bits},{v.term}⟩)" for k, v in cut.locals.items()
    )
    predecessor = "none" if cursor.predecessor is None else f"some {cursor.predecessor}"
    return f"""
def {name} {BINDERS}{extra} : Machine :=
  ⟨⟨{function},{cursor.block},{cursor.instruction},{str(cursor.entered).lower()},{predecessor},none⟩,[],
    {{world := journal,memory := mem,arguments := [],returnData := returndata,locals := [{locals}]}}⟩
"""


def path_source(function, path_name, prefix, endpoint, conditions, fuel, comparison):
    ((guard, taken),) = conditions
    condition = f"{guard.term} {'=' if taken else '≠'} 1#1"
    stages = [cut for cut, _ in prefix] + [endpoint[0]]
    current_fuel = fuel
    declarations = [f"namespace {path_name}"]
    for i, stage in enumerate(stages):
        declarations.append(machine_source(f"stage{i}", function, stage))
    for i, (_, work) in enumerate(prefix):
        declarations.append(f"""
theorem advance{i} {BINDERS} (edge : {condition}) :
    MIR.State.transition {current_fuel - 1} mirCfg functions (stage{i} {ARGS}) =
      .ok (.next {work} (stage{i + 1} {ARGS})) := by
  have add : 1 ∈ mirCfg.available := inCatalog 1 (by decide) rfl
  have lt : 16 ∈ mirCfg.available := inCatalog 16 (by decide) rfl
  simp (config := {{maxSteps := 20000}}) [stage{i}, stage{i + 1}, functions,
    MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.read,
    MIR.State.readBits, MIR.State.readValue, MIR.State.Value.word, MIR.State.Value.fits,
    MIR.State.Scalar.ofWord, MIR.State.Scalar.word, MIR.State.ValueType.width,
    MIR.State.ValueType.same, MIR.State.enter, MIR.State.put, MIR.State.instruction,
    MIR.State.operation, MIR.State.value, MIR.State.assign, MIR.State.assignValue,
    MIR.State.effect, MIR.State.next, MIR.State.advance, MIR.State.branch,
    MIR.State.wordBits, MIR.State.widenBits, MIR.eval, MIR.compare,
    add, lt, edge, List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> first
    | rfl
    | cases test : {comparison} <;> simp [MIR.compare, test] at edge ⊢
""")
        current_fuel -= 1 + work
    _, opcode, endpoint_words = endpoint
    args = "[" + ",".join(endpoint_words) + "]"
    proof_steps = []
    remaining = fuel
    for i, (_, work) in enumerate(prefix):
        available = remaining - 1
        proof_steps.append(
            f"  have step{i} := observeNext mirCfg functions [90,82] {available} "
            f"_ _ rfl {work} (by decide) (advance{i} {ARGS} edge)\n"
        )
        remaining = available - work
    chain = "step0"
    for i in range(1, len(proof_steps)):
        chain = f"({chain}).trans step{i}"
    declarations.append(f"""
abbrev endpoint := stage{len(prefix)}

theorem checked {BINDERS} (edge : {condition}) :
    MIR.CallerCut.observe mirCfg functions [90,82] {fuel} (stage0 {ARGS}) =
      .ok ({opcode},{args},journal,mem,returndata) := by
{"".join(proof_steps)}  exact ({chain}).trans (by rw [MIR.CallerCut.observe.eq_def]; rfl)
""")
    declarations.append(f"end {path_name}\n")
    return "".join(declarations)


def matched_source(condition, fuel, stride, bound):
    return f"""
open EVM.State.Amsterdam (ExecutionPrefix)

theorem matched (journal : Journal) (environment : World.Environment)
    (mem returndata : List Byte) (reply : BitVec 1) (index previous created first selector : Word) :
    let replyWord : Word := reply.setWidth 256
    if {condition} = 0#256 then
      ExecutionPrefix cfg journal
        (repeatCallFallthrough.stage0 environment mem returndata replyWord index previous created first selector)
        journal (repeatCallFallthrough.endpoint environment mem returndata replyWord index previous created first selector)
        repeatCallFallthrough.steps repeatCallFallthrough.cost ∧
      MIR.CallerCut.observe mirCfg functions [90,82] {fuel}
        (Exit.stage0 journal mem returndata reply index first) =
        .ok (CreationMIR.physical journal
          (repeatCallFallthrough.endpoint environment mem returndata replyWord index previous created first selector) 2)
    else
      ExecutionPrefix cfg journal
        (repeatCallTaken.stage0 environment mem returndata replyWord index previous created first selector)
        journal (repeatCallTaken.endpoint environment mem returndata replyWord index previous created first selector)
        repeatCallTaken.steps repeatCallTaken.cost ∧
      MIR.CallerCut.observe mirCfg functions [90,82] {fuel}
        (Continue.stage0 journal mem returndata reply index first) =
        .ok (CreationMIR.physical journal
          (repeatCallTaken.endpoint environment mem returndata replyWord index previous created first selector) 0) := by
  dsimp only
  have compareGuard :
      Evm.lt (Evm.add {stride} index) {bound} ≠ 0#256 ↔
        (if (MIR.compare .lt (index + {stride}#256) {bound}#256).setWidth 256 = 0#256 then 0#1 else 1#1) = 1#1 := by
    cases test : (index + {stride}#256).ult {bound}#256 <;>
      simp [Evm.add, BitVec.add_comm ({stride}#256) index, Evm.lt, MIR.compare, test]
  split
  · rename_i edge
    refine ⟨repeatCallFallthrough.checked journal environment mem returndata (reply.setWidth 256)
      index previous created first selector edge,?_⟩
    exact Exit.checked journal mem returndata reply index first
      (fun guard => (compareGuard.mpr guard) edge)
  · rename_i edge
    refine ⟨repeatCallTaken.checked journal environment mem returndata (reply.setWidth 256)
      index previous created first selector edge,?_⟩
    exact Continue.checked journal mem returndata reply index first
      (compareGuard.mp edge)

#print axioms matched
"""


def sample_source(fn, cut, steps):
    block = fn["blocks"][cut.cursor.block]
    position = cut.cursor.instruction
    instructions = block["instructions"]
    if (
        position + 1 >= len(instructions)
        or instructions[position + 1]["operation"].get("name") != "staticcall"
    ):
        raise Unsupported("MIR loop GAS does not precede the repeated call")
    sample_index = position + len(block["phis"])
    owner = json.dumps(fn["return_buffer"])
    post = Cut(
        cut.cursor.next(),
        put(cut.locals, instructions[position]["result"], Value(256, "gasWord")),
    )
    return (
        machine_source("afterSample", fn["id"], post, " (gasWord : Word)")
        + f"""
theorem sampled {BINDERS} (environment : World.Environment)
    (previous created selector : Word) (meter : Meter) :
    let logical := Continue.endpoint {ARGS}
    let physical := repeatCallTaken.endpoint environment mem returndata
      (reply.setWidth 256) index previous created first selector
    let sampled := EVM.MessageBoundary.afterGas {{physical with gas := meter.execution}}
    let word := BitVec.ofNat 256 (meter.execution-2)
    let next := afterSample {ARGS} word
    (EVM.State.Amsterdam.instruction cfg journal physical meter =
      if meter.execution < 2 then
        .ok (.done ⟨.outOfGas,[],journal,0,0⟩ {{meter with execution := 0}},[])
      else .ok (.next journal sampled {{meter with execution := meter.execution-2}},[])) ∧
    (MIR.State.gasTraceStep 1 mirCfg functions logical
        [⟨{owner},{cut.cursor.block},{sample_index},meter.execution⟩] =
      if meter.execution < 2 then .ok (.finished (MIR.State.finish .outOfGas logical.frame),[])
      else .ok (.next 0 next,[])) ∧
    MIR.CallerCut.observe mirCfg functions [250] 1 next =
      .ok (CreationMIR.physical journal sampled 6) := by
  dsimp only
  refine ⟨EVM.State.Amsterdam.CallerTrace.gas_sample cfg journal _ meter rfl rfl
    (of_decide_eq_true rfl),?_,?_⟩
  · have gasAvailable : 90 ∈ mirCfg.available := inCatalog 90 (by decide) rfl
    by_cases short : meter.execution < 2 <;>
      simp (config := {{maxSteps := 20000}}) [MIR.State.gasTraceStep, MIR.State.gasSite,
        Continue.stage{steps}, afterSample, functions, MIR.State.function, MIR.State.transition,
        MIR.State.required, MIR.State.instruction, MIR.State.operation, MIR.State.layoutOperation,
        MIR.State.assign, MIR.State.assignValue, MIR.State.effect, MIR.State.Value.fits,
        MIR.State.ValueType.width, MIR.State.Scalar.ofWord, MIR.State.put, MIR.State.next,
        MIR.State.advance, gasAvailable, short, Bind.bind, Except.bind, Pure.pure, Except.pure] <;> rfl
  · rw [MIR.CallerCut.observe.eq_def]
    rfl

#print axioms sampled

private def selectedCall : Option (List MIR.State.Operand) := do
  let inst ← MIR.TransferFromEntry.instAt functions
    {{function := {fn["id"]}, block := {cut.cursor.block}, next := {position + 1}, entered := true}}
  match inst.operation with
  | .external (.raw 0xfa) => some inst.operands
  | _ => none

theorem prepared {BINDERS} (previous created selector : Word) (meter : Meter) :
    let before := repeatCallTaken.endpoint mirCfg.environment mem returndata
      (reply.setWidth 256) index previous created first selector
    let frame := EVM.MessageBoundary.afterGas {{before with gas := meter.execution}}
    let charged := {{meter with execution := meter.execution-2}}
    let request := BitVec.ofNat 256 charged.execution
    let logical := afterSample {ARGS} request
    let args := selectedCall.getD []
    EVM.State.Amsterdam.MessageAgreement cfg
      (EVM.State.Amsterdam.instruction cfg journal frame charged) (do
        let (opcode,operands,next,requested) ← MIR.State.messageArguments mirCfg logical.frame (.raw 0xfa) args
        let gas ← MIR.State.required requested "missing explicit MIR call request"
        EVM.State.Amsterdam.instruction cfg next.world
          {{environment := mirCfg.environment, code := [BitVec.ofNat 8 opcode],
            stack := gas :: operands, memory := next.memory, returnData := next.returnData,
            gas := charged.execution}} charged) := by
  intro before frame charged request logical args
  exact EVM.State.Amsterdam.MessageAgreement.of_boundary cfg _ _
    (MIR.AmsterdamCaller.call_boundary mirCfg cfg logical.frame logical.frame (.raw 0xfa) args
      ((frame.stack.take 6).drop 1) 0xfa ⟨journal,frame,charged⟩ request
      (Or.inr (Or.inr (Or.inr rfl))) rfl rfl rfl rfl
      (of_decide_eq_true rfl) (of_decide_eq_true rfl) rfl rfl rfl rfl rfl)

#print axioms prepared
"""
    )


def repeat_source(model, condition):
    entries = list(loop_entries(model))
    if len(entries) != 1:
        raise Unsupported("no unique STATICCALL loop with an induction and reply phi")
    fn, entry, stride, bound = entries[0]
    blocks = fn["blocks"]
    paths = explore(blocks, entry, {"gas", "mstore"})
    if len(paths) != 2 or any(len(conditions) != 1 for _, _, conditions in paths):
        raise Unsupported("expected two edges of the MIR call loop")
    fuel = 1 + max(sum(1 + work for _, work in prefix) for prefix, _, _ in paths)
    comparison = f"(index + {stride}#256).ult {bound}#256"
    sources = [HEADER]
    sample = None
    for prefix, cut, conditions in paths:
        inst = blocks[cut.cursor.block]["instructions"][cut.cursor.instruction][
            "operation"
        ]
        taken = conditions[0][1]
        name, opcode = ("gas", 0x5A) if taken else ("mstore", 0x52)
        if inst.get("name") != name:
            raise Unsupported(f"MIR loop edge did not reach {name}")
        args = [operand(arg, cut.locals).widened(256).term for arg in inst["args"]]
        sources.append(
            path_source(
                fn["id"],
                "Continue" if taken else "Exit",
                prefix,
                (cut, opcode, args),
                conditions,
                fuel,
                comparison,
            )
        )
        if taken:
            sample = sample_source(fn, cut, len(prefix))
    if sample is None:
        raise Unsupported("MIR loop did not reach its GAS sample")
    return (
        "".join(sources)
        + matched_source(condition, fuel, stride, bound)
        + sample
        + "end RepeatedMIR\n"
    )
