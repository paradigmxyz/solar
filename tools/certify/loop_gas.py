#!/usr/bin/env python3
"""The per-call gas of a counted loop: its iterations times the per-iteration gas, plus the exit.

  tools/certify/loop_gas.py SOURCE.sol --function FN [--contract C] [--solar BIN] [--solc BIN]
      [--claim JSON] [--resources-ns NS --evm TERM --import MOD ... --lean FILE] [--out FILE]

The fixed-fuel stage (fixed_fuel.py) states one bound for every call, at an iteration bound over all
of them: for a limit the call chooses that bound is the word's whole range and needs 2^64 gas, so the
stage rejects it. Here the bound is the call's own:

    G call = iters call * perIter + exit

* perIter = 22100 * (B * bmax) and exit = 22100 * ((E + X) * bmax) + memory are the loop checker's
  per-iteration and exit gas (solidity-lean Verify.Gas.FixedFuel.perIterGas, exitGas), from the
  loop_resources.py obligation of the exact bytes: B, E, X over the final EVM IR restricted to the
  function's selector, bmax and memory from the loop checker's certificate (per_call);
* iters call is the call's own limit word: the loop is the counted loop of fixed_fuel.source_loops
  (a counter from 0 stepped by one), compared with "<" to a uint256 parameter of the function, the
  word at calldata offset 4 + 32 * i (limit_arg);
* the statement holds on the calls whose own G is below 2^64 (solidity-lean Verify.Gas.Loop.Fits)
  and states it as their gas (Verify.Gas.Loop.certified_per_call, resources_per_call); a call whose
  G is at least 2^64 is outside the valid calls: nothing is stated about it, and it never counts
  toward the strongest status (not_certified_past).

Every refusal names its mismatch (Refused): a claimed per-iteration or exit gas other than the
bytes', a bound claimed at or above 2^64, a limit that is not one of the call's words, a counter
that does not step by one (fixed_fuel.Unsupported, passed on). With --lean the stage writes the
Lean module that proves the final EVM IR's resources at the call's own gas from loop_resources.py's
generated bridge (emit); the kernel re-derives perIter and exit from the certificate's block costs,
so a wrong number is a Lean failure, never a weaker statement.
"""

import argparse
import dataclasses
import json
import pathlib
import sys
import tempfile
import typing

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import fixed_fuel
import generic
import loop_gas_schema as schema
import loop_resources

GAS_LIMIT = 2**64
ITEM = fixed_fuel.ITEM


class Refused(Exception):
    """The per-call gas statement is refused; the message names the mismatch."""


# --- the documents ---------------------------------------------------------------------------


@dataclasses.dataclass
class Claim:
    """--claim: the numbers a statement claims, each checked against the bytes'."""

    per_iteration_gas: int | schema.Absent = schema.ABSENT
    exit_gas: int | schema.Absent = schema.ABSENT
    bound: int | None | schema.Absent = schema.ABSENT


@dataclasses.dataclass
class PerCall:
    """The per-call gas term of one loop (per_call)."""

    kind: typing.Literal["per-call"]
    iterations: str
    arg: int
    per_iteration_gas: int
    exit_gas: int
    term: str
    lean_gas: str
    valid: str
    fits_up_to: int
    past: str


@dataclasses.dataclass
class LoopGas(PerCall):
    """The stage's JSON record (--out): the per-call term with the loop's numbers and its call."""

    header: int
    B: int
    E: int
    X: int
    bmax: int
    memory: int
    final_evm_ir: str
    selector: str
    nargs: int


@dataclasses.dataclass
class RefusedRecord:
    """The record of a refused stage."""

    kind: typing.Literal["per-call"]
    verdict: typing.Literal["refused"]
    why: str


@dataclasses.dataclass
class AbiParam:
    """A parameter of a solc ABI entry (a view: solc owns the ABI's schema)."""

    OPEN = True
    type: str
    extra: dict = dataclasses.field(default_factory=dict)


@dataclasses.dataclass
class AbiEntry:
    """A solc ABI entry (a view: solc owns the ABI's schema)."""

    OPEN = True
    type: str
    name: str | schema.Absent = schema.ABSENT
    inputs: list[AbiParam] = dataclasses.field(default_factory=list)
    extra: dict = dataclasses.field(default_factory=dict)


@dataclasses.dataclass
class SolcContract:
    """A contract of solc's output, as far as the stage reads it (a view)."""

    OPEN = True
    abi: list[AbiEntry] = dataclasses.field(default_factory=list)
    extra: dict = dataclasses.field(default_factory=dict)


# --- the bytes' gas ----------------------------------------------------------------------------


def bytes_gas(ob):
    """perIter and exit recomputed from the obligation's block counts and certificate numbers."""
    for k, v in (
        ("B", ob.B),
        ("E", ob.E),
        ("X", ob.X),
        ("bmax", ob.bmax),
        ("memory", ob.memory),
    ):
        if v < 0:
            raise Refused(f"the obligation has no {k}")
    return ITEM * (ob.B * ob.bmax), ITEM * ((ob.E + ob.X) * ob.bmax) + ob.memory


def kmax(per_iter, exit_gas):
    """The largest iteration count whose gas is below 2^64."""
    return (GAS_LIMIT - 1 - exit_gas) // per_iter


def parse_claim(text):
    """--claim's JSON, parsed at the command line (the input boundary) into a Claim."""
    return schema.parse(Claim, json.loads(text) if text else {}, "claim")


def per_call(ob, arg, claim=None):
    """The per-call gas term (PerCall) of the obligation OB (loop_resources.Obligation) for a limit
    at argument ARG, checked against CLAIM (a Claim: per_iteration_gas, exit_gas, bound: an
    iteration count the statement claims to fit)."""
    claim = claim if claim is not None else Claim()
    pi, ex = bytes_gas(ob)
    for key, got, want, what in (
        (
            "per_iteration_gas",
            schema.opt(claim.per_iteration_gas, ob.per_iteration_gas),
            pi,
            f"{ob.B} blocks of at most {ob.bmax}",
        ),
        (
            "exit_gas",
            schema.opt(claim.exit_gas, ob.exit_gas),
            ex,
            f"{ob.E + ob.X} blocks of at most {ob.bmax} and memory {ob.memory}",
        ),
    ):
        if got != want:
            side = "below" if got < want else "other than"
            raise Refused(
                f"{key.replace('_', ' ')} {got} is {side} the bytes' {want} ({what})"
            )
    if pi <= 0:
        raise Refused("the loop's iteration costs no gas: no per-iteration bound")
    if ex >= GAS_LIMIT:
        raise Refused(f"the exit alone needs {ex} gas, at least 2^64")
    k = kmax(pi, ex)
    bound = schema.opt(claim.bound)
    if bound is not None and bound * pi + ex >= GAS_LIMIT:
        raise Refused(
            f"bound claimed at or above 2^64: {bound} iterations need {bound * pi + ex} gas "
            f"(the largest that fits is {k})"
        )
    return PerCall(
        kind="per-call",
        iterations=f"word {arg} of the call (calldata offset {4 + 32 * arg})",
        arg=arg,
        per_iteration_gas=pi,
        exit_gas=ex,
        term=f"iters call * {pi} + {ex}",
        lean_gas=f"fun call => Verify.Gas.Loop.callGas {pi} {ex} (iters call)",
        valid=f"Verify.Gas.Loop.Fits V iters {pi} {ex}",
        fits_up_to=k,
        past="outside the valid calls: nothing is stated about them; never the strongest status",
    )


# --- the limit: one of the call's words ----------------------------------------------------------


def limit_arg(ast, contract, function):
    """The index of the uint256 parameter that FUNCTION's counted loop compares its counter with,
    the counter starting at 0 and stepping by one, and the parameter count; Refused otherwise."""
    loops = [
        lp for lp in fixed_fuel.source_loops(ast, contract) if lp.function == function
    ]
    if len(loops) != 1:
        raise Refused(f"{function} has {len(loops)} counted loops; the stage takes one")
    fns = [
        n
        for d in fixed_fuel.Node(ast).nodes
        if d is not None and d.node_type == "ContractDefinition" and d.name == contract
        for n in d.walk()
        if n.node_type == "FunctionDefinition" and n.name == function
    ]
    if len(fns) != 1:
        raise Refused(f"{function} is not one function of {contract}")
    fn = fns[0]
    loop = next(
        n for n in (fn.body or fixed_fuel.EMPTY).walk() if n.node_type == "ForStatement"
    )
    vid, _, start = fixed_fuel.counter_of(loop.initialization_expression)
    if start != 0:
        raise Refused(
            f"iterations not tied to the call's word: the counter starts at {start}"
        )
    cond = loop.condition or fixed_fuel.EMPTY
    lhs = cond.left_expression or fixed_fuel.EMPTY
    rhs = cond.right_expression or fixed_fuel.EMPTY
    op = cond.operator
    if fixed_fuel.is_var(rhs, vid) and op == ">":
        lhs, rhs, op = rhs, lhs, "<"
    if not fixed_fuel.is_var(lhs, vid) or op != "<":
        raise Refused(
            "iterations not tied to the call's word: the condition is not counter < limit"
        )
    params = [
        q for q in (fn.parameter_list or fixed_fuel.EMPTY).parameters if q is not None
    ]
    for i, p in enumerate(params):
        if rhs.node_type == "Identifier" and fixed_fuel.ref_of(
            rhs
        ) == fixed_fuel.decl_id(p):
            if any(fixed_fuel.type_of(q) != "uint256" for q in params):
                raise Refused(
                    "iterations not tied to the call's word: a parameter is not a uint256 word"
                )
            return i, len(params)
    what = rhs.name or rhs.node_type
    raise Refused(
        f"iterations not tied to the call's word: the limit {what} is not a parameter"
    )


# --- the Lean module ---------------------------------------------------------------------------


def emit(ns, mod, imports, evm, gas, sel):
    """The module (for GAS, a LoopGas) proving the final EVM IR's resources at the call's own gas from loop_resources'
    generated namespace NS (check_ok, cert, code, Valid, loops) for the program term EVM, with
    SEL the function's selector: iters is tied to the call's word (iters_eq) and every call of SEL
    whose own gas fits is valid (covers), so the statement is not narrowed by a wrong word."""
    if gas.nargs != 1:
        raise Refused(
            f"{gas.nargs} argument words: the module is emitted for one, the limit"
        )
    pi, ex = gas.per_iteration_gas, gas.exit_gas
    B, E, X = gas.B, gas.E, gas.X
    off, arg = 4 + 32 * gas.arg, gas.arg
    imps = "\n".join(f"import {m}" for m in ["Verify.Gas.Loop.PerCall", *imports])
    return f"""{imps}

-- Generated by solar's tools/certify/loop_gas.py from loop_resources.py's obligation; do not edit.
-- Untrusted data: the kernel re-derives every claim.

/-!
# The final EVM IR's resources at the call's own gas

`iters call` is the call's word at offset {off}; the gas is `iters call * {pi} + {ex}`, on the
calls in the generated `Valid` of their own iteration count whose gas is below `2 ^ 64`.
-/

namespace {mod}

open SolarTV SolarTV.Machine SolidCore.Refinement SolidCore.Refinement.Generic Verify.Gas.FixedFuel

/-- The iterations a call asks for: its limit word. -/
def iters (call : Call) : Nat := (calldataWord call (BitVec.ofNat 256 {off})).toNat

/-- **The certificate's per-iteration gas**, from its block costs. -/
theorem per_iter : perIterGas {ns}.cert {B} = {pi} := by decide +kernel

/-- **The certificate's exit gas**, from its block costs and memory. -/
theorem exit_eq : exitGas {ns}.cert {E} {X} = {ex} := by decide +kernel

/-- The valid calls at their own gas. -/
def Valid (call : Call) : Prop :=
  {ns}.Valid (iters call) call ∧ Verify.Gas.Loop.callGas {pi} {ex} (iters call) < 2 ^ 64

/-- The call of selector {sel} with limit word `a`, no value, storage `σ`. -/
abbrev callOf (σ : List (Nat × Nat)) (a : Nat) : Call :=
  {{ calldata := Abi.calldata {sel} [a], callvalue := 0, storage := σ }}

/-- **The iterations are the call's word.** -/
theorem iters_eq (σ : List (Nat × Nat)) {{a : Nat}} (ha : a < 2 ^ 256) : iters (callOf σ a) = a :=
  (Counted.call_facts {sel} (by decide) [a]
    (fun x hx => by simp only [List.mem_cons, List.not_mem_nil, or_false] at hx; subst hx; exact ha)
    σ (n := 1) rfl {arg} (by decide) (by decide)).2.2.2

/-- **Every call whose own gas fits is valid.** -/
theorem covers (σ : List (Nat × Nat)) {{a : Nat}} (ha : a < 2 ^ 256)
    (hg : Verify.Gas.Loop.callGas {pi} {ex} a < 2 ^ 64) : Valid (callOf σ a) := by
  refine ⟨?_, by rw [iters_eq σ ha]; exact hg⟩
  rw [iters_eq σ ha]
  exact ⟨σ, a, ha, Nat.le_refl a, rfl⟩

/-- **Resources at the call's own gas**, from the generated bridge at the call's own limit. -/
theorem resources :
    Shapes.Resources (evmirSem Shapes.oracle) {evm} {ns}.code Valid
      (fun call => Verify.Gas.Loop.callGas {pi} {ex} (iters call)) := by
  have h := Verify.Gas.Loop.resources_per_call (iters := iters) (E := {E}) (B := {B}) (X := {X})
    (Valid := Valid) {ns}.check_ok Shapes.oracle (fun _ => Shapes.oracle_ok.1)
    (fun _ => Shapes.oracle_ok.2)
    (Verify.Gas.Loop.total_per_call (iters := iters) fun call hv =>
      {ns}.loops Shapes.oracle _ call hv.1)
    (Stage.refl _ _ _) (fun call hv => {ns}.loops Shapes.oracle _ call hv.1)
    (fun call hv => by rw [per_iter, exit_eq]; exact hv.2)
  rw [per_iter, exit_eq] at h
  exact h

end {mod}

/-- info: '{mod}.resources' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms {mod}.resources

/-- info: '{mod}.covers' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms {mod}.covers
"""


# --- the command line --------------------------------------------------------------------------


def run(solar, solc, src, contract, function, claim=None):
    ast, abi = generic.solc_ast(solc, src)
    contract = fixed_fuel.contract_of(ast, contract)
    arg, nargs = limit_arg(ast, contract, function)
    sel = selector_of(abi, contract, function)
    with tempfile.TemporaryDirectory() as tmp:
        plain, err = generic.export_stages(solar, src, contract, tmp)
        if plain is None:
            raise Refused(
                "the stage exporter rejects the contract: " + (err or "").strip()[:300]
            )
        o = loop_resources.compute_obligation(
            pathlib.Path(tmp) / "gen" / contract, plain, sel, nargs
        )
    pc = per_call(o, arg, claim)
    return LoopGas(
        **{f.name: getattr(pc, f.name) for f in dataclasses.fields(PerCall)},
        header=o.header,
        B=o.B,
        E=o.E,
        X=o.X,
        bmax=o.bmax,
        memory=o.memory,
        final_evm_ir=o.final_evm_ir,
        selector=f"{sel:#010x}",
        nargs=nargs,
    )


def selector_of(abi, contract, function):
    import keccak

    contracts = schema.parse_map(SolcContract, abi or {}, "solc output")
    out = contracts.get(contract) or SolcContract()
    entries = [e for e in out.abi if e.type == "function" and e.name == function]
    if len(entries) != 1:
        raise Refused(f"{function} is not one external function of {contract}")
    sig = f"{function}({','.join(i.type for i in entries[0].inputs)})"
    return int.from_bytes(keccak.keccak256(sig.encode())[:4], "big")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("source")
    ap.add_argument("--function", required=True)
    ap.add_argument("--contract")
    ap.add_argument("--solar", default=str(generic.ROOT / "target" / "debug" / "solar"))
    ap.add_argument(
        "--solc",
        default=str(
            pathlib.Path.home() / ".cache/solc" / f"solc-{generic.SOLC_VERSION}"
        ),
    )
    ap.add_argument("--claim", help="JSON object: per_iteration_gas, exit_gas, bound")
    ap.add_argument("--resources-ns")
    ap.add_argument("--module", default="Verify.Gas.Loop.Gen.PerCall")
    ap.add_argument("--evm")
    ap.add_argument("--import", dest="imports", action="append", default=[])
    ap.add_argument("--out")
    ap.add_argument("--lean")
    a = ap.parse_args()
    try:
        claim = parse_claim(a.claim)
        gas = run(
            a.solar,
            a.solc,
            pathlib.Path(a.source).resolve(),
            a.contract,
            a.function,
            claim,
        )
        line, code = (
            f"PER-CALL {gas.term} below 2^64 (up to {gas.fits_up_to} iterations)",
            0,
        )
        if a.lean:
            if not (a.resources_ns and a.evm):
                raise Refused("--lean needs --resources-ns and --evm")
            text = emit(
                a.resources_ns, a.module, a.imports, a.evm, gas, int(gas.selector, 16)
            )
            pathlib.Path(a.lean).write_text(text)
    except (Refused, fixed_fuel.Unsupported, schema.SchemaError) as e:
        gas, line, code = (
            RefusedRecord(kind="per-call", verdict="refused", why=str(e)),
            f"REFUSED: {e}",
            3,
        )
    text = json.dumps(schema.dump(gas), indent=2)
    if a.out:
        pathlib.Path(a.out).write_text(text + "\n")
    print(text)
    print(line)
    sys.exit(code)


if __name__ == "__main__":
    main()
