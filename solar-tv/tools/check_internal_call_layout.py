"""Check emitted internal dispatch, recursive continuations, and return publication."""

import argparse
import json
from pathlib import Path

import check_backend_entry as backend
from check_abi_bytecode import FORK, ROOT, TIMEOUT, digest, replay_mir
from check_spill_join import checked_module, groups
from check_spill_layout import Trace, image_source
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)
from validator.check import build_model, run

MODULE = "SolarTV.EVMIR.Transforms.InternalCallLayout"
SOURCE = ROOT / "solar-tv/examples/mir/return-buffers/dispatch-recursive.mir"
RESUME, BUFFER, SLOT, PUBLISHED = 41, 224, 256, 52


def compile_mir(solar, output, source=SOURCE):
    args = [
        solar,
        source,
        "-j1",
        "-Onone",
        f"--evm-version={FORK}",
        "-Zmir-pipeline=none",
        "--emit=abi,bin,bin-runtime",
    ]

    def artifact(flags):
        result = entry_proof.success(
            run([*args, *flags], ROOT, TIMEOUT), "lowered MIR compiler"
        )
        return json.loads(
            next(
                line for line in result.splitlines() if line.startswith('{"contracts"')
            )
        )

    normal = artifact([])
    captured = artifact([f"-Zsolar-tv={output / 'captures'}", "-Zsolar-tv-capture"])
    entry_proof.require(normal == captured, "capture changed the compiled MIR")
    (contract,) = normal["contracts"].values()
    return normal["version"], contract


def physical_paths(directory, image, catalog):
    source = image_source(image, catalog)
    checked_module(directory, "InternalCallImage", source)
    opcodes = {row["opcode"]: row for row in catalog["evmir"]}
    traces = {}

    def path(name, start, stop, stack, branches=None, guard=("", ""), jumps=()):
        trace = Trace(
            image,
            opcodes,
            start,
            stack,
            guard=guard,
            branches=branches or {},
            static_jumps=frozenset(jumps),
        )
        trace.step()
        while trace.pc != stop and len(trace.steps) < 24:
            trace.step()
        assert trace.pc == stop
        groups(directory, "InternalCallImage", name, trace)
        traces[name] = trace

    path("EntryTransfer", 8, 13, ["(args 0)", "(args 1)", "(args 2)"], jumps=[12])
    path(
        "PlainDispatch",
        13,
        29,
        [str(RESUME), "1", "(args 0)", "(args 1)"],
        branches={21: (False, "rfl")},
        jumps=[28],
    )
    path(
        "RecursiveDispatch",
        13,
        80,
        [str(RESUME), "2", "(args 0)", "(args 1)"],
        branches={21: (True, "decide +kernel"), 75: (False, "rfl")},
        jumps=[79],
    )
    path("PlainReturn", 29, RESUME, [str(RESUME), "(args 0)"], jumps=[40])
    path(
        "RecursiveBase",
        80,
        "ret.toNat",
        ["ret", "(args 0)", "0"],
        branches={84: (False, "rfl")},
        guard=("(valid : ret.toNat ∈ code.jumps 0)", "valid"),
    )
    path(
        "RecursiveDescent",
        80,
        80,
        ["ret", "(args 0)", "(args 1)"],
        branches={84: (True, "exact nonzero")},
        guard=("(nonzero : args 1 ≠ 0)", "nonzero"),
        jumps=[112],
    )
    path(
        "RecursiveResume",
        113,
        "ret.toNat",
        ["(args 0)", "(args 1)", "ret"],
        guard=("(valid : ret.toNat ∈ code.jumps 0)", "valid"),
    )
    path("Publication", RESUME, PUBLISHED, ["(args 0)", "(args 1)"])
    return traces


def placement_source(bound, traces):
    def pcs(name):
        return [row[0] for row in traces[name].steps]

    publication = traces["Publication"]
    # These compile-time relocations are checked by the physical path proof.
    assert [(store.address, store.value) for store in publication.stores] == [
        (SLOT, "(args 1)"),
        (32, str(BUFFER)),
    ]
    return (
        "import "
        + MODULE
        + "\n"
        + "\n".join(f"import {name}" for name in traces)
        + "\nopen SolarTV EvmRules Execution EVM.State EVM.InternalCallLayout\n"
        + bound
        + f"""
set_option maxRecDepth 32768
set_option maxHeartbeats 12000000
set_option Elab.async false
open MIR.State (Machine Value ValueType)

def pairPlacement : MIR.State.FunctionPlacement := {{returnBuffer := some {BUFFER}}}
def placed (env : World.Environment) : MIR.State.Config :=
  {{fork := .cancun, environment := env, context := {{}}, available := [], entry := true,
    layout := {{functions := [("pick",pairPlacement),("plain",pairPlacement),("recursive",pairPlacement)]}}}}
def scalar (word : Word) : Value := .scalar ⟨256,word⟩

theorem callTransfer (env : World.Environment) (journal : Journal) (args : Nat → Word)
    (caller : MIR.State.Frame) :
    MeteredPrefix cfg journal (EntryTransfer.frame8 env journal args 0 0)
      journal ⟨env,image,13,[{RESUME},args 0,args 1,args 2],[],[],0⟩ 3 14 ∧
    arguments ⟨env,image,13,[{RESUME},args 0,args 1,args 2],[],[],0⟩ [.stack 1,.stack 2,.stack 3] =
      some [scalar (args 0),scalar (args 1),scalar (args 2)] ∧
    MIR.State.transition 1 (placed env) functions
      ⟨{{function := 0, next := 3, entered := true}},[],
        {{caller with locals := [(1,scalar (args 0)),(3,scalar (args 1)),(5,scalar (args 2))]}}⟩ =
      .ok (.next 0 ⟨{{function := 1}},
        [⟨{{function := 0,next := 4,entered := true}},
          {{caller with locals := [(1,scalar (args 0)),(3,scalar (args 1)),(5,scalar (args 2))]}},
          some 6,.word 256⟩],
        {{caller with arguments := [scalar (args 0),scalar (args 1),scalar (args 2)],locals := []}}⟩) := by
  refine ⟨EntryTransfer.path env journal args 0 0,rfl,?_⟩
  simp [MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.readValue, MIR.State.start,
    MIR.State.typedWords, MIR.State.Value.fits, MIR.State.ValueType.same, MIR.State.callSignature,
    MIR.State.next, MIR.State.advance, functions, placed, scalar, List.mapM, List.mapM.loop,
    Bind.bind, Except.bind, Pure.pure, Except.pure]

theorem dispatchArguments (env : World.Environment) (journal : Journal) (args : Nat → Word) :
    let plain : Frame := ⟨env,image,29,[{RESUME},args 0],[],[],0⟩
    let recursive : Frame := ⟨env,image,80,[{RESUME},args 0,args 1],[],[],0⟩
    MeteredPrefix cfg journal (PlainDispatch.frame13 env journal args 0 0) journal
      plain {len(traces["PlainDispatch"].steps)} {traces["PlainDispatch"].gas} ∧
    MeteredPrefix cfg journal (RecursiveDispatch.frame13 env journal args 0 0) journal
      recursive {len(traces["RecursiveDispatch"].steps)} {traces["RecursiveDispatch"].gas} ∧
    arguments plain [.stack 1] = some [scalar (args 0)] ∧
    arguments recursive [.stack 1,.stack 2] = some [scalar (args 0),scalar (args 1)] :=
  ⟨PlainDispatch.path env journal args 0 0, RecursiveDispatch.path env journal args 0 0, rfl, rfl⟩

theorem dispatcherChoice (env : World.Environment) (args : Nat → Word) (caller : MIR.State.Frame)
    (stack : List MIR.State.Continuation) (second : Bool) :
    let dispatch := {{caller with arguments := [scalar (if second then 2 else 1),scalar (args 0),scalar (args 1)]}}
    MIR.State.transition 1 (placed env) functions ⟨{{function := 1,entered := true}},stack,dispatch⟩ =
      .ok (.next 0 ⟨{{function := 1,block := if second then 2 else 1,predecessor := some 0}},stack,dispatch⟩) := by
  cases second <;> rfl

theorem recursiveLayout {{first last : Frame}}
    (path : Balanced cfg code 3 2 first last) : last.stack.drop 2 = first.stack.drop 3 :=
  path.suffix

theorem recursiveShapes :
    StackFrame.endHeight cfg code {pcs("RecursiveBase")} 3 = some 2 ∧
    StackFrame.endHeight cfg code {pcs("RecursiveDescent")} 3 = some 4 ∧
    StackFrame.endHeight cfg code {pcs("RecursiveResume")} 3 = some 2 := by decide +kernel

theorem published (env : World.Environment) (journal : Journal) (args : Nat → Word) :
    MeteredPrefix cfg journal (Publication.frame{RESUME} env journal args 0 0) journal
      ⟨env,image,{PUBLISHED},[args 0],Publication.memory2 args 0,[],0⟩
      {len(publication.steps)} {publication.gas} ∧
    readWord (Publication.memory2 args 0) 32 = {BUFFER} ∧
    readWord (Publication.memory2 args 0) {SLOT} = args 1 ∧
    pairMemory [] {BUFFER} (args 1) = .ok (Publication.memory2 args 0) ∧
    arguments ⟨env,image,{PUBLISHED},[args 0],Publication.memory2 args 0,[],0⟩
      [.stack 0,.spill {SLOT}] = some [scalar (args 0),scalar (args 1)] := by
  have storedExtra : readWord (Publication.memory2 args 0) {SLOT} = args 1 := by
    unfold Publication.memory2
    rw [EVM.SpillLayout.read_put_disjoint (Publication.memory1 args 0) 288 32 {SLOT} {BUFFER} (by decide)]
    exact EVM.SpillLayout.read_put _ _ _ _ (by decide)
  refine ⟨Publication.path env journal args 0 0,EVM.SpillLayout.read_put _ _ _ _ (by decide),storedExtra,?_,?_⟩
  · have extent : expand [] {SLOT} 32 = .ok (EVM.SpillLayout.pad [] 288) := rfl
    have active : expand (Publication.memory1 args 0) 32 32 = .ok (Publication.memory1 args 0) := by
      simp [expand, requiredWords, memoryWords, memoryLimit]
    have stored : writeBytes (EVM.SpillLayout.pad [] 288) {SLOT} (wordBytes (args 1)) =
        Publication.memory1 args 0 := rfl
    simp only [pairMemory, show (({BUFFER} : Word)+32).toNat = {SLOT} from rfl,
      extent, Bind.bind, Except.bind, stored, active, Pure.pure, Except.pure]
    simp [Publication.memory2, EVM.SpillLayout.put, EVM.SpillLayout.pad]
  · simpa [arguments, WordLocation.read, scalar, List.mapM, List.mapM.loop] using storedExtra

theorem logicalPublication (env : World.Environment) (frame : MIR.State.Frame) (first extra : Word)
    (params : List ValueType) (blocks : List MIR.State.Block) :
    MIR.State.publishReturns (placed env) ⟨params,[.word 256,.word 256],blocks,some "pick"⟩
      [.scalar ⟨256,first⟩,.scalar ⟨256,extra⟩] frame =
    (pairMemory frame.memory {BUFFER} extra).map (fun memory => {{frame with memory}}) :=
  publish_pair _ _ _ _ _ _ _ _ rfl rfl

def resumeCursor : MIR.State.Cursor := {{function := 0,next := 4,entered := true}}
def returnFromPick (second : Bool) (caller child : MIR.State.Frame) (first extra : Word) : Machine :=
  let locals := if second then [(11,scalar first),(16,scalar extra)] else [(5,scalar first),(10,scalar extra)]
  ⟨{{function := 1,block := if second then 2 else 1,next := 4,entered := true}},
    [⟨resumeCursor,caller,some 6,.word 256⟩],{{child with memory := [],locals}}⟩

def resumedPick (caller child : MIR.State.Frame) (first : Word) (memory : List Byte) : Machine :=
  ⟨resumeCursor,[],{{caller with
    world := child.world
    memory := memory
    returnData := child.returnData
    creationIndex := child.creationIndex
    builtinIndex := child.builtinIndex
    messageGas := child.messageGas
    locals := MIR.State.put caller.locals 6 (scalar first)}}⟩

theorem matchedReturn (env : World.Environment) (journal : Journal) (args : Nat → Word)
    (caller child : MIR.State.Frame) (second : Bool) :
    MeteredPrefix cfg journal (Publication.frame{RESUME} env journal args 0 0) journal
      ⟨env,image,{PUBLISHED},[args 0],Publication.memory2 args 0,[],0⟩
      {len(publication.steps)} {publication.gas} ∧
    MIR.State.transition 1 (placed env) functions (returnFromPick second caller child (args 0) (args 1)) =
      .ok (.next 0 (resumedPick caller child (args 0) (Publication.memory2 args 0))) := by
  obtain ⟨path,_,_,writes,_⟩ := published env journal args
  refine ⟨path,?_⟩
  cases second <;>
    simp [MIR.State.transition, MIR.State.function, MIR.State.required, MIR.State.readValue,
      MIR.State.typedWords, MIR.State.Value.fits, MIR.State.assignValue,
      MIR.State.effect, MIR.State.next, functions, scalar, returnFromPick, resumedPick,
      List.mapM, List.mapM.loop, Bind.bind, Except.bind, Pure.pure, Except.pure] <;>
    rw [logicalPublication env _ (args 0) (args 1)] <;>
    dsimp only [Except.map] <;>
    rw [writes] <;> rfl

#print axioms callTransfer
#print axioms dispatchArguments
#print axioms dispatcherChoice
#print axioms recursiveShapes
#print axioms recursiveLayout
#print axioms published
#print axioms logicalPublication
#print axioms matchedReturn
"""
    )


def entry_setup(fixture):
    return (
        backend.setup(fixture).partition("\ndef runMir")[0]
        + f"""
def runMir (memory : List Byte) :=
  let slots : List (String × MIR.State.FunctionPlacement) :=
    [("pick",{{returnBuffer := some {BUFFER}}}),("plain",{{returnBuffer := some {BUFFER}}}),
      ("recursive",{{returnBuffer := some {BUFFER}}})]
  MIR.State.execute 1024 {{mirCfg with layout := {{functions := slots}}}} functions entry
    {{world := journal, memory, arguments := []}}
"""
    )


def transaction_cases(solar, replay, directory, image, text, model, catalog):
    reports = []
    for selector, value, depth in (
        (1, 42, 0),
        (2, 0, 0),
        (2, 2**256 - 1, 3),
        (3, 42, 0),
    ):
        case = directory / f"{selector}-{depth}"
        case.mkdir()
        request = case / "world.json"
        calldata = b"".join(
            word.to_bytes(32, "big") for word in (selector, value, depth)
        )
        request.write_text(
            json.dumps({"version": 1, "calldata": "0x" + calldata.hex()})
        )
        evm_world = world.read(request, solar, "exact")
        cfg_mir = {
            "functions": {
                name: {"return_buffer": BUFFER}
                for name in ("pick", "plain", "recursive")
            },
        }
        mir_request = case / "mir-world.json"
        mir_request.write_text(
            json.dumps({**json.loads(request.read_text()), "mir_layout": cfg_mir})
        )
        mir_world = world.read(mir_request, solar, None, kind="mir")
        mir = replay_mir(text, mir_world, replay)
        source = backend.bindings(model, catalog, image, text) + entry_setup(evm_world)
        observed = backend.certify(case, source)
        assert [observed["status"], observed["data"]] == [mir["outcome"], mir["data"]]
        raw = {}
        for gas in (
            observed["required"] - 1,
            observed["required"],
            observed["required"] + 17,
        ):
            read = heap_entry.observe(
                image, {**evm_world, "gas": gas}, FORK, replay, TIMEOUT
            )
            assert read[:3] == (
                ["out-of-gas", [], 0]
                if gas < observed["required"]
                else [mir["outcome"], mir["data"], gas - observed["charged"]]
            )
            raw[gas] = read
        if selector != 3:
            received = heap_entry.observe(
                image, evm_world, FORK, replay, TIMEOUT, pc=13
            )
            published = heap_entry.observe(
                image, evm_world, FORK, replay, TIMEOUT, pc=PUBLISHED
            )
            assert list(map(int, received["stack"])) == [RESUME, selector, value, depth]
            assert int.from_bytes(bytes(published["memory"][32:64]), "big") == BUFFER
            assert int.from_bytes(
                bytes(published["memory"][SLOT : SLOT + 32]), "big"
            ) == int.from_bytes(bytes(mir["data"][32:]), "big")
        reports.append(
            {
                "selector": selector,
                "depth": depth,
                "lean": observed,
                "mir": mir,
                "rust": raw,
            }
        )
    return reports


def reject_changed_slot(
    directory, solar, replay, image, text, model, catalog, expected
):
    assert image[43:46] == bytes.fromhex("610100")
    changed = image[:45] + bytes([32]) + image[46:]
    fixture = world.read(directory / "1-0/world.json", solar, "exact")
    observed = heap_entry.observe(changed, fixture, FORK, replay, TIMEOUT)
    assert observed[:2] == ["success", expected[:32] + [0] * 32]
    assert observed[1] != expected
    source = backend.bindings(model, catalog, changed, text) + entry_setup(fixture)
    source += f"""
theorem changedSlot :
    (execute 1024 cfg journal {{frame with gas := 1000000}}).toOption.map
      (fun result => (result.stop,result.data)) = some (.success,{observed[1]}) := by decide +kernel
theorem rejects :
    ((execute 1024 cfg journal {{frame with gas := 1000000}}).toOption.map (·.data)) ≠
      ((observeMir (runMir [])).map (·.data)) := by decide +kernel
#print axioms changedSlot
#print axioms rejects
"""
    axioms = checked_module(directory, "ChangedReturnSlot", source, 2)
    return {"runtime_sha256": digest(changed), "rust": observed, "axioms": axioms}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument("--" + flag, required=True, type=Path)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True)
    solar, replay = str(args.solar.resolve()), str(args.replay.resolve())
    compiler, artifact = compile_mir(solar, output)
    text = SOURCE.read_text()
    image = bytes.fromhex(artifact["bin-runtime"])
    catalog = native.catalog(replay, TIMEOUT)
    model = type_prune.export(text, replay, TIMEOUT)
    entry_proof.success(build_model(TIMEOUT, "SolarTV"), "SolarTV")
    traces = physical_paths(output, image, catalog)
    operations = {op["name"]: op for op in catalog["evmir"]}
    functions = ",".join(
        mir_state.function_body(body, operations) for body in model["functions"]
    )
    binding = (
        f"def functions : MIR.State.Functions := [{functions}]\n"
        f"def entry : Nat := {model['dispatch_entry']}\n"
        + source_mir.binding(text, model)
    )
    axioms = checked_module(
        output, "PlacementBinding", placement_source(binding, traces), 8
    )
    reports = transaction_cases(solar, replay, output, image, text, model, catalog)
    changed = reject_changed_slot(
        output, solar, replay, image, text, model, catalog, reports[0]["mir"]["data"]
    )
    (output / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": digest(Path(solar).read_bytes()),
                "replay_sha256": digest(Path(replay).read_bytes()),
                "mir_sha256": digest(text.encode()),
                "runtime_sha256": digest(image),
                "capture_neutral": True,
                "import_correspondence": source_mir.evidence(),
                "axioms": axioms,
                "cases": reports,
                "changed_return_slot": changed,
            },
            indent=2,
        )
        + "\n"
    )
    print(
        f"Checked {len(traces)} symbolic windows and {len(reports)} entry paths",
        flush=True,
    )


if __name__ == "__main__":
    main()
