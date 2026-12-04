"""Check a sampled value CALL and its reached MIR callback."""

import argparse
import json
from dataclasses import dataclass
from itertools import pairwise
from pathlib import Path

import check_priced_entry as priced
from check_backend_entry import bindings
from check_spill_join import checked_module
from validator import (
    amsterdam_storage,
    caller_gas,
    entry_proof,
    heap_entry,
    native,
    type_prune,
    world,
)
from validator.call_budget import decode_runtime
from validator.check import build_model

MODULE = "SolarTV.EVMIR.Transforms.SampledPayload"
FIXTURE = (
    Path(__file__).parents[1] / "examples/solidity/backend-placement/ValueReentry.sol"
)
SELECTOR = bytes([1, 2, 3, 4])
OWNER = 65536
TARGET = 8738


@dataclass(frozen=True)
class Stage:
    pc: int
    stack: str
    memory: str
    gas: int


@dataclass(frozen=True)
class CallerPath:
    before: tuple[Stage, ...]
    between: tuple[Stage, ...]

    @property
    def sample(self):
        return self.before[-1].pc

    @property
    def call(self):
        return self.between[-1].pc

    @property
    def prefix_cost(self):
        return self.before[0].gas - self.before[-1].gas

    @property
    def between_cost(self):
        return self.between[0].gas - self.between[-1].gas


def discover_path(directory, image, catalog, base, executable):
    inputs = ((2**200 + 19, 7, 4096), (2**220 + 35, 13, 8192))
    fixtures = [
        {
            **base,
            "gas": gas,
            "calldata": list(payload.to_bytes(32, "big") + value.to_bytes(32, "big")),
        }
        for payload, value, gas in inputs
    ]
    debits = caller_gas.cancun_path_to_message(
        directory, image, catalog, fixtures[0], priced.TIMEOUT
    )
    samples = [index for index, debit in enumerate(debits) if debit.opcode == 0x5A]
    entry_proof.require(
        debits[0].pc == 0 and debits[-1].opcode == 0xF1 and len(samples) == 1,
        "expected one GAS sample before the value CALL",
    )
    (sample,) = samples
    entry_proof.require(
        0 < sample < len(debits) - 2 and len({row.pc for row in debits}) == len(debits),
        "expected separate finite prefixes before and after GAS",
    )
    prefix_cost = debits[0].before - debits[sample].before
    requests = tuple(gas - prefix_cost - 2 for _, _, gas in inputs)
    words = {
        tuple(payload for payload, _, _ in inputs): "payload",
        tuple(value for _, value, _ in inputs): "value",
        requests: "request",
    }
    memories = {
        (b"", b""): "[]",
        (bytes(96), bytes(96)): "boot",
        tuple(
            request.to_bytes(32, "big") + bytes(64) for request in requests
        ): "(header request)",
        tuple(
            request.to_bytes(32, "big") + payload.to_bytes(32, "big") + bytes(32)
            for (payload, _, _), request in zip(inputs, requests, strict=True)
        ): "(body request payload)",
    }
    stages = []
    for debit in debits:
        left, right = (
            heap_entry.observe(
                image, fixture, priced.FORK, executable, priced.TIMEOUT, pc=debit.pc
            )
            for fixture in fixtures
        )
        entry_proof.require(
            left["gas"] == debit.before
            and inputs[1][2] - right["gas"] == inputs[0][2] - left["gas"],
            "caller probes produced different pre-message debits",
        )
        stack = []
        for a, b in zip(left["stack"], right["stack"], strict=True):
            if a == b:
                stack.append(str(int(a)))
            else:
                word = words.get((int(a), int(b)))
                entry_proof.require(
                    word is not None, "cannot propose a symbolic stack word"
                )
                stack.append(word)
        memory = memories.get((bytes(left["memory"]), bytes(right["memory"])))
        entry_proof.require(memory is not None, "cannot propose symbolic caller memory")
        stages.append(Stage(debit.pc, ",".join(stack), memory, debit.before))
    return CallerPath(tuple(stages[: sample + 1]), tuple(stages[sample + 1 :]))


BINDERS = "(payload value request : Word)"
ARGS = "payload value request"


def path_source(name, rows, image, catalog):
    code = {op["opcode"]: op for op in catalog["evmir"]}
    definitions = []
    steps = []
    costs = []
    for row in rows:
        definitions.append(f"""
def stage{row.pc} {BINDERS} : Frame :=
  ⟨env payload value,image,{row.pc},[{row.stack}],{row.memory},[],0⟩
""")
    for before, after in pairwise(rows):
        pc, successor = before.pc, after.pc
        opcode = image[pc]
        row = code[opcode]
        inputs, outputs = row["stack"]
        cost = row["forks"][priced.FORK]["base_gas"]
        charge = before.gas - after.gas
        costs.append(charge)
        names = [
            "frameSize",
            "instructionWithImage",
            "schema",
            "pureOp",
            "EVM.step",
            "stages",
            "Evm.eq",
            "Evm.iszero",
            "next",
            "fork",
            "Fork.atLeast",
            "Fork.ordinal",
        ]
        local = ""
        if opcode == 0x52:
            names += [
                "withMemory",
                "memoryCharge",
                "memoryCost",
                "requiredWords",
                "memoryWords",
                "expand",
                "memoryLimit",
                "put",
                "pad",
                "Bind.bind",
                "Except.bind",
            ]
        if 0x60 <= opcode <= 0x7F:
            width = opcode - 0x5F
            immediate = int.from_bytes(image[pc + 1 : pc + 1 + width], "big")
            local = f"  have imm : code.immediate {pc} {width} = {immediate} := rfl\n"
            names.append("imm")
        # Keep the defining equations of the two frames local to each step.
        simp = ", ".join(
            f"stage{i}" if name == "stages" else name
            for name in names
            for i in ([pc, successor] if name == "stages" else [0])
        )
        if opcode == 0x52:
            simp += ", boot, header, body"
        definitions.append(f"""
theorem step{pc} (journal : Journal) {BINDERS} :
    MeteredPrefix cfg journal (stage{pc} {ARGS}) journal
      (stage{successor} {ARGS}) 1 {charge} := by
  have schema : available cfg {opcode} = ⟨true,{cost},0,{inputs},{outputs}⟩ := rfl
{local}  refine .step (charge := {charge}) (code.meteredStep cfg journal journal _ _
    {opcode} {charge} rfl rfl ?_) (.done _ _)
  intro gas
  simp [{simp}] <;> rfl
""")
        steps.append(f"(step{pc} journal {ARGS})")
    chain = steps[0]
    for step in steps[1:]:
        chain = f"({chain}).append {step}"
    definitions.append(f"""
theorem {name} (journal : Journal) {BINDERS} :
    MeteredPrefix cfg journal (stage{rows[0].pc} {ARGS}) journal
      (stage{rows[-1].pc} {ARGS}) {len(steps)} {sum(costs)} :=
  {chain}
""")
    return "".join(definitions), sum(costs)


def image_source(model, catalog, image, mir, fixture, path):
    head, cost = path_source("beforeGas", path.before, image, catalog)
    tail, later = path_source("afterGas", path.between, image, catalog)
    assert (cost, later) == (path.prefix_cost, path.between_cost)
    (cold_call,) = (
        row["forks"][priced.FORK]["base_gas"]
        for row in catalog["evmir"]
        if row["opcode"] == 0xF1
    )
    return (
        f"import {MODULE}\nimport {priced.MODULE}\n"
        "import SolarTV.EVMIR.Transforms.SpillLayout\nimport SolarTV.EVMIR.State.Observe\n"
        + bindings(model, catalog, image, mir)
        + f"""
open EVM.SampledPayload EVM.SpillLayout
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option linter.defProp false

def baseEnv : World.Environment := {world.environment_expression(fixture)}
def cfg : Config := {{fork := .cancun, opcodes := prices, root := {OWNER}}}
theorem fork : cfg.fork = .cancun := rfl
"""
        + entry_proof.image_definitions(image).split("\ndef image :=", 1)[0]
        + f"""
theorem imageBound : image = code.bytes := rfl
theorem frameSize : code.size = {len(image)} := rfl

def env (payload value : Word) : World.Environment :=
  {{baseEnv with input := wordBytes payload ++ wordBytes value}}

@[simp] theorem inputLength (payload value : Word) : (env payload value).input.length = 64 := by
  simp [env]

@[simp] theorem inputPayload (payload value : Word) : readWord (env payload value).input 0 = payload := by
  unfold env
  rw [readWord_append_prefix _ _ _ (by simp)]
  exact EVM.State.SymbolicEntry.loadWord payload

@[simp] theorem inputValue (payload value : Word) : readWord (env payload value).input 32 = value := by
  unfold env
  simpa only [wordBytes_length] using readAppendedWord (wordBytes payload) value

def boot := put [] 96 64 0
def header (request : Word) := put boot 96 0 request
def body (request payload : Word) := put (header request) 96 32 payload

@[simp] theorem bootLength : boot.length = 96 := rfl
@[simp] theorem headerLength (request : Word) : (header request).length = 96 :=
  length_put _ _ _ _ (by simp)
@[simp] theorem bodyLength (request payload : Word) : (body request payload).length = 96 :=
  length_put _ _ _ _ (by simp)

theorem payloadBytes (request payload : Word) :
    readBytes (body request payload) 0 64 = wordBytes request ++ wordBytes payload := by
  have padded : pad (header request) 96 = header request := by simp [pad]
  have first : readBytes (header request) 0 32 = wordBytes request := by
    unfold header put
    simpa only [wordBytes_length] using
      readBytes_writeBytes_same (pad boot 96) (wordBytes request) 0 (by simp [pad])
  change readBytes (writeBytes (pad (header request) 96) 32 (wordBytes payload)) 0 (32+32) = _
  rw [padded, readBytes_split, readBytes_writeBytes_disjoint _ _ _ _ _ (by simp), first]
  simpa only [wordBytes_length, Nat.zero_add] using congrArg (wordBytes request ++ ·)
    (readBytes_writeBytes_same (header request) (wordBytes payload) 32 (by simp))

"""
        + head
        + tail
        + f"""
def samplePC : Nat := {path.sample}
def sampleCost : Nat := {path.prefix_cost + 2}
def callCost : Nat := {path.prefix_cost + 2 + path.between_cost}
def callStage := stage{path.call}

def liveSite (value : Word) (request : Word) : Site :=
  ⟨8738,value,0,64,0,0,[request]⟩

def emittedEntry (journal : Journal) (payload value : Word) (fuel gas : Nat) :=
  fromEntry (beforeGas journal payload value 0) (callStage payload value)
    (fun word => show MeteredPrefix cfg journal (stage{path.between[0].pc} payload value word) journal
        (callStage payload value word) {len(path.between) - 1} {path.between_cost} from afterGas journal payload value word)
    rfl rfl (by change 0 < 1024; decide) fuel gas

theorem decodedCall (journal : Journal) (payload value request : Word) (gas : Nat) :
    instruction cfg journal {{callStage payload value request with gas}} =
      (liveSite value request).action cfg journal {{callStage payload value request with gas}} request :=
  (liveSite value request).decoded cfg journal _ request {cold_call} rfl rfl rfl rfl rfl
    (by change 8 ≤ 1024; decide)

#print axioms emittedEntry
#print axioms decodedCall
#print axioms payloadBytes
"""
    )


MIR_PROOF = """
import PayloadImage
open SolarTV EvmRules Execution EVM.State EVM.SampledPayload
set_option Elab.async false
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
set_option linter.unusedSimpArgs false
set_option linter.defProp false

def mirConfig (environment : World.Environment) : MIR.State.Config :=
  {fork := cfg.fork, context := cfg.block, environment, entry := true,
    available := [0x14,0x35,0x36,0x52,0x55,0x5a,0xf1].filter
      (fun opcode => (EVM.State.available cfg opcode).available)}

def initial (journal : Journal) : MIR.State.Frame :=
  {world := journal, memory := [], arguments := []}

def reachedMessage (journal : Journal) (payload value : Word) (gas : Nat) := do
  let cfg := mirConfig (env payload value)
  let frame ← MIR.State.start functions entry [] (initial journal)
  let cut ← MIR.PricedEntry.toMessage cfg functions 32 ⟨{function := entry},[],frame⟩ [(samplePC,gas)]
  let some ⟨_,_,_,.external op,operands⟩ :=
    MIR.TransferFromEntry.instAt functions cut.machine.cursor | throw "missing CALL"
  let (opcode,args,frame,request) ← MIR.State.messageArguments cfg cut.machine.frame op operands
  return (opcode,args,frame.memory,frame.world,frame.messageGas,request,cut.samples)
"""

# Put the actual interpreter result in weak head normal form before
# simplifying its symbolic fields. Lean checks the definitional reduction.
REDUCE_EXECUTION = """  run_tac
    let goal ← Lean.Elab.Tactic.getMainGoal
    let target ← goal.getType
    let lhs ← Lean.Meta.withTransparency .all (Lean.Meta.whnf target.getAppArgs[1]!)
    let new ← Lean.Meta.withTransparency .all
      (goal.change (← Lean.Meta.mkEq lhs target.getAppArgs[2]!))
    Lean.Elab.Tactic.replaceMainGoal [new]
"""


def mir_source(model):
    sites = [
        (function["id"], block_index, index)
        for function in model["functions"]
        for block_index, block in enumerate(function["blocks"])
        for index, instruction in enumerate(block["instructions"])
        if instruction["operation"].get("name") == "gas"
    ]
    entry_proof.require(
        len(sites) == 1, "expected one GAS instruction in the captured MIR"
    )
    ((function, block, instruction),) = sites
    return (
        MIR_PROOF
        + f"""
attribute [local irreducible] wordBytes readWord

theorem reachedAfterGas (journal : Journal) (payload value : Word) (gas : Nat) :
    reachedMessage journal payload value (gas+2) =
      .ok (0xf1,[8738,value,0,64,0,0],body (BitVec.ofNat 256 gas) payload,
        journal,[],some (BitVec.ofNat 256 gas),[⟨{function},{block},{instruction},samplePC,gas+2⟩]) := by
{REDUCE_EXECUTION}
  simp [MIR.State.Scalar.word, MIR.State.Scalar.ofWord, MIR.State.ValueType.width,
    MIR.State.wordBits, MIR.State.widenBits, MIR.State.branch, MIR.State.advance, entry,
    expand, requiredWords, memoryWords, memoryLimit,
    boot, header, body, EVM.SpillLayout.put, EVM.SpillLayout.pad,
    mirConfig, initial, Nat.add_sub_cancel]
  repeat' (first | rfl | constructor)

theorem reached (journal : Journal) (payload value : Word) (gas : Nat) (paid : 2 ≤ gas) :
    reachedMessage journal payload value gas =
      .ok (0xf1,[8738,value,0,64,0,0],body (BitVec.ofNat 256 (gas-2)) payload,
        journal,[],some (BitVec.ofNat 256 (gas-2)),[⟨{function},{block},{instruction},samplePC,gas⟩]) := by
  simpa only [Nat.sub_add_cancel paid] using reachedAfterGas journal payload value (gas-2)

def callbackInput (payload : Word) : List Byte := [1,2,3,4] ++ wordBytes payload
def callbackEnv (payload : Word) : World.Environment :=
  {{baseEnv with input := callbackInput payload, caller := 8738, depth := 2}}

@[simp] theorem callbackLength (payload : Word) : (callbackEnv payload).input.length = 36 := by
  simp [callbackEnv, callbackInput]

@[simp] theorem callbackWord (payload : Word) : readWord (callbackEnv payload).input 4 = payload :=
  readAppendedWord [1,2,3,4] payload

theorem callbackMIR (journal : Journal) (payload : Word) :
    (MIR.State.execute 32 (mirConfig (callbackEnv payload)) functions entry (initial journal)).map
      (fun result => (result.completion,result.world)) =
    .ok (.success [],finalize (putAccount (warmSlot journal 65536 7)
      {{(account journal 65536) with storage := slotsWrite (account journal 65536).storage 7 payload}})) := by
{REDUCE_EXECUTION}
  simp [MIR.State.finish, MIR.State.Scalar.word, MIR.State.Scalar.ofWord, MIR.State.ValueType.width,
    MIR.State.wordBits, MIR.State.widenBits, mirConfig, initial]
  rfl

def pricedBudgets (journal : Journal) (payload value : Word) (gas : Nat) (word : gas < 2^256) :=
  let request := BitVec.ofNat 256 (gas-sampleCost)
  let cut : Frame := {{callStage payload value request with gas := gas-callCost}}
  let logical : MIR.State.Frame := {{(initial journal) with memory := body request payload}}
  let priced : MIR.State.Config := {{(mirConfig cut.environment) with messageGas := some [gas-callCost]}}
  have exactWord : request.toNat = gas-sampleCost := by
    simp [request, BitVec.toNat_ofNat, Nat.mod_eq_of_lt (by omega : gas-sampleCost < 2^256)]
  have ample : cut.gas ≤ request.toNat := by rw [exactWord]; change gas-callCost ≤ gas-sampleCost; unfold callCost sampleCost; omega
  have input : expand (body request payload) 0 64 = .ok (body request payload) := by
    simp [expand, requiredWords, memoryWords, memoryLimit]
  have output : expand (body request payload) 0 0 = .ok (body request payload) := by
    simp [expand, requiredWords, memoryWords, memoryLimit]
  (liveSite value request).boundary cfg journal cut request
    (body request payload) (body request payload) priced logical [gas-callCost]
    rfl rfl rfl rfl rfl rfl rfl ample input output

#print axioms reached
#print axioms callbackMIR
#print axioms pricedBudgets
"""
    )


def settle_source(fixture, payload, value, observed, callback, *, changed=None):
    accounts = world.accounts_expression(fixture, changed)
    warm = ",".join(world.warm_addresses(fixture, priced.FORK))
    expected = amsterdam_storage.expected_observation(observed)
    code = "image" if changed is None else str(list(changed))
    marked = ""
    if callback or changed is not None:
        check = (
            """(match Reentry.executeWith cfg mark 256 journal root with
      | .error reason => reason == "captured callback reached"
      | .ok _ => false)"""
            if callback
            else "(Reentry.executeWith cfg mark 256 journal root).toOption.isSome"
        )
        marked = f"""
def mark : Reentry.Route := fun fuel proceed current frame =>
  (route fuel proceed current frame).map fun selected => do
    let reply ← selected
    unless frame.environment.depth == 2 && frame.environment.caller == {TARGET} &&
        frame.environment.value == 0 && frame.environment.input == callbackInput {payload} &&
        reply.stop == .success &&
        slotsRead (account reply.world {OWNER}).storage 7 == {payload} do
      throw "callback frame or returned state differs"
    throw "captured callback reached"

theorem admission :
    {check} = true := by decide +kernel
#print axioms admission
"""
    if callback:
        marked += f"""
def paired := MIR.PricedEntry.checkRoot (mirConfig root.environment) functions entry 256
  (initial journal) cfg root.code 256 root.gas

theorem rootMIR :
    paired.toOption.map (fun receipt => EVM.State.observe cfg .exact receipt.result) =
      some {expected} := by decide +kernel
#print axioms rootMIR
"""
    return (
        f"""import PayloadMIR
open SolarTV EvmRules Execution EVM.State
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
set_option Elab.async false

def accounts : List Account := {accounts}
def journal : Journal := ⟨accounts,accounts,[{warm}],[],[],0⟩
def root : Frame := {{stage0 {payload} {value} 0 with code := {code},gas := {fixture["gas"]}}}
def route : EVM.State.Reentry.Route :=
  MIR.PricedEntry.childRoute cfg {OWNER} root.code {list(SELECTOR)} functions entry 128
theorem routed : EVM.State.Reentry.executeWith cfg route 256 journal root =
    execute 256 cfg journal root :=
  EVM.State.Reentry.execute_correspondence cfg route (MIR.PricedEntry.childRoute_sound
    cfg {OWNER} root.code {list(SELECTOR)} functions entry 128) 256 journal root

theorem matchesReplay :
    (EVM.State.Reentry.executeWith cfg route 256 journal root).toOption.map
      (EVM.State.observe cfg .exact) = some {expected} := by decide +kernel
#print axioms routed
#print axioms matchesReplay
"""
        + marked
    )


def child_code(rollback):
    # Retain the earlier GAS word in slot 9, then call the owner with the
    # selector and the second word. Propagate callback failure or a forced revert.
    prefix = bytes.fromhex(
        "5f35600955630102030460e01b5f526020356004525f5f60245f5f620100005af1"
    )
    tail = bytes.fromhex("505f5ffd" if rollback else "15600057005b5f5ffd")
    if not rollback:
        tail = tail[:2] + bytes([len(prefix) + 5]) + tail[3:]
    return prefix + tail


def replay_case(
    output,
    image,
    base,
    executable,
    label,
    payload,
    value,
    gas,
    child,
    stop,
    path,
    opcode_definitions,
    *,
    callback=False,
    warm=False,
):
    calldata = payload.to_bytes(32, "big") + value.to_bytes(32, "big")
    fixture = {
        **base,
        "gas": gas,
        "calldata": list(calldata),
        "warm_addresses": [str(TARGET)] if warm else [],
        "accounts": [
            {**account, "code": list(child)}
            if int(account["address"]) == TARGET
            else account
            for account in base["accounts"]
        ],
    }
    fixture = world.with_runtime(fixture, image)
    actual = heap_entry.observe(image, fixture, priced.FORK, executable, priced.TIMEOUT)
    entry_proof.require(actual[0] == stop, f"{label} reached an unexpected exit")
    cuts = None
    if gas >= path.prefix_cost + 2 + path.between_cost:
        cuts = heap_entry.observe(
            image, fixture, priced.FORK, executable, priced.TIMEOUT, pc=path.call
        )
        request = gas - path.prefix_cost - 2
        entry_proof.require(
            cuts["samples"] == [gas - path.prefix_cost]
            and cuts["gas"] == request - path.between_cost
            and list(map(int, cuts["stack"]))
            == [request, TARGET, value, 0, 64, 0, 0, request]
            and bytes(cuts["memory"][:64])
            == request.to_bytes(32, "big") + calldata[:32],
            f"{label} changed the non-adjacent sample, value or payload",
        )
        if label.endswith("-cap"):
            fee = (100 if warm else 2600) + (9000 if value else 0)
            available = cuts["gas"] - fee
            forwarded = available - available // 64 + (2300 if value else 0)
            reply = heap_entry.observe(
                image,
                fixture,
                priced.FORK,
                executable,
                priced.TIMEOUT,
                pc=path.call + 1,
            )
            entry_proof.require(
                int.from_bytes(bytes(reply["returndata"]), "big") == forwarded - 2,
                f"{label} forwarded a different execution budget",
            )
    if callback:
        states = {int(row[0]): (int(row[2]), dict(row[4])) for row in actual[4]}
        if stop == "success":
            assert states[OWNER] == (
                100 - value,
                {"7": str(payload)} if payload else {},
            )
            assert states[TARGET] == (value, {"9": str(gas - path.prefix_cost - 2)})
        else:
            assert states[OWNER] == (100, {}) and states[TARGET] == (0, {})
    axioms = checked_module(
        output,
        label.title().replace("-", ""),
        settle_source(fixture, payload, value, actual, callback),
        4 if callback else 2,
        timeout=180,
        memory=6144,
    )
    record = {
        "input": [str(payload), str(value)],
        "gas": gas,
        "rust": actual,
        "call_cut": cuts,
        "axioms": axioms,
    }
    if label == "nested-commit":
        decoded = decode_runtime(image, opcode_definitions)
        pcs = list(decoded)
        [slot] = [
            a
            for a, b in pairwise(pcs)
            if decoded[a] == ("push1", 7) and image[b] == 0x55
        ]
        changed = image[: slot + 1] + bytes([8]) + image[slot + 2 :]
        different = heap_entry.observe(
            changed, fixture, priced.FORK, executable, priced.TIMEOUT
        )
        owner = next(row for row in different[4] if int(row[0]) == OWNER)
        assert different[0] == "success" and dict(owner[4]) == {"8": str(payload)}
        checked = checked_module(
            output,
            "WrongCallbackSlot",
            settle_source(fixture, payload, value, different, False, changed=changed),
            3,
            timeout=180,
            memory=6144,
        )
        record["changed_callback"] = {
            "runtime_sha256": priced.digest(changed),
            "rust": different,
            "axioms": checked,
        }
    print(f"{label} {stop}", flush=True)
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("solar", "replay", "output"):
        parser.add_argument(f"--{key}", required=True, type=Path)
    parser.add_argument("--source", type=Path, default=FIXTURE)
    parser.add_argument("--contract", default="ValueReentry")
    parser.add_argument(
        "--optimization", choices=("none", "gas", "size"), default="none"
    )
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True)
    solar, executable = str(args.solar.resolve()), str(args.replay.resolve())
    artifact, compiler = priced.compile_fixture(
        solar,
        output,
        args.source.resolve(),
        contract_name=args.contract,
        optimization=args.optimization,
    )
    image = bytes.fromhex(artifact["bin-runtime"])
    mir = priced.captured_mir(output, args.contract)
    catalog = native.catalog(executable, priced.TIMEOUT)
    model = type_prune.export(mir, executable, priced.TIMEOUT)
    request = output / "world.json"
    request.write_text(
        json.dumps(
            {
                "version": 1,
                "accounts": [
                    {"address": OWNER, "balance": 100},
                    {"address": TARGET, "code": "0x00"},
                ],
            }
        )
    )
    fixture = world.read(request, solar, "exact")
    for module in (MODULE, priced.MODULE):
        entry_proof.success(build_model(180, module), module)
    path = discover_path(output, image, catalog, fixture, executable)
    image_axioms = checked_module(
        output,
        "PayloadImage",
        image_source(model, catalog, image, mir, fixture, path),
        3,
        timeout=180,
    )
    mir_axioms = checked_module(
        output, "PayloadMIR", mir_source(model), 3, timeout=180, memory=6144
    )
    echo = bytes.fromhex("5a5f5260205ff3")
    opcode_definitions = {row["name"]: row for row in catalog["evmir"]}
    cold_call = opcode_definitions["call"]["forks"][priced.FORK]["base_gas"]
    sample_paid = path.prefix_cost + 2
    setup_paid = sample_paid + path.between_cost
    cases = {
        "unpaid-prefix": (17, 0, path.prefix_cost - 1, b"\0", "out-of-gas"),
        "unpaid-gas": (17, 0, sample_paid - 1, b"\0", "out-of-gas"),
        "unpaid-between": (17, 0, setup_paid - 1, b"\0", "out-of-gas"),
        "unpaid-call": (17, 0, setup_paid + cold_call - 1, b"\0", "out-of-gas"),
        "cold-zero-cap": (2**256 - 1, 0, 50_000, echo, "success"),
        "warm-value-cap": (42, 7, 51_000, echo, "success"),
        "excess-value": (1, 2**256 - 1, 51_000, echo, "revert"),
        "nested-commit": (2**256 - 1, 7, 120_000, child_code(False), "success"),
        "nested-zero": (0, 0, 110_000, child_code(False), "success"),
        "nested-rollback": (55, 3, 130_000, child_code(True), "revert"),
    }
    results = {
        label: replay_case(
            output,
            image,
            fixture,
            executable,
            label,
            *case,
            path,
            opcode_definitions,
            callback=label.startswith("nested-"),
            warm=label == "warm-value-cap",
        )
        for label, case in cases.items()
    }
    (output / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": priced.digest(Path(solar).read_bytes()),
                "replay_sha256": priced.digest(Path(executable).read_bytes()),
                "runtime_sha256": priced.digest(image),
                "mir_sha256": priced.digest(mir.encode()),
                "world_sha256": priced.digest(request.read_bytes()),
                "source_sha256": priced.digest(args.source.read_bytes()),
                "abi_and_bytecode_capture_neutral": True,
                "optimization": args.optimization,
                "entry_path": [stage.pc for stage in path.before + path.between],
                "gas_pc": path.sample,
                "call_pc": path.call,
                "prefix_gas": path.prefix_cost,
                "between_gas": path.between_cost,
                "axioms": image_axioms + mir_axioms,
                "cases": results,
            },
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
