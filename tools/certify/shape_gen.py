#!/usr/bin/env python3
"""The proof module of a loop-free generic-stage contract's published statement, generated.

`shape_gen.py SHAPE_JSON --name NAME --certified DIR --out SHAPE_LEAN` writes the Lean module
NAME.Shape: the term `published` that tools/certify/final.py's fixed statement asks for, for a
contract whose source stage is solidity-lean's generic check (`Generic.check`, and
`Generic.checkValue` for calls with a value) and whose final EVM IR the checker of code with loops
(`AssembleLoop.checkL`) accepts against the fresh bytecode. Everything here is untrusted data and
composition: the module applies `SolidCore.Refinement.Shapes.compiled` (or `compiled0`) to

* the source check of the contract's Lowering module (shape.json `generic`),
* solar-tv's backend stages of this run's export (DIR/NAME/Proofs/Stages.lean) and the last
  stage's fuel, which bounds the final EVM IR's run on every call,
* the loop checker's certificate, inferred by tools/certify/asm_cert.py from this run's final
  EVM IR and bytecode,

and, for kind `certified`, the triples shape.json `generic.triples` names (solar-verify's
discharged obligations of the same SolidCore contract). The kernel re-derives every claim: a wrong
certificate, a stale export or a gas bound below the checker's fails the module.

shape.json `generic` keys:
  lowering   the module of the source check (imported)
  ns         its namespace (`contract?`, `fuel`, `mirFuel`, `fns` and the check theorems)
  style      "core" (`deployed_of hc : c.core = coreLit ∧ ∃ d, DeployedAt ...`, `check` about
             `coreLit`) or "checked" (`deployed hc : ∃ d, ...`, `checks` of `checkOn` per function)
  check, check_value   the check theorems (style core); `check_value` absent: no value calls
  checks     list of [fn, theorem] (style checked)
  fns        the functions term; storage  the constructor's storage term
  triples    (kind certified) list of terms `hc ↦ Triple ...`, written with `hc` and the
             statement's premises `_h0`, `_h1`, …
"""

import argparse
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import asm_cert
import export_ns
import gen_ctxgas
import shape_blocks
import succeeds_witness


def ctor_bounds_term(n):
    """Each constructor argument word at most its bound 2 ^ w - 1, from h_i : A_i < 2 ^ w."""
    hs = [f"Nat.le_of_lt_succ h{i}" for i in range(n)]
    return hs[0] if n == 1 else "⟨" + ", ".join(hs) + "⟩"


def fail(msg):
    print(f"shape_gen.py: {msg}", file=sys.stderr)
    sys.exit(1)


def contract_ok_lean(ns, shape_fn="shapeOf"):
    """`contract_ok`: SolidCore type checks the contract, read off the Lowering module's `shape_eq`.
    A Lowering module defines `shape?` either through `Generic.shapeOf` (the current template;
    `Generic.ctorShapeOf` or `ctorShapeOfL`, SHAPE_FN, for constructor arguments) or
    as the same match inline (archived records, such as Certified/record/acc4-flag, which do not
    import it): `shapeOf` is unfolded only when it is there (`unfold` fails on a name it cannot
    resolve or a hypothesis it does not change), and either way the match on `contract?` is what
    `split` takes apart, so a Lowering of neither form fails."""
    return (
        f"/-- SolidCore type checks the contract. -/\n"
        f"theorem contract_ok : ∃ c, {ns}.contract? = .ok c := by\n"
        f"  have h := {ns}.shape_eq\n"
        f"  unfold {ns}.shape? at h\n"
        f"  try unfold SolidCore.Refinement.Generic.{shape_fn} at h\n"
        f"  split at h\n  · next c hc => exact ⟨c, hc⟩\n  · simp at h\n"
    )


def last_stage(stages_text):
    """The last EVM IR stage of Stages.lean: names, fuels and the composition theorem."""
    ns = re.search(r"^namespace (SolarTV\.Milestone\.\w+)", stages_text, re.MULTILINE)
    st = re.findall(
        r"theorem stage_(\w+) \(o : Oracle\) : Stage \(evmirSem o\) \(evmirSem o\) (\w+) (\w+) anyCall :=\n"
        r"\s+stage_of_runs \(A := EVM\.Program\.layer\) \(B := EVM\.Program\.layer\) (\d+) (\d+) "
        r"\((\w+) o\)\s*\n\s*\(fun call _ => (\w+) o call\)",
        stages_text,
    )
    comp = re.search(
        r"theorem (\w+_mir_to_evmir) \(o : Oracle\) : Stage \(mirSem o\) \(evmirSem o\) (\w+) (\w+) anyCall",
        stages_text,
    )
    if ns and comp and not st:
        # Cut-point stages (certify.py's write_cut_points): the composition relates the programs
        # whatever their loops' iterations, and Runs/Ends.lean, when certify.py found the final EVM
        # IR's fuel fixed, proves that it ends within that fuel on every call.
        within = re.search(
            r"theorem (\w+)_ends_within \(o : Oracle\) : ∀ call, anyCall call →\n"
            r"\s+\(EVM\.Program\.run o (\w+) call (\d+)\)\.isSome = true :=",
            stages_text,
        )
        if within is None:
            fail(
                "Stages.lean: cut-point stages and no fixed fuel for the final EVM IR "
                "(certify.py's Runs/Ends.lean)"
            )
        if not (within.group(1) == within.group(2) == comp.group(3)):  # ty: ignore[unresolved-attribute]
            fail("Stages.lean: the fixed fuel is not of the composition's target")
        return {
            "ns": ns.group(1),  # ty: ignore[unresolved-attribute]
            "last": comp.group(3),  # ty: ignore[unresolved-attribute]
            "fuel": int(within.group(3)),
            "ends_within": f"{within.group(1)}_ends_within",
            "compose": comp.group(1),  # ty: ignore[unresolved-attribute]
            "first": comp.group(2),  # ty: ignore[unresolved-attribute]
        }
    if not (ns and st and comp):
        fail("Stages.lean: no EVM IR stage chain to the final EVM IR")
    _, prev, last, fuel0, fuel, prev_ends, last_run = st[-1]
    if last != comp.group(3):  # ty: ignore[unresolved-attribute]
        fail("Stages.lean: the last EVM IR stage is not the composition's target")
    return {
        "ns": ns.group(1),  # ty: ignore[unresolved-attribute]
        "prev": prev,
        "last": last,
        "fuel": int(fuel),
        "fuel0": int(fuel0),
        "prev_ends": prev_ends,
        "last_run": last_run,
        "compose": comp.group(1),  # ty: ignore[unresolved-attribute]
        "first": comp.group(2),  # ty: ignore[unresolved-attribute]
    }


def ends_term(stages, X, o, indent, call="call"):
    """The term of `(EVM.Program.run O LAST CALL N).isSome = true`: the final EVM IR ends within
    the last stage's fuel, from the plain chain's last two runs (ends_of_runs) or, for cut-point
    stages, from Stages.lean's fixed fuel (`LAST_ends_within`)."""
    M = stages["ns"]
    if "ends_within" in stages:
        return f"{M}.{stages['ends_within']} {o} {call} trivial"
    return (
        "SolarTV.Milestone.W1.ends_of_runs (A := EVM.Program.layer) (B := EVM.Program.layer)\n"
        f"{indent}(o := {o}) (p := {X}.{stages['prev']}) (q := {X}.{stages['last']}) "
        f"(n := {stages['fuel0']}) (m := {stages['fuel']})\n"
        f"{indent}({M}.{stages['prev_ends']} {o}) (fun call _ => {M}.{stages['last_run']} {o} call) "
        f"{call} trivial"
    )


def any_spec_lean(name, contract, K, sc_text, code, valid, sns, se):
    """NAME.AnyCaller's published_any_spec, on the caller route "any" when shape.json any_caller.spec
    asks for it: in every real context, every result the exact bytes return on a valid call from the
    bound K on meets the run's exported postcondition and allowed statuses (Shapes.bundlePost,
    Shapes.bundleAllowed) read in that caller's context (AnyCaller.ctxOfCallFrom). It rewrites the
    bytes' result (CODE, NAME.CtxGas's) to the source's with published_any, and the source's spec from that caller is
    NAME.SpecConnect's _holds_from of each function (tools/certify/spec_connect.py --any-caller),
    carried to the valid calls (AnyCaller.holdsFn_genericValid_of_valueScope) and to the result
    (AnyCaller.post_allowed_of_holds). The statement's own copy of the type is final.py's; the
    kernel checks this term at it. SE is shape.json's spec_export (shape_blocks.SpecExport).
    Returns (imports, text)."""
    S = "SolidCore.Refinement.Shapes"
    B = f"Certified.{name}.gen.{contract}.Spec.{contract}"
    step = se.step
    if se.ctx != f"{S}.ctxOfCall" or step not in (f"{S}.idStep", f"{S}.exportStep {B}"):
        fail(
            f"any_caller.spec: spec_export must be ctx {S}.ctxOfCall and step {S}.idStep or {S}.exportStep {B}"
        )
    SC = f"{name}.SpecConnect"
    if f"abbrev spec : Bundle := {B}" not in sc_text:
        fail(f"{name}/SpecConnect.lean is not about this run's export {B}")
    idx = {
        m.group(1): int(m.group(2))
        for m in re.finditer(
            r"^def (\w+)_spec : FnSpec := spec\.spec\.specs\[(\d+)\]",
            sc_text,
            re.MULTILINE,
        )
    }
    fnd = set(
        re.findall(
            r"^def fn_(\w+) : SolidCore\.Refinement\.Abi\.Fn :=", sc_text, re.MULTILINE
        )
    )
    from_names = set(
        re.findall(r"^theorem (\w+)_holds_from \{c ", sc_text, re.MULTILINE)
    )
    if not idx or set(idx) != fnd or set(idx) != from_names:
        fail(
            f"{name}/SpecConnect.lean: every function needs its _holds_from (spec_connect.py --any-caller)"
        )
    if sorted(idx.values()) != list(range(len(idx))):
        fail(
            f"{name}/SpecConnect.lean does not connect every function of the spec from every caller"
        )
    hstep = (
        f"(fun call _ g => SolidCore.Spec.Bundle.ghostStep_eq_of {B} {S}.ctxOfCall (by decide) call g)"
        if step != f"{S}.idStep"
        else "(fun _ _ _ => rfl)"
    )
    ctx = "(SolidCore.Verify.AnyCaller.ctxOfCallFrom ctx.caller)"
    cases = [
        f"    · exact SolidCore.Verify.AnyCaller.holdsFn_genericValid_of_valueScope (fn := {SC}.fn_{fid})\n"
        f"        (by rfl) (by decide) ({SC}.{fid}_holds_from hc ({step}) {hstep} ctx.caller hctx.1 hctx.2)"
        for fid, _ in sorted(idx.items(), key=lambda kv: kv[1])
    ]
    cases.append(f"    · simp [{B}] at hi <;> omega")
    text = (
        f"""
set_option linter.unusedTactic false in
set_option linter.unreachableTactic false in
/-- **{contract}'s exported spec from every caller.** In every real context, on every valid call
and at every gas from {K} on, every result the exact bytes return meets the run's exported
postcondition and allowed statuses read in that caller's context (partial correctness). -/
theorem published_any_spec : ∀ ctx : SolidCore.Verify.Generic.Context, ctx.Ok →
    ∀ call, {valid} call → ∀ gas, (fun _ => {K}) call ≤ gas → ∀ obs,
      SolidCore.Verify.Generic.runAt ctx gas {code} call = some obs →
        {S}.bundlePost {B} {ctx} ({step}) call obs ∧
          {S}.bundleAllowed {B} {ctx} call obs := by
  intro ctx hctx call hv gas hg obs hrun
  obtain ⟨c, hc, h⟩ := published_any ctx hctx
  rw [h call hv gas hg] at hrun
  have hholds : SolidCore.Spec.Holds (solidCoreFrom ctx.caller {sns}.fuel) c ({valid}) {B}
      {ctx} ({step}) := by
    refine {S}.holds_of_getElem ?_
    intro i hi
    rcases i with {" | ".join(["_"] * len(idx))} | i
"""
        + "\n".join(cases)
        + f"""
  exact SolidCore.Verify.AnyCaller.post_allowed_of_holds hholds hv hrun

/-- info: 'Certified.{name}.AnyCaller.published_any_spec' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms published_any_spec
"""
    )
    return [
        SC,
        f"{name}.gen.{contract}.Spec",
        "Verify.AnyCaller.Spec",
        "Verify.Spec.GhostStep",
    ], text


def any_caller_lean(name, contract, g, shape, stages, bound, K, export=None, spec=None):
    """NAME.AnyCaller for the caller route "any" (with SPEC, (SpecConnect.lean's text, spec_export),
    also published_any_spec, any_spec_lean): AnyCaller.bytes_eq_source_from on Lowering's
    check for every caller (check_sym_stage0, checkValueSym_stage0), solar-tv's backend stages to
    the final EVM IR under every oracle, the final EVM IR's run within its fuel on every call and
    NAME.CtxGas's checker with contexts and gas on the exact bytes. The same text for every
    contract on the route, from shape.json and Stages.lean alone; untrusted: the kernel re-derives
    every claim, and final.py states the type it must have."""
    X = export or export_ns.of_contract(contract)
    M = stages["ns"]
    ns = g["ns"]
    sns = g.get("source_ns", ns)
    last = f"{X}.{stages['last']}"
    C = f"{X}.CtxGas"
    N = stages["fuel"]
    q = chr(96)
    mods = [
        g["lowering"],
        f"{name}.Proofs.Stages",
        f"{name}.CtxGas",
        "Verify.AnyCaller.Theorem",
        "Verify.ShapeGeneric",
    ]
    spec_imports, spec_text = [], ""
    if spec is not None:
        spec_imports, spec_text = any_spec_lean(
            name, contract, K, spec[0], f"{C}.code", shape["valid"], sns, spec[1]
        )
    mods += spec_imports
    about = (
        "This is translation equality for every caller; the specification is not part of it."
        if spec is None
        else f"{q}published_any_spec{q} adds the run's exported specification from every caller, read in that\n"
        f"caller's context, of every result the exact bytes return ({name}.SpecConnect's {q}_holds_from{q})."
    )
    return (
        "\n".join(f"import {m}" for m in mods)
        + f"""

-- Generated by solar's tools/certify/shape_gen.py from {name}/shape.json and this run's export;
-- do not edit. Untrusted data and composition: the kernel re-derives every claim.

/-!
# {contract} from every caller

{q}published_any{q}: in every real context (a caller below {q}2 ^ 160{q} other than the contract), every call
of the statement and every gas from {K} on, the exact bytecode run from the context's caller is
SolidCore's run of the source sent by it. It is {q}AnyCaller.bytes_eq_source_from{q} on the check for
every caller ({q}{ns}.{g["check_sym"]}{q}, {q}{ns}.{g["check_value_sym"]}{q}), the backend stages
{q}{M}.{stages["compose"]}{q} under every oracle, the run of {q}{stages["last"]}{q} within {N} blocks and
{q}{C}.check_ok{q}. The gas bound of the checker with contexts is {bound}. {about}
-/

namespace Certified.{name}.AnyCaller

open SolarTV SolidCore.Refinement SolidCore.Refinement.Solar SolidCore.Refinement.Generic

theorem norm_eq : AssembleCtx.norm {last} = {last} := rfl

theorem guard_eq : AssembleCtxGas.guard {C}.F (AssembleCtx.norm {last}) = {last} :=
  {C}.guarded_eq.trans rfl

theorem gas_le : AssembleLoop.gasBoundL {C}.cx.base {N} ≤ {K} := by decide +kernel

{contract_ok_lean(ns)}
/-- **{contract} from every caller.** -/
theorem published_any : ∀ ctx : SolidCore.Verify.Generic.Context, ctx.Ok →
    ∃ c, {sns}.contract? = .ok c ∧ ∀ call, {shape["valid"]} call →
      ∀ gas, (fun _ => {K}) call ≤ gas →
        SolidCore.Verify.Generic.runAt ctx gas {C}.code call =
          (solidCoreFrom ctx.caller {sns}.fuel).run c call := by
  intro ctx hctx
  obtain ⟨c, hc⟩ := contract_ok
  obtain ⟨hk, d, hd⟩ := {ns}.deployed_of hc
  have hchk : Generic.checkSym {sns}.fuel {ns}.mirFuel c.core {X}.stage0 ({g["fns"]}) = true := by
    rw [hk]; exact {ns}.{g["check_sym"]}
  have hval : Generic.checkValue {ns}.mirFuel c.core {X}.stage0 ({g["fns"]}) .allSym = true := by
    rw [hk]; exact {ns}.{g["check_value_sym"]}
  have backend : ∀ o, Stage (MIR.Lowered.moduleSem o) (evmirSem o) {X}.stage0
      (AssembleCtx.norm {last}) (SolidCore.Verify.AnyCaller.scope ({g["storage"]}) ({g["fns"]})) :=
    fun o => by
      rw [norm_eq]
      exact SolarTV.Stage.mono ({M}.{stages["compose"]} o) (fun _ _ => trivial)
  have ends : ∀ o call, SolidCore.Verify.AnyCaller.scope ({g["storage"]}) ({g["fns"]}) call →
      (EVM.Program.run o (AssembleCtxGas.guard {C}.F (AssembleCtx.norm {last})) call {N}).isSome = true :=
    fun o call _ => by
      rw [guard_eq]
      exact {ends_term(stages, X, "o", "        ")}
  have guard_run : ∀ o call, SolidCore.Verify.AnyCaller.scope ({g["storage"]}) ({g["fns"]}) call →
      EVM.Program.run o (AssembleCtx.norm {last}) call {N} =
        EVM.Program.run o (AssembleCtxGas.guard {C}.F (AssembleCtx.norm {last})) call {N} :=
    fun o call _ => by rw [guard_eq, norm_eq]
  refine ⟨c, hc, fun call hv gas hg => ?_⟩
  exact SolidCore.Verify.AnyCaller.bytes_eq_source_from hd hchk hval backend {C}.check_ok rfl ends
    guard_run ctx.caller hctx.1 hctx.2 call hv gas (Nat.le_trans gas_le hg)

/-- info: 'Certified.{name}.AnyCaller.published_any' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms published_any
{spec_text}
end Certified.{name}.AnyCaller
"""
    )


def any_caller_route(name, shape, g, root, gen, contract, stages, value):
    """The caller route "any": (CtxGas.lean, AnyCaller.lean) for this run, or None on the fixed
    route. A shape that names the route without what it needs fails, never falls back: the
    driver only names it after the probe's check for every caller and the checker with contexts
    on its own export (generic.py's caller_route, ctx_route)."""
    caller = g.get("caller", "0x2000")
    if caller == "0x2000":
        if shape.get("any_caller") is not None:
            fail(
                "shape.json: any_caller is for generic.caller any; the fixed route claims one caller"
            )
        return None
    if caller != "any":
        fail(f"shape.json: generic.caller must be 0x2000 or any, not {caller!r}")
    if (
        g.get("check_sym") != "check_sym_stage0"
        or g.get("check_value_sym") != "checkValueSym_stage0"
    ):
        fail("shape.json: generic.caller any needs check_sym and check_value_sym")
    if g.get("style") != "core" or not value:
        fail("shape.json: generic.caller any needs the core style with the value check")
    try:
        anyc = shape_blocks.AnyCaller.decode(shape.get("any_caller"))
    except shape_blocks.Invalid:
        fail(
            "shape.json: generic.caller any needs any_caller {module, proof, gas} (and spec)"
        )
    if (
        anyc.module != f"{name}.AnyCaller"
        or anyc.proof != f"Certified.{name}.AnyCaller.published_any"
    ):
        fail(f"shape.json: any_caller must name {name}.AnyCaller and its published_any")
    spec = None
    if anyc.spec is not None:
        # The spec from every caller: NAME.SpecConnect's _holds_from (spec_connect.py --any-caller,
        # which generic.spec_connect.any_caller asks for), composed into published_any_spec.
        if anyc.spec != f"Certified.{name}.AnyCaller.published_any_spec":
            fail(
                f"shape.json: any_caller.spec must name {name}.AnyCaller's published_any_spec"
            )
        try:
            sc = shape_blocks.SpecConnect.decode(g)
            se = shape_blocks.SpecExport.decode(shape.get("spec_export"))
        except shape_blocks.Invalid as e:
            fail(f"shape.json: any_caller.spec: {e}")
        if not sc.any_caller:
            fail(
                "shape.json: any_caller.spec needs generic.spec_connect.any_caller (the _holds_from theorems)"
            )
        sc_path = root / "SpecConnect.lean"
        if not sc_path.exists():
            fail(f"{sc_path} is missing: the driver writes it before this module")
        spec = (sc_path.read_text(), se)
    m = re.fullmatch(r"fun _ => (\d+)", anyc.gas)
    if m is None:
        fail("shape.json: any_caller.gas must be a constant bound, fun _ => K")
    K = int(m.group(1))  # ty: ignore[unresolved-attribute]
    if stages["first"] != "stage0":
        fail(
            f"Stages.lean: the backend composition starts at {stages['first']}, not stage0"
        )
    try:
        ctx_text, info = gen_ctxgas.generate(
            gen, f"{name}.gen.{contract}", contract, stages["last"]
        )
    except gen_ctxgas.CtxGasError as e:
        fail(f"the checker with contexts and gas cannot certify this export: {e}")
    if info["reads"] or info["F"]:
        fail(
            "the checker with contexts and gas leaves the export's environment reads or blocks unchecked"
        )
    bound = gen_ctxgas.gas_bound(info, stages["fuel"])
    if K < bound or K >= 2**64:
        fail(
            f"shape.json: any_caller gas bound {K} is below the checker's {bound} or not below 2^64"
        )
    return ctx_text, any_caller_lean(
        name, contract, g, shape, stages, bound, K, export_ns.of_gen(gen), spec
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("shape")
    ap.add_argument("--name", required=True)
    ap.add_argument(
        "--certified", required=True, help="the solidity-lean Certified directory"
    )
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    shape = json.load(open(a.shape))  # noqa: SIM115
    g = shape.get("generic")
    if not isinstance(g, dict):
        fail("shape.json has no generic block")
    kind = shape.get("kind")
    root = pathlib.Path(a.certified) / a.name
    # solar exports every contract of the source; the statement is about the one shape.json's
    # source names (source_ast.contract), whose export the stage proofs and the bytes are of.
    gens = sorted(p.name for p in (root / "gen").iterdir() if p.is_dir())
    named = (shape.get("source_ast") or {}).get("contract")
    if named is None:
        if len(gens) != 1:
            fail(
                "expected one exported contract under gen/, or shape.json source_ast.contract"
            )
        named = gens[0]
    if not isinstance(named, str) or named not in gens:
        fail(
            f"no export of the source's contract {named!r} under gen/ ({', '.join(gens)})"
        )
    gen = root / "gen" / named
    contract = gen.name
    stages = last_stage((root / "Proofs" / "Stages.lean").read_text())
    bt = (gen / "Bytecode.lean").read_text()
    hx = re.search(r'def bytecodeHex : String :=\n  "([0-9a-f]+)"', bt)
    if hx is None:
        fail("Bytecode.lean defines no bytecodeHex")
    code = bytes.fromhex(hx.group(1))  # ty: ignore[unresolved-attribute]
    if re.search(r"def dataStart : Nat := (\d+)", bt):
        fail("the runtime bytecode carries data: outside the loop-free shape")
    last_module = (
        "Evm" + stages["last"][3:] if stages["last"].startswith("evm") else None
    )
    last_text = (gen / f"{last_module}.lean").read_text()
    outside = asm_cert.outside(last_text)
    if outside:
        fail(f"the final EVM IR is outside the loop checker's fragment: {outside}")
    # `checkL` when it bounds every memory access; `checkK` (constants known across blocks) only when
    # `checkL` cannot bound some access and `checkK` bounds them all (asm_cert.infer_route).
    route, inferred = asm_cert.infer_route(last_text, code)
    cert, maxs = asm_cert.lean_cert(inferred)
    known = route == "K"
    N = stages["fuel"]
    bmax = max(inferred["costs"]) if inferred["costs"] else 0
    words = inferred["top"] // 32
    mem = 3 * words + words * words // 512
    need = 22100 * (N * bmax) + mem
    gas = shape.get("gas", "")
    m = re.fullmatch(r"fun _ => (\d+)", gas)
    if m is None:
        fail(
            f"shape.json: gas must be a constant bound, fun _ => K (the checker needs {need})"
        )
    K = int(m.group(1))  # ty: ignore[unresolved-attribute]
    if K < need or K >= 2**64:
        fail(
            f"shape.json: gas bound {K} is below the checker's {need} or not below 2^64"
        )
    X = export_ns.of_gen(gen)
    if X != export_ns.of_shape(shape, contract):
        fail(
            f"shape.json: export_ns is not the namespace of the export under gen/ ({X})"
        )
    M = stages["ns"]
    ns = g["ns"]
    sns = g.get("source_ns", ns)
    A, L, S = (
        "SolidCore.Refinement.Solar.Assemble",
        "SolidCore.Refinement.Solar.AssembleLoop",
        "SolidCore.Refinement.Shapes",
    )
    last = f"{X}.{stages['last']}"
    value = "check_value" in g
    runtime = g.get("runtime") is True
    if runtime and (
        g.get("caller", "0x2000") != "0x2000"
        or "any_caller" in shape
        or any(k in g for k in ("ctor", "storage", "spec_connect", "triples", "checks"))
        or any(
            k in shape
            for k in (
                "ctor_args",
                "ctor_returns",
                "spec_export",
                "allowed_export",
                "storage",
                "statement",
                "post",
                "allowed",
            )
        )
    ):
        fail(
            "generic.runtime: the runtime-only tier is the fixed caller with no constructor, storage or "
            "specification"
        )
    any_route = any_caller_route(a.name, shape, g, root, gen, contract, stages, value)
    if known and (runtime or g.get("ctor") is not None):
        fail(
            "the checker with constants known across blocks (checkK) has the compiled and compiled0 "
            "compositions only: no constructor arguments, no runtime-only tier"
        )
    CK = "K" if known else ""
    if runtime:
        # The runtime-only tier (Verify/ShapeGenericRuntime.lean): no constructor, any storage.
        if (
            g["style"] != "core"
            or kind != "compiled"
            or any_route is not None
            or shape.get("source_sem")
            != "SolidCore.Refinement.Generic.Loop.solidCoreRuntime"
        ):
            fail(
                "generic.runtime needs style core, kind compiled, no ctor, the fixed caller, no storage "
                "and source_sem SolidCore.Refinement.Generic.Loop.solidCoreRuntime"
            )
        valid = f"{S}.runtimeValid{'' if value else '0'} ({g['fns']})"
    else:
        if "source_sem" in shape:
            fail("shape.json: source_sem is for generic.runtime only")
        valid = f"{S}.genericValid{'' if value else '0'} ({g['fns']}) ({g['storage']})"
    if shape.get("valid") != valid:
        fail(f"shape.json: valid must be {valid!r} for this generic block")
    env = shape.get("env", [])
    binders = " ".join(f"_h{i}" for i in range(len(env)))
    ctor = g.get("ctor")
    if ctor is not None and (
        g["style"] != "core"
        or not value
        or not (kind == "compiled" or (kind == "certified" and g.get("spec_connect")))
    ):
        fail(
            "generic.ctor needs style core, check_value and kind compiled, or kind certified with spec_connect"
        )
    if runtime:
        # The Lowering module's checks are about its literal core; `hk` is that it is `c.core`.
        start = f"  have hk := {ns}.core_of hc\n  have hchk := hk ▸ {ns}.{g['check']}\n"
        if value:
            start += f"  have hval := hk ▸ {ns}.{g['check_value']}\n"
        okthm = "contract_ok"
        okdef = contract_ok_lean(ns) + "\n"
    elif g["style"] == "core" and ctor is not None:
        # Every constructor argument list (Verify/Generic/CtorWords.lean): the deployment on the
        # statement's words A0, A1, ..., each below 2 ^ its width, from the Lowering module's one
        # evaluation of the constructor's erasure.
        args, widths = ctor["args"], ctor["widths"]
        if [b.get("var") for b in shape.get("ctor_args", [])] != args or [
            b.get("lt") for b in shape.get("ctor_args", [])
        ] != [f"2 ^ {w}" for w in widths]:
            fail("shape.json: ctor_args must be generic.ctor's words and widths")
        alts = " | ".join("rfl" for _ in args)
        lifts = "".join(
            f"  · exact Nat.lt_of_lt_of_le h{i} (Nat.pow_le_pow_right (by decide) (by decide))\n"
            for i in range(len(args))
        )
        start = (
            f"  obtain ⟨hk, hdep, hnorm⟩ := {ns}.deployed_of hc\n"
            f"  have hall : ∀ a ∈ [{', '.join(args)}], a < 2 ^ 256 := by\n"
            f"    intro a ha\n"
            f"    simp only [List.mem_cons, List.not_mem_nil, or_false] at ha\n"
            f"    rcases ha with {alts}\n"
            + "".join("  " + l + "\n" for l in lifts.splitlines())
            + f"  have hcl : Generic.argsClean {ns}.ctorWidths [{', '.join(args)}] = true := by\n"
            f"    simp only [Generic.argsClean, {ns}.ctorWidths, Generic.argOk_max, Bool.and_true, Bool.and_eq_true, decide_eq_true_eq]\n"
            f"    exact {ctor_bounds_term(len(args))}\n"
            + (
                "  have hret := hR\n"
                if ctor.get("branches")
                else f"  have hret := hnorm [{', '.join(args)}] rfl hall hcl rfl\n"
            )
            + f"  obtain ⟨d, hd, hcov⟩ := hdep [{', '.join(args)}] rfl hall hcl hret\n"
            f"  have hchk := hk ▸ {ns}.{g['check']}\n"
            f"  have hval := hk ▸ {ns}.{g['check_value']}\n"
        )
        okthm = "contract_ok"
        # A constructor with counted loops is erased by eraseLoopStmt (Verify/Generic/CtorLoop.lean).
        okdef = (
            contract_ok_lean(ns, "ctorShapeOfL" if ctor.get("loops") else "ctorShapeOf")
            + "\n"
        )
    elif g["style"] == "core":
        # The Lowering module's checks are about its literal core; `hk` is that it is `c.core`.
        start = (
            f"  obtain ⟨hk, d, hd⟩ := {ns}.deployed_of hc\n"
            f"  have hchk := hk ▸ {ns}.{g['check']}\n"
        )
        if value:
            start += f"  have hval := hk ▸ {ns}.{g['check_value']}\n"
        okthm = "contract_ok"
        okdef = contract_ok_lean(ns) + "\n"
    elif g["style"] == "checked":
        hs = " ".join(f"h{i}" for i in range(len(g["checks"])))
        start = f"  obtain ⟨d, hd⟩ := {ns}.deployed hc\n"
        for i, (_, thm) in enumerate(g["checks"]):
            start += f"  have h{i} := {ns}.check_of hc {thm}\n"
        start += (
            f"  have hchk : Generic.check {sns}.fuel {ns}.mirFuel c.core {X}.stage0 ({g['fns']}) .all = true := by\n"
            f"    simp only [Generic.check, List.all_cons, List.all_nil, Bool.and_true] at {hs} ⊢\n"
            f"    simp only [{', '.join(f'h{i}' for i in range(len(g['checks'])))}, Bool.and_self]\n"
        )
        if value:
            fail("style checked has no value check")
        okthm, okdef = g["contract_ok"], ""
    else:
        fail("generic.style must be core or checked")
    nonvac = ""
    # Runtime loops of a closed trip count (generic.unroll): the source check is Generic.checkL and
    # the composition Shapes.compiledL / compiled0L (Verify/Generic/Unroll.lean), whose conclusion is
    # compiled's word for word; only the plain core style without constructor words takes it.
    unroll = g.get("unroll") is True
    if unroll and (
        runtime or ctor is not None or g["style"] != "core" or any_route is not None
    ):
        fail(
            "generic.unroll: the unrolled check is composed for style core with no constructor words, the fixed caller"
        )
    if unroll and known:
        fail(
            "generic.unroll: the unrolled check is composed with checkL only (Shapes.compiledL); "
            "the checker with constants known across blocks (checkK) has no unrolled composition"
        )
    L_ = "L" if unroll else ""
    comp = (
        f"{S}.compiled{'' if value else '0'}{L_}{CK} hd hchk {'hval ' if value else ''}"
        f"({S}.genericValid{'' if value else '0'}_inhabited _ _ _)\n"
        f"      ({M}.{stages['compose']} {S}.oracle) (fun _ _ => trivial) ends check_ok\n"
        f"      (Nat.lt_of_le_of_lt gas_le (by decide))"
    )
    if runtime:
        comp = (
            f"{S}.compiled{'' if value else '0'}Runtime hchk {'hval ' if value else ''}"
            f"({S}.runtimeValid{'' if value else '0'}_inhabited _ _)\n"
            f"      ({M}.{stages['compose']} {S}.oracle) (fun _ _ => trivial) ends check_ok\n"
            f"      (Nat.lt_of_le_of_lt gas_le (by decide))"
        )
        shape_t = f"{S}.Compiled (Generic.Loop.solidCoreRuntime {sns}.fuel) c code ({valid}) ({gas})"
        body = f"  exact ⟨c, hc, ({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)⟩\n"
    if ctor is not None:
        # Every constructor argument list: Compiled of the contract deployed with the words
        # (Shapes.compiledArgs); the certified tier below adds the spec (Shapes.certifiedArgs).
        comp = (
            f"{S}.compiledArgs hd hcov hchk hval ({S}.genericValid_inhabited _ _ _)\n"
            f"      ({M}.{stages['compose']} {S}.oracle) (fun _ _ => trivial) ends check_ok\n"
            f"      (Nat.lt_of_le_of_lt gas_le (by decide))"
        )
    sem_t = (
        f"(solidCoreFromArgs callerAddress {sns}.fuel [{', '.join(ctor['args'])}])"
        if ctor is not None
        else f"(solidCore {sns}.fuel)"
    )
    if runtime:
        pass
    elif ctor is not None and kind == "compiled":
        shape_t = f"{S}.Compiled {sem_t} c code ({valid}) ({gas})"
        body = f"  exact ⟨c, hc, ({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)⟩\n"
    elif ctor is not None and not (kind == "certified" and g.get("spec_connect")):
        fail(
            "generic.ctor: the constructor's arguments are stated on the compiled tier or with spec_connect"
        )
    elif kind == "compiled":
        shape_t = f"{S}.Compiled (solidCore {sns}.fuel) c code ({valid}) ({gas})"
        body = f"  exact ⟨c, hc, ({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)⟩\n"
    elif kind == "certified" and not g.get("spec_connect"):
        triples = g.get("triples", [])
        if not triples:
            fail("kind certified needs generic.triples")
        meets = f"{S}.meets_of_triple ({triples[-1]})"
        for t in reversed(triples[:-1]):
            meets = f"{S}.Meets.and ({S}.meets_of_triple ({t})) ({meets})"
        shape_t = (
            f"{S}.Certified (solidCore {sns}.fuel) c code ({valid}) ({shape['allowed']}) "
            f"({shape['post']}) ({gas})"
        )
        body = (
            f"  exact ⟨c, hc, (({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)).certified\n"
            f"    (fun _ _ _ _ => trivial) ({meets})⟩\n"
        )
        if shape.get("allowed") != "fun _ _ => True":
            fail(
                "kind certified from triples: allowed must be fun _ _ => True (the triples state no revert condition)"
            )
    elif kind == "certified" and g.get("spec_connect"):
        # The specification is solar-verify's export of this run's source (NAME.gen.C.Spec), its
        # postcondition and allowed statuses (Shapes.bundlePost, Shapes.bundleAllowed), proved of
        # SolidCore's contract function by function from the erased trees by NAME.SpecConnect
        # (tools/certify/spec_connect.py, written in this run before this module).
        se = shape.get("spec_export")
        if not isinstance(se, dict) or shape.get("allowed_export") is not True:
            fail("generic.spec_connect needs spec_export and allowed_export")
        B0 = f"Certified.{a.name}.gen.{contract}.Spec.{contract}"
        if se.get("ctx") != f"{S}.ctxOfCall" or se.get("step") not in (
            f"{S}.idStep",
            f"{S}.exportStep {B0}",
        ):
            fail(
                f"generic.spec_connect: spec_export must be ctx {S}.ctxOfCall and step {S}.idStep or "
                f"{S}.exportStep {B0}"
            )
        # The statement's ghost step: the export's (Verify/Spec/GhostStep.lean), or idStep. Each
        # function's _holds takes it, with the step's identity on its calls when the export has no
        # ghost assignments (Bundle.ghostStep_eq_of, by the kernel's evaluation of the export).
        STEP = se["step"]
        export_step = STEP != f"{S}.idStep"
        sc_path = root / "SpecConnect.lean"
        if not sc_path.exists():
            fail(f"{sc_path} is missing: the driver writes it before this module")
        sct = sc_path.read_text()
        SC = f"{a.name}.SpecConnect"
        B = f"Certified.{a.name}.gen.{contract}.Spec.{contract}"
        if f"abbrev spec : Bundle := {B}" not in sct:
            fail(f"{sc_path} is not about this run's export {B}")
        fnd = {
            m.group(1): (int(m.group(2)), int(m.group(3)))
            for m in re.finditer(
                r"^def fn_(\w+) : SolidCore\.Refinement\.Abi\.Fn := ⟨(\d+), List\.replicate (\d+) \(\.uint 256\)⟩",
                sct,
                re.MULTILINE,
            )
        }
        idx = {
            m.group(1): int(m.group(2))
            for m in re.finditer(
                r"^def (\w+)_spec : FnSpec := spec\.spec\.specs\[(\d+)\]",
                sct,
                re.MULTILINE,
            )
        }
        # With constructor arguments spec_connect.py --ctor-args writes F_holds_args, for every argument
        # list on which the constructor returns, in place of F_holds.
        hsuf = "_holds_args" if ctor is not None else "_holds"
        hyps = {
            m.group(1): (m.group(2) or "").strip()
            for m in re.finditer(
                r"^theorem (\w+)" + hsuf + r"((?: \(hsep : [^)]*\))?) \{c",
                sct,
                re.MULTILINE,
            )
        }
        fixed = "(hstep :" in sct
        if not idx or set(idx) != set(fnd) or set(idx) != set(hyps):
            fail(f"{sc_path}: cannot read its functions")
        if sorted(idx.values()) != list(range(len(idx))):
            fail(f"{sc_path} does not connect every function of the spec")
        norm = lambda x: " ".join(x.split())
        envs = [norm(e) for e in env]

        def hsep_arg(fid):
            h = hyps[fid]
            if not h:
                return ""
            ty = norm(h[len("(hsep : ") : -1])
            full = "SolidCore.Spec." + ty if not ty.startswith("SolidCore.") else ty
            if full not in envs:
                fail(f"shape.json: env must name {full}, the premise of {fid}_holds")
            return f" _h{envs.index(full)}"

        cases = []
        for fid, i in sorted(idx.items(), key=lambda kv: kv[1]):
            hstep_t = (
                f" (fun call _ g => SolidCore.Spec.Bundle.ghostStep_eq_of {B} {S}.ctxOfCall (by decide) call g)"
                if export_step
                else " (fun _ _ _ => rfl)"
            )
            step_arg = f" ({STEP})" + (hstep_t if fixed else "")
            holds = f"({SC}.{fid}_holds{hsep_arg(fid)} hc{step_arg})"
            if ctor is not None:
                ws = f"[{', '.join(ctor['args'])}]"
                holds = (
                    f"({SC}.{fid}_holds_args{hsep_arg(fid)} hc ({STEP}) {ws} rfl hall hcl hret"
                    + (hstep_t if fixed else "")
                    + ")"
                )
                if not value:
                    fail("generic.ctor with spec_connect needs the value check")
                cases.append(
                    f"    · exact {S}.holdsFn_genericValidArgs hd hchk hval (fun _ => rfl)\n"
                    f"        (by first | exact Or.inl rfl | exact Or.inr (by simp [{S}.valueGuarded, {S}.valueZero, {B}]))\n"
                    f"        (fn := {SC}.fn_{fid}) (by rfl) (by decide) {holds}"
                )
                continue
            if value:
                cases.append(
                    f"    · exact {S}.holdsFn_genericValid{L_} hd hchk hval (fun _ => rfl)\n"
                    f"        (by first | exact Or.inl rfl | exact Or.inr (by simp [{S}.valueGuarded, {S}.valueZero, {B}]))\n"
                    f"        (fn := {SC}.fn_{fid}) (by rfl) (by decide) {holds}"
                )
            else:
                cases.append(
                    f"    · exact {S}.holdsFn_genericValid0 (fn := {SC}.fn_{fid}) (by rfl) (by decide)\n"
                    f"        {holds}"
                )
        # The index past the last function: simp reads the spec's length, and omega closes what
        # it leaves (with two or more functions simp stops at `i + 1 + 1 < 2`).
        cases.append(f"    · simp [{B}] at hi <;> omega")
        holds_proof = (
            f"  have hholds : SolidCore.Spec.Holds {sem_t} c ({valid}) {B} {S}.ctxOfCall ({STEP}) := by\n"
            f"    refine {S}.holds_of_getElem ?_\n    intro i hi\n"
            f"    rcases i with {' | '.join(['_'] * len(idx))} | i\n"
            + "\n".join(cases)
            + "\n"
        )
        allowed_t = f"({S}.bundleAllowed {B} {S}.ctxOfCall)"
        post_t = f"({S}.bundlePost {B} {S}.ctxOfCall ({STEP}))"
        shape_t = f"{S}.Certified {sem_t} c code ({valid}) {allowed_t} {post_t} ({gas})"
        body = (
            holds_proof
            + f"  exact ⟨c, hc, (({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)).certified_of_holds\n"
            f"    (fun _ h => h) hholds⟩\n"
        )
        # Non-vacuity: the first function spec with succeeds-if conditions, on zero words, no
        # value, from the constructor's slots written with 0, must succeed; the same call
        # reverting is rejected by both the postcondition and the allowed statuses.
        wit = g["spec_connect"].get("witness")
        if wit not in idx:
            fail(
                "generic.spec_connect.witness must name a connected function with succeeds-if conditions"
            )
        storage = g["storage"]
        # With constructor arguments, the valid calls' storage depends on the words: each non-vacuity
        # theorem holds for every argument list (its binders), and final.py applies it to the claim's.
        nv_bind = f" ({' '.join(ctor['args'])} : Nat)" if ctor is not None else ""
        nv_app = f" {' '.join(ctor['args'])}" if ctor is not None else ""
        # The witness call is on zero words. Zero words can fail the succeeds-if conditions (a bool
        # argument that must be true), so without constructor arguments the proof falls back to the
        # same call on words 1, which every bool, uint, int and address parameter decodes; a
        # witness the kernel does not accept fails the theorem, and with it the run.
        words_alt, words_thm = "", ""
        wsel, wn = fnd[wit]
        efn = next(
            (e["fn"] for e in shape.get("entries", []) if e.get("sel") == wsel), None
        )
        if ctor is None and efn is not None:
            W = "[" + ", ".join(["1"] * wn) + "]"
            scope = f"⟨{efn}, by simp [{g['fns']}], {W}, rfl, by decide, rfl⟩"
            vcall = (
                f"⟨_, 0, {S}.covers_zeros _, (SolidCore.Refinement.Generic.fullScopeValue_zero _ _ _).2 {scope}⟩"
                if value
                else f"⟨_, {S}.covers_zeros _, {scope}⟩"
            )
            words_alt = f"""
  | exact {S}.nonvacuous_of_succeeds
      (call := ⟨SolidCore.Refinement.Abi.calldata {wsel} {W}, 0, {S}.zeros ({storage})⟩)
      (fs := ({B}).spec.specs[{idx[wit]}]'(by decide)) (args := {W})
      (pre := ⟨fun _ => 0, SolidCore.Spec.Ghost.zero, 0⟩)
      {vcall}
      (List.getElem_mem _)
      (by
        refine ⟨decodes_words {W} (by decide) (by decide) (by rfl)
          (by first | rfl | decide | simp [{B}, SolidCore.Spec.decodeWords, SolidCore.Spec.Ty.ofWord]) 0 _,
          ({S}.slotValue_zeros _).symm, by simp [{S}.ctxOfCall], ?_, ?_⟩ <;>
        spec_sat [{B}])
      (by simp [{B}]) (by spec_sat [{B}])"""
            words_thm = f"""
/-- The precondition's decoding of the stage's call data on any words below §2 ^ 256§. -/
theorem decodes_words {{fs : SolidCore.Spec.FnSpec}} {{sel : Nat}} (ws : List Nat)
    (hws : ∀ a ∈ ws, a < 2 ^ 256) (hsel : sel < 2 ^ 32) (hfs : fs.selector = sel)
    {{args : List Int}} (hd : SolidCore.Spec.decodeWords fs.params ws = some args)
    (v : Nat) (σ : List (Nat × Nat)) :
    SolidCore.Spec.Decodes fs {{ calldata := SolidCore.Refinement.Abi.calldata sel ws, callvalue := v, storage := σ }} args := by
  refine ⟨?_, by rw [{S}.selectorOf_calldata hsel, hfs], ?_⟩
  · show 4 ≤ (SolidCore.Refinement.Abi.calldata sel ws).size
    have := congrArg List.length (SolidCore.Refinement.Dirty.bytes_calldata sel ws)
    simp only [List.length_map, Array.length_toList, List.length_append, EthLib.Base.natToBytes_length] at this
    rw [ByteArray.size, this]
    omega
  · show SolidCore.Spec.decodeWords fs.params (SolidCore.Spec.words
      (((SolidCore.Refinement.Abi.calldata sel ws).data.toList.map (·.toNat)).drop 4)) = some args
    rw [SolidCore.Spec.words_calldata _ hws]
    exact hd

/-- info: 'Certified.{a.name}.Shape.decodes_words' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms decodes_words
""".replace("§", "\u0060")
        nonvac_main = (
            words_thm
            + f"""
/-- **Non-vacuity**: `{wit}` with no value, from the constructor's slots written with 0, on zero
words (or, failing that, on words 1), meets its precondition and its succeeds-if conditions, so the
spec requires it to succeed: the same call reverting is rejected by the exported postcondition and
by the exported allowed statuses. -/
theorem nonvacuous{nv_bind} :
    (∃ (call : SolarTV.Call) (obs : SolarTV.Observable), ({valid}) call ∧ ¬ {post_t} call obs) ∧
      (∃ (call : SolarTV.Call) (obs : SolarTV.Observable), ({valid}) call ∧ obs.success = false ∧
        ¬ {allowed_t} call obs) := by
  first
  | (refine {S}.nonvacuous_of_succeeds ({S}.valid{"" if value else "0"}_of_find ({S}.covers_zeros _) (by decide))
      (List.getElem_mem _) (pre_sat_{wit}{nv_app}) (by simp [{B}]) ?_
     spec_sat [{B}]
     done){words_alt}

/-- info: 'Certified.{a.name}.Shape.nonvacuous' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms nonvacuous
"""
        )
        if shape.get("nonvacuous") != f"Certified.{a.name}.Shape.nonvacuous":
            fail(f"shape.json: nonvacuous must be Certified.{a.name}.Shape.nonvacuous")
        g.setdefault("imports", [])
        # Per-function non-vacuity: for every connected function, its precondition (the spec's
        # requires, under the statement's fixed environment) holds on zero words with no value from
        # the constructor's slots written with 0. One witness does not cover a sibling whose
        # requires is unsatisfiable (or false in the fixed block): each such function fails its
        # theorem here, and with it the run. Fail-closed: a satisfiable precondition that needs other
        # arguments or storage fails too.
        for fid, i in sorted(idx.items(), key=lambda kv: kv[1]):
            fsel, fn_n = fnd[fid]
            nonvac += f"""
/-- **Non-vacuity of §{fid}§'s precondition**: it holds on zero words with no value, from the
constructor's slots written with 0, in the statement's fixed environment. -/
theorem pre_sat_{fid}{nv_bind} :
    let wcall : SolarTV.Call := {{ calldata := SolidCore.Refinement.Abi.calldata {fsel} (List.replicate {fn_n} 0), callvalue := 0, storage := {S}.zeros ({storage}) }}
    SolidCore.Spec.Pre {B} (({B}).spec.specs[{i}]'(by decide))
      ({S}.ctxOfCall wcall) ⟨fun _ => 0, SolidCore.Spec.Ghost.zero, 0⟩ wcall (List.replicate {fn_n} 0) := by
  intro wcall
  spec_pre_zero [{B}]

/-- info: 'Certified.{a.name}.Shape.pre_sat_{fid}' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms pre_sat_{fid}
""".replace("§", "\u0060")
        # The witness's precondition is its pre_sat theorem above.
        sw = shape.get("succeeds_witness")
        if sw is None:
            nonvac += nonvac_main
        elif ctor is not None:
            fail(
                "generic.ctor: the succeeds witness runs the deployment with no arguments; with constructor "
                "arguments the non-vacuity witness is a function with succeeds-if conditions"
            )
        else:
            # No function has succeeds-if conditions: the driver's succeeds witness instead
            # (succeeds_witness.py). The statement's allowed statuses and postcondition are the
            # export's, each with the witness clause; that the witness succeeds is the kernel's
            # evaluation of SolidCore on it (kernel_rfl), and its precondition is its pre_sat.
            try:
                wf, wsel, wn, _, _ = succeeds_witness.check(sw)
                W = succeeds_witness.call_term(sw, g["storage"])
            except ValueError as e:
                fail(f"shape.json: {e}")
            if wf != wit or fnd.get(wit) != (wsel, wn):
                fail(
                    "shape.json: succeeds_witness must be generic.spec_connect.witness, with its selector and arity"
                )
            D = succeeds_witness.domain_term(B, f"{S}.ctxOfCall")
            allowed_w = succeeds_witness.strengthen(
                allowed_t, sw, g["storage"], B, f"{S}.ctxOfCall"
            )
            post_w = succeeds_witness.strengthen(
                post_t, sw, g["storage"], B, f"{S}.ctxOfCall"
            )
            shape_t = f"{S}.Certified (solidCore {sns}.fuel) c code ({valid}) ({allowed_w}) ({post_w}) ({gas})"
            usings = " ".join(
                [
                    f"{sns}.selector_eq",
                    "SolidCore.Verify.VC.mkIdx_eq",
                    *g["spec_connect"].get("using", []),
                ]
            )
            body = (
                holds_proof
                + f"  exact ⟨c, hc, certified_witness (W := {W}) (D := fun call => {D})\n"
                f"    ((({comp}).mono_gas (fun _ => gas_le) (fun _ => by decide)).certified_of_holds\n"
                f"      (fun _ h => h) hholds) (wit_run hc)⟩\n"
            )
            okdef += f"""
/-- A certified contract stays certified when its allowed statuses and postcondition both gain the
clause that a call §W§ from a pre-state in §D§ succeeds, given a successful source run of §W§. -/
theorem certified_witness {{S' : SolarTV.Sem}} {{p : S'.Prog}} {{code' : ByteArray}}
    {{Valid : SolarTV.Call → Prop}} {{A P : SolarTV.Call → SolarTV.Observable → Prop}}
    {{G : SolarTV.Call → Nat}} {{W : SolarTV.Call}} {{D : SolarTV.Call → Prop}}
    (h : {S}.Certified S' p code' Valid A P G)
    (hw : ∃ obs, S'.run p W = some obs ∧ obs.success = true) :
    {S}.Certified S' p code' Valid
      (fun call obs => A call obs ∧ (call = W → D call → obs.success = true))
      (fun call obs => P call obs ∧ (call = W → D call → obs.success = true)) G := by
  have key : ∀ obs, S'.run p W = some obs → obs.success = true := by
    intro obs hr
    obtain ⟨o, ho, hs⟩ := hw
    rw [ho] at hr
    exact Option.some.inj hr ▸ hs
  refine ⟨h.inhabited, h.equiv, fun call hc => ?_, fun call hc obs hr => ?_, h.resources⟩
  · obtain ⟨obs, hr, ha⟩ := h.terminates call hc
    exact ⟨obs, hr, ha, fun hW _ => key obs (hW ▸ hr)⟩
  · exact ⟨h.meets call hc obs hr, fun hW _ => key obs (hW ▸ hr)⟩

/-- Whether SolidCore's run of the witness call §{wit}§ succeeds: evaluated by the kernel below. -/
def wit_ok? : Bool :=
  match {sns}.contract? with
  | .ok c => (SolidCore.Refinement.Source.run {sns}.fuel c {W}).any (·.success)
  | .error _ => false

set_option maxRecDepth 100000 in
kernel_rfl wit_ok_eq wit_ok? true using {usings}

/-- **The witness succeeds**: SolidCore's run of §{wit}§ on zero words with no value, from the
constructor's slots written with 0, returns successfully. -/
theorem wit_run {{c : SolidCore.Solidity.TypeCheck.CheckedContract}} (hc : {sns}.contract? = .ok c) :
    ∃ obs, (solidCore {sns}.fuel).run c {W} = some obs ∧ obs.success = true := by
  have h := wit_ok_eq
  simp only [wit_ok?, hc] at h
  cases hr : SolidCore.Refinement.Source.run {sns}.fuel c {W} with
  | none => rw [hr] at h; simp [Option.any] at h
  | some o => rw [hr] at h; exact ⟨o, hr, h⟩
""".replace("§", chr(96))
            nonvac += f"""
/-- **Non-vacuity**: the witness §{wit}§ on zero words with no value, from the constructor's slots
written with 0, is a valid call meeting its function spec's precondition (§pre_sat_{wit}§), so the
witness clause requires it to succeed: the same call reverting is rejected by the statement's
postcondition and by its allowed statuses. -/
theorem nonvacuous :
    (∃ (call : SolarTV.Call) (obs : SolarTV.Observable), ({valid}) call ∧ ¬ ({post_w}) call obs) ∧
      (∃ (call : SolarTV.Call) (obs : SolarTV.Observable), ({valid}) call ∧ obs.success = false ∧
        ¬ ({allowed_w}) call obs) := by
  have hv : ({valid}) {W} :=
    {S}.valid{"" if value else "0"}_of_find (sel := {wsel}) (n := {wn}) ({S}.covers_zeros _) (by decide)
  have hd : (fun call => {D}) {W} := ⟨_, List.getElem_mem _, _, _, pre_sat_{wit}⟩
  refine ⟨⟨{W}, ⟨false, [], [], fun _ => 0⟩, hv, fun h => ?_⟩,
    ⟨{W}, ⟨false, [], [], fun _ => 0⟩, hv, rfl, fun h => ?_⟩⟩ <;>
    exact Bool.false_ne_true (h.2 rfl hd)

/-- info: 'Certified.{a.name}.Shape.nonvacuous' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms nonvacuous

/-- info: 'Certified.{a.name}.Shape.wit_run' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms wit_run
""".replace("§", chr(96))
        g["imports"] = [
            *g["imports"],
            "Verify.ShapeSpecExport",
            "Verify.ShapeSpecExportTac",
            SC,
        ]
    else:
        fail("kind must be compiled or certified")
    # Negative controls the module proves: the loop checker rejects the bytecode with a jump
    # target moved, an SSTORE dropped (as POP) and an opcode outside the fragment (CREATE) in its
    # place, each by the kernel's evaluation, failing at the walk.
    insns = asm_cert.decode(code)
    mutants = []
    for (pc, op, _), nxt in zip(insns, insns[1:]):  # noqa: RUF007
        if op == 0x60 and nxt[1] in (0x56, 0x57):
            mutants.append(
                ("jump", "a jump target moved", pc + 1, (code[pc + 1] + 1) % 256)
            )
            break
    for pc, op, _ in insns:
        if op == 0x55:
            mutants.append(("sstore", "an SSTORE dropped (as POP)", pc, 0x50))
            mutants.append(
                (
                    "opcode",
                    "an opcode outside the fragment (CREATE) for an SSTORE",
                    pc,
                    0xF0,
                )
            )
            break
    negs = (
        "set_option maxRecDepth 100000 in\n/-- The checker rejects the bytecode with one byte changed: "
        + "; ".join(f"{what} (byte {i})" for _, what, i, _ in mutants)
        + ". -/\ntheorem rejects : ["
        + ", ".join(f"({i}, {b})" for _, _, i, b in mutants)
        + (
            f"].all fun (i, b) => !{L}.checkK {last} (mutant i b) cert maxs kn := by\n  decide +kernel\n\n"
            if known
            else f"].all fun (i, b) => !{L}.checkL {last} (mutant i b) cert maxs := by\n  decide +kernel\n\n"
        )
        if mutants
        else ""
    )
    premises = "".join(f"({e}) →\n    " for e in env)
    intro = f"  intro {binders}\n" if env else ""
    if ctor is not None:
        if env:
            fail("generic.ctor states no env premises")
        args = ctor["args"]
        branches = bool(ctor.get("branches"))
        wit = (shape.get("ctor_returns") or {}).get("witness")
        if branches != (wit is not None):
            fail(
                "shape.json: ctor_returns must be present exactly when the constructor's erasure branches"
            )
        premises = (
            f"∀ ({' '.join(args)} : Nat), "
            + "".join(f"{v} < 2 ^ {w} → " for v, w in zip(args, ctor["widths"]))
            + (
                f"Generic.CtorReturns {sns}.fuel {sns}.contract? [{', '.join(args)}] → "
                if branches
                else ""
            )
            + "\n    "
        )
        intro = (
            f"  intro {' '.join(args)} {' '.join(f'h{i}' for i in range(len(args)))}"
            + (" hR" if branches else "")
            + "\n"
        )
    wit_conj = ""
    if ctor is not None and ctor.get("branches"):
        w = ", ".join(str(x) for x in shape["ctor_returns"]["witness"])
        wit_conj = (
            f"\n/-- The claim, and one argument list on which the constructor returns. -/\n"
            f"theorem published : ({premises}∃ c, {sns}.contract? = .ok c ∧\n      {shape_t}) ∧\n"
            f"    Generic.CtorReturns {sns}.fuel {sns}.contract? [{w}] :=\n"
            f"  ⟨claim, {ns}.ctorReturns_witness⟩\n"
        )
    if known:
        check_text = (
            "\n/-- The constants each block is entered with (tools/certify/asm_cert.py): checkL cannot bound\n"
            "every memory access of this final EVM IR, the checker with constants known across blocks can. -/\n"
            f"def kn : List {L}.Known := {asm_cert.lean_known(inferred)}\n\n"
            "set_option maxRecDepth 100000 in\n"
            "/-- The checker of code with loops and constants known across blocks accepts the exact bytecode\n"
            "for the final EVM IR: one kernel evaluation. -/\n"
            f"theorem check_ok : {L}.checkK {last} code cert maxs kn = true := by\n  decide +kernel\n"
        )
    else:
        check_text = (
            "\nset_option maxRecDepth 100000 in\n"
            "/-- The checker of code with loops accepts the exact bytecode for the final EVM IR: one kernel\n"
            "evaluation of its fast form (the walk on the code's suffixes, which implies the labels' check). -/\n"
            f"theorem check_ok : {L}.checkL {last} code cert maxs = true :=\n  {L}.checkL_of_checkLS (by decide +kernel)\n"
        )
    mods = [
        "Verify.ShapeGeneric",
        *(["Verify.ShapeKnown"] if known else []),
        *(["Verify.Generic.CtorWords"] if ctor is not None else []),
        *(
            ["Verify.Generic.ExpectedArgs"]
            if ctor is not None and kind == "certified"
            else []
        ),
        *(
            ["Verify.Spec.GhostStep"]
            if kind == "certified" and g.get("spec_connect")
            else []
        ),
        *(
            ["Verify.Generic.CtorLoop"]
            if ctor is not None and ctor.get("loops")
            else []
        ),
        *(["Verify.ShapeGenericRuntime"] if runtime else []),
        *(["Verify.Generic.Unroll"] if g.get("unroll") is True else []),
        *(
            ["Verify.Generic.UnrollSpec"]
            if g.get("unroll") is True and g.get("spec_connect")
            else []
        ),
        "SolidCore.Refinement.Solar.AssembleCheckFast",
        g["lowering"],
        f"{a.name}.Proofs.Stages",
        f"{a.name}.gen.{contract}.Bytecode",
        *g.get("imports", []),
    ]
    text = (
        "\n".join(f"import {m}" for m in dict.fromkeys(mods))
        + f"""

-- Generated by solar's tools/certify/shape_gen.py from {a.name}/shape.json and this run's export;
-- do not edit. Untrusted data and composition: the kernel re-derives every claim.

/-!
# {contract}: the proof of the published statement

`published` applies `{S}.compiled{"" if value else "0"}{CK}` to the source check of `{ns}`, solar-tv's backend
stages to `{stages["last"]}` (`{M}.{stages["compose"]}`), the final EVM IR's run within {N} blocks on every
call (the last stage's fuel) and the loop checker on the exact bytecode, with the certificate
tools/certify/asm_cert.py inferred. The gas bound is `gasBoundL cert {N}` = 22100 · ({N} · {bmax}) + {mem}
= {need}, at most the statement's {K}.
-/

namespace Certified.{a.name}.Shape

open SolidCore.Refinement SolidCore.Refinement.Solar SolarTV

/-- The exported runtime bytecode. -/
def code : ByteArray := ⟨({X}.bytecode.map UInt8.ofNat).toArray⟩

/-- The loop checker's certificate (tools/certify/asm_cert.py). -/
def cert : {A}.Cert :=
  {cert}

/-- The highest stack each block is entered with. -/
def maxs : List Nat := {maxs}
{check_text}
/-- The final EVM IR ends within {N} blocks on every call, under the bytecode's oracle. -/
theorem ends (call : Call) : (EVM.Program.run {S}.oracle {last} call {N}).isSome = true :=
  {ends_term(stages, X, S + ".oracle", "    ")}

/-- The bytecode with byte `i` replaced by `b`. -/
def mutant (i b : Nat) : ByteArray := ⟨(({X}.bytecode.set i b).map UInt8.ofNat).toArray⟩

{negs}theorem gas_le : {L}.gasBoundL cert {N} ≤ {K} := by decide +kernel

{okdef}
/-- **What the published statement asks of this module.** -/
theorem {"claim" if wit_conj else "published"} : {premises}∃ c, {sns}.contract? = .ok c ∧
      {shape_t} := by
{intro}  obtain ⟨c, hc⟩ := {okthm}
{start}{body}{wit_conj}
/-- info: 'Certified.{a.name}.Shape.published' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms published
{nonvac}
end Certified.{a.name}.Shape
"""
    )
    text = text.replace("`", chr(96))
    pathlib.Path(a.out).write_text(text)
    if any_route is not None:
        # The caller route "any": the modules final.py's equivalence in every context imports.
        (root / "CtxGas.lean").write_text(any_route[0])
        (root / "AnyCaller.lean").write_text(any_route[1])
    print(
        json.dumps(
            {
                "proof": f"Certified.{a.name}.Shape.published",
                "gas_needed": need,
                "blocks": N,
            }
        )
    )


if __name__ == "__main__":
    main()
