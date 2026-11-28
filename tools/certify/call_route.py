#!/usr/bin/env python3
"""The driver's route for contracts whose functions make one external call each.

A contract whose external functions each make at most one external call, a STATICCALL with no
value and no arguments of a parameter's address that returns one uint256, is certified as
Shapes.OpenFunctional (Verify/ShapeCall.lean): its exact bytecode, at every gas below 2 ^ 256, in
every environment that meets the callee-world assumption (CallEnvOk: in a successful valid run at a
gas below 2 ^ 256, every frame of the code at a
STATICCALL byte whose run goes on to the run's final frame, reached from the start or not, targets an
address outside SolidCore's precompile set 0x01-0x0a, whatever code is there, possibly none, or
ECRECOVER at address 1 with no delegation and at least 3000 gas passed on) against SolidCore's
checked source in some open world that fits and agrees with a MIR oracle (CallWorldOk), on the valid calls
(Generic.CValid: no value, any storage, the target argument not the contract itself and its low 160
bits no address of EthLib's Fusaka precompile set 0x01-0x11 and 0x100), under
AssembleCallPre.EcrecoverAgree. A returned word is the source's on some admitted world's answer, not
necessarily on the answer this environment's callee gives.

What the route writes, beside the generic driver's Source module, stage exports and stage proofs:

* NAME.CallSpec (a statement input): the checked contract (CheckedInput.contract of the frontend's
  source unit), the fuel and the functions (Generic.CFn: selector, word count, target argument);
* NAME.Ctx (asm_ctx.py): the bytes edge, AssembleCallOpen's bytecode_run for bytes whose only calls
  are STATICCALLs;
* NAME.CallProof (the proof): the kernel's evaluation of Shapes.callCheck (the type check, no seeded
  accounts, a constructor that leaves nothing, and Generic.checkC: SolidCore's call tree and the
  symbolic run of the first lowered MIR agree for every function) with the selectors by table, and
  the claim by Shapes.openFunctional_of_check;
* shape.json for final.py (kind open_functional), which writes NAME.Statement and NAME.Final.

Nothing here is trusted: the plan is data the kernel's check re-derives (a wrong target, selector or
count fails the check), and the statement says exactly what is assumed. Contracts outside the
fragment are refused with the reason (Refused), never certified on a weaker statement.
"""

import json
import pathlib
import re
import sys

here = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(here))
import generic
import keccak

FUEL = 4096
MIR_FUEL = 4096

# The opcodes and assembly effects the call route takes, which the generic route refuses: the bytes
# edge (asm_ctx.py's bytecode_run) proves them; the source and MIR stages are the call tree's.
ROUTE_OPCODES = {"STATICCALL", "RETURNDATASIZE", "RETURNDATACOPY", "GAS"}


def route_class(cls):
    """Whether a refusal class of the generic route is one the call route takes on: the external
    calls themselves, the opcodes its bytes edge proves, and the effects of the final EVM IR that
    the generic route's loop checker refuses for them."""
    if cls == "external call":
        return True
    m = re.fullmatch(r"bytecode opcode outside fragment: (\w+)", cls)
    if m:
        return m.group(1) in ROUTE_OPCODES
    return cls in (
        "assembly fragment: effect gas",
        "assembly fragment: effect call",
        "assembly fragment: stack returndatasize",
        "assembly fragment: effect returndatacopy",
        "assembly fragment: effect returndatasize",
    )


class Refused(Exception):
    def __init__(self, step, why):
        super().__init__(f"{step}: {why}")
        self.step = step
        self.why = why


def walk(n):
    if isinstance(n, dict):
        yield n
        for v in n.values():
            yield from walk(v)
    elif isinstance(n, list):
        for v in n:
            yield from walk(v)


def external_calls(fdef):
    """The external calls in a function's body: function calls whose callee is a member of a
    contract-typed or address-typed value."""
    out = []
    for n in walk(fdef.get("body") or {}):
        if n.get("nodeType") != "FunctionCall" or n.get("kind") != "functionCall":
            continue
        e = n.get("expression") or {}
        if e.get("nodeType") != "MemberAccess":
            continue
        ty = (e.get("typeDescriptions") or {}).get("typeString", "")
        base = ((e.get("expression") or {}).get("typeDescriptions") or {}).get(
            "typeIdentifier", ""
        )
        if ty.startswith("function") and (
            " external" in ty or base.startswith("t_address")
        ):
            out.append(n)
    return out


def all_signatures(ast, contracts):
    """Every external function signature of the source unit, with its selector: the type checker's
    selectors, which the proof's table gives the kernel."""
    sigs = {}
    for c in contracts.values():
        for e in c.get("abi", []):
            if e.get("type") == "function":
                sig = f"{e['name']}({','.join(generic.abi_canon(p) for p in e['inputs'])})"
                sigs[sig] = int.from_bytes(keccak.keccak256(sig.encode())[:4], "big")
    return sorted(sigs.items())


def plan(ast, contracts, contract, natspec):
    """The call route's plan of CONTRACT: its functions with their selector, word count and the
    argument their one external call calls (or None), and every signature of the unit."""
    if natspec:
        raise Refused(
            "spec",
            "the call route states equivalence and termination only (Shapes.OpenFunctional with no "
            "postcondition); a NatSpec specification of a contract with external calls is not stated yet",
        )
    cdef = next(
        (
            n
            for n in ast.get("nodes", [])
            if n.get("nodeType") == "ContractDefinition" and n.get("name") == contract
        ),
        None,
    )
    if cdef is None:
        raise Refused("contract", f"no contract {contract} in the source")
    if len(cdef.get("linearizedBaseContracts", [])) != 1:
        raise Refused("contract", "inheritance is not taken by the call route yet")
    fns = []
    for e in contracts[contract]["abi"]:
        if e["type"] != "function":
            continue
        sig = f"{e['name']}({','.join(generic.abi_canon(p) for p in e['inputs'])})"
        sel = int.from_bytes(keccak.keccak256(sig.encode())[:4], "big")
        for p in e["inputs"]:
            if p["type"] not in ("address", "uint256"):
                raise Refused(
                    "abi",
                    f"{sig}: parameter {p['type']} is not a word the route takes (address or uint256)",
                )
        fdef = next(
            (
                n
                for n in cdef.get("nodes", [])
                if n.get("nodeType") == "FunctionDefinition"
                and n.get("functionSelector") == f"{sel:08x}"
            ),
            None,
        )
        if fdef is None:
            raise Refused(
                "abi",
                f"{sig}: not a function of {contract} (a getter or an inherited function)",
            )
        calls = external_calls(fdef)
        target = None
        if len(calls) > 1:
            raise Refused(
                "calls",
                f"{sig}: {len(calls)} external calls; the call tree covers one per path",
            )
        if calls:
            call = calls[0]
            e2 = call["expression"]
            ty = (e2.get("typeDescriptions") or {}).get("typeString", "")
            if e2.get("memberName") in (
                "call",
                "delegatecall",
                "staticcall",
                "transfer",
                "send",
            ):
                raise Refused(
                    "calls",
                    f"{sig}: a low-level .{e2.get('memberName')}; the route takes calls of interface functions",
                )
            if " view " not in ty and not ty.endswith(" view"):
                raise Refused(
                    "calls",
                    f"{sig}: the call is not a view function's (a STATICCALL): a CALL can reenter, and the "
                    "route states no reentrancy assumption yet",
                )
            if call.get("arguments"):
                raise Refused(
                    "calls",
                    f"{sig}: the call has arguments; the route erases selector-only calls",
                )
            if not re.search(r"returns \(uint256\)$", ty):
                raise Refused(
                    "calls",
                    f"{sig}: the call returns {ty.split('returns', 1)[-1].strip() or 'nothing'}, not one uint256",
                )
            base = e2.get("expression") or {}
            params = [
                p["id"] for p in (fdef.get("parameters") or {}).get("parameters", [])
            ]
            if (
                base.get("nodeType") != "Identifier"
                or base.get("referencedDeclaration") not in params
            ):
                raise Refused("calls", f"{sig}: the call's target is not a parameter")
            target = params.index(base["referencedDeclaration"])
        fns.append({"sig": sig, "sel": sel, "n": len(e["inputs"]), "target": target})
    if not fns:
        raise Refused("abi", "the contract has no external functions")
    if all(f["target"] is None for f in fns):
        raise Refused(
            "calls", "no function makes an external call (the generic route applies)"
        )
    return {"fns": fns, "sigs": all_signatures(ast, contracts)}


def cfn(f):
    t = "none" if f["target"] is None else f"(some {f['target']})"
    return f"⟨{hex(f['sel'])}, {f['n']}, {t}⟩"


def spec_module(name, contract, p):
    fns = ", ".join(cfn(f) for f in p["fns"])
    return f"""-- Generated by solar's tools/certify/call_route.py; do not edit. A statement input.
import {name}.Source
import Verify.ShapeCall

/-! The inputs of {contract}'s statement on the call route: SolidCore's checked contract (the type
checker over the solc-AST frontend's source unit), its fuel, and the functions the statement covers,
each with its selector, its number of argument words and the argument its external call calls. -/

namespace Certified.{name}.CallSpec

/-- SolidCore's checked {contract}. -/
def contract? : Except SolidCore.Solidity.TypeCheck.TypeError SolidCore.Solidity.TypeCheck.CheckedContract :=
  SolidCore.Solidity.TypeCheck.CheckedInput.contract Certified.{name}.Src.importedSourceUnit {json.dumps(contract)}

/-- SolidCore's statement fuel. -/
def fuel : Nat := {FUEL}

/-- The functions: {", ".join(f["sig"] + (f" (calls argument {f['target']})" if f["target"] is not None else "") for f in p["fns"])}. -/
def fns : List SolidCore.Refinement.Generic.CFn := [{fns}]

end Certified.{name}.CallSpec
"""


def proof_module(
    name, contract, p, gen_module, export, stages_module, stages_thm, ctx_module
):
    table = generic.kernel_table(
        *generic.SELECTOR_TABLE, [(s, hex(v)) for s, v in p["sigs"]]
    ).replace("§", "\x60")
    f0, *rest = p["fns"]
    rest_l = "[" + ", ".join(cfn(f) for f in rest) + "]"
    return f"""-- Generated by solar's tools/certify/call_route.py; do not edit.
import {name}.CallSpec
import {gen_module}.Stage0
import {stages_module}
import {ctx_module}
import SolidCore.Refinement.KernelTable
import Verify.VC.KernelIdx

/-! {contract} on the call route: the kernel's check of the contract (Shapes.callCheck) and the claim
of the statement (Shapes.openFunctional_of_check). -/

namespace Certified.{name}.CallProof

open SolidCore.Refinement SolidCore.Refinement.Generic SolidCore.Refinement.Shapes
open SolidCore.Refinement.Solar

{table}
/-- The kernel's check of {contract} on the call route. -/
def check : Bool :=
  callCheck Certified.{name}.CallSpec.contract? Certified.{name}.CallSpec.fuel {MIR_FUEL} {export}.stage0
    Certified.{name}.CallSpec.fns

set_option maxRecDepth 100000 in
kernel_rfl check_eq check true using selector_eq SolidCore.Verify.VC.mkIdx_eq

theorem check_eq' : callCheck Certified.{name}.CallSpec.contract? Certified.{name}.CallSpec.fuel {MIR_FUEL}
    {export}.stage0 ({cfn(f0)} :: {rest_l}) = true := check_eq

/-- **The claim**: under EcrecoverAgree, {contract}'s exact bytecode in every environment that meets the
callee-world assumption (CallEnvOk), against SolidCore's checked {contract} in some admitted open
world (CallWorldOk), not necessarily the one this environment's callee computes. -/
theorem claim (h : AssembleCallPre.EcrecoverAgree) :
    ∃ c, Certified.{name}.CallSpec.contract? = .ok c ∧
      OpenFunctional Certified.{name}.CallSpec.fuel c ⟨({export}.bytecode.map UInt8.ofNat).toArray⟩
        (CallEnvOk Certified.{name}.CallSpec.fns ⟨({export}.bytecode.map UInt8.ofNat).toArray⟩)
        CallWorldOk CallWorldOk (CValid Certified.{name}.CallSpec.fns) (fun _ _ _ => True) (fun _ _ _ => True) :=
  openFunctional_of_check check_eq' (fun o => ({stages_thm} o).mono fun _ _ => trivial)
    (fun env hwf gas hg call hv hr => by
      obtain ⟨o, W, a1, a2, a3, a4, a5, a6⟩ :=
        {export}.Ctx.bytecode_run (CValid Certified.{name}.CallSpec.fns) h env hwf gas hg call hv hr
      exact ⟨o, W, a1, a2, a3, a4, a5, a6⟩)

/-- info: 'Certified.{name}.CallProof.claim' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms claim

end Certified.{name}.CallProof
"""


def shape(name, contract, p, export_ns):
    ns = f"Certified.{name}.CallSpec"
    return {
        "kind": "open_functional",
        "contract": f"{ns}.contract?",
        "fuel": f"{ns}.fuel",
        "valid": f"SolidCore.Refinement.Generic.CValid {ns}.fns",
        "allowed": "fun _ _ _ => True",
        "post": "fun _ _ _ => True",
        "vacuity": "no specification: the call route states equivalence and termination (any status) in every "
        "admitted world, with no postcondition",
        "spec": "none: no specification requested (the call route states equivalence and termination)",
        "env": ["SolidCore.Refinement.Solar.AssembleCallPre.EcrecoverAgree"],
        "env_ok": f"SolidCore.Refinement.Shapes.CallEnvOk {ns}.fns Certified.{name}.Final.code",
        "wide": "SolidCore.Refinement.Shapes.CallWorldOk",
        "admit": "SolidCore.Refinement.Shapes.CallWorldOk",
        "spec_modules": [f"{name}.CallSpec", "Verify.ShapeCall"],
        "proof_module": f"{name}.CallProof",
        "proof": f"Certified.{name}.CallProof.claim",
        "export_ns": export_ns,
        "excluded": [
            "resources: no gas bound (a callee may spend any gas it is forwarded)",
            "runs at a gas of 2 ^ 256 or more: OpenFunctional and CallEnvOk quantify over gas below 2 ^ 256",
            (
                "the callee's answer: a returned word matches the source on some admitted world's answer "
                "(CallWorldOk), not necessarily the answer this environment's actual callee gives "
                "(Shapes.OpenFunctional.equiv is existential in the world)"
            ),
            (
                "calls whose target argument is the contract itself, or whose low 160 bits are an address "
                "of EthLib's Fusaka precompile set, 0x01-0x11 and 0x100 (Generic.CValid)"
            ),
            (
                "environments in which, in a successful valid run at a gas below 2 ^ 256, a frame of the code at a STATICCALL byte "
                "whose run goes on to the run's final frame (reached from the start or not) targets an "
                "address of SolidCore's precompile set 0x01-0x0a other than ECRECOVER at address 1 with no "
                "delegation there and at least 3000 gas passed on (CallEnvOk); "
                "CallEnvOk asks nothing of the code at a target outside 0x01-0x0a, which may be empty or a "
                "delegation; for ECRECOVER (address 1) it asks that the code there, if any, is no delegation"
            ),
        ],
    }


def stages_theorem(stages_text):
    """The final stage theorem certify.py wrote (from the first lowered MIR to the final EVM IR)."""
    ns = re.search(r"^namespace (\S+)", stages_text, re.MULTILINE)
    th = re.search(r"^theorem (\w+_mir_to_evmir) ", stages_text, re.MULTILINE)
    if not ns or not th:
        raise Refused(
            "stages",
            "certify.py's Stages.lean states no stage from the first lowered MIR to the final EVM IR",
        )
    return f"{ns.group(1)}.{th.group(1)}"
