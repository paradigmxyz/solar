"""Certify an emitted storage backedge with state-dependent gas and rollback."""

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
from check_symbolic_loops import check_steps, mir_simplifier, succs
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


def sections(image, opcodes):
    at_head = Frame(5, ("index",))
    initial = trace(image, opcodes, Frame(0), cuts={at_head.pc})
    entry_proof.require(isinstance(initial.end, Branch), "expected value guard")
    admitted, reject = initial.end.zero, initial.end.nonzero
    loop = trace(image, opcodes, at_head, cuts={at_head.pc}, slot=7)
    entry_proof.require(isinstance(loop.end, Branch), "expected loop guard")
    done, body = loop.end.zero, loop.end.nonzero
    entry_proof.require(
        admitted.end == Frame(at_head.pc, ("0#256",))
        and body.end == Frame(at_head.pc, ("(Evm.add 1#256 index)",)),
        "storage loop entry or backedge does not establish the counter invariant",
    )
    return (
        at_head,
        [
            [*initial.steps, *admitted.steps],
            [*initial.steps, *reject.steps],
            [*loop.steps, *done.steps],
            [*loop.steps, *body.steps],
        ],
        reject.end,
        done.end,
    )


def access_proof(number, step):
    op = step.opcode
    store = op == 0x55
    value = step.before.stack[1] if store else ""
    access = f"store env ({value})" if store else "load env"
    fee = f"writeFee env journal ({value})" if store else "readFee env journal"
    next_world = f"stored env journal ({value})" if store else "warmed env journal"
    before = step.before.lean()
    after = (
        step.after.lean()
        if store
        else step.after.lean().replace("seen", "(load env).read journal")
    )
    static = " (mutable : env.isStatic = false)" if store else ""
    schema = ", ".join(map(str, step.schema))
    charge = f"(({access}).price .cancun journal).gas"
    finish = (
        f"""  by_cases sentry : balance ≤ 2300
  · have short : balance < max 2301 {charge} := by omega
    simp only [store] at short
    simp only [sentry, short, ite_true]
  · by_cases priced : balance < {charge}
    · have short : balance < max 2301 {charge} := by omega
      simp only [store] at priced short
      simp only [sentry, priced, short, ite_true, ite_false]
    · have paid : ¬balance < max 2301 {charge} := by omega
      simp only [store] at priced paid
      simp only [sentry, priced, paid, ite_false] <;> rfl"""
        if store
        else f"""  by_cases short : balance < {charge} <;>
    simp only [load] at short <;> simp only [short, ite_true, ite_false] <;> rfl"""
    )
    return f"""
theorem step{number} (env : World.Environment) (journal : Journal) (index seen : Word){static}
    (balance : Nat) :
    instruction cfg journal {{({before}) with gas := balance}} =
      if balance < ({fee}).minimum then stepExhausted journal
      else .ok (.next ({next_world}) {{({after}) with gas := balance - ({fee}).cost}}) := by
  have opcode : code.get? {step.before.pc} = some {op} := rfl
  have schema : available cfg {op} = ⟨true,{schema}⟩ := by decide +kernel
  have image : {step.before.pc} < code.size := by decide +kernel
  refine (code.instruction_eq cfg journal {{({before}) with gas := balance}}).trans ?_
  change instructionWithImage cfg journal {{({before}) with gas := balance}} code.size
    ((code.get? {step.before.pc}).getD 0) (code.immediate {step.before.pc})
    (fun target => (code.jumps 0).contains target.toNat) = _
  simp only [opcode, Option.getD_some]
  have check := storageAccess_instruction cfg journal {{({before}) with gas := balance}}
    code.size ({op} : Byte) (code.immediate {step.before.pc}) (fun target => (code.jumps 0).contains target.toNat)
    ({access}) {step.schema[0]} {step.schema[1]} (by decide) image
    rfl schema rfl
  rw [check]
  simp only [physical, readFee, writeFee, warmed, stored, StorageAccess.stop,
    cancunSentry, fork, StorageAccess.output, load, store, Option.isSome_some, Option.isSome_none,
    Option.isNone_some, Option.isNone_none, Bool.false_and, Bool.true_and, Bool.not_false,
    Bool.and_true, Bool.and_false, Bool.false_eq_true, decide_eq_true_eq, ite_false, ite_true, schema,
    List.drop_succ_cons, List.drop_zero, Option.toList_some, Option.toList_none,
    List.singleton_append, List.nil_append, next{", mutable" if store else ""}]
{finish}
"""


def storage_steps(first, steps, branch):
    proof = ""
    current = "journal"
    read = "((load env).read journal)"
    for n, step in enumerate(steps, first):
        if step.opcode == 0x54:
            proof += f"  apply Checked.next (Nat.le_refl _) (step{n} env {current} index {read})\n"
            current = "(warmed env journal)"
        elif step.opcode == 0x55:
            proof += f"  apply Checked.next (Nat.le_max_right _ _) (step{n} env {current} index {read} mutable)\n"
            current = "(nextWorld env journal)"
        else:
            args = f"env {current} index {read}"
            if step.condition:
                args += f" {branch}"
            proof += f"  apply Checked.next (by decide) (step{n} {args})\n"
    return proof


def fees_for(steps, *, terminal):
    fees = []
    for step in steps:
        if step.opcode == 0x54:
            fees.append("readFee env journal")
        elif step.opcode == 0x55:
            fees.append("writeFee env (warmed env journal) (update env journal)")
        else:
            fees.append(f"⟨{step.cost},{step.cost}⟩")
    if terminal:
        fees.append("⟨0,0⟩")
    return "[" + ",".join(fees) + "]"


def compile_proof(image, catalog):
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    head, phases, reject, done = sections(image, opcodes)
    init_steps, reject_steps, done_steps, body_steps = phases
    source = (
        f"import {MODULE}\nimport SolarTV.EVMIR.State.StorageAccess\nopen SolarTV\n"
        + entry_proof.image_definitions(image)
        + HEADER
        + f"""
set_option linter.unusedVariables false
def cfg : Config := {{fork := .cancun, opcodes := {world.opcode_rows(catalog, FORK)}, root := 65536}}
theorem imageSize : code.size = {len(image)} := rfl
theorem fork : cfg.fork = .cancun := rfl
theorem cancunSentry : Fork.cancun.atLeast .istanbul = true := rfl
def count (env : World.Environment) : Word := readWord env.input 0
def nextIndex (index : Word) : Word := Evm.add 1#256 index
def load (env : World.Environment) : StorageAccess := ⟨env.address,7,false,none⟩
def store (env : World.Environment) (value : Word) : StorageAccess := ⟨env.address,7,false,some value⟩
def readFee (env : World.Environment) (journal : Journal) : Debit :=
  let charge := ((load env).price cfg.fork journal).gas
  ⟨charge,charge⟩
def writeFee (env : World.Environment) (journal : Journal) (value : Word) : Debit :=
  let charge := ((store env value).price cfg.fork journal).gas
  ⟨max 2301 charge,charge⟩
def warmed (env : World.Environment) (journal : Journal) : Journal :=
  (load env).after cfg.fork journal
def stored (env : World.Environment) (journal : Journal) (value : Word) : Journal :=
  (store env value).after cfg.fork journal
def update (env : World.Environment) (journal : Journal) : Word :=
  Evm.add (readWord env.input 32) ((load env).read journal)
def nextWorld (env : World.Environment) (journal : Journal) : Journal :=
  stored env (warmed env journal) (update env journal)

def loopFees (env : World.Environment) : Nat → Journal → List Debit
  | 0, journal => {fees_for(done_steps, terminal=True)}
  | n+1, journal => {fees_for(body_steps, terminal=False)} ++ loopFees env n (nextWorld env journal)

def loopExit (env : World.Environment) : Nat → Journal → Exit
  | 0, journal => ⟨.success,wordBytes ((load env).read journal),warmed env journal⟩
  | n+1, journal => loopExit env n (nextWorld env journal)

theorem loopExitSuccess (env : World.Environment) (n : Nat) (journal : Journal) :
    (loopExit env n journal).stop = .success := by
  induction n generalizing journal with
  | zero => rfl
  | succ n ih => exact ih (nextWorld env journal)

theorem indexStep (index bound : Word) (active : index.toNat < bound.toNat) :
    (nextIndex index).toNat = index.toNat + 1 := by
  have within := bound.isLt
  rw [nextIndex, Evm.add, BitVec.toNat_add]
  change (1 + index.toNat) % (2^256) = index.toNat + 1
  rw [Nat.add_comm 1 index.toNat]
  exact Nat.mod_eq_of_lt (by omega)

theorem loopGuard (env : World.Environment) (index : Word) :
    Evm.lt index (count env) = 0#256 ↔ (count env).toNat ≤ index.toNat := by
  by_cases h : index.toNat < (count env).toNat <;>
    simp [Evm.lt, BitVec.ult_eq_decide, h] <;> omega
"""
    )
    starts = []
    start = 0
    for i, steps in enumerate(phases):
        starts.append(start)
        for n, step in enumerate(steps, start):
            if step.opcode in (0x54, 0x55):
                source += access_proof(n, step)
            else:
                source += step_proof(n, step, " (index seen : Word)" if i >= 2 else "")
        start += len(steps)

    source += f"""
theorem returnPath (env : World.Environment) (journal : Journal) (index seen : Word) :
    Checked cfg journal ({done.frame.lean()}) [⟨0,0⟩] ⟨.success,wordBytes seen,journal⟩ := by
{terminal_proof(done.frame, done)}

theorem donePath (env : World.Environment) (journal : Journal) (index : Word)
    (branch : Evm.lt index (count env) = 0#256) :
    Checked cfg journal ({head.lean()}) (loopFees env 0 journal) (loopExit env 0 journal) := by
  unfold loopFees loopExit
{storage_steps(starts[2], done_steps, "branch")}  exact returnPath env (warmed env journal) index ((load env).read journal)

theorem bodyPath (env : World.Environment) (journal : Journal) (index : Word)
    (mutable : env.isStatic = false) (branch : Evm.lt index (count env) ≠ 0#256)
    (fees : List Debit) (exit : Exit)
    (rest : Checked cfg (nextWorld env journal) (physical env {head.pc} [nextIndex index] []) fees exit) :
    Checked cfg journal ({head.lean()}) ({fees_for(body_steps, terminal=False)} ++ fees) exit := by
{storage_steps(starts[3], body_steps, "branch")}  exact rest

theorem loopPath (env : World.Environment) (mutable : env.isStatic = false)
    (n : Nat) (journal : Journal) (index : Word)
    (remaining : index.toNat + n = (count env).toNat) :
    Checked cfg journal ({head.lean()}) (loopFees env n journal) (loopExit env n journal) := by
  induction n generalizing index journal with
  | zero =>
    exact donePath env journal index ((loopGuard env index).mpr (by omega))
  | succ n ih =>
    have active : index.toNat < (count env).toNat := by omega
    have next : (nextIndex index).toNat + n = (count env).toNat := by
      rw [indexStep index (count env) active]
      omega
    have branch : Evm.lt index (count env) ≠ 0#256 := fun h => by
      have := (loopGuard env index).mp h
      omega
    exact bodyPath env journal index mutable branch _ _ (ih _ _ next)

def fees (env : World.Environment) (journal : Journal) : List Debit :=
  if env.value = 0#256 then {costs(init_steps, terminal=False)} ++ loopFees env (count env).toNat journal
  else {costs(reject_steps)}

def terminal (env : World.Environment) (journal : Journal) : Exit :=
  if env.value = 0#256 then loopExit env (count env).toNat journal
  else ⟨.reverted,[],journal⟩

theorem entryPath (env : World.Environment) (journal : Journal) (mutable : env.isStatic = false) :
    Checked cfg journal (physical env 0 [] []) (fees env journal) (terminal env journal) := by
  by_cases paid : env.value = 0#256
  · simp only [fees, terminal, paid, ite_true]
{indent(check_steps(starts[0], init_steps, branch="paid").rstrip(), "  ")}
    exact loopPath env mutable (count env).toNat journal 0 (by simp)
  · simp only [fees, terminal, paid, ite_false]
{indent(check_steps(starts[1], reject_steps, branch="paid").rstrip(), "  ")}
{indent(terminal_proof(reject.frame, reject), "  ")}

theorem runtime (env : World.Environment) (journal : Journal) (mutable : env.isStatic = false)
    (fuel gas : Nat) :
    (EVM.State.execute (fuel+(fees env journal).length) cfg journal
      {{(physical env 0 [] []) with gas}}).map (fun result => {{result with work := 0}}) =
      .ok (settle journal (expected (fees env journal) (terminal env journal) journal gas)) :=
  (entryPath env journal mutable).execute fuel gas
#print axioms runtime
"""
    return source


def compose_mir(model, catalog, mir):
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    names = {row["name"]: row for row in catalog["evmir"]}
    functions = ",\n".join(
        mir_state.function_body(body, names) for body in model["functions"]
    )
    return f"""import SymbolicStorageLoop

open SolarTV EvmRules Execution EVM.State EVM.State.SymbolicEntry EVM.State.BudgetedPath
set_option autoImplicit false
set_option Elab.async false
set_option maxRecDepth 4096
set_option maxHeartbeats 6000000
set_option linter.unusedSimpArgs false

def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
{source_mir.binding(mir, model)}
def mirCfg (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}},
    available := {[op for op, row in opcodes.items() if row["forks"][FORK]["available"]]}, entry := true}}
def mirFrame (journal : Journal) : MIR.State.Frame :=
  {{world := journal, memory := [], arguments := []}}
def shadow (journal : Journal) (refund : Int) : Journal := {{journal with refund}}

theorem accountShadow (journal : Journal) (refund : Int) (owner : Address) :
    account (shadow journal refund) owner = account journal owner := rfl
theorem warmedShadow (env : World.Environment) (journal : Journal) (refund : Int) :
    warmSlot (shadow journal refund) env.address 7#256 = shadow (warmed env journal) refund := rfl
theorem storedShadow (env : World.Environment) (journal : Journal) (value : Word) (refund : Int) :
    putAccount (shadow (warmed env journal) refund)
      {{(account journal env.address) with
        storage := slotsWrite (account journal env.address).storage 7#256 value}} =
      shadow (stored env journal value) refund := rfl
theorem shadowItself (journal : Journal) : shadow journal journal.refund = journal := by
  cases journal
  rfl

def scalar (word : Word) : MIR.State.Value := .scalar ⟨256,word⟩
def mirHead (env : World.Environment) (journal : Journal) (index : Word)
    (previous : Option Word) : MIR.State.Machine :=
  let stale := match previous with
    | none => []
    | some read => [(5,scalar index),(18,scalar (Evm.add (readWord env.input 32) read)),(17,scalar read),
      (10,.scalar ⟨1,1#1⟩),(8,scalar 1),(7,.scalar ⟨1,1#1⟩)]
  ⟨⟨1,1,0,true,some (if previous.isSome then 3 else 0),some 0⟩,[],
    {{ (mirFrame journal) with
      locals := (6,scalar index) :: (stale ++ [(3,scalar (readWord env.input 32)),(1,scalar (count env))]) }}⟩

{mir_simplifier("MIR.State.storageOperation, accountShadow, warmedShadow, storedShadow, nextWorld, update, StorageAccess.read, load")}

theorem mirBody (env : World.Environment) (journal : Journal) (refund : Int) (index : Word)
    (previous : Option Word) (fuel : Nat) (mutable : env.isStatic = false)
    (active : index.toNat < (count env).toNat) :
    MIR.State.run {succs("fuel", 12)} (mirCfg env) functions
      (mirHead env (shadow journal refund) index previous) =
    MIR.State.run fuel (mirCfg env) functions (mirHead env (shadow (nextWorld env journal) refund)
      (nextIndex index) (some ((load env).read journal))) := by
  have less : index.ult (readWord env.input 0) = true := BitVec.ult_iff_toNat_lt.mpr active
  cases previous <;> simp_loop <;> rfl

def completed (exit : Exit) (refund : Int) : MIR.State.Result :=
  {{completion := .success exit.data, world := shadow exit.world refund, memory := exit.data}}

theorem mirDone (env : World.Environment) (journal : Journal) (refund : Int) (index : Word)
    (previous : Option Word) (inactive : (count env).toNat ≤ index.toNat) :
    MIR.State.run 8 (mirCfg env) functions (mirHead env (shadow journal refund) index previous) =
      .ok (completed (loopExit env 0 journal) refund) := by
  have less : index.ult (readWord env.input 0) = false := (ultFalse _ _).mpr inactive
  have emptyMemory : expand [] 0 32 = .ok (wordBytes 0#256) := rfl
  cases previous <;> simp only [completed, loopExit] <;> simp_loop <;> rfl

def mirWork : Nat → Nat
  | 0 => 8
  | n+1 => {succs("mirWork n", 12)}

theorem mirLoop (env : World.Environment) (mutable : env.isStatic = false) (n : Nat)
    (journal : Journal) (refund : Int) (index : Word) (previous : Option Word)
    (remaining : index.toNat + n = (count env).toNat) :
    MIR.State.run (mirWork n) (mirCfg env) functions (mirHead env (shadow journal refund) index previous) =
      .ok (completed (loopExit env n journal) refund) := by
  induction n generalizing index journal previous with
  | zero => exact mirDone env journal refund index previous (by omega)
  | succ n ih =>
    have active : index.toNat < (count env).toNat := by omega
    have next : (nextIndex index).toNat + n = (count env).toNat := by
      rw [indexStep index (count env) active]
      omega
    rw [mirWork, mirBody env journal refund index previous _ mutable active]
    exact ih _ _ _ next

theorem mirEntry (env : World.Environment) (journal : Journal) (fuel : Nat)
    (admitted : env.value = 0#256) :
    MIR.State.execute {succs("fuel", 14)} (mirCfg env) functions entry (mirFrame journal) =
      MIR.State.conclude (mirCfg env) (mirFrame journal)
        (MIR.State.run fuel (mirCfg env) functions (mirHead env journal 0 none)) := by
  simp only [MIR.State.execute, MIR.State.start, MIR.State.typedWords, entry,
    ↓MIR.State.reduceFunction, mirCfg, mirFrame, List.length_nil, Except.bind,
    Bind.bind, Pure.pure, Except.pure, List.all_nil, Bool.not_true, ite_false]
  simp_loop

def runMir (env : World.Environment) (journal : Journal) : MIR.State.Run :=
  MIR.State.execute (if env.value = 0#256 then {succs("mirWork (count env).toNat", 14)} else 6)
    (mirCfg env) functions entry (mirFrame journal)

def withRefund (run : MIR.State.Run) (refund : Int) : MIR.State.Run :=
  run.map (fun result => {{result with world := shadow result.world refund}})

theorem observation (env : World.Environment) (journal : Journal) (mutable : env.isStatic = false) :
    BackendEntry.observeMir (withRefund (runMir env journal) (terminal env journal).world.refund) =
      some (BackendEntry.funded journal (terminal env journal)) := by
  by_cases admitted : env.value = 0#256
  · simp only [runMir, terminal, admitted, ite_true]
    have tail := mirLoop env mutable (count env).toNat journal journal.refund 0 none (by simp)
    rw [shadowItself] at tail
    rw [mirEntry env journal _ admitted, tail]
    simp [completed, withRefund, shadow, BackendEntry.observeMir, BackendEntry.funded,
      settle, Exit.result, MIR.State.conclude, finalize, Except.bind, Bind.bind,
      Except.toOption, Except.map, Functor.map, Pure.pure, Except.pure, loopExitSuccess]
  · have emptyMemory : expand [] 0 0 = .ok [] := rfl
    simp only [runMir, terminal, admitted, ite_false]
    simp only [MIR.State.execute, MIR.State.start, MIR.State.typedWords, entry,
      ↓MIR.State.reduceFunction, mirCfg, mirFrame, List.length_nil, Except.bind,
      Bind.bind, Pure.pure, Except.pure, List.all_nil, Bool.not_true, ite_false]
    simp_loop
    rfl

theorem backend (env : World.Environment) (journal : Journal) (mutable : env.isStatic = false)
    (fuel gas : Nat) :
    (EVM.State.execute (fuel+(fees env journal).length) cfg journal
      {{(physical env 0 [] []) with gas}}).map (fun result => {{result with work := 0}}) =
      BackendEntry.metered journal (fees env journal)
        (withRefund (runMir env journal) (terminal env journal).world.refund) gas :=
  BackendEntry.compose (entryPath env journal mutable) _ (observation env journal mutable) fuel gas
#print axioms backend
"""


def replay_storage(directory, solar, replay, mir, image, catalog):
    cases = []
    proposal = """import SymbolicStorageLoop
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State Lean
"""
    for label, count, delta, initial, warm in (
        ("cold-read", 0, 99, 42, False),
        ("new-slot", 1, 17, 0, False),
        ("clear", 1, -42, 42, False),
        ("dirty", 3, -42, 42, False),
        ("warm-noop", 1, 0, 42, True),
    ):
        path = directory / f"{label}.world.json"
        storage = {"9": "89"}
        if initial:
            storage["7"] = str(initial)
        path.write_text(
            json.dumps(
                {
                    "version": 1,
                    "calldata": "0x" + (word(count) + word(delta % (1 << 256))).hex(),
                    "accounts": [{"address": 65536, "storage": storage}],
                    "warm_slots": [[65536, 7]] if warm else [],
                }
            )
        )
        fixture = world.read(path, str(solar), "exact")
        env = world.environment_expression(fixture)
        slots = [(int(k), int(v)) for k, v in sorted(storage.items())]
        accounts = f"[{{address := 65536, nonce := 1, storage := {slots}}}]"
        warmth = "[(65536,7)]" if warm else "[]"
        proposal += f"""#eval do
  let env : World.Environment := {env}
  let accounts : List Account := {accounts}
  let journal : Journal := ⟨accounts,accounts,[],{warmth},[],0⟩
  let debits := fees env journal
  let summary : List Int := [BudgetedPath.required debits, BudgetedPath.charged debits,
    (terminal env journal).world.refund]
  IO.println (toJson summary).compress
"""
        cases.append(
            (label, path, fixture, initial, (initial + count * delta) % (1 << 256))
        )
    observed_costs = entry_proof.success(
        entry_proof.lean(directory, "ReplayStorageBudgets", proposal, TIMEOUT),
        "symbolic storage budgets",
    ).splitlines()
    records = {}
    for (label, path, fixture, initial, final), cost in zip(
        cases, observed_costs, strict=True
    ):
        required, charged, refund = json.loads(cost)
        logical = replay_mir(
            mir, world.read(path, str(solar), None, kind="mir"), replay
        )
        data = list(word(final))
        entry_proof.require(
            [logical["outcome"], logical["data"]] == ["success", data],
            f"{label} lowered MIR",
        )
        updated = [account[:5] for account in logical["accounts"]]
        restored = [
            [
                "65536",
                "1",
                "0",
                [],
                ([["7", str(initial)]] if initial else []) + [["9", "89"]],
            ]
        ]
        runs = {}
        for gas in (required - 1, required, required + 7):
            raw = heap_entry.observe(
                image, {**fixture, "gas": gas}, FORK, replay, TIMEOUT
            )
            expected = (
                ["out-of-gas", [], 0, 0, restored, []]
                if gas < required
                else ["success", data, gas - charged, refund, updated, logical["logs"]]
            )
            entry_proof.require(
                raw == expected, f"{label} bytecode at gas {gas}: {raw}"
            )
            runs[gas] = raw
        records[label] = {
            "required": required,
            "charged": charged,
            "refund": refund,
            "mir": logical,
            "runtime": runs,
        }

    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    _, phases, _, _ = sections(image, opcodes)
    (write,) = (step.before.pc for step in phases[3] if step.opcode == 0x55)
    _, _, dirty, _, _ = next(case for case in cases if case[0] == "dirty")
    early = heap_entry.observe(
        image,
        {**dirty, "gas": records["dirty"]["required"] - 1},
        FORK,
        replay,
        TIMEOUT,
        pc=write + 1,
    )
    entry_proof.require(
        isinstance(early, dict) and write in early["pcs"],
        "rollback run did not pass its first SSTORE",
    )

    entry_proof.require(
        image[write - 2 : write] == bytes([0x60, 7]), "store slot operand layout"
    )
    changed = image[: write - 1] + bytes([8]) + image[write:]
    try:
        sections(changed, opcodes)
    except Unsupported as err:
        rejection = str(err)
    else:
        raise RuntimeError(
            "changing the written slot preserved the checked storage invariant"
        )
    _, _, clear, _, _ = next(case for case in cases if case[0] == "clear")
    changed_result = heap_entry.observe(
        changed, {**clear, "gas": 100_000}, FORK, replay, TIMEOUT
    )
    entry_proof.require(
        changed_result[:2] == ["success", list(word(42))] and changed_result[3] == 0,
        "changing the written slot did not preserve the original slot",
    )
    mutation = {
        "pc": write - 1,
        "runtime_sha256": digest(changed),
        "rejection": rejection,
        "runtime": changed_result,
    }
    return records, early, mutation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--solar", required=True, type=Path)
    parser.add_argument("--replay", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    for module in (MODULE, "SolarTV.EVMIR.State.StorageAccess"):
        entry_proof.success(build_model(TIMEOUT, module), module)
    catalog = native.catalog(args.replay, TIMEOUT)
    fixture = FIXTURES / "StorageLoop.sol"
    artifact, compiler = compile_fixture(args.solar, args.output, fixture)
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = captured_mir(args.output, "StorageLoop")
    axioms = checked_module(
        args.output, "SymbolicStorageLoop", compile_proof(image, catalog), 1
    )
    model = type_prune.export(mir, args.replay, TIMEOUT)
    axioms += checked_module(
        args.output, "SymbolicStorageMIR", compose_mir(model, catalog, mir), 1
    )
    replays, rollback, mutation = replay_storage(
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
        "before_late_rollback": rollback,
        "changed_slot": mutation,
    }
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
