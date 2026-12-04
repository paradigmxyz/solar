"""Bind the emitted creation split to the first lowered MIR switch."""

from validator.common import Unsupported

MIR_MODULE = "SolarTV.MIR.Transforms.CallerCut"
MIR_SIMP = """MIR.State.transition, MIR.State.function, MIR.State.required,
    functions, machine, live, MIR.State.read, MIR.State.readValue,
    MIR.State.Value.word, MIR.State.Value.fits, MIR.State.Scalar.word,
    Bind.bind, Except.bind, Pure.pure, Except.pure"""


def creation_switch(model):
    def choose(block, edges):
        switch = block["terminator"]
        return (
            switch["kind"] == "switch"
            and len(switch["cases"]) == 1
            and switch["cases"][0][0].get("value") == "0"
            and [switch["cases"][0][1], switch["default"]] == edges
        )

    candidates = []
    for function in model["functions"]:
        blocks = function["blocks"]
        destinations = [
            [
                i
                for i, block in enumerate(blocks)
                if block["instructions"]
                and not block["phis"]
                and block["instructions"][0]["operation"].get("name") == operation
            ]
            for operation in ("create", "create2")
        ]
        if any(len(matches) != 1 for matches in destinations):
            continue
        edges = [matches[0] for matches in destinations]
        for block_index, block in enumerate(blocks):
            if not block["instructions"] or not choose(block, edges):
                continue
            test = block["instructions"][-1]
            guard = block["terminator"]["args"][0]
            inputs = test["operation"].get("args", [])
            if (
                test["operation"].get("name") == "and"
                and len(inputs) == 2
                and inputs[0]["kind"] == "local"
                and inputs[1].get("value") == "1"
                and guard.get("index") == test["result"]
            ):
                candidates.append(
                    (
                        function["id"],
                        block_index,
                        len(block["instructions"]) - 1,
                        inputs[0]["index"],
                        test["result"],
                        *edges,
                    )
                )
    if len(candidates) != 1:
        raise Unsupported("no unique masked MIR switch for CREATE and CREATE2")
    return candidates[0]


def creation_source(model, condition):
    function, block, index, selector_id, guard, ordinary, salted = creation_switch(
        model
    )
    next_index = index + 1
    return f"""
namespace CreationMIR
open MIR.CallerCut
open MIR.State (Machine)

def machine (position : Nat) (locals : List (Nat × MIR.State.Value))
    (world : Journal) (mem returndata : List Byte) : Machine :=
  ⟨{{function := {function}, block := {block}, next := position, entered := true}},[],
    {{world,memory := mem,arguments := [],locals,returnData := returndata}}⟩

def live (name : Nat) (value : Word) : Nat × MIR.State.Value := (name,.scalar ⟨256,value⟩)

private theorem afterAnd (journal : Journal) (mem returndata : List Byte) (selector : Word) :
    MIR.State.transition 11 mirCfg functions
      (machine {index} [live {selector_id} selector] journal mem returndata) =
    .ok (.next 0 (machine {next_index} [live {guard} (Evm.and selector 1),live {selector_id} selector]
      journal mem returndata)) := by
  have supported : 22 ∈ mirCfg.available := by
    change 22 ∈ (List.range 256).filter (fun op => (available cfg op).available)
    exact List.mem_filter.mpr ⟨List.mem_range.mpr (by decide),rfl⟩
  simp (config := {{maxSteps := 20000}}) [{MIR_SIMP},
    MIR.State.instruction, supported, MIR.State.operation,
    MIR.State.value, MIR.State.assign, MIR.State.assignValue, MIR.State.effect,
    MIR.State.Scalar.ofWord, MIR.State.ValueType.width, MIR.State.wordBits, MIR.State.widenBits,
    MIR.State.next, MIR.State.put, MIR.State.advance, MIR.eval, Evm.and,
    List.mapM, List.mapM.loop]

private theorem branch (journal : Journal) (mem returndata : List Byte)
    (selector key : Word) (ordinary : Bool)
    (edge : if ordinary then key = 0#256 else key ≠ 0#256) :
    let before := machine {next_index} [live {guard} key,live {selector_id} selector] journal mem returndata
    MIR.State.transition 10 mirCfg functions before = .ok (.next 0
      ⟨{{function := {function}, block := if ordinary then {ordinary} else {salted},
        predecessor := some {block}}},[],before.frame⟩) := by
  cases ordinary
  · have nonzero : 0#256 ≠ key := Ne.symm edge
    simp (config := {{maxSteps := 20000}}) [{MIR_SIMP},
      MIR.State.choose, MIR.State.branch, MIR.State.next, nonzero]
  · change key = 0#256 at edge
    subst key
    simp (config := {{maxSteps := 20000}}) [{MIR_SIMP},
      MIR.State.choose, MIR.State.branch, MIR.State.next]

def physical (journal : Journal) (frame : Frame) (inputs : Nat) : MIR.CallerCut.Observation :=
  ((frame.code[frame.pc]?.getD 0).toNat,frame.stack.take inputs,journal,frame.memory,frame.returnData)

private theorem reached (journal : Journal) (mem returndata : List Byte)
    (selector key : Word) (ordinary : Bool) :
    let frame := (machine {next_index} [live {guard} key,live {selector_id} selector] journal mem returndata).frame
    let cursor : MIR.State.Cursor := ⟨{function},if ordinary then {ordinary} else {salted},0,false,some {block},none⟩
    let before : Machine := ⟨cursor,[],frame⟩
    MIR.CallerCut.observe mirCfg functions [240,245] 10 before =
      if ordinary then .ok (240,[1,0,10],journal,mem,returndata)
      else .ok (245,[1,0,10,selector],journal,mem,returndata) := by
  intro frame cursor before
  let after : Machine := ⟨{{cursor with entered := true}},[],frame⟩
  have entered : MIR.State.transition 9 mirCfg functions before = .ok (.next 0 after) := by
    cases ordinary <;> rfl
  rw [observeNext mirCfg functions _ 9 _ _ (by cases ordinary <;> rfl) _ (Nat.zero_le _) entered]
  cases ordinary <;> rw [MIR.CallerCut.observe.eq_def] <;> rfl

theorem matched (journal : Journal) (environment : World.Environment)
    (mem returndata : List Byte) (first selector : Word) :
    let mir := machine {index} [live {selector_id} selector] journal mem returndata
    if {condition} = 0#256 then
      ExecutionPrefix cfg journal (chooseCreationFallthrough.stage0 environment mem returndata first selector)
        journal (chooseCreationFallthrough.endpoint environment mem returndata first selector)
        chooseCreationFallthrough.steps chooseCreationFallthrough.cost ∧
      MIR.CallerCut.observe mirCfg functions [240,245] 12 mir =
        .ok (physical journal (chooseCreationFallthrough.endpoint environment mem returndata first selector) 3)
    else
      ExecutionPrefix cfg journal (chooseCreationTaken.stage0 environment mem returndata first selector)
        journal (chooseCreationTaken.endpoint environment mem returndata first selector)
        chooseCreationTaken.steps chooseCreationTaken.cost ∧
      MIR.CallerCut.observe mirCfg functions [240,245] 12 mir =
        .ok (physical journal (chooseCreationTaken.endpoint environment mem returndata first selector) 4) := by
  dsimp only
  have splitKey : Evm.sub 0 (Evm.and selector 1) = 0#256 ↔ Evm.and selector 1 = 0#256 := by
    simp [Evm.sub, BitVec.neg_eq_zero_iff]
  split
  · rename_i edge
    refine ⟨chooseCreationFallthrough.checked journal environment mem returndata first selector edge,?_⟩
    rw [observeNext mirCfg functions _ 11 _ _ rfl _ (Nat.zero_le _) (afterAnd journal mem returndata selector)]
    have key := splitKey.mp edge
    rw [key]
    exact (observeNext mirCfg functions [240,245] 10 _ _ rfl _ (Nat.zero_le _)
      (branch journal mem returndata selector 0 true rfl)).trans
        (reached journal mem returndata selector 0 true)
  · rename_i edge
    refine ⟨chooseCreationTaken.checked journal environment mem returndata first selector edge,?_⟩
    rw [observeNext mirCfg functions _ 11 _ _ rfl _ (Nat.zero_le _) (afterAnd journal mem returndata selector)]
    have key : Evm.and selector 1 ≠ 0#256 := fun h => edge (splitKey.mpr h)
    exact (observeNext mirCfg functions [240,245] 10 _ _ rfl _ (Nat.zero_le _)
      (branch journal mem returndata selector _ false key)).trans
        (reached journal mem returndata selector _ false)

#print axioms matched
end CreationMIR
"""
