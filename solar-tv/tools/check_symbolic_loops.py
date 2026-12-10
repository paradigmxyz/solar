"""Check a symbolic loop invariant against compiler-emitted runtime and MIR."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from textwrap import indent

from check_abi_bytecode import FORK, TIMEOUT, digest, replay_mir
from check_spill_join import checked_module
from check_spill_layout import captured_mir, compile_fixture
from check_symbolic_abi import (
    FIXTURES,
    HEADER,
    MODULE,
    Branch,
    Frame,
    costs,
    step_proof,
    terminal_proof,
    trace,
    word,
)
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model
from validator.common import Unsupported


def physical_sections(image, opcodes):
    # The invariant is checked at the emitted JUMPDEST. The prefix must
    # initialize its counter and scratch word, and the backedge must restore
    # exactly the same layout with the updated values.
    head = 8
    prefix = trace(image, opcodes, Frame(0), cuts={head})
    entry_proof.require(isinstance(prefix.end, Branch), "expected value guard")
    initial = prefix.end.zero
    reject = prefix.end.nonzero
    at_head = Frame(head, ("index",), "acc")
    loop = trace(image, opcodes, at_head, cuts={head})
    entry_proof.require(isinstance(loop.end, Branch), "expected loop guard")
    done = loop.end.zero
    body = loop.end.nonzero
    entry_proof.require(
        initial.end == Frame(head, ("0#256",), "0#256")
        and body.end
        == Frame(
            head,
            ("(Evm.add 1#256 index)",),
            "(Evm.add (readWord env.input 32) acc)",
        ),
        "loop entry or backedge does not establish the invariant",
    )
    return prefix, initial, reject, at_head, loop, done, body


def check_steps(first, steps, params="", branch=""):
    proof = ""
    for n, step in enumerate(steps, first):
        args = "env journal" + params
        if step.condition:
            args += " " + branch
        proof += f"  apply Checked.next (by decide) (step{n} {args})\n"
    return proof


def compile_proof(image, model, catalog, mir):
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    names = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, names) for body in model["functions"]
    )
    prefix, initial, reject, at_head, loop, done, body = physical_sections(
        image, opcodes
    )
    init_steps = [*prefix.steps, *initial.steps]
    reject_steps = [*prefix.steps, *reject.steps]
    done_steps = [*loop.steps, *done.steps]
    body_steps = [*loop.steps, *body.steps]
    source = (
        f"import {MODULE}\nopen SolarTV\n"
        + entry_proof.image_definitions(image)
        + HEADER
        + f"""
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem imageSize : code.size = {len(image)} := rfl
theorem fork : cfg.fork = .cancun := rfl
def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
def mirCfg (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}},
    available := {[op for op, row in opcodes.items() if row["forks"][FORK]["available"]]}, entry := true}}
def count (env : World.Environment) : Word := readWord env.input 0
def delta (env : World.Environment) : Word := readWord env.input 32
def nextIndex (index : Word) : Word := Evm.add 1#256 index
def nextAcc (env : World.Environment) (acc : Word) : Word := Evm.add (delta env) acc

def valueAfter (env : World.Environment) : Nat → Word → Word
  | 0, acc => acc
  | n+1, acc => valueAfter env n (nextAcc env acc)

def loopFees : Nat → List Debit
  | 0 => {costs(done_steps)}
  | n+1 => {costs(body_steps, terminal=False)} ++ loopFees n

theorem indexStep (index bound : Word) (active : index.toNat < bound.toNat) :
    (nextIndex index).toNat = index.toNat + 1 := by
  have within := bound.isLt
  rw [nextIndex, Evm.add, BitVec.toNat_add]
  change (1 + index.toNat) % (2^256) = index.toNat + 1
  rw [Nat.add_comm 1 index.toNat]
  exact Nat.mod_eq_of_lt (by change index.toNat + 1 < 2^256; omega)

theorem loopGuard (env : World.Environment) (index : Word) :
    Evm.lt index (count env) = 0#256 ↔ (count env).toNat ≤ index.toNat := by
  by_cases h : index.toNat < (count env).toNat <;>
    simp [Evm.lt, BitVec.ult_eq_decide, h] <;> omega
"""
    )
    source += source_mir.binding(mir, model)
    proof_steps = [
        (init_steps, ""),
        (reject_steps, ""),
        (done_steps, " (index acc : Word)"),
        (body_steps, " (index acc : Word)"),
    ]
    starts = []
    start = 0
    for steps, params in proof_steps:
        starts.append(start)
        for n, step in enumerate(steps, start):
            source += step_proof(n, step, params)
        start += len(steps)

    source += f"""
theorem donePath (env : World.Environment) (journal : Journal) (index acc : Word)
    (branch : Evm.lt index (count env) = 0#256) :
    Checked cfg journal ({at_head.lean()}) (loopFees 0) ⟨.success,wordBytes acc,journal⟩ := by
  unfold loopFees
{check_steps(starts[2], done_steps, " index acc", "branch")}{terminal_proof(done.end.frame, done.end)}

theorem bodyPath (env : World.Environment) (journal : Journal) (index acc : Word)
    (branch : Evm.lt index (count env) ≠ 0#256) (fees : List Debit) (exit : Exit)
    (rest : Checked cfg journal (physical env {at_head.pc} [nextIndex index]
      (wordBytes (nextAcc env acc))) fees exit) :
    Checked cfg journal ({at_head.lean()}) ({costs(body_steps, terminal=False)} ++ fees) exit := by
{check_steps(starts[3], body_steps, " index acc", "branch")}  exact rest

theorem loopPath (env : World.Environment) (journal : Journal) (n : Nat)
    (index acc : Word) (remaining : index.toNat + n = (count env).toNat) :
    Checked cfg journal ({at_head.lean()}) (loopFees n)
      ⟨.success,wordBytes (valueAfter env n acc),journal⟩ := by
  induction n generalizing index acc with
  | zero =>
    exact donePath env journal index acc ((loopGuard env index).mpr (by omega))
  | succ n ih =>
    have active : index.toNat < (count env).toNat := by omega
    have next : (nextIndex index).toNat + n = (count env).toNat := by
      rw [indexStep index (count env) active]
      omega
    have branch : Evm.lt index (count env) ≠ 0#256 := fun h => by
      have := (loopGuard env index).mp h
      omega
    exact bodyPath env journal index acc branch _ _ (ih _ _ next)

def fees (env : World.Environment) : List Debit :=
  if env.value = 0#256 then {costs(init_steps, terminal=False)} ++ loopFees (count env).toNat
  else {costs(reject_steps)}

def terminal (env : World.Environment) (journal : Journal) : Exit :=
  if env.value = 0#256 then ⟨.success,wordBytes (valueAfter env (count env).toNat 0),journal⟩
  else ⟨.reverted,[],journal⟩

theorem entryPath (env : World.Environment) (journal : Journal) :
    Checked cfg journal (physical env 0 [] []) (fees env) (terminal env journal) := by
  by_cases paid : env.value = 0#256
  · simp only [fees, terminal, paid, ite_true]
{indent(check_steps(starts[0], init_steps, branch="paid").rstrip(), "  ")}
    exact loopPath env journal (count env).toNat 0 0 (by simp)
  · simp only [fees, terminal, paid, ite_false]
{indent(check_steps(starts[1], reject_steps, branch="paid").rstrip(), "  ")}
{chr(10).join("  " + line for line in terminal_proof(reject.end.frame, reject.end).splitlines())}

theorem runtime (env : World.Environment) (journal : Journal) (fuel gas : Nat) :
    (EVM.State.execute (fuel+(fees env).length) cfg journal
      {{(physical env 0 [] []) with gas}}).map (fun result => {{result with work := 0}}) =
      .ok (settle journal (expected (fees env) (terminal env journal) journal gas)) :=
  (entryPath env journal).execute fuel gas
"""
    return source + mir_proof()


def mir_simplifier(extra):
    return f"""macro "simp_loop" : tactic =>
  `(tactic| simp [mirCfg, mirHead, mirFrame, scalar, count, nextIndex,
    ↓MIR.State.reduceShapedRun, ↓MIR.State.reduceFunction,
    ↓MIR.State.reduceFits, ↓MIR.State.reduceOpcode,
    MIR.State.transition, MIR.State.enter, MIR.State.ValueType.same, MIR.State.ValueType.width,
    List.mapM, List.mapM.loop, List.foldl, List.filter_cons, List.getElem?_cons, List.find?_cons,
    MIR.State.instruction, MIR.State.operation, MIR.State.memoryOperation,
    MIR.State.assign, MIR.State.assignValue, MIR.State.required,
    MIR.State.value, MIR.State.effect, MIR.State.read, MIR.State.readValue, MIR.State.advance,
    MIR.State.branch, MIR.State.put, MIR.State.Scalar.ofWord, MIR.State.Scalar.word,
    MIR.State.wordBits, MIR.State.widenBits, MIR.State.Value.word,
    MIR.State.next, MIR.State.stop, MIR.State.finish, MIR.compare, Evm.add, BitVec.add_comm,
    Except.bind, Bind.bind, Pure.pure, Except.pure, Nat.succ_sub_one, -Nat.succ_eq_add_one,
    expandWord, loadWord, wordBytes_length, readWordBytes, {extra},
    storeWord (wordBytes _) _ (wordBytes_length _), *])
"""


def mir_proof():
    return f"""
def mirFrame (journal : Journal) : MIR.State.Frame :=
  {{world := journal, memory := [], arguments := []}}

def scalar (word : Word) : MIR.State.Value := .scalar ⟨256,word⟩

def mirHead (env : World.Environment) (journal : Journal) (index acc : Word)
    (previous : Option Word) : MIR.State.Machine :=
  let stale := match previous with
    | none => []
    | some prior => [(7,scalar index),(17,scalar acc),(16,scalar prior),
      (12,.scalar ⟨1,1#1⟩),(10,scalar 1),(9,.scalar ⟨1,1#1⟩)]
  ⟨⟨1,1,0,true,some (if previous.isSome then 3 else 0),some 0⟩,[],
    {{ (mirFrame journal) with
      memory := wordBytes acc
      locals := (8,scalar index) :: (stale ++ [(3,scalar (delta env)),(1,scalar (count env))]) }}⟩

{mir_simplifier("delta, nextAcc")}

theorem mirBody (env : World.Environment) (journal : Journal) (index acc : Word)
    (previous : Option Word) (fuel : Nat) (active : index.toNat < (count env).toNat) :
    MIR.State.run {succs("fuel", 12)} (mirCfg env) functions (mirHead env journal index acc previous) =
      MIR.State.run fuel (mirCfg env) functions
        (mirHead env journal (nextIndex index) (nextAcc env acc) (some acc)) := by
  have less : index.ult (readWord env.input 0) = true := BitVec.ult_iff_toNat_lt.mpr active
  cases previous <;> simp_loop

def completed (journal : Journal) (acc : Word) : MIR.State.Result :=
  {{completion := .success (wordBytes acc), world := journal, memory := wordBytes acc}}

theorem mirDone (env : World.Environment) (journal : Journal) (index acc : Word)
    (previous : Option Word) (inactive : (count env).toNat ≤ index.toNat) :
    MIR.State.run 6 (mirCfg env) functions (mirHead env journal index acc previous) =
      .ok (completed journal acc) := by
  have less : index.ult (readWord env.input 0) = false := (ultFalse _ _).mpr inactive
  cases previous <;> simp [completed] <;> simp_loop

def mirWork : Nat → Nat
  | 0 => 6
  | n+1 => {succs("mirWork n", 12)}

theorem mirLoop (env : World.Environment) (journal : Journal) (n : Nat) (index acc : Word)
    (previous : Option Word) (remaining : index.toNat + n = (count env).toNat) :
    MIR.State.run (mirWork n) (mirCfg env) functions (mirHead env journal index acc previous) =
      .ok (completed journal (valueAfter env n acc)) := by
  induction n generalizing index acc previous with
  | zero => exact mirDone env journal index acc previous (by omega)
  | succ n ih =>
    have active : index.toNat < (count env).toNat := by omega
    have next : (nextIndex index).toNat + n = (count env).toNat := by
      rw [indexStep index (count env) active]
      omega
    rw [mirWork, mirBody env journal index acc previous _ active]
    exact ih _ _ _ next

theorem mirEntry (env : World.Environment) (journal : Journal) (fuel : Nat)
    (admitted : env.value = 0#256) :
    MIR.State.execute {succs("fuel", 15)} (mirCfg env) functions entry (mirFrame journal) =
      MIR.State.conclude (mirCfg env) (mirFrame journal)
        (MIR.State.run fuel (mirCfg env) functions (mirHead env journal 0 0 none)) := by
  have emptyMemory : expand [] 0 32 = .ok (wordBytes 0#256) := rfl
  simp only [MIR.State.execute, MIR.State.start, MIR.State.typedWords, entry,
    ↓MIR.State.reduceFunction, mirCfg, mirFrame, List.length_nil, Except.bind,
    Bind.bind, Pure.pure, Except.pure, List.all_nil, Bool.not_true, ite_false]
  simp_loop

def runMir (env : World.Environment) (journal : Journal) : MIR.State.Run :=
  MIR.State.execute
    (if env.value = 0#256 then {succs("mirWork (count env).toNat", 15)} else 6)
    (mirCfg env) functions entry (mirFrame journal)

theorem observation (env : World.Environment) (journal : Journal) :
    BackendEntry.observeMir (runMir env journal) = some (BackendEntry.funded journal (terminal env journal)) := by
  by_cases admitted : env.value = 0#256
  · simp only [runMir, terminal, admitted, ite_true]
    rw [mirEntry env journal _ admitted, mirLoop env journal _ 0 0 none (by simp)]
    simp [completed, BackendEntry.observeMir, BackendEntry.funded, settle, Exit.result,
      MIR.State.conclude, Bind.bind, Except.bind, Pure.pure, Except.pure, Except.toOption]
  · have emptyMemory : expand [] 0 0 = .ok [] := rfl
    simp only [runMir, terminal, admitted, ite_false]
    simp only [MIR.State.execute, MIR.State.start, MIR.State.typedWords, entry,
      ↓MIR.State.reduceFunction, mirCfg, mirFrame, List.length_nil, Except.bind,
      Bind.bind, Pure.pure, Except.pure, List.all_nil, Bool.not_true, ite_false]
    simp_loop
    rfl

theorem backend (env : World.Environment) (journal : Journal) (fuel gas : Nat) :
    (EVM.State.execute (fuel+(fees env).length) cfg journal
      {{(physical env 0 [] []) with gas}}).map (fun result => {{result with work := 0}}) =
      BackendEntry.metered journal (fees env) (runMir env journal) gas :=
  BackendEntry.compose (entryPath env journal) _ (observation env journal) fuel gas
#print axioms backend
"""


def succs(base, count):
    return f"(({base}){'.succ' * count})"


def replay_loop(directory, solar, executable, mir, image, catalog):
    cases = []
    proposal = """import SymbolicLoop
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State Lean
"""
    for label, calldata, n, change in (
        ("empty", b"", 0, 0),
        ("zero", word(0) + word(7), 0, 7),
        ("one", word(1) + word(7), 1, 7),
        ("three", word(3) + word(7), 3, 7),
        ("wrap", word(4) + word((1 << 256) - 1), 4, (1 << 256) - 1),
        ("truncated", word(2) + bytes([128]), 2, 128 << 248),
    ):
        path = directory / f"{label}.world.json"
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + calldata.hex(),
                    "accounts": [{"address": 65536, "storage": {"7": "42"}}],
                }
            )
        )
        fixture = world.read(path, str(solar), "exact")
        cases.append((label, path, fixture, list(word((n * change) % (1 << 256)))))
        env = world.environment_expression(fixture)
        proposal += f"#eval IO.println (toJson (BudgetedPath.required (fees ({env})))).compress\n"
    budgets = entry_proof.success(
        entry_proof.lean(directory, "ReplayBudgets", proposal, TIMEOUT),
        "symbolic loop budgets",
    ).splitlines()
    records = {}
    for (label, path, fixture, data), debit in zip(
        cases, map(int, budgets), strict=True
    ):
        logical = replay_mir(
            mir, world.read(path, str(solar), None, kind="mir"), executable
        )
        entry_proof.require(
            [logical["outcome"], logical["data"]] == ["success", data],
            f"{label} lowered MIR",
        )
        accounts = [account[:5] for account in logical["accounts"]]
        runs = {}
        for gas in (debit - 1, debit, debit + 7):
            raw = heap_entry.observe(
                image, {**fixture, "gas": gas}, FORK, executable, TIMEOUT
            )
            expected = (
                ["out-of-gas", [], 0] if gas < debit else ["success", data, gas - debit]
            )
            entry_proof.require(
                raw == [*expected, 0, accounts, logical["logs"]],
                f"{label} bytecode at gas {gas}",
            )
            runs[gas] = raw
        records[label] = {"required": debit, "mir": logical, "runtime": runs}

    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    *_, body = physical_sections(image, opcodes)
    update = next(step.before.pc for step in body.steps if step.opcode == 1)
    changed = image[:update] + bytes([3]) + image[update + 1 :]
    try:
        physical_sections(changed, opcodes)
    except Unsupported as err:
        rejection = str(err)
    else:
        raise RuntimeError("changing the memory update preserved the loop invariant")
    _, _, world_three, _ = next(case for case in cases if case[0] == "three")
    observed = heap_entry.observe(
        changed,
        {**world_three, "gas": records["three"]["required"]},
        FORK,
        executable,
        TIMEOUT,
    )
    entry_proof.require(
        observed[:3] == ["success", list(word(7)), 0],
        "changed loop update did not produce the independently expected bytes",
    )
    mutation = {
        "pc": update,
        "runtime_sha256": digest(changed),
        "rejection": rejection,
        "runtime": observed,
    }
    return records, mutation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--solar", required=True, type=Path)
    parser.add_argument("--replay", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    catalog = native.catalog(args.replay, TIMEOUT)
    fixture = FIXTURES / "MemoryLoop.sol"
    artifact, compiler = compile_fixture(args.solar, args.output, fixture)
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(args.output, "MemoryLoop")
    model = type_prune.export(mir, args.replay, TIMEOUT)
    axioms = checked_module(
        args.output, "SymbolicLoop", compile_proof(image, model, catalog, mir), 1
    )
    replays, mutation = replay_loop(
        args.output, args.solar, args.replay, mir, image, catalog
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
        "axioms": axioms,
        "replays": replays,
        "changed_update": mutation,
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
