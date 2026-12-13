"""Discover and prove the metered cuts around branches in the Amsterdam caller."""

from itertools import pairwise

from check_caller_after_store import after_store_source
from check_caller_creation_mir import mark_mir_source
from check_caller_creation_resume import creation_resume_source
from check_caller_creation_run import creation_run_source
from check_caller_first_loop import first_request_source
from check_caller_loop import repeat_source
from check_caller_loop_reply import settled_loop_source
from check_caller_loop_run import loop_run_source
from check_caller_mir import MIR_MODULE, creation_source
from check_caller_output import output_source
from check_caller_paths import Path, Stage, Word, path_source
from check_caller_resume import resume_source
from check_caller_resume_mir import resume_mir_source
from check_caller_root import root_source
from check_caller_root_mir import root_mir_source
from check_caller_terminal import MODULE as TERMINAL_MODULE
from check_caller_terminal import halt_source, logical_source, terminal_entry
from check_caller_whole_run import whole_run_source
from check_spill_join import checked_module
from validator import entry_proof
from validator.call_budget import decode_runtime
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.State.Transactions.MeteredPrefix"
WORD_OPS = {0x01: "add", 0x03: "sub", 0x10: "lt", 0x16: "and", 0x1C: "shr"}


def discover(image, decoded, pc, stack, stops):
    """Follow literal targets and propose both arms of a symbolic jump."""
    next_pc = dict(pairwise(decoded))

    def target(stack):
        destination = stack.pop(0).literal
        if destination not in decoded or image[destination] != 0x5B:
            raise Unsupported("caller cut has an unresolved jump destination")
        return destination

    def walk(pc, stack, stages, branch=None):
        while pc in decoded and len(stages) < 64:
            if any(stage.pc == pc for stage in stages):
                raise Unsupported(
                    "caller cut revisits an instruction before a boundary"
                )
            stage = Stage(pc, tuple(stack))
            stages = (*stages, stage)
            op = image[pc]
            if op in stops:
                if branch is None:
                    raise Unsupported("caller cut did not reach a conditional branch")
                return [Path(stages, *branch)]
            if pc not in next_pc:
                raise Unsupported("caller cut ends without a boundary")
            resume = next_pc[pc]
            if op == 0x5F or 0x60 <= op <= 0x7F:
                stack.insert(0, Word.constant(decoded[pc][1]))
            elif 0x80 <= op <= 0x8F:
                stack.insert(0, stack[op - 0x80])
            elif 0x90 <= op <= 0x9F:
                index = op - 0x8F
                stack[0], stack[index] = stack[index], stack[0]
            elif op in WORD_OPS:
                a, b, *stack = stack
                stack.insert(
                    0, Word(f"(Evm.{WORD_OPS[op]} {a.expression} {b.expression})")
                )
            elif op == 0x50:
                stack.pop(0)
            elif op == 0x56:
                resume = target(stack)
            elif op == 0x57:
                if branch is not None:
                    raise Unsupported("caller cut has more than one conditional branch")
                destination = target(stack)
                condition = stack.pop(0)
                return walk(resume, stack.copy(), stages, (condition, False)) + walk(
                    destination, stack, stages, (condition, True)
                )
            elif op != 0x5B:
                raise Unsupported(
                    f"unsupported instruction {op:#x} at caller cut PC {pc}"
                )
            pc = resume
        raise Unsupported("caller cut did not close within the path budget")

    try:
        return walk(pc, stack, ())
    except (IndexError, TypeError, ValueError) as err:
        raise Unsupported("caller cut does not match the proposed live stack") from err


def proof_source(image, catalog, source, cuts):
    opcodes = {op["opcode"]: op for op in catalog["evmir"]}
    decoded = decode_runtime(image, {op["name"]: op for op in opcodes.values()})
    declarations = [
        f"import {MODULE}\n" + source,
        "open EVM.State.Amsterdam (ExecutionPrefix executionStep executionOnly)\n",
        "set_option linter.unusedSimpArgs false\nset_option linter.unusedVariables false\n",
        entry_proof.image_definitions(image).split("\ndef image :=", 1)[0],
        f"\ntheorem imageSize : code.size = {len(image)} := rfl\n",
        "theorem cfgFork : cfg.fork = .amsterdam := rfl\n",
        "attribute [local irreducible] Evm.and Evm.sub Evm.lt Evm.add\n",
    ]
    records = {}
    conditions = {}
    for name, pc, variables, stops in cuts:
        left, right = discover(image, decoded, pc, list(map(Word, variables)), stops)
        if left.taken or not right.taken or left.condition != right.condition:
            raise Unsupported("caller cut does not cover both edges of one conditional")
        declarations.extend(
            path_source(name + arm, path, image, opcodes, variables)
            for arm, path in (("Fallthrough", left), ("Taken", right))
        )
        names = " ".join(variables)
        args = f"env mem returndata {names}"
        cond = left.condition.expression
        conditions[name] = cond
        declarations.append(f"""
theorem {name} (journal : Journal) (env : World.Environment)
    (mem returndata : List Byte) ({names} : Word) :
    if {cond} = 0#256 then
      ExecutionPrefix cfg journal ({name}Fallthrough.stage0 {args}) journal
        ({name}Fallthrough.endpoint {args}) {name}Fallthrough.steps {name}Fallthrough.cost
    else
      ExecutionPrefix cfg journal ({name}Taken.stage0 {args}) journal
        ({name}Taken.endpoint {args}) {name}Taken.steps {name}Taken.cost := by
  split
  · rename_i test
    exact {name}Fallthrough.checked journal {args} test
  · rename_i test
    exact {name}Taken.checked journal {args} test

#print axioms {name}
""")
        records[name] = {
            arm: {
                "pcs": [stage.pc for stage in path.stages],
                "execution_charge": sum(
                    opcodes[image[stage.pc]]["forks"]["amsterdam"]["base_gas"]
                    for stage in path.stages[:-1]
                ),
            }
            for arm, path in (("fallthrough", left), ("taken", right))
        }
    return "".join(declarations), records, conditions


def certify_terminal(directory, image, decoded, opcodes, model, first_store):
    start = terminal_entry(image, decoded, first_store)
    left, right = discover(image, decoded, start, [Word("selector")], {0xF3, 0xFD})
    sizes = {path.stages[-1].stack[1].literal for path in (left, right)}
    if (
        image[left.stages[-1].pc] != 0xF3
        or image[right.stages[-1].pc] != 0xFD
        or len(sizes) != 1
    ):
        raise Unsupported(
            "terminal branch does not select return and revert with the same size"
        )
    (size,) = sizes
    proof = f"""import CallerLoopReply
import {TERMINAL_MODULE}
open SolarTV EvmRules Execution EVM.State
open MIR.State (Machine)
open EVM.State.Amsterdam (ExecutionPrefix executionStep executionOnly executionReturn returnMemory settleRoot)
open EVM.Transaction.Reservoir (Meter)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
"""
    routes = {}
    for name, path in (("Returns", left), ("Reverts", right)):
        proof += path_source(name, path, image, opcodes, ("selector",))
        proof += halt_source(name, image, path)
        routes[name.lower()] = {
            "pcs": [stage.pc for stage in path.stages],
            "execution_charge": sum(
                opcodes[image[stage.pc]]["forks"]["amsterdam"]["base_gas"]
                for stage in path.stages[:-1]
            ),
        }
    proof += logical_source(model, size, left.condition.expression)
    axioms = checked_module(directory, "CallerTerminal", proof, 6, timeout=240)
    return {
        "paths": routes,
        "axioms": axioms,
        "size": size,
        "condition": left.condition.expression,
    }


def certify(directory, image, model, catalog, source):
    decoded = decode_runtime(image, {op["name"]: op for op in catalog["evmir"]})
    opcodes = {op["opcode"]: op for op in catalog["evmir"]}
    next_pc = dict(pairwise(decoded))
    calls = [pc for pc in decoded if image[pc] == 0xF1]
    repeated = [pc for pc in decoded if image[pc] == 0xFA]
    if len(calls) != 1 or len(repeated) != 1:
        raise Unsupported("expected one value-call site and one static-call site")
    store = next((pc for pc in decoded if pc > calls[0] and image[pc] == 0x52), None)
    if store not in next_pc or repeated[0] not in next_pc:
        raise Unsupported("could not locate the Amsterdam caller cut entries")
    cuts = (
        ("chooseCreation", next_pc[store], ("first", "selector"), (0xF0, 0xF5)),
        (
            "repeatCall",
            next_pc[repeated[0]],
            ("reply", "index", "previous", "created", "first", "selector"),
            (0x5A, 0x52),
        ),
    )
    proof, records, conditions = proof_source(image, catalog, source, cuts)
    axioms = checked_module(
        directory, "CallerCuts", proof, 3 * len(cuts), timeout=240, memory=6144
    )
    mir_proof = f"""import CallerCuts
import {MIR_MODULE}
open SolarTV EvmRules Execution EVM.State
open EVM.State.Amsterdam (ExecutionPrefix)
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
""" + creation_source(model, conditions["chooseCreation"])
    mir_axioms = checked_module(directory, "CallerCutsMIR", mir_proof, 1, timeout=240)
    loop_proof = "import CallerCutsMIR\n" + repeat_source(
        model, conditions["repeatCall"]
    )
    mir_axioms.extend(
        checked_module(directory, "CallerLoopMIR", loop_proof, 3, timeout=240)
    )
    entry_proof_source, entry_summary = root_source(image, decoded, opcodes)
    entry_summary["axioms"] = checked_module(
        directory, "AmsterdamRootEntry", entry_proof_source, 8, timeout=240
    )
    entry_mir_source, entry_mir = root_mir_source(model, entry_summary)
    entry_mir["axioms"] = checked_module(
        directory, "CallerRootMIR", entry_mir_source, 2, timeout=240, memory=4096
    )
    entry_summary["mir"] = entry_mir
    resumed_source, resumed = resume_source(
        image,
        decoded,
        opcodes,
        entry_summary,
        cuts[0][1],
        conditions["chooseCreation"],
    )
    resumed["axioms"] = checked_module(
        directory, "CallerResume", resumed_source, 2, timeout=240, memory=4096
    )
    resumed_mir_source, resumed_mir = resume_mir_source(
        model, entry_summary, conditions["chooseCreation"]
    )
    resumed_mir["axioms"] = checked_module(
        directory, "CallerResumeMIR", resumed_mir_source, 3, timeout=240, memory=4096
    )
    resumed["mir"] = resumed_mir
    entry_summary["resumed"] = resumed
    creation_resume_proof, creation_continuation = creation_resume_source(
        image, decoded, opcodes, records
    )
    creation_continuation["axioms"] = checked_module(
        directory,
        "CallerAfterCreation",
        creation_resume_proof,
        10,
        timeout=240,
        memory=4096,
    )
    mark_proof, mark_mir = mark_mir_source(model, creation_continuation)
    mark_mir["axioms"] = checked_module(
        directory, "CallerMarkMIR", mark_proof, 3, timeout=240, memory=4096
    )
    creation_continuation["mir"] = mark_mir
    first_loop_proof, first_loop_mir = first_request_source(
        model, creation_continuation
    )
    first_loop_mir["axioms"] = checked_module(
        directory, "FirstLoopMIR", first_loop_proof, 3, timeout=240, memory=4096
    )
    creation_continuation["first_iteration"]["mir"] = first_loop_mir
    reply_proof, loop_reply = settled_loop_source(
        model,
        records["repeatCall"],
        conditions["repeatCall"],
        creation_continuation["first_iteration"],
    )
    loop_reply["axioms"] = checked_module(
        directory, "CallerLoopReply", reply_proof, 7, timeout=240, memory=4096
    )
    exit_pc = records["repeatCall"]["fallthrough"]["pcs"][-1]
    terminal = certify_terminal(
        directory,
        image,
        decoded,
        opcodes,
        model,
        exit_pc,
    )
    tail_proof, output = output_source(
        image,
        decoded,
        opcodes,
        model,
        exit_pc,
        terminal,
        conditions["repeatCall"],
        loop_reply["mir_work"]["Exit"],
    )
    output["axioms"] = checked_module(
        directory, "CallerOutputTail", tail_proof, 9, timeout=240, memory=4096
    )
    loop_axioms = checked_module(
        directory,
        "CallerLoopRun",
        loop_run_source(
            loop_reply,
            output,
            conditions["repeatCall"],
            creation_continuation["first_iteration"],
        ),
        2,
        timeout=240,
        memory=4096,
    )
    store_axioms = checked_module(
        directory,
        "CallerAfterStore",
        after_store_source(creation_continuation["first_iteration"], output),
        1,
        timeout=240,
        memory=4096,
    )
    creation_run_axioms = checked_module(
        directory,
        "CallerCreationRun",
        creation_run_source(output),
        2,
        timeout=240,
        memory=4096,
    )
    whole_run_axioms = checked_module(
        directory,
        "CallerWholeRun",
        whole_run_source(entry_summary, conditions["chooseCreation"]),
        2,
        timeout=240,
        memory=4096,
    )
    return {
        "paths": records,
        "axioms": axioms,
        "mir_axioms": mir_axioms,
        "terminal": terminal,
        "entry": entry_summary,
        "creation_continuation": creation_continuation,
        "loop_reply": loop_reply,
        "output_tail": output,
        "loop_run_axioms": loop_axioms,
        "after_store_axioms": store_axioms,
        "creation_run_axioms": creation_run_axioms,
        "whole_run_axioms": whole_run_axioms,
    }
