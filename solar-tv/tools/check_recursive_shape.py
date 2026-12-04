"""Find direct recursive MIR sites and propose a guarded unsigned rank."""

from dataclasses import dataclass

from validator import entry_proof


def unique(values, reason):
    found = list(values)
    entry_proof.require(len(found) == 1, reason)
    return found[0]


@dataclass(frozen=True)
class MirCall:
    function: int
    block: int
    position: int
    result: int

    def resumed(self):
        return (
            f"{{function := {self.function}, block := {self.block}, "
            f"next := {self.position + 1}, entered := true}}"
        )


def calls(model):
    return [
        (
            instruction["operation"]["function"],
            MirCall(body["id"], block, position, instruction["result"]),
        )
        for body in model["functions"]
        for block, region in enumerate(body["blocks"])
        for position, instruction in enumerate(region["instructions"])
        if instruction["operation"]["kind"] == "call"
        and instruction["result"] is not None
    ]


def recursive_sites(model):
    sites = calls(model)
    helper, recursive = unique(
        ((callee, site) for callee, site in sites if callee == site.function),
        "expected one recursive MIR call",
    )
    outer = unique(
        (site for callee, site in sites if callee == helper and site != recursive),
        "expected one outer call to the recursive MIR helper",
    )
    return outer, recursive


@dataclass(frozen=True)
class UnitRank:
    argument: int
    guard: int
    guard_result: int
    decrement: int
    decrement_result: int
    recursive: int
    base: int


def infer_unit_rank(body, call):
    """Require the recursive call edge to guard the same word it decrements."""
    blocks = body["blocks"]
    guard = blocks[0]["terminator"]
    entry_proof.require(
        call.block != 0
        and guard["kind"] == "branch"
        and guard["then"] == call.block
        and guard["else"] != call.block,
        "recursive call is not on a direct guarded branch",
    )
    incoming = [
        index
        for index, block in enumerate(blocks)
        if call.block in successors(block["terminator"])
    ]
    entry_proof.require(incoming == [0], "recursive block has an unguarded predecessor")
    (condition,) = guard["args"]
    guard_index, condition_inst = unique(
        (
            (index, inst)
            for index, inst in enumerate(blocks[0]["instructions"])
            if condition["kind"] == "local" and inst["result"] == condition["index"]
        ),
        "cannot find the MIR recursive guard",
    )
    args = condition_inst["operation"]["args"]
    entry_proof.require(
        condition_inst["operation"]["kind"] == "ne" and len(args) == 2,
        "recursive guard does not test the rank word against zero",
    )
    argument, zero = args
    entry_proof.require(
        argument["kind"] == "arg"
        and zero["kind"] == "constant"
        and int(zero["value"]) == 0
        and argument["type"]["bits"] == 256,
        "recursive guard does not test a 256-bit argument against zero",
    )
    rank = argument["index"]
    instructions = blocks[call.block]["instructions"]
    operand = instructions[call.position]["operation"]["args"][rank]
    decrement, inst = unique(
        (
            (index, inst)
            for index, inst in enumerate(instructions[: call.position])
            if operand["kind"] == "local" and inst["result"] == operand["index"]
        ),
        "cannot find the next recursive rank word",
    )
    sub = inst["operation"]
    entry_proof.require(
        sub.get("name") == "sub"
        and len(sub["args"]) == 2
        and sub["args"][0] == argument
        and sub["args"][1]["kind"] == "constant"
        and int(sub["args"][1]["value"]) == 1,
        "recursive argument does not decrease by one under its nonzero guard",
    )
    return UnitRank(
        rank,
        guard_index,
        condition_inst["result"],
        decrement,
        inst["result"],
        call.block,
        guard["else"],
    )


def successors(terminator):
    match terminator["kind"]:
        case "branch":
            return [terminator["then"], terminator["else"]]
        case "switch":
            return [
                terminator["default"],
                *(target for _, target in terminator["cases"]),
            ]
        case "jump":
            return [terminator["target"]]
        case _:
            return []


def rank_source(call, rank, functions):
    """Bind the proposed guard, decrement and call to the imported MIR."""
    return f"""
namespace DiscoveredRank

private def reachesBlock (target : Nat) : MIR.State.Terminator → Bool
  | .jump destination => destination == target
  | .branch _ yes no => yes == target || no == target
  | .switch _ fallback cases => fallback == target || cases.any (fun choice => choice.2 == target)
  | _ => false

private def instructionAt (function block position : Nat) : Option MIR.State.Instruction := do
  let (_, body) ← {functions}.find? (·.1 == function)
  let region ← body.blocks[block]?
  region.instructions[position]?

private def parent : MIR.State.Operand := ⟨.argument {rank.argument}, .word 256⟩
private def literal (word : Word) : MIR.State.Operand := ⟨.constant ⟨256,word⟩, .word 256⟩
private def describe (instruction : MIR.State.Instruction) :=
  (instruction.result, instruction.ty, instruction.operation, instruction.operands)

theorem instructions :
    (instructionAt {call.function} 0 {rank.guard}).map describe =
      some (some {rank.guard_result}, .word 1, .notEqual, [parent, literal 0]) ∧
    (({functions}.find? (·.1 == {call.function})).bind (·.2.blocks[0]?)).map (·.terminator) =
      some (.branch ⟨.local {rank.guard_result}, .word 1⟩ {rank.recursive} {rank.base}) ∧
    (instructionAt {call.function} {call.block} {rank.decrement}).map describe =
      some (some {rank.decrement_result}, .word 256, .binary .sub 256, [parent, literal 1]) ∧
    (instructionAt {call.function} {call.block} {call.position}).map
      (fun call => (call.operation, call.operands[{rank.argument}]?)) =
      some (.call {call.function}, some ⟨.local {rank.decrement_result}, .word 256⟩) :=
  ⟨rfl,rfl,rfl,rfl⟩

theorem guardedPredecessor :
    {rank.recursive} ≠ 0 ∧
    (({functions}.find? (·.1 == {call.function})).map fun (_, body) =>
      body.blocks.zipIdx.filterMap fun (block, index) =>
        if reachesBlock {rank.recursive} block.terminator then some index else none) = some [0] := by
  decide +kernel

theorem decreases (value : Word) (guard : MIR.compare .ne value 0#256 = 1) :
    (MIR.eval .sub value 1).toNat < value.toNat := by
  have nonzero : value ≠ 0#256 := by
    intro zero
    subst value
    contradiction
  exact MIR.InternalCallComposition.unitRankDecreases value nonzero

#print axioms instructions
#print axioms guardedPredecessor
#print axioms decreases

end DiscoveredRank
"""
