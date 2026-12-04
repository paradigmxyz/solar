"""Render checked metered instruction paths over the emitted caller image."""

from dataclasses import dataclass
from itertools import pairwise


@dataclass(frozen=True)
class Word:
    expression: str
    literal: int | None = None

    @staticmethod
    def constant(value):
        return Word(f"{value}#256", value)


@dataclass(frozen=True)
class Stage:
    pc: int
    stack: tuple[Word, ...]
    memory: str = "mem"
    return_data: str = "returndata"


@dataclass(frozen=True)
class Path:
    stages: tuple[Stage, ...]
    condition: Word | None
    taken: bool
    prices: tuple[int, ...] | None = None


def path_source(
    name, path, image, opcodes, variables, *, memory_input=True, memory_extent=None
):
    declarations = [f"namespace {name}"]
    parameters = " ".join(variables)
    edge = "" if path.condition is None else " edge"
    comparator = "≠" if path.taken else "="
    guard = (
        ""
        if path.condition is None
        else f" (edge : {path.condition.expression} {comparator} 0#256)"
    )
    args_memory = " mem returndata" if memory_input else ""
    bind_memory = " (mem returndata : List Byte)" if memory_input else ""
    arguments = f"env{args_memory} {parameters}"
    binders = f"(env : World.Environment){bind_memory} ({parameters} : Word)"
    extent = (
        "" if memory_extent is None else f" (extent : mem.length = {memory_extent})"
    )
    premises = edge + (" extent" if extent else "")
    for index, stage in enumerate(path.stages):
        stack = ", ".join(word.expression for word in stage.stack)
        declarations.append(f"""
def stage{index} {binders} : Frame :=
  ⟨env,image,{stage.pc},[{stack}],{stage.memory},{stage.return_data},0⟩
""")
    phases, cost = [], 0
    for index, (before, after) in enumerate(pairwise(path.stages)):
        opcode = image[before.pc]
        spec = opcodes[opcode]
        tariff = spec["forks"]["amsterdam"]["base_gas"]
        inputs, outputs = spec["stack"]
        charge = tariff if path.prices is None else path.prices[index]
        extra = ""
        simp_facts = ["schema", "imageSize", "cfgFork", "next", "pureOp", "EVM.step"]
        if 0x60 <= opcode <= 0x7F:
            width = opcode - 0x5F
            immediate = int.from_bytes(
                image[before.pc + 1 : before.pc + 1 + width], "big"
            )
            extra += f"  have imm : code.immediate {before.pc} {width} = {immediate} := rfl\n"
            simp_facts.append("imm")
        if opcode == 0x56 or opcode == 0x57 and after.pc == before.stack[0].literal:
            extra += f"  have jump : {after.pc} ∈ code.jumps 0 := by decide +kernel\n"
            simp_facts.append("jump")
        if opcode == 0x57 and path.condition is not None:
            simp_facts.append("edge")
        if opcode == 0x52:
            simp_facts.extend(
                [
                    "withMemory",
                    "memoryCharge",
                    "memoryCost",
                    "requiredWords",
                    "memoryWords",
                    "expand",
                    "memoryLimit",
                    "EVM.SpillLayout.put",
                    "EVM.SpillLayout.pad",
                    "writeBytes",
                    "length_word",
                    "Bind.bind",
                    "Except.bind",
                    "Pure.pure",
                    "Except.pure",
                ]
            )
            if extent:
                simp_facts.extend(["extent", "EVM.SpillLayout.length_put"])
        declarations.append(f"""
theorem debit{index} (journal : Journal) {binders}{guard}{extent} :
    ExecutionPrefix cfg journal (stage{index} {arguments}) journal
      (stage{index + 1} {arguments}) 1 {charge} := by
  have schema : available cfg {opcode} = ⟨true,{tariff},0,{inputs},{outputs}⟩ := rfl
{extra}  have step := code.meteredStep cfg journal journal (stage{index} {arguments})
    (stage{index + 1} {arguments}) {opcode} {charge} rfl rfl (by
      intro gas
      simp [instructionWithImage, stage{index}, stage{index + 1}, {", ".join(simp_facts)}] <;> rfl)
  exact .step (executionStep cfg journal journal _ _ {opcode} {charge} rfl (by decide +kernel) step)
    (.done _ _)
""")
        phases.append(f"(debit{index} journal {arguments}{premises})")
        cost += charge
    chain = phases[0] if phases else "(.done _ _)"
    for step in phases[1:]:
        chain = f"({chain}).append {step}"
    declarations.append(f"""
def cost : Nat := {cost}
def steps : Nat := {len(phases)}
def endpoint := stage{len(phases)}

theorem checked (journal : Journal) {binders}{guard}{extent} :
    ExecutionPrefix cfg journal (stage0 {arguments}) journal (endpoint {arguments}) steps cost :=
  {chain}

theorem budget (journal : Journal) {binders}{guard}{extent}
    (fuel : Nat) (meter : Meter) :
    if cost ≤ meter.execution then
      EVM.State.Amsterdam.run cfg (fuel+steps) journal (stage0 {arguments}) meter =
        (EVM.State.Amsterdam.run cfg fuel journal (endpoint {arguments})
          {{meter with execution := meter.execution-cost}}).map
          (fun outcome => {{outcome with result := {{outcome.result with work := outcome.result.work+steps}}}})
    else
      ∃ outcome, EVM.State.Amsterdam.execute cfg (fuel+steps) journal (stage0 {arguments}) meter = .ok outcome ∧
        outcome.result.stop = .outOfGas ∧ outcome.result.data = [] ∧
        outcome.result.world = journal ∧ outcome.result.work ≤ steps ∧
        outcome.meter = {{meter.rollback with execution := 0}} := by
  have trace := checked journal {arguments}{premises}
  split
  · rename_i enough
    exact trace.paid fuel meter enough
  · rename_i short
    exact trace.rollbackOutOfGas cfgFork fuel meter (Nat.lt_of_not_ge short)

end {name}

#print axioms {name}.budget
""")
    return "".join(declarations)
