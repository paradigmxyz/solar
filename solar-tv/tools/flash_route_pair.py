"""Build paired physical certificates for the pinned Morpho FlashLoan routes."""

from pathlib import Path

from check_call_budget_profiles import fixtures
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import entry_proof, heap_entry, native, world

MODULE = "SolarTV.EVMIR.Transforms.FlashRoutePair"

HEADER = """import FlashAbiBefore
import FlashAbiAfter
import EvmRules.Bits

open SolarTV EvmRules Execution EVM.State EVM.ERC20Layout
set_option autoImplicit false
set_option maxRecDepth 16000
set_option maxHeartbeats 5000000
set_option Elab.async false
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false

namespace FlashMaskWindow

def windowFrame (code : CodeChunks) (env : World.Environment) (pc : Nat)
    (stack : EVM.Stack) (memory ret : List Byte) (probe : Nat) : Frame :=
  ⟨env,code.bytes,pc,stack,memory,ret,probe⟩

private theorem unmask (w : Word) (clear : Evm.shr 160 w = 0) :
    Evm.and 1461501637330902918203684832716283019655932542975 w = w := by
  have shifted := congrArg BitVec.toNat clear
  rw [toNat_shr] at shifted
  change w.toNat / 2^160 = 0 at shifted
  have fits := Nat.lt_of_div_eq_zero (k := 2^160) (by decide) shifted
  apply BitVec.eq_of_toNat_eq
  rw [Evm.and, BitVec.toNat_and, Nat.and_comm]
  change w.toNat &&& (2^160-1) = w.toNat
  exact Nat.and_two_pow_sub_one_of_lt_two_pow fits
"""
FIELDS = """(env : World.Environment) (world : Journal) (memory ret : List Byte)
    (dataStart size amount : Word) (tail : EVM.Stack) (probe : Nat) (room : tail.length ≤ 1018)
    (fits : Evm.shr 160 (readWord env.input 4) = 0) (nonzero : Evm.iszero amount = 0)"""
ARGS = "env world memory ret dataStart size amount tail probe room fits nonzero"
MASK = (1 << 160) - 1
WINDOWS = {"Before": (90, 101), "After": (90, 96)}


def window_source(side, route):
    body = f"""
namespace {side}Window
def code := {side}.code
def cfg := {side}.tvWorldConfig

private theorem fork : cfg.fork = .cancun := rfl
"""
    stack = ["dataStart", "size", "amount"]
    start_stack = stack.copy()
    begin, end = WINDOWS[side]
    cost_sum = 0
    steps = []
    for idx in range(begin, end):
        pc, op, immediate = route[idx]
        nextpc = route[idx + 1][0]
        if immediate is not None:
            assert 0x60 <= op <= 0x7F
            width = op - 0x5F
            extra = f"  have immediate : code.immediate {pc} {width} = {immediate} := by decide +kernel\n"
        else:
            extra = ""
        step = f"step{idx - begin}"
        old_height = len(stack)
        pre = f"(windowFrame code env {pc} ({ln(stack)} ++ tail) memory ret probe)"
        ni, no, cost = 0, 1, 3
        if 0x60 <= op <= 0x7F:
            stack.insert(0, immediate)
        elif op == 0x5F:
            stack.insert(0, 0)
            cost = 2
        elif op == 0x19:
            assert stack[0] == 0
            ni = 1
            stack[0] = (1 << 256) - 1
        elif op == 0x1C:
            assert stack[:2] == [96, (1 << 256) - 1]
            ni = 2
            stack = [MASK, *stack[2:]]
        elif op == 0x35:
            assert stack[0] == 4
            ni = 1
            stack[0] = "(readWord env.input 4)"
        elif op == 0x16:
            assert stack[:2] == ["(readWord env.input 4)", MASK]
            ni = 2
            stack = stack[:1] + stack[2:]
            extra += (
                "  have low : Evm.and (readWord env.input 4) "
                + str(MASK)
                + " = readWord env.input 4 :=\n    (BitVec.and_comm _ _).trans (unmask _ fits)\n"
            )
        elif 0x80 <= op <= 0x8F:
            ni = op - 0x80 + 1
            no = ni + 1
            stack.insert(0, stack[ni - 1])
        elif op == 0x15:
            assert stack[0] == "amount"
            ni = 1
            stack[0] = 0
        elif op == 0x57:
            assert stack[:2] == [175, 0]
            ni, no, cost = 2, 0, 10
            stack = stack[2:]
        else:
            raise ValueError(op)
        post = f"(windowFrame code env {nextpc} ({ln(stack)} ++ tail) memory ret probe)"
        cost_sum += cost
        steps.append(step)
        body += f"""
private theorem {step} {FIELDS} (gas : Nat) :
    instruction cfg world {{ {pre} with gas }} =
      if gas < {cost} then stepExhausted world
      else .ok (.next world {{ {post} with gas := gas-{cost} }}) := by
  refine opcodeAt cfg _ code _ gas {op} _ rfl (by change code.get? {pc} = some {op}; decide +kernel) ?_
  have schema : available cfg {op} = ⟨true,{cost},0,{ni},{no}⟩ := rfl
  have inside : ¬ code.size ≤ {pc} := by decide +kernel
  have admits : ¬ ((tail.length+{old_height}) < {ni} ∨ 1024 < tail.length+{old_height}-{ni}+{no}) := by omega
{extra}  by_cases short : gas < {cost} <;> simp [instructionWithImage, windowFrame, next, fork, Fork.atLeast,
    Fork.ordinal, pureOp, EVM.step, schema, inside, short, nonzero, Nat.add_assoc, admits{", immediate" if immediate is not None else ""}{", low" if op == 0x16 else ""}]
  all_goals first | rfl | omega | (split <;> first | omega | rfl | simp_all)
"""
    assert stack == ["(readWord env.input 4)", *start_stack]
    body += (
        f"""
theorem path {FIELDS} :
    MeteredPrefix cfg world (windowFrame code env {route[begin][0]} ({ln(start_stack)} ++ tail) memory ret probe)
      world (windowFrame code env {route[end][0]} ({ln(stack)} ++ tail) memory ret probe)
      {end - begin} {cost_sum} :=
"""
        + "".join(f"  .step ({step} {ARGS}) (\n" for step in steps)
        + "  .done _ _"
        + ")" * len(steps)
        + f"""

#print axioms path
end {side}Window
"""
    )
    return body


def ln(items):
    return "[" + ", ".join(map(str, items)) + "]"


def decode(image, pcs):
    for pc in pcs:
        opcode = image[pc]
        width = opcode - 0x5F if 0x60 <= opcode <= 0x7F else 0
        word = int.from_bytes(image[pc + 1 : pc + 1 + width], "big") if width else None
        yield pc, opcode, word


def aligned_cuts(before, after, table, addresses):
    """Propose address positions from the opcode arities. Lean checks every row."""
    patches = addresses.copy()
    cuts = []
    for (old, opcode, word), (new, new_opcode, immediate) in zip(
        before, after, strict=True
    ):
        assert opcode == new_opcode
        branch = opcode in (0x56, 0x57)
        changed = word != immediate
        if 0x80 <= opcode <= 0x8F:
            assert opcode - 0x80 not in patches
            patches = {slot + 1: value for slot, value in patches.items()}
        elif 0x90 <= opcode <= 0x9F:
            other = opcode - 0x8F
            left = patches.pop(0, None)
            right = patches.pop(other, None)
            if left is not None:
                patches[other] = left
            if right is not None:
                patches[0] = right
        else:
            info = table[opcode]
            popped, pushed = info["stack"]
            assert all(slot >= popped or (branch and slot == 0) for slot in patches)
            patches = {
                slot - popped + pushed: value
                for slot, value in patches.items()
                if slot >= popped
            }
            if changed:
                assert 0x60 <= opcode <= 0x7F
                patches[0] = immediate
        replacements = (
            "some " + ln(f"({slot},{value})" for slot, value in sorted(patches.items()))
            if branch or changed
            else "none"
        )
        cuts.append(f"  ⟨{old},{new},{replacements}⟩")
    return cuts, patches


def after_token(patches):
    assert all(slot >= 6 for slot in patches)
    return {slot - 5: value for slot, value in patches.items()}


def paired_cuts(before, after, table):
    source = """import SolarTV.EVMIR.State.RelocatedPricing
namespace FlashRouteCuts
open SolarTV.EVM.State.RelocatedPricing
"""
    patches = {}
    for label, old_route, new_route in (
        ("head", before["toTransfer"][:90], after["toTransfer"][:90]),
        ("setup", before["toTransfer"][101:], after["toTransfer"][96:]),
        ("sample", before["toSample"], after["toSample"]),
        ("repay", before["toRepayment"], after["toRepayment"]),
        ("finish", before["toStop"], after["toStop"]),
    ):
        if label in ("sample", "finish"):
            patches = after_token(patches)
        cuts, patches = aligned_cuts(old_route, new_route, table, patches)
        source += f"def {label} : List Cut := [\n" + ",\n".join(cuts) + "\n]\n"
        if label in ("head", "sample", "finish"):
            assert patches == {}
    return source + "end FlashRouteCuts\n"


def samples_source(cases):
    source = """import MorphoFlashPair
open SolarTV EvmRules Execution EVM.State EVM.FlashEntry MorphoFlashPair
set_option maxRecDepth 65536
set_option maxHeartbeats 16000000
set_option cbv.maxSteps 12000000
set_option Elab.async false

"""
    for index, (fixture, before, after) in enumerate(cases):
        data = bytes(fixture["calldata"])
        asset = int.from_bytes(data[4:36], "big")
        amount = int.from_bytes(data[36:68], "big")
        offset = 4 + int.from_bytes(data[68:100], "big")
        size = int.from_bytes(data[offset : offset + 32], "big")
        payload = list(data[offset + 32 : offset + 32 + size])
        warm = ", ".join(world.warm_addresses(fixture, FORK))
        source += f"""
namespace FlashSample{index}
def env : World.Environment := {world.environment_expression(fixture)}
def accounts : List Account := {world.accounts_expression(fixture)}
def journal : Journal := ⟨accounts,accounts,[{warm}],[],[],0⟩
def start := abiFrame [] env {asset} {amount} {payload} {fixture["gas"]}
def projected := (certify journal start).map
  (fun checked => (checked.route.oldDebit,checked.route.newDebit))
theorem receipt : projected = some ({before},{after}) := by first | decide +kernel | cbv
#print axioms receipt
end FlashSample{index}
"""
    return source


def check(args, fixture, images, paths, reports):
    before, after = (
        {name: list(decode(images[side], pcs)) for name, pcs in paths[side].items()}
        for side in ("before", "after")
    )
    table = {
        entry["opcode"]: entry for entry in native.catalog(args.replay, 30)["evmir"]
    }
    cases = []
    replayed = {}
    for label, variant in fixtures(fixture, False):
        old, new = (
            reports[side]["replays"][label]["success_threshold"]
            for side in ("before", "after")
        )
        observations = [
            heap_entry.observe(images[side], variant, FORK, args.replay, 30)
            for side in ("before", "after")
        ]
        original, rewritten = observations
        assert original[:2] == rewritten[:2] == ["success", []]
        assert original[3:] == rewritten[3:]
        assert variant["gas"] - original[2] == old
        assert variant["gas"] - rewritten[2] == new
        assert old - new == 14
        cases.append((variant, old, new))
        replayed[label] = {"before": old, "after": new, "same_effects": True}

    sources = (
        (
            "FlashMaskWindow",
            HEADER
            + window_source("Before", before["toTransfer"])
            + window_source("After", after["toTransfer"])
            + "\nend FlashMaskWindow\n",
            2,
        ),
        ("FlashRouteCuts", paired_cuts(before, after, table), 0),
        (
            "MorphoFlashPair",
            (Path(__file__).parent / "proofs/MorphoFlashPair.lean").read_text(),
            1,
        ),
        ("FlashRouteSamples", samples_source(cases), len(cases)),
    )
    proofs = {}
    for name, source, count in sources:
        result = entry_proof.lean(
            args.output, name, source, TIMEOUT, module=True, memory=4096
        )
        (args.output / f"{name}.log").write_text(result.stdout + result.stderr)
        axioms = entry_proof.success(result, name).splitlines()
        entry_proof.check_axioms(axioms, count)
        proofs[name] = {"proof_sha256": digest(source.encode()), "axioms": axioms}
        print(f"{name} checked", flush=True)
    return {"kernel": proofs, "replays": replayed}
