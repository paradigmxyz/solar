"""Split the captured ABI path at each source transition and GAS sample."""

from dataclasses import dataclass, replace

from check_caller_loop import Value, operand, put
from validator.common import Unsupported
from validator.mir_state import operands as lean_operands
from validator.mir_state import value_type


@dataclass(frozen=True)
class Machine:
    function: int
    block: int = 0
    position: int = 0
    entered: bool = False
    predecessor: int | None = None
    owner: int | None = None
    locals: tuple[tuple[int, Value], ...] = ()
    memory: str = "[]"
    extent: int = 0

    def jump(self, target):
        return replace(
            self, block=target, position=0, entered=False, predecessor=self.block
        )

    def assign(self, slot, value):
        return replace(
            self,
            position=self.position + 1,
            locals=tuple(put(dict(self.locals), slot, value).items()),
        )


def propose(model, gas_pcs):
    functions = {fn["id"]: fn["blocks"] for fn in model["functions"]}
    machine = Machine(model["dispatch_entry"])
    stages = []
    samples = {}
    stores = {}
    while len(stages) < 64:
        block = functions[machine.function][machine.block]
        pos = machine.position
        stage = len(stages)
        stages.append(machine)
        if not machine.entered:
            if block["phis"]:
                raise Unsupported("phi before the first ABI call")
            machine = replace(machine, entered=True)
            continue
        if pos == len(block["instructions"]):
            term = block["terminator"]
            if term["kind"] == "jump":
                machine = machine.jump(term["target"])
            elif term["kind"] == "branch":
                cond = operand(term["args"][0], dict(machine.locals))
                if cond.term not in {"0#1", "1#1"}:
                    raise Unsupported(
                        "unresolved MIR branch after providing the entry call value"
                    )
                machine = machine.jump(
                    term["then"] if cond.term == "1#1" else term["else"]
                )
            elif term["kind"] == "tail_call" and not term["args"]:
                owner = machine.function if machine.owner is None else machine.owner
                machine = Machine(
                    term["function"],
                    owner=owner,
                    memory=machine.memory,
                    extent=machine.extent,
                )
            else:
                raise Unsupported("unsupported MIR dispatch transfer")
            continue
        inst = block["instructions"][pos]
        op = inst["operation"]
        operands = [operand(x, dict(machine.locals)) for x in op["args"]]
        name = op.get("name")
        if name == "call":
            if len(samples) != len(gas_pcs):
                raise Unsupported("captured MIR entry did not reach both GAS sites")
            return stages, samples, stores, inst
        if name == "callvalue":
            value = Value(256, "0#256")
        elif op["kind"] == "ne" and len(operands) == 2 and operands[0] == operands[1]:
            value = Value(1, "0#1")
        elif name == "calldataload":
            value = Value(256, f"(readWord env.input ({operands[0].term}).toNat)")
        elif name == "gas":
            index = len(samples)
            if index >= len(gas_pcs):
                raise Unsupported("extra GAS site before the first MIR call")
            word = ("first", "second")[index]
            samples[stage] = gas_pcs[index], word
            value = Value(256, f"(BitVec.ofNat 256 {word})")
        elif name == "mstore":
            address, value = operands
            constant, _, width = address.term.partition("#")
            if not constant.isdecimal() or width != "256":
                raise Unsupported("dynamic memory offset before the first MIR call")
            offset = int(constant)
            extent = max(machine.extent, ((offset + 63) // 32) * 32)
            if extent > 65536:
                raise Unsupported("MIR entry memory exceeds the proved range")
            stores[stage] = address.term, value.term, lean_operands(op["args"])
            memory = (
                f"(EVM.SpillLayout.put {machine.memory} {extent} {offset} {value.term})"
            )
            machine = replace(machine, position=pos + 1, memory=memory, extent=extent)
            continue
        else:
            raise Unsupported(f"unsupported operation on the MIR entry path: {name}")
        machine = machine.assign(inst["result"], value)
    raise Unsupported("MIR entry did not reach the first call")


ARGS = "journal env first second"
BINDERS = "(journal : Journal) (env : World.Environment) (first second : Nat)"


def root_mir_source(model, entry):
    pcs = (entry["first_gas"]["pc"], entry["second_gas"]["pc"])
    stages, samples, stores, called = propose(model, pcs)
    lines = [
        """import AmsterdamRootEntry
open SolarTV EvmRules Execution EVM.State
open MIR.PricedEntry (toMessage toMessage_step toMessage_sample toMessage_atCall)
open MIR.State (Machine)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000

namespace CallerRootMIR

def config (env : World.Environment) : MIR.State.Config :=
  {mirCfg with environment := {env with value := 0}}

def priced (env : World.Environment) (gas : Nat) : MIR.State.Config :=
  {config env with layout := {(config env).layout with gasBefore := some gas}}

private theorem length_word (value : Word) : (wordBytes value).length = 32 := by simp [wordBytes]
attribute [local irreducible] wordBytes readWord

theorem storeAt (cfg : MIR.State.Config) (frame : MIR.State.Frame)
    (address : Word) (size : Nat) (word : Word)
    (extent : 32 * requiredWords frame.memory address.toNat 32 = size)
    (bound : size ≤ 65536) :
    MIR.State.memoryOperation cfg frame .store [address,word] =
      .ok (.returned (none, {frame with memory := EVM.SpillLayout.put frame.memory size address.toNat word})) := by
  simp only [MIR.State.memoryOperation, length_word,
    EVM.SpillLayout.expand_at frame.memory size address.toNat 32 extent bound,
    Bind.bind, Except.bind]
  rfl

"""
    ]
    for idx, m in enumerate(stages):
        pred = f"some {m.predecessor}" if m.predecessor is not None else "none"
        owner = f"some {m.owner}" if m.owner is not None else "none"
        values = ",".join(
            f"({key},.scalar ⟨{value.bits},{value.term}⟩)" for key, value in m.locals
        )
        lines.append(f"""
def stage{idx} {BINDERS} : Machine :=
  ⟨⟨{m.function},{m.block},{m.position},{str(m.entered).lower()},{pred},{owner}⟩,[],
    {{world := journal,memory := {m.memory},arguments := [],locals := [{values}]}}⟩
""")
    for idx, after in enumerate(stages[1:]):
        fuel = len(stages) - 1 - idx
        cfg = (
            f"(priced env ({samples[idx][1]}+2))" if idx in samples else "(config env)"
        )
        if idx not in stores:
            lines.append(f"""
theorem advance{idx} {BINDERS} (remaining : Nat) :
    MIR.State.transition (remaining+{fuel}) {cfg} functions (stage{idx} {ARGS}) =
      .ok (.next 0 (stage{idx + 1} {ARGS})) := by rfl
""")
            continue
        offset, word, encoded = stores[idx]
        cur = f"(stage{idx} {ARGS})"
        lines.append(f"""
theorem advance{idx} {BINDERS} (remaining : Nat) :
    MIR.State.transition (remaining+{fuel}) {cfg} functions (stage{idx} {ARGS}) =
      .ok (.next 0 (stage{idx + 1} {ARGS})) := by
  let inst : MIR.State.Instruction := ⟨none,.word 0,some 82,.memory .store,{encoded}⟩
  have extent : 32 * requiredWords {cur}.frame.memory ({offset}).toNat 32 = {after.extent} := by
    simp [stage{idx}, requiredWords, memoryWords, EVM.SpillLayout.length_put]
  have stored := storeAt {cfg} {cur}.frame ({offset}) {after.extent} {word} extent (by decide)
  have still : MIR.State.instruction {cfg} {cur}.frame inst =
      .ok (.returned (none,(stage{idx + 1} {ARGS}).frame)) := by
    change (do
      let result ← MIR.State.memoryOperation {cfg} {cur}.frame .store [({offset}),{word}]
      match result with
      | .returned (word,next) => MIR.State.assign next none (.word 0) word
      | .reverted data => return .reverted data
      | .invalid => return .invalid) = _
    rw [stored]
    rfl
  change (do
    let result ← MIR.State.instruction {cfg} {cur}.frame inst
    match result with
    | .returned (_,frame) => MIR.State.next (MIR.State.advance {cur}.cursor) [] frame
    | .reverted data => MIR.State.stop (.reverted (MIR.State.failureData data)) {cur}.frame
    | .invalid => MIR.State.stop .invalid {cur}.frame) = _
  rw [still]
  rfl
""")
    count = len(stages)
    bindings = ",".join(f"({pc},{word}+2)" for pc, word in samples.values())
    trace = ",".join(
        f"⟨{stages[idx].function},{stages[idx].block},{stages[idx].position},{pc},{word}+2⟩"
        for idx, (pc, word) in samples.items()
    )
    destination = "none" if called["result"] is None else f"some {called['result']}"
    ty = value_type(called["type"])
    call_operands = lean_operands(called["operation"]["args"])
    lines.append(f"""
def callOperands : List MIR.State.Operand := {call_operands}

theorem reached {BINDERS} (remaining : Nat) :
    toMessage (config env) functions (remaining+{count}) (stage0 {ARGS}) [{bindings}] =
      .ok ⟨stage{count - 1} {ARGS},remaining,[{trace}]⟩ := by
""")
    for idx in range(count - 1):
        fuel = count - 1 - idx
        advance = f"(advance{idx} {ARGS} remaining)"
        if idx in samples:
            pc, word = samples[idx]
            lines.append(
                f"  rw [toMessage_sample (config env) functions (remaining+{fuel}) _ _ _ {pc} ({word}+2) "
                f"{stages[idx].position} _ _ rfl rfl {advance}]\n"
            )
        else:
            lines.append(
                f"  rw [toMessage_step (config env) functions (remaining+{fuel}) _ _ _ rfl rfl {advance}]\n"
            )
    lines.append(f"""  rw [toMessage_atCall (config env) functions remaining _
    ({destination}) (some 241) ({ty}) (.raw 241) callOperands rfl]
  rfl

#print axioms reached
""")
    lines.append(match_entry(count, bindings, trace, entry["call"]["debit_so_far"]))
    reached_sites = [
        {
            "function": stages[idx].function,
            "block": stages[idx].block,
            "instruction": stages[idx].position,
            "pc": pc,
        }
        for idx, (pc, _) in samples.items()
    ]
    return "".join(lines), {"mir_steps": count - 1, "mir_samples": reached_sites}


def match_entry(count, bindings, trace, cost):
    return f"""
private theorem entryEnvironment (env : World.Environment) (zero : env.value = 0#256) :
    (config env).environment = env := by
  cases env
  simp_all [config]

def agreement (journal : Journal) (env : World.Environment) (first second : Nat)
    (meter : Meter) : Prop :=
  let mir := stage{count - 1} journal env first second
  let call := callFrame env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second)
  EVM.State.Amsterdam.MessageAgreement cfg
    (EVM.State.Amsterdam.instruction cfg journal call meter) (do
      let (opcode,operands,frame,requested) ←
        MIR.State.messageArguments (config env) mir.frame (.raw 241) callOperands
      let gas ← MIR.State.required requested "missing explicit MIR call request"
      EVM.State.Amsterdam.instruction cfg frame.world
        {{environment := (config env).environment, code := [BitVec.ofNat 8 opcode],
          stack := gas :: operands, memory := frame.memory, returnData := frame.returnData,
          gas := meter.execution}} meter)

theorem prepared {BINDERS} (meter : Meter) (zero : env.value = 0#256) :
    agreement journal env first second meter := by
  let mir := (stage{count - 1} {ARGS}).frame
  let request := BitVec.ofNat 256 second
  let call := callFrame env (BitVec.ofNat 256 first) request
  exact EVM.State.Amsterdam.MessageAgreement.of_boundary cfg _ _
    (MIR.AmsterdamCaller.call_boundary (config env) cfg mir mir (.raw 241) callOperands
      ((call.stack.take 7).drop 1) 241 ⟨journal,call,meter⟩ request (Or.inl rfl)
      rfl rfl rfl rfl (of_decide_eq_true rfl) (of_decide_eq_true rfl)
      rfl (entryEnvironment env zero) rfl rfl rfl)

theorem fromEntry (journal : Journal) (env : World.Environment) (meter : Meter)
    (mirFuel evmFuel : Nat) (zero : env.value = 0#256) (enough : {cost} ≤ meter.execution) :
    let first := meter.execution-Entry.cost-2
    let second := first-BeforeRequest.cost-2
    let charged := {{meter with execution := second}}
    let call := callFrame env (BitVec.ofNat 256 first) (BitVec.ofNat 256 second)
    let initial : Machine := ⟨{{function := entry}},[],{{world := journal,memory := [],arguments := []}}⟩
    first+2 = meter.execution-Entry.cost ∧ second+2 = first-BeforeRequest.cost ∧
    toMessage (config env) functions (mirFuel+{count}) initial
      [{bindings}] = .ok ⟨stage{count - 1} journal env first second,mirFuel,[{trace}]⟩ ∧
    EVM.State.Amsterdam.run cfg (evmFuel+1+BeforeRequest.steps+1+Entry.steps) journal
      (Entry.stage0 env 0) meter =
      (EVM.State.Amsterdam.run cfg evmFuel journal call charged).map
        (fun outcome => {{outcome with result :=
          {{outcome.result with work := outcome.result.work+1+BeforeRequest.steps+1+Entry.steps}}}}) ∧
    agreement journal env first second charged := by
  dsimp only
  refine ⟨?_,?_,reached _ _ _ _ _,rootFunded evmFuel journal env meter zero enough,
    prepared _ _ _ _ _ zero⟩ <;> simp only [Entry.cost, BeforeRequest.cost] <;> omega

#print axioms fromEntry
end CallerRootMIR
"""
