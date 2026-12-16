"""Kernel proofs and independently checked witnesses for explicit-world entries."""

import json
import re
import tempfile
from pathlib import Path

from . import audit, native, report
from .check import PRELUDE, build_model, definition, run
from .common import Inconclusive, Program, Unsupported

UNFOLD = (
    "before, after, EVM.State.equivalent, EVM.State.observe, "
    "EVM.State.execute, EVM.State.reduceRun, EVM.State.instruction, EVM.State.instructionWithImage, EVM.State.available, "
    "EVM.State.next, EVM.State.stepFailed, EVM.State.stepExhausted, EVM.State.withMemory, EVM.State.account, "
    "EVM.State.putAccount, EVM.State.slotsRead, EVM.State.slotsWrite, EVM.State.warmSlot, "
    "EVM.State.warmAddress, EVM.State.memoryCharge, EVM.State.requiredWords, "
    "EVM.State.memoryCost, EVM.State.memoryWords, EVM.State.expand, EVM.State.readWord, "
    "EVM.State.readBytes, EVM.State.wordBytes, EVM.State.writeBytes, EVM.State.pureOp, "
    "EVM.State.pushValue, EVM.State.normalizedSlots, tvWorldConfig, "
    "EVM.step, Evm.add, Evm.sub, Evm.mul, Evm.eq, Evm.iszero, "
    "Storage.readPrice, Storage.writePrice, Storage.netMetered, Fork.atLeast, Fork.ordinal, "
    "Except.bind, Except.map, Except.pure, Bind.bind, Pure.pure, Functor.map, EVM.State.finalize"
)


# Typed SSA boxing introduces dependent width casts. Unfold their representation
# so address arithmetic reduces without unfolding symbolic byte memory.
MIR_UNFOLD = (
    "before, after, mirWorldConfig, MIR.State.withinReplayMemory, MIR.State.equivalent, MIR.State.observe, "
    "MIR.State.execute, ↓MIR.State.reduceConclude, ↓MIR.State.reduceRun, MIR.State.transition, MIR.State.next, MIR.State.stop, MIR.State.enter, MIR.State.function, MIR.State.start, "
    "MIR.State.typedWords, MIR.State.callSignature, MIR.State.publishReturns, MIR.State.returnLeaves, MIR.State.branch, MIR.State.choose, MIR.State.advance, "
    "MIR.State.instruction, MIR.State.operation, MIR.State.storageOperation, MIR.State.assign, "
    "MIR.State.read, MIR.State.readBits, MIR.State.readValue, MIR.State.Value.word, ↓MIR.State.reduceFits, MIR.State.Value.flatten, MIR.State.ValueType.same, MIR.State.sameTypes, MIR.State.ValueType.width, MIR.State.ValueType.fields, MIR.State.assignValue, MIR.State.insertField, MIR.State.extractField, MIR.State.Scalar.word, MIR.State.Scalar.ofWord, MIR.State.wordBits, MIR.State.widenBits, MIR.State.required, MIR.State.put, MIR.State.narrow, MIR.State.value, MIR.State.effect,  "
    "BitVec.cast, BitVec.toNat_cast, BitVec.cast_eq, BitVec.cast_cast, BitVec.ult_iff_toNat_lt, BitVec.ule_iff_toNat_le, MIR.State.finish, MIR.eval, MIR.compare, MIR.wordBinary, MIR.unary, MIR.shift, Word.binary, Word.unary, Word.shift, "
    "MIR.State.allocate, MIR.State.deferredAllocate, MIR.State.activationBase, MIR.State.placementBinding, MIR.State.layoutBinding, MIR.State.freePointer, MIR.State.memoryOperation, "
    "MIR.State.abiRequirePayload, MIR.State.requireLiteral, MIR.State.failureData, RevertData.fromBytes, MIR.State.abiEncode, MIR.State.abiWriteWords, MIR.State.abiDecode, MIR.State.abiCanonical, MIR.State.abiObligation, "
    "Execution.expand, Execution.requiredWords, Execution.memoryWords, Execution.memoryLimit, "
    "Execution.reduceClosedRead, Execution.readWord, "
    "Execution.readBytes, Execution.wordBytes, Execution.writeBytes, "
    "Execution.account, Execution.putAccount, Execution.warmSlot, Execution.warmAddress, "
    "Execution.slotsRead, Execution.slotsWrite, Execution.normalizedSlots, "
    "Execution.ordered, Execution.orderedInsert, Except.bind, Except.map, Except.pure, "
    "Bind.bind, Pure.pure, Functor.map, List.mapM.loop, List.mapM, List.foldl, List.getElem?_cons, List.find?_cons"
)
MIR_GAS_TRACE_UNFOLD = (
    "MIR.State.executeGasTrace, MIR.State.runGasTrace, MIR.State.gasTraceStep, "
    "MIR.State.gasSite, MIR.State.layoutOperation, Except.toOption"
)
AMSTERDAM_UNFOLD = (
    UNFOLD + ", EVM.State.Amsterdam.equivalent, EVM.State.Amsterdam.execute, "
    "EVM.State.Amsterdam.run, EVM.State.Amsterdam.instruction, EVM.State.Amsterdam.exitKind, "
    "EVM.State.Amsterdam.finalize, EVM.State.isExtendedStack, "
    "EVM.Transaction.Reservoir.FrameMeter.settle"
)

# A mismatch witness for direct MIR pairs. `tvDiffers` tests every observation
# field, so it is true exactly when the observations differ, and the lemma turns
# it into the negated relation. Fields that rarely carry hashes come first.
MIR_WITNESS = """def tvDiffers (o p : MIR.State.Observation) : Bool :=
  decide (o.status ≠ p.status) || decide (o.memory ≠ p.memory) || decide (o.data ≠ p.data) ||
  decide (o.returnData ≠ p.returnData) || decide (o.accounts ≠ p.accounts) ||
  decide (o.logs ≠ p.logs) || decide (o.warmAddresses ≠ p.warmAddresses) ||
  decide (o.warmSlots ≠ p.warmSlots) || decide (o.boundaryBudgets ≠ p.boundaryBudgets) ||
  decide (o.messageGas ≠ p.messageGas) || decide (o.values ≠ p.values)
theorem tvNotRelated (a b : MIR.State.Run)
    (h : (match a, b with
      | .ok x, .ok y => tvDiffers ({observe} x) ({observe} y)
      | _, _ => true) = true) : ¬ {relation} a b := by
  intro e
  cases a <;> cases b <;> simp_all [{relation}, tvDiffers]
"""


class NoWorldEvidence(Inconclusive):
    """The proof did not close and no concrete pattern established a mismatch."""


def check(
    a: Program,
    b: Program,
    timeout: int,
    *,
    replay_command: str,
    replay_executable: str,
    verbose: bool,
) -> audit.Result:
    if a.interface != b.interface or a.world is None or b.world is None:
        raise Unsupported("explicit-world interfaces differ")
    if a.world["configuration"] != b.world["configuration"]:
        raise Unsupported("explicit-world opcode configurations differ")
    if a.world.get("direct_mir"):
        for group in ("params", "returns"):
            left = a.world["boundary"][group]
            right = b.world["boundary"][group]
            for old, new in zip(left, right, strict=True):
                if (
                    old.get("kind") == new.get("kind") == "pointer"
                    and old["location"] != new["location"]
                ):
                    raise Unsupported("MIR boundary pointer address spaces differ")
    build = build_model(timeout)
    if build.returncode:
        raise Unsupported(build.stderr or build.stdout)
    policy = "effects" if a.gas is None else a.gas
    direct_mir = a.world.get("direct_mir", False)
    split_gas = "amsterdam_reservoir" in a.world
    declarations = (
        PRELUDE
        + "set_option maxRecDepth 16384\nset_option maxHeartbeats 2000000\n"
        + a.world["configuration"]
        + definition("before", a)
        + definition("after", b)
    )
    arguments = " ".join(a.inputs)
    widths = a.input_widths or (256,) * len(a.inputs)
    binders = " ".join(
        f"({name} : BitVec {width})"
        for name, width in zip(a.inputs, widths, strict=True)
    )

    # Free memory and the memory size are unobservable without MSIZE, so a pair in which
    # neither side reads it compares memory below the free memory pointer only. Frame slots
    # live at convention-defined addresses the allocator does not track (external scratch
    # starts at 0x80, where the free memory pointer begins), so a pair that touches a frame
    # slot keeps comparing all of memory.
    observes_free = any(
        re.search(r"\bmsize\b|\bframe_(?:load|store)\b", text)
        for program in (a, b)
        for text in (program.body, program.canonical_ir, program.replay_ir)
    )
    mir_relation = (
        "MIR.State.equivalent" if observes_free else "MIR.State.equivalentBelowFree"
    )

    def relation(left, right):
        if direct_mir:
            return (
                f"{mir_relation} (MIR.State.withinReplayMemory ({left})) "
                f"(MIR.State.withinReplayMemory ({right}))"
            )
        if split_gas:
            return f"EVM.State.Amsterdam.equivalent tvWorldConfig .{policy} ({left}) ({right})"
        return f"EVM.State.equivalent tvWorldConfig tvWorldConfig .{policy} ({left}) ({right})"

    def describe(term):
        if direct_mir:
            return f"MIR.State.describe (MIR.State.withinReplayMemory ({term}))"
        if split_gas:
            return f"EVM.State.Amsterdam.describe tvWorldConfig ({term})"
        return f"EVM.State.describe tvWorldConfig .{policy} ({term})"

    statement = f"theorem pair_correct {binders} : {relation('before ' + arguments, 'after ' + arguments)} := by\n"
    # Closed executions use kernel evaluation directly. Trying definitional
    # equality first duplicates hash evaluation and is much slower for creation.
    unfold = MIR_UNFOLD if direct_mir else AMSTERDAM_UNFOLD if split_gas else UNFOLD
    if "mir_gas_samples" in a.world:
        unfold += ", " + MIR_GAS_TRACE_UNFOLD
    if not a.inputs:
        proof = "  decide +kernel\n"
    elif direct_mir and len(a.inputs) <= 4 and all(width == 1 for width in widths):
        # A tiny Boolean domain has a complete kernel certificate without
        # normalizing a machine under unknown control flow. Exhaust every value;
        # this is not a set of testing assumptions or sampled executions.
        proof = "  have boolCases : \u2200 value : BitVec 1, value = 0 \u2228 value = 1 := by decide +kernel\n"
        for index, name in enumerate(a.inputs):
            proof += (
                f"  all_goals have cases{index} := boolCases {name}\n"
                f"  all_goals rcases cases{index} with h | h\n"
                f"  all_goals subst {name}\n"
            )
        proof += "  all_goals decide +kernel\n"
    elif direct_mir:
        # Preserve symbolic shifts instead of recursively reducing Nat multiplication.
        declarations += "attribute [local irreducible] Nat.mul\n"
        # Normalize each execution before comparing it. Keep byte memory abstract
        # for the range-proved read/write laws; expanding every symbolic byte
        # before reading a disjoint FMP word loses that useful structure.
        # A fixed slot can reduce even when other frame values are symbolic.
        abstract = unfold + ", MIR.State.fixedSlot"
        for name in (
            "before",
            "after",
            "MIR.State.equivalent",
            "MIR.State.equivalentBelowFree",
            "MIR.State.observe",
            "MIR.State.observeBelowFree",
            "MIR.State.belowFree",
            "Execution.readWord",
            "Execution.readBytes",
            "Execution.wordBytes",
            "Execution.writeBytes",
        ):
            abstract = abstract.replace(name + ", ", "")
        # Compare observation fields before simplifying their contents. Identical
        # account/access sets need no repeated normalization under symbolic bytes.
        # Splitting a guard can expose a continuation, so normalize again there.
        # Normalize completed word observations if the existing solvers cannot
        # close equality, including operand order after closed memory reads.
        finish = f"  repeat (split_mir_guard <;> simp_all [{abstract}, MIR.State.equivalent, MIR.State.equivalentBelowFree, MIR.State.observe, MIR.State.observeBelowFree, Nat.add_comm] <;> try omega)\n  all_goals first | rfl | omega | (solve | simp [MIR.State.equivalent, MIR.State.equivalentBelowFree, MIR.State.observe, MIR.State.observeBelowFree, MIR.State.belowFree, BitVec.add_comm, Nat.add_comm])\n"
        proof = (
            "  unfold before after\n"
            f"  conv => arg 1; simp [{abstract}]\n"
            f"  conv => arg 2; simp [{abstract}]\n" + finish
        )
    else:
        proof = (
            "  first\n    | rfl\n    | decide +kernel\n"
            f"    | (simp [{unfold}] <;> (repeat (first | split | intro _)); all_goals simp_all <;> omega)\n"
        )
    with tempfile.TemporaryDirectory(prefix="solar-tv-world-proof-") as tmp:
        file = Path(tmp) / "WorldPair.lean"

        def lean(text):
            file.write_text(declarations + text)
            return run(
                ["lake", "env", "lean", file],
                Path(__file__).resolve().parents[1],
                timeout,
            )

        # VM evaluation only proposes a witness; it never supplies proof evidence.
        # Probe zero first even for symbolic inputs, rather than spending the full
        # budget attempting a false universal theorem. A matching sample still
        # requires the quantified proof below. Mismatches need kernel and native replay.
        concrete_zero = " ".join(f"0#{width}" for width in widths)
        if direct_mir:
            probe_source = f"""#eval IO.println (
  match MIR.State.withinReplayMemory (before {concrete_zero}),
        MIR.State.withinReplayMemory (after {concrete_zero}) with
  | .error reason,_ | _,.error reason => "unsupported: " ++ reason
  | old,new => if decide ({mir_relation} old new) then "equivalent" else "different")
"""
        else:
            probe_source = (
                f"#eval IO.println (if decide ({relation('before ' + concrete_zero, 'after ' + concrete_zero)}) "
                'then "equivalent" else "different")\n'
            )
        probe = lean(probe_source)
        lines = probe.stdout.strip().splitlines()
        if not probe.returncode and lines and lines[-1].startswith("unsupported: "):
            raise Unsupported(lines[-1])
        if (
            probe.returncode
            or not lines
            or lines[-1] not in {"equivalent", "different"}
        ):
            raise Inconclusive(
                "invalid concrete-pair evaluation\n" + probe.stdout + probe.stderr
            )
        different = lines[-1] == "different"
        result = (
            None
            if different
            else lean(statement + proof + "#print axioms pair_correct\n")
        )
        log = (
            "VM proposes a mismatch; kernel witness required"
            if result is None
            else result.stdout + result.stderr
        )
        verified = result is not None and result.returncode == 0
        if verified:
            axioms = re.search(
                r"^'pair_correct' depends on axioms: \[(.*?)\]$", log, re.MULTILINE
            )
            if "'pair_correct' does not depend on any axioms" not in log and (
                not axioms
                or set(axioms[1].split(", "))
                - {"propext", "Quot.sound", "Classical.choice"}
            ):
                raise Unsupported("unexpected world proof axioms\n" + log)
        patterns = [[0] * len(a.inputs)]
        if not verified:
            patterns.extend(
                [
                    [value % 2**width for width in widths]
                    for value in (1, 2**255, 2**256 - 1)
                ]
            )
        for values in patterns:
            concrete = " ".join(
                f"{value}#{width}" for value, width in zip(values, widths, strict=True)
            )
            left, right = "before " + concrete, "after " + concrete
            witness = (
                ""
                if verified
                else f"example : ¬ ({relation(left, right)}) := by decide +kernel\n"
            )
            if direct_mir and not verified:
                # The derived equality compares `values` second, so a returned hash
                # forces kernel Keccak even when an earlier byte of memory already
                # differs. Decide the same negation through a complete field test
                # that leaves `values` for last and stops at the first difference.
                witness = (
                    MIR_WITNESS.format(
                        relation=mir_relation,
                        observe="MIR.State.observe"
                        if observes_free
                        else "MIR.State.observeBelowFree",
                    )
                    + f"example : ¬ ({relation(left, right)}) := "
                    + "tvNotRelated "
                    + f"(MIR.State.withinReplayMemory ({left})) "
                    + f"(MIR.State.withinReplayMemory ({right})) (by decide +kernel)\n"
                )
            observations = lean(
                witness
                + f"#eval IO.println ({describe(left)})\n"
                + f"#eval IO.println ({describe(right)})\n"
            )
            lines = observations.stdout.strip().splitlines()
            if any(line.startswith("unsupported:") for line in lines):
                raise Unsupported(
                    "\n".join(line for line in lines if line.startswith("unsupported:"))
                )
            if observations.returncode:
                continue
            try:
                outputs = [json.loads(line) for line in lines[-2:]]
            except ValueError:
                raise Inconclusive(
                    "invalid Lean world observations\n" + observations.stdout
                ) from None
            try:
                if split_gas:
                    from .amsterdam_storage import replay_frame

                    native_outputs = [
                        replay_frame(
                            program,
                            program.world["image"],
                            program.world["amsterdam_reservoir"],
                            values,
                            replay_executable,
                            timeout,
                        )
                        for program in (a, b)
                    ]
                elif "mir_gas_samples" in a.world:
                    native_outputs = [
                        json.loads(
                            native.replay(
                                program,
                                program,
                                values,
                                executable=replay_executable,
                                timeout=timeout,
                            )["observations"][0]
                        )
                        for program in (a, b)
                    ]
                else:
                    independent = native.replay(
                        a, b, values, executable=replay_executable, timeout=timeout
                    )
                    native_outputs = [
                        json.loads(line) for line in independent["observations"]
                    ]
            except ValueError:
                raise Inconclusive("invalid native world observations") from None
            if outputs != native_outputs:
                raise Inconclusive(
                    f"Lean and native world execution disagree\nLean: {outputs}\nNative: {native_outputs}"
                )
            if verified:
                return audit.Result(
                    "verified", "verified\n", program=a, pair=(a, b), native_samples=1
                )
            descriptions = [
                json.dumps(value, separators=(",", ":")) for value in outputs
            ]
            return audit.Result(
                "counterexample",
                report.counterexample(
                    a,
                    b,
                    values,
                    descriptions[0],
                    descriptions[1],
                    replay_command,
                    verbose=verbose,
                    native_checked=True,
                ),
                program=a,
                pair=(a, b),
                native_samples=1,
                witness={
                    "inputs": dict(zip(a.inputs, map(str, values), strict=True)),
                    "observations": outputs,
                    "native_observations": native_outputs,
                },
            )
        raise NoWorldEvidence(
            "Lean could not prove or replay the explicit-world pair\n"
            + log
            + "\nConcrete replay diagnostics\n"
            + observations.stdout
            + observations.stderr
        )
