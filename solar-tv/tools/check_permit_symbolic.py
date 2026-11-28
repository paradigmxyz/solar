"""Prove the pinned WETH permit rewrite for symbolic calldata and journals."""

import argparse
import json
from pathlib import Path

from check_call_budget_profiles import fixtures
from check_gas_refinement import FORK, digest
from check_permit_abi import REVERT, inspect
from validator import audit, entry_proof, native, world
from validator.call_budget import decode_runtime
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.Transforms.PermitRefinement"
TIMEOUT = 360

HEADER = """import SolarTV.EVMIR.Transforms.PermitRefinement
import SolarTV.State.MemoryLaws
import EvmRules.Bits

open SolarTV EvmRules Execution EVM.State EVM.ERC20Layout
set_option maxRecDepth 10000
set_option maxErrors 25
set_option maxHeartbeats 2500000
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
"""
WORD_MASK = (1 << 256) - 1

binary = {
    "add": lambda a, b: (a + b) & WORD_MASK,
    "sub": lambda a, b: (a - b) & WORD_MASK,
    "and": lambda a, b: a & b,
    "or": lambda a, b: a | b,
    "xor": lambda a, b: a ^ b,
    "shr": lambda a, b: b >> a if a < 256 else 0,
    "shl": lambda a, b: (b << a) & WORD_MASK if a < 256 else 0,
    "lt": lambda a, b: int(a < b),
    "gt": lambda a, b: int(a > b),
    "eq": lambda a, b: int(a == b),
}
inputs = {
    4: "owner",
    36: "spender",
    68: "amount",
    100: "deadline",
    132: "v",
    164: "r",
    196: "s",
}
fields = "(env : World.Environment) (journal : Journal) (block : Execution.Block)"
args = "env journal block"
args += " selected large zeroValue ownerWidth spenderWidth vWidth ordinary timely"
guards = """(selected : Evm.shr 224 (readWord env.input 0) = 3573918927)
    (large : 228 ≤ (BitVec.ofNat 256 env.input.length).toNat)
    (zeroValue : env.value = 0)
    (ownerWidth : Evm.shr 160 (readWord env.input 4) = 0)
    (spenderWidth : Evm.shr 160 (readWord env.input 36) = 0)
    (vWidth : Evm.gt (readWord env.input 132) 255 = 0)
    (ordinary : Evm.iszero (Evm.or (Evm.xor (readWord env.input 36) 180847076211518657644945212059388835) (Evm.iszero (Evm.not (readWord env.input 68)))) = 0)
    (timely : Evm.lt (readWord env.input 100) (environmentValue (cfg block) 66 0) = 0)"""


# Timestamp takes no arguments in the execution model.
def ln(items):
    return "[" + ", ".join(map(str, items)) + "]"


def defs(arr):
    groups = []
    i = 0
    while i < len(arr):
        item = arr[i]
        if isinstance(item, int):
            j = i + 1
            while j < len(arr) and isinstance(arr[j], int):
                j += 1
            groups.append(ln(arr[i:j]))
        else:
            word, offset = item
            j = i + 1
            while j < len(arr) and arr[j] == (word, offset + j - i):
                j += 1
            v = f"(wordBytes {word})"
            if offset:
                v = f"({v}.drop {offset})"
            if offset + j - i < 32:
                v = f"({v}.take {j - i})"
            groups.append(v)
        i = j
    return " ++ ".join(groups) if groups else "[]"


def putword(arr, off, val):
    if isinstance(val, int):
        arr[off : off + 32] = list(val.to_bytes(32, "big"))
    else:
        arr[off : off + 32] = [(val, i) for i in range(32)]


def wordat(arr, off):
    bits = arr[off : off + 32]
    assert len(bits) == 32
    if all(isinstance(x, int) for x in bits):
        return int.from_bytes(bytes(bits), "big")
    w, i = bits[0]
    assert i == 0 and bits == [(w, i) for i in range(32)], bits
    return w


def proof_source(side, runtime, table, configuration, paths, markers):
    sample, npc, apc, stop = markers
    phases = (
        "toRecovery",
        "toNonce",
        "toAllowance",
        "toStop",
        "toFailedRevert",
        "toFailedStore",
    )
    cuts = [
        (sample, "recovery", None, 90),
        (npc, "sstore", None, 85),
        (apc, "sstore", None, 85),
        (stop, "stop", None, 0),
    ]
    route = [
        row
        for name, cut in zip(phases[:4], cuts, strict=True)
        for row in [*paths[name], cut]
    ]
    route += [
        (0, "beginFailure", None, 0),
        *paths["toRevert"],
        (REVERT, "failRevert", None, 0),
        (0, "beginFailure", None, 0),
        *paths["toNonce"],
        (npc, "failStore", None, 85),
    ]
    inc = entry_proof.image_definitions(runtime)
    prologue = (
        HEADER
        + f"\nnamespace Weth{side}\n"
        + inc
        + configuration
        + f"""
def cfg (block : Execution.Block) : Config := {{tvWorldConfig with block}}
theorem runtimeSize : code.size = {len(runtime)} := by decide +kernel
theorem readActive (memory : List Byte) (offset count : Nat)
    (active : offset+count ≤ memory.length) :
    readBytes memory offset count = (memory.drop offset).take count := by
  apply List.ext_getElem?
  intro i
  by_cases h : i < count
  · have present : offset+i < memory.length := by omega
    simp [readBytes, h, List.getElem?_take, List.getElem?_drop, List.getElem?_eq_getElem present]
  · simp [readBytes, h, List.getElem?_take]
theorem loadActive (memory : List Byte) (offset : Nat) (value : Word)
    (matched : readBytes memory offset 32 = wordBytes value) : readWord memory offset = value := by
  rw [readWord, matched, ← BitVec.flattenList_eq_flattenListFast]
  exact flatten_wordBytes value
abbrev calldataSize (env : World.Environment) : Word := BitVec.ofNat 256 env.input.length
"""
        + "\n".join(
            f"abbrev {name} (env : World.Environment) : Word := readWord env.input {at}"
            for at, name in inputs.items()
        )
        + "\n"
    )
    mem = "[]"
    data = []
    wc = 0
    memory_name = ""
    stack = []
    j = "journal"
    code = ""
    ready = []
    hashes = 0
    last = 0
    from_frame = "(frame code env 0 [] [])"
    from_journal = "journal"
    ret = None
    failure = None
    recovery_start = None
    fail_cond = "(Evm.sub (owner env) (hash5 env journal block))"
    fail_steps = len(paths["toRevert"])

    def extra_binders():
        return (
            f" (mismatch : {fail_cond} {'≠' if failure == 'revert' else '='} 0)"
            if failure
            else ""
        )

    def render_frame(pc, stack, mem):
        raw = f"(frame code env {pc} {ln(stack)} ({mem}))"
        return raw if ret is None else f"({{ {raw} with returnData := {ret} }} : Frame)"

    def accumulate(name, final_frame, final_journal):
        price = (
            " + (".join(str(d) for _, d in ready)
            + " + 0"
            + ")" * max(len(ready) - 1, 0)
        )
        total = sum(d for _, d in ready if isinstance(d, int))
        dynamic = [str(d) for _, d in ready if not isinstance(d, int)]
        normalized = " + ".join([str(total), *dynamic])
        writable = " (writable : env.isStatic = false)" if name == "toStop" else ""
        extra_args = (" mismatch" if failure else "") + (
            " writable" if writable else ""
        )
        earlier = (
            from_journal + " " + from_frame + " " + final_journal + " " + final_frame
        )
        if len(dynamic) > 1:
            raise ValueError("unexpected additional priced load in the permit route")
        if dynamic:
            charge_terms = price.replace(dynamic[0], "load")
            check = f"private theorem {name}Price (load : Nat) : ({charge_terms}) = {total}+load := by omega"
            instantiate = f"({name}Price {dynamic[0]})"
        else:
            check = f"private theorem {name}Price : ({price}) = {total} := by decide"
            instantiate = f"{name}Price"
        theorem = f"""

{check}
def {name}Debit {fields} : Nat := {normalized}
private theorem {name}Raw {fields} {guards}{extra_binders()}{writable} :
    MeteredPrefix (cfg block) {earlier} {len(ready)} ({price}) := by
"""
        for step, _ in ready:
            theorem += f"  refine .step ({step} {args}{' mismatch' if failure else ''}{' writable' if name == 'toStop' and step == ready[-1][0] else ''}) ?_\n"
        theorem += f"""  exact .done _ _
theorem {name} {fields} {guards}{extra_binders()}{writable} :
    MeteredPrefix (cfg block) {earlier} {len(ready)} ({name}Debit env journal block) := by
  have checked := {name}Raw {args}{extra_args}
  rw [{instantiate}] at checked
  exact checked
"""
        return theorem

    for idx, (pc, op, imm, byte) in enumerate(route):
        next_pc = route[idx + 1][0] if idx + 1 < len(route) else stop
        frame = render_frame(pc, stack, mem)
        prev = j
        if op == "beginFailure":
            failure = (
                "revert"
                if route[idx + 1 : idx + 1 + len(paths["toRevert"])]
                == paths["toRevert"]
                else "store"
            )
            assert recovery_start is not None
            recovery_tail, before_response, mem, wc, j = recovery_start
            stack = [0, *recovery_tail]
            data = before_response.copy()
            memory_name = f"m{wc}"
            ret = "[]"
            from_frame = render_frame(next_pc, stack, mem)
            from_journal = j
            continue
        if op in ("recovery", "sstore", "stop", "failRevert", "failStore"):
            name = phases[last]
            code += accumulate(name, frame, j)
            ready = []
            last += 1
        if op == "recovery":
            # Bind the bytes prepared by the actual prefix to recovery at address one.
            assert stack[:5] == [1, 0, 128, 32, 32], stack
            payload = defs(data[:128])
            code += f"""

def recoveryFrame {fields} : Frame := {frame}
def recoveryWorld {fields} : Journal := {j}
def payload {fields} : List Byte := {payload}
theorem recoveryInput {fields} :
    readBytes (recoveryFrame env journal block).memory 0 128 = payload env journal block := by
  change readBytes ({mem}) 0 128 = _
  rw [readActive _ _ _ (by simp [m{wc}])]
  simp [m{wc},payload,List.take_append,List.take_of_length_le,List.drop_eq_nil_of_le]
def recoverySite {fields} (empty : (account journal 1).code = []) (depth : env.depth < 1024) :
    EVM.PermitRecovery.Site (cfg block) (recoveryWorld env journal block)
      (recoveryFrame env journal block) where
  inputStart := 0
  inputSize := 128
  outStart := 32
  outSize := 32
  tail := {ln(stack[5:])}
  fork := rfl
  known := rfl
  gasSchema := rfl
  callSchema := rfl
  gasOp := by change code.bytes[{sample}]? = some 90; rw [← CodeChunks.get_eq]; decide +kernel
  callOp := by change code.bytes[{sample + 1}]? = some 250; rw [← CodeChunks.get_eq]; decide +kernel
  shape := rfl
  room := by change {len(stack) - 5}+5 < 1024; decide
  depth := by exact depth
  empty := empty
  input := by simp [recoveryFrame,frame,expand,requiredWords,memoryWords,m{wc},memoryLimit]
  output := by simp [recoveryFrame,frame,expand,requiredWords,memoryWords,m{wc},memoryLimit]
"""
            site = "(recoverySite env journal block empty depth)"
            recovery_tail = stack[5:]
            before_response = data.copy()
            recovery_memory = mem
            recovery_mem_idx = wc
            putword(data, 32, "(owner env)")
            response = f"m{wc + 1}"
            ret = "(wordBytes (owner env))"
            code += f"def {response} {fields} : List Byte := {defs(data)}\n"
            orig = mem
            mem = f"({response} env journal block)"
            stack = [1, *stack[5:]]
            j = f"(warmAddress {j} 1)"
            from_journal = j
            recovery_start = (
                recovery_tail,
                before_response,
                recovery_memory,
                recovery_mem_idx,
                j,
            )
            from_frame = render_frame(next_pc, stack, mem)
            code += f"""

theorem returned {fields} (empty : (account journal 1).code = []) (depth : env.depth < 1024)
    (recover : Precompiles.Signatures.recover (payload env journal block) = wordBytes (owner env)) :
    {site}.returned = {from_frame} := by
  have input := recoveryInput env journal block
  simp only [EVM.PermitRecovery.Site.returned,recoverySite]
  change ({{ (recoveryFrame env journal block) with
    pc := {next_pc}
    stack := {ln(stack)}
    returnData := Precompiles.Signatures.recover (readBytes ({orig}) 0 128)
    memory := writeBytes ({orig}) 32
      ((Precompiles.Signatures.recover (readBytes ({orig}) 0 128)).take 32) }} : Frame) = _
  change readBytes ({orig}) 0 128 = _ at input
  rw [input, recover]
  simp [recoveryFrame,frame,{response},m{wc},writeBytes,List.take_append,List.drop_append,List.take_of_length_le,List.drop_eq_nil_of_le]
"""
            wc += 1
            memory_name = response
            continue
        if op in ("sstore", "failStore"):
            slot, value = stack[:2]
            stack = stack[2:]
            store = (
                "failedStore"
                if op == "failStore"
                else "nonceStore"
                if pc == npc
                else "allowanceStore"
            )
            # The proof reflects the emitted SSTORE without assuming its sentry is its debit.
            code += f"""

def {store} {fields} (writable : env.isStatic = false) :
    EVM.PermitRecovery.Store (cfg block) {j} {frame} code where
  slot := {slot}
  value := {value}
  tail := {ln(stack)}
  image := rfl
  opcode := by change code.get? {pc} = some 85; decide +kernel
  fork := rfl
  schema := rfl
  writable := writable
  inside := by change {pc} < code.size; rw [runtimeSize]; decide
  shape := rfl
  height := by change {len(stack)} ≤ 1024; decide
"""
            j = f"(storeSlot (cfg block) {j} env.address {slot} {value})"
            from_journal = j
            from_frame = render_frame(next_pc, stack, mem)
            continue
        if op == "stop":
            code += f"""

def exitFrame {fields} : Frame := {frame}
def exitWorld {fields} : Journal := {j}
theorem halt {fields} (gas : Nat) :
    instruction (cfg block) (exitWorld env journal block) {{ (exitFrame env journal block) with gas }} =
      .ok (.done ⟨.success,[],exitWorld env journal block,gas,0⟩) := by
  apply EVM.FlashRepayment.stop
  · change code.bytes[{stop}]? = some 0; rw [← CodeChunks.get_eq]; decide +kernel
  · rfl
  · change {len(stack)} ≤ 1024; decide
"""
            continue
        if op == "failRevert":
            continue
        info = table[byte]["forks"]["cancun"]
        ni, no = table[byte]["stack"]
        xs, rest = stack[:ni], stack[ni:]
        cost = info["base_gas"]
        facts = []
        simp = []

        def assert_eq(lhs, rhs, tactic, *, facts=facts, rewrites=simp):
            name = f"h{len(facts)}"
            facts.append(f"  have {name} : {lhs} = {rhs} := by\n    {tactic}")
            rewrites.append(name)

        if imm is not None:
            if byte != 95:
                assert_eq(f"code.immediate {pc} {byte - 95}", imm, "decide +kernel")
            stack = [imm, *stack]
        elif op.startswith("dup"):
            stack = [stack[byte - 128], *stack]
        elif op.startswith("swap"):
            i = byte - 143
            stack[0], stack[i] = stack[i], stack[0]
        elif op in binary or op in {"not", "iszero"}:
            commuted = (
                op == "and" and not isinstance(xs[0], int) and isinstance(xs[1], int)
            )
            if commuted:
                original = xs.copy()
                xs = list(reversed(xs))
                assert_eq(
                    f"(Evm.and {' '.join(map(str, original))})",
                    f"(Evm.and {' '.join(map(str, xs))})",
                    "exact BitVec.and_comm _ _",
                )
            term = f"(Evm.{op} {' '.join(map(str, xs))})"
            if all(isinstance(x, int) for x in xs):
                n = (
                    binary[op](*xs)
                    if op in binary
                    else (int(xs[0] == 0) if op == "iszero" else WORD_MASK ^ xs[0])
                )
                assert_eq(term, n, "decide +kernel")
            elif term == "(Evm.shr 224 (readWord env.input 0))":
                n = 3573918927
                simp.append("selected")
            elif term in (
                "(Evm.lt (calldataSize env) 4)",
                "(Evm.lt (calldataSize env) 228)",
            ):
                n = 0
                assert_eq(
                    term,
                    n,
                    "have bound : ¬ (calldataSize env).toNat < "
                    + str(xs[1])
                    + " := by change 228 ≤ (calldataSize env).toNat at large; omega\n    simpa [Evm.lt, BitVec.ult] using bound",
                )
            elif term in (
                "(Evm.shr 160 (owner env))",
                "(Evm.shr 160 (spender env))",
                "(Evm.gt (v env) 255)",
            ):
                n = 0
                simp.append(
                    {
                        "(Evm.shr 160 (owner env))": "ownerWidth",
                        "(Evm.shr 160 (spender env))": "spenderWidth",
                        "(Evm.gt (v env) 255)": "vWidth",
                    }[term]
                )
            elif term == "(Evm.lt (deadline env) (environmentValue (cfg block) 66 0))":
                n = 0
                simp.append("timely")
            elif op == "sub" and xs[0] == xs[1]:
                n = 0
                simp.append("Evm.sub")
            elif op == "or" and (0 in xs):
                n = xs[1] if xs[0] == 0 else xs[0]
                simp.append("Evm.or")
            elif op == "and" and xs in [
                [(1 << 160) - 1, "(owner env)"],
                [(1 << 160) - 1, "(spender env)"],
                [255, "(v env)"],
            ]:
                n = xs[1]
                if xs[0] == 255:
                    assert_eq(term, n, "apply lowBits8\n    exact vWidth")
                else:
                    assert_eq(
                        term,
                        n,
                        "apply lowBits160\n    exact "
                        + ("ownerWidth" if n == "(owner env)" else "spenderWidth"),
                    )
            else:
                n = term
            stack = [n, *rest]
        elif op in ["jump", "jumpi"]:
            dst = xs[0]
            if next_pc == dst:
                facts.append(
                    f"  have destination : {dst} ∈ code.jumps 0 := by decide +kernel"
                )
                simp.append("destination")
            if op == "jumpi":
                cond = xs[1]
                if not isinstance(cond, int):
                    if cond == "(calldataSize env)":
                        facts.append(
                            "  have hcond : calldataSize env ≠ 0 := by\n    intro zero\n    have impossible : (calldataSize env).toNat = 0 := by simp [zero]\n    change 228 ≤ (calldataSize env).toNat at large\n    omega"
                        )
                        simp.append("hcond")
                    else:
                        if failure:
                            assert cond == fail_cond, cond
                            simp.append("mismatch")
                        else:
                            assert next_pc == pc + 1, (pc, cond)
                            assert "180847076211518657644945212059388835" in cond, cond
                            assert_eq(
                                cond,
                                0,
                                "first | exact ordinary | simpa only [Evm.or, Evm.xor, BitVec.or_comm, BitVec.xor_comm] using ordinary",
                            )
            stack = rest
        elif op == "jumpdest":
            pass
        elif op == "pop":
            stack = rest
        elif op == "returndatasize":
            assert ret is not None
            stack = [0 if failure else 32, *rest]
        elif op == "callvalue":
            simp.append("zeroValue")
            stack = [0, *rest]
        elif op == "calldatasize":
            stack = ["(calldataSize env)", *rest]
        elif op == "calldataload":
            n = (
                f"({inputs[xs[0]]} env)"
                if xs[0] in inputs
                else f"(readWord env.input {xs[0]})"
            )
            stack = [n, *rest]
        elif op in {"timestamp", "chainid"}:
            stack = [f"(environmentValue (cfg block) {byte} 0)", *rest]
            facts.append(
                f"  have context : ∀ a, environmentValue (cfg block) {byte} a = environmentValue (cfg block) {byte} 0 := by intro a; rfl"
            )
            simp.append("context")
        elif op == "address":
            stack = ["(env.address.setWidth 256)", *rest]
        elif op in {"mstore", "mload", "keccak256"}:
            off = xs[0]
            count = xs[1] if op == "keccak256" else 32
            assert all(isinstance(a, int) for a in (off, count)), (pc, op, xs)
            grown = max(len(data), ((off + count + 31) // 32) * 32)
            cost += 3 * (grown - len(data)) // 32
            if op == "keccak256":
                cost += 6 * ((count + 31) // 32)
            assert_eq(
                f"({mem} : List Byte).length",
                len(data),
                f"simp [{memory_name}]" if wc else "rfl",
            )
            simp.extend(
                [
                    "withMemory",
                    "memoryCost",
                    "memoryCharge",
                    "memoryWords",
                    "requiredWords",
                    "expand",
                    "memoryLimit",
                ]
            )
            if op == "mstore":
                extension = grown - len(data)
                data.extend([0] * (grown - len(data)))
                putword(data, off, xs[1])
                new = f"m{wc + 1}" if not failure else f"failedMemory{idx}"
                code += f"def {new} {fields} : List Byte := {defs(data)}\n"
                args0 = "env journal block"
                nxt = f"({new} {args0})"
                stack = rest
                # Discharge memory normalization once per changed write.
                constant = ""
                if isinstance(xs[1], int):
                    constant = f"h{len(facts)}"
                    facts.append(
                        f"  have {constant} : wordBytes {xs[1]} = {ln(xs[1].to_bytes(32, 'big'))} := by decide +kernel"
                    )
                assert_eq(
                    f"writeBytes (({mem}) ++ List.replicate {extension} 0) {off} (wordBytes {xs[1]})",
                    nxt,
                    f"simp [writeBytes, {new}"
                    + (f", {memory_name}" if wc else "")
                    + ", List.take_append, List.drop_append, List.drop_drop, List.take_take, List.take_drop, List.take_of_length_le, List.drop_eq_nil_of_le"
                    + (f", {constant}" if constant else "")
                    + "] <;> rfl",
                )
                mem = nxt
                wc += 1
                memory_name = new
            elif op == "mload":
                assert grown == len(data)
                n = wordat(data, off)
                if isinstance(n, int):
                    proof = f"rw [readActive _ _ _ (by simp [{memory_name}])]; simp [{memory_name}, wordBytes] <;> rfl"
                else:
                    proof = f"rw [readActive _ _ _ (by simp [{memory_name}])]; simp [{memory_name}, List.drop_append, List.take_append, List.take_of_length_le, List.drop_eq_nil_of_le]"
                k = f"h{len(facts)}"
                facts.append(
                    f"  have {k} : readWord ({mem}) {off} = {n} := by\n    apply loadActive\n    {proof}"
                )
                simp.append(k)
                stack = [n, *rest]
            else:
                assert grown == len(data)
                chunk = defs(data[off : off + count])
                assert_eq(
                    f"readBytes ({mem}) {off} {count}",
                    f"({chunk})",
                    f"rw [readActive _ _ _ (by simp [{memory_name}])]; simp [{memory_name}, List.drop_append, List.take_append, List.take_drop, List.take_take, List.drop_drop, List.take_of_length_le, List.drop_eq_nil_of_le]",
                )
                hashed = f"hash{hashes + 1}"
                hashes += 1
                code += f"def {hashed} {fields} : Word := Keccak.hash ({chunk})\n"
                simp.append(hashed)
                stack = [f"({hashed} env journal block)", *rest]
        elif op == "log3":
            off, count, *topics = xs
            assert (
                isinstance(off, int)
                and isinstance(count, int)
                and off + count <= len(data)
            )
            cost += info["dynamic_gas"] * count
            chunk = defs(data[off : off + count])
            assert_eq(f"({mem} : List Byte).length", len(data), f"simp [{memory_name}]")
            assert_eq(
                f"readBytes ({mem}) {off} {count}",
                f"({chunk})",
                f"rw [readActive _ _ _ (by simp [{memory_name}])]; simp [{memory_name}, List.drop_append, List.take_append, List.take_drop, List.take_take, List.drop_drop, List.take_of_length_le, List.drop_eq_nil_of_le]",
            )
            j = f"(log {j} env.address {ln(topics)} ({chunk}))"
            stack = rest
            simp.extend(
                [
                    "log",
                    "withMemory",
                    "memoryCharge",
                    "memoryCost",
                    "expand",
                    "requiredWords",
                    "memoryWords",
                    "memoryLimit",
                    "writable",
                ]
            )
        elif op == "sload":
            slot = xs[0]
            cost = f"(loadPrice (cfg block) journal env.address {slot})"
            j = f"(warmSlot journal env.address {slot})"
            stack = [f"(readSlot journal env.address {slot})", *rest]
            simp.extend(["loadPrice", "readSlot"])
        else:
            raise Unsupported(f"unsupported permit instruction {op} at PC {pc}")
        after = render_frame(next_pc, stack, mem)
        key = f"step{idx}"
        ready.append((key, cost))
        nfields = fields + " " + guards + extra_binders() + " (gas : Nat)"
        if op == "log3":
            nfields = nfields.replace(
                " (gas : Nat)", " (writable : env.isStatic = false) (gas : Nat)"
            )
        common = "frame, instructionWithImage, runtimeSize, schema, next, pureOp, EVM.step, EVM.Context.ofEnvironment, Fork.atLeast, Fork.ordinal, Bind.bind, Except.bind"
        more = ", ".join(simp)
        # No speculative branch or arithmetic is trusted.
        code += f"""
theorem {key} {nfields} :
  instruction (cfg block) {prev} {{ {frame} with gas }} =
    if gas < {cost} then stepExhausted {prev}
    else .ok (.next {j} {{ {after} with gas := gas-{cost} }}) := by
  refine opcodeAt (cfg block) _ code _ gas {byte} _ rfl (by change code.get? {pc} = some {byte}; decide +kernel) ?_
  have fork : (cfg block).fork = .cancun := rfl
  have schema : available (cfg block) {byte} = ⟨true,{info["base_gas"]},{info["dynamic_gas"]},{ni},{no}⟩ := rfl
{chr(10).join(facts)}
  by_cases short : gas < {cost} <;> simp [{common}, fork, short{", " + more if more else ""}]
  all_goals first | rfl | simp_all | omega
"""
    proof = endpoint(
        side,
        fields,
        guards,
        args,
        sum(len(paths[p]) for p in phases[:4]) + 4,
        fail_steps,
        len(paths["toNonce"]),
    )
    helper = """
theorem lowBits160 (w : Word) (clear : Evm.shr 160 w = 0) :
    Evm.and 1461501637330902918203684832716283019655932542975 w = w := by
  have shifted := congrArg BitVec.toNat clear
  rw [toNat_shr] at shifted
  change w.toNat / 2^160 = 0 at shifted
  have fits := Nat.lt_of_div_eq_zero (k := 2^160) (by decide) shifted
  apply BitVec.eq_of_toNat_eq
  rw [Evm.and, BitVec.toNat_and, Nat.and_comm]
  change w.toNat &&& (2^160-1) = w.toNat
  exact Nat.and_two_pow_sub_one_of_lt_two_pow fits

theorem lowBits8 (w : Word) (clear : Evm.gt w 255 = 0) :
    Evm.and 255 w = w := by
  have fits : w.toNat < 2^8 := by
    simp [Evm.gt, BitVec.ult] at clear
    omega
  apply BitVec.eq_of_toNat_eq
  rw [Evm.and, BitVec.toNat_and, Nat.and_comm]
  change w.toNat &&& (2^8-1) = w.toNat
  exact Nat.and_two_pow_sub_one_of_lt_two_pow fits

"""
    return prologue + helper + code + proof


def endpoint(side, fields, guards, args, count, fail_steps, failed_nonce_steps):
    ns = "Weth" + side
    return f"""
theorem failedExhausts {fields} {guards}
    (empty : (account journal 1).code = []) (depth : env.depth < 1024)
    (writable : env.isStatic = false) (fuel gas : Nat) (short : gas ≤ 47) :
    EVM.FlashEntry.OutOfGas
      (run (fuel+{fail_steps}) (cfg block) (warmAddress (recoveryWorld env journal block) 1)
        {{ (recoverySite env journal block empty depth).failed with gas }}) := by
  by_cases mismatch : Evm.sub (owner env) (hash5 env journal block) = 0
  · have path := (EVM.SuccessBudget.Path.metered (toFailedStore {args} mismatch)).append
        (EVM.SuccessBudget.Path.store (failedStore env journal block writable))
    have unaffordable : gas < max (toFailedStoreDebit env journal block)
        (toFailedStoreDebit env journal block + max 2301
          (storePrice (cfg block) (warmAddress (recoveryWorld env journal block) 1) env.address
            (failedStore env journal block writable).slot (failedStore env journal block writable).value).gas) := by
      omega
    have balance : gas < 2^256 := by omega
    have halted := path.short (fuel+{fail_steps - failed_nonce_steps - 1}) gas unaffordable balance
    exact halted
  · exact (EVM.FlashEntry.Segment.metered (toFailedRevert {args} mismatch)).unpaid (by
        unfold toFailedRevertDebit
        omega) fuel

def ordinaryCosts {fields} : EVM.PermitRefinement.Overheads :=
  let entry := toRecoveryDebit env journal block
  let nonce := entry + toNonceDebit env journal block
  let allowance := nonce + toAllowanceDebit env journal block
  ⟨entry,nonce,allowance,allowance + toStopDebit env journal block⟩

def recoveryDebit {fields} (empty : (account journal 1).code = []) (depth : env.depth < 1024) : Nat :=
  2+(recoverySite env journal block empty depth).fee+3000

def nonceDebit {fields} (writable : env.isStatic = false) : Nat :=
  let site := nonceStore env journal block writable
  (storePrice (cfg block) (warmAddress (recoveryWorld env journal block) 1)
    env.address site.slot site.value).gas

def allowanceDebit {fields} (writable : env.isStatic = false) : Nat :=
  let nonce := nonceStore env journal block writable
  let site := allowanceStore env journal block writable
  (storePrice (cfg block) nonce.journalAfter env.address site.slot site.value).gas

def success {fields} {guards}
    (empty : (account journal 1).code = []) (depth : env.depth < 1024)
    (writable : env.isStatic = false)
    (recover : Precompiles.Signatures.recover (payload env journal block) = wordBytes (owner env)) :
    EVM.SuccessBudget.Exit (cfg block) journal (frame code env 0 [] []) := by
  let site := recoverySite env journal block empty depth
  let bound := ordinaryCosts env journal block
  let fee := recoveryDebit env journal block empty depth
  let nonce := nonceDebit env journal block writable
  let allowance := allowanceDebit env journal block writable
  refine ⟨exitWorld env journal block, exitFrame env journal block, {count}, {fail_steps},
    bound.minimum fee nonce allowance, bound.debit fee nonce allowance, ?_, halt env journal block⟩
  have recovery := EVM.SuccessBudget.Path.recoverAfter site
    (failedExhausts {args} empty depth writable)
  have resumed := returned env journal block empty depth recover
  change EVM.SuccessBudget.Path (cfg block) (recoveryWorld env journal block)
    (recoveryFrame env journal block) (warmAddress (recoveryWorld env journal block) 1)
    (recoverySite env journal block empty depth).returned 2 {fail_steps}
    (2+site.fee+3047) (2+site.fee+3000) at recovery
  rw [resumed] at recovery
  have threshold : 2+site.fee+3047 = fee+47 := by dsimp [fee,recoveryDebit,site] <;> omega
  rw [threshold] at recovery
  exact EVM.PermitRefinement.route
    (EVM.SuccessBudget.Path.metered (toRecovery {args}))
    recovery
    (EVM.SuccessBudget.Path.metered (toNonce {args}))
    (EVM.SuccessBudget.Path.store (nonceStore env journal block writable))
    (EVM.SuccessBudget.Path.metered (toAllowance {args}))
    (EVM.SuccessBudget.Path.store (allowanceStore env journal block writable))
    (EVM.SuccessBudget.Path.metered (toStop {args} writable))

#print axioms recoveryInput
#print axioms toRecovery
#print axioms success
end {ns}
"""


def proposed_routes(runtime, table, sample, signed, invalid, replay):
    """Use Rust only to propose PCs and measure the signed fixture."""
    signed_report, signed_evidence = inspect(runtime, sample, signed, replay, True)
    invalid_report, invalid_evidence = inspect(runtime, sample, invalid, replay, False)
    stores, stop, phases, *_ = signed_evidence
    entry, revert, *_ = invalid_evidence
    decoded = decode_runtime(runtime, {op["name"]: op for op in table.values()})

    def instructions(pcs):
        return [(pc, *decoded[pc], runtime[pc]) for pc in pcs]

    paths = {
        name: instructions(pcs)
        for name, pcs in zip(
            ("toRecovery", "toNonce", "toAllowance", "toStop", "toRevert"),
            (entry, *phases, revert),
            strict=True,
        )
    }
    return (
        paths,
        (sample, *stores, stop),
        {"signed": signed_report, "invalid": invalid_report},
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("world", "output", "compiler", "replay"):
        parser.add_argument(
            f"--{flag}", required=True, type=lambda path: Path(path).resolve()
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    entry_proof.success(build_model(TIMEOUT, MODULE), MODULE)
    fixture = world.read(args.world / "world.json", str(args.compiler), "exact")
    samples = dict(fixtures(fixture, True))
    manifest = json.loads((args.world / "physical-calls.json").read_text())
    configuration = world.configuration(
        str(args.compiler), FORK, fixture, 30, args.replay
    )
    table = {op["opcode"]: op for op in native.catalog(args.replay, 30)["evmir"]}
    report = {}
    for side in ("before", "after"):
        (contract,) = json.loads((args.world / side / "combined.json").read_text())[
            "contracts"
        ].values()
        runtime = bytes.fromhex(contract["bin-runtime"])
        capture = manifest[side]
        assert digest(runtime) == capture["runtime_sha256"]
        paths, markers, replays = proposed_routes(
            runtime,
            table,
            capture["calls"][0]["pc"] - 1,
            samples["signed-permit"],
            samples["v27-r0-s1"],
            args.replay,
        )
        label = f"Weth{side.title()}"
        source = proof_source(
            side.title(), runtime, table, configuration, paths, markers
        )
        result = entry_proof.lean(
            args.output, label, source, TIMEOUT, module=True, memory=4096
        )
        (args.output / f"{label}.log").write_text(result.stdout + result.stderr)
        axioms = entry_proof.success(result, label).splitlines()
        entry_proof.check_axioms(axioms, 3)
        report[side] = {
            "runtime_sha256": digest(runtime),
            "source_sha256": digest(source.encode()),
            "replays": replays,
            "axioms": axioms,
        }
        print(f"{side} permit routes checked", flush=True)

    source = (Path(__file__).parent / "proofs/WethPermitPair.lean").read_text()
    result = entry_proof.lean(
        args.output, "WethPermitPair", source, TIMEOUT, memory=4096
    )
    (args.output / "WethPermitPair.log").write_text(result.stdout + result.stderr)
    axioms = entry_proof.success(result, "paired permit refinement").splitlines()
    entry_proof.check_axioms(axioms, 2)
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "world_sha256": digest((args.world / "world.json").read_bytes()),
        "pair_sha256": digest(source.encode()),
        "pair_axioms": axioms,
        "images": report,
    }
    (args.output / "permit-symbolic.json").write_text(
        json.dumps(receipt, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
