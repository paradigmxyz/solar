"""Discover internal transfers and check dynamic memory writes against live spills."""

import argparse
import json
from pathlib import Path

from check_abi_bytecode import FORK, ROOT, TIMEOUT, digest, replay_mir
from check_internal_call_layout import compile_mir
from check_spill_join import checked_module
from check_spill_layout import HEADER, image_source
from validator import (
    entry_proof,
    heap_entry,
    mir_state,
    native,
    source_mir,
    type_prune,
    world,
)

MODULE = "SolarTV.EVMIR.Transforms.CallDiscovery"
SOURCE = ROOT / "solar-tv/examples/mir/return-buffers/aliased-sites.mir"
VALUES = (11, 22, 33, 44)
PROOF_TIMEOUT = 300
LOOP = bytes([0x5B, 0x5F, 0x56])


def checked_source(text, image, catalog, replay):
    model = type_prune.export(text, replay, TIMEOUT)
    opcodes = {row["name"]: row for row in catalog["evmir"]}
    functions = ",".join(
        mir_state.function_body(body, opcodes) for body in model["functions"]
    )
    (owner,) = (
        body["id"] for body in model["functions"] if body["return_buffer"] == "ordered"
    )
    loop_image = entry_proof.image_definitions(LOOP)
    return f"""import {MODULE}
{image_source(image, catalog)}
open EVM.InternalCallLayout EVM.InternalCallLayout.CallDiscovery
set_option maxHeartbeats 16000000
set_option maxRecDepth 32768

def functions : MIR.State.Functions := [{functions}]
def entry : Nat := {model["dispatch_entry"]}
{source_mir.binding(text, model)}
theorem resultShape :
    (MIR.State.function functions {owner}).toOption.map (·.returns) =
      some [.word 256,.word 256,.word 256,.word 256] := rfl

def inputs : CallInputs :=
  {{calldata := [(0,0),(32,1),(64,2),(96,3),(128,4),(160,5),(192,6),(224,7)],
    bounds := [(5,⟨160,192⟩),(6,⟨0,32⟩),(7,⟨64,96⟩)]}}
def wordOverlapInputs : CallInputs :=
  {{inputs with bounds := [(5,⟨96,96⟩),(6,⟨0,32⟩),(7,⟨64,96⟩)]}}
def byteOverlapInputs : CallInputs :=
  {{inputs with bounds := [(5,⟨128,128⟩),(6,⟨0,32⟩),(7,⟨64,96⟩)]}}
def copyOverlapInputs : CallInputs :=
  {{inputs with bounds := [(5,⟨160,192⟩),(6,⟨0,64⟩),(7,⟨64,96⟩)]}}
def emptyCopyInputs : CallInputs :=
  {{inputs with bounds := [(5,⟨160,192⟩),(6,⟨0,0⟩)]}}

def root : Point := ⟨0,{{}}⟩
def search (spec : CallInputs) := discover spec cfg code (4 * code.size) root
-- proposed graphs
def orders : List (List Nat) := [[1,2,3,4],[4,3,2,1]]

def statesAt (points : List Point) (pc : Nat) : List Point :=
  points.filter fun point => point.pc == pc

def stackAt (points : List Point) (pc : Nat) (words : List Atom) : Bool :=
  let states := statesAt points pc
  !states.isEmpty && states.all (fun point => (point.facts.results .stack words).isSome)

def entryStates (points : List Point) (site : CallSite) : List Point :=
  (statesAt points site.callee).filter fun point =>
    decide (point.facts.lookup (.stack 0) = some (.literal (BitVec.ofNat 256 site.resume)))

def argumentsAt (points : List Point) (site : CallSite) (order : List Nat) : Bool :=
  let states := entryStates points site
  let words := .literal (BitVec.ofNat 256 site.resume) :: order.map Atom.input
  !states.isEmpty && states.all (fun point => (point.facts.results .stack words).isSome)

def bufferFacts (facts : PlacementFacts) (order : List Nat) (base : Word) : Bool :=
  decide (facts.lookup (.spill 32) = some (.literal base)) &&
    (facts.results .buffer (order.map Atom.input)).isSome

-- Follow every abstract edge from the named continuation until publication.
-- A terminal, failed transfer, or exhausted bound before the cut fails the check.
def reachesCut (spec : CallInputs) (cut : Nat) : Nat → Point → Bool
  | 0, point => point.pc == cut
  | fuel + 1, point =>
    if point.pc == cut then true else
    match successors spec cfg code point with
    | some edges => !edges.isEmpty && edges.all (reachesCut spec cut fuel)
    | none => false

def continuationPublishes (spec : CallInputs) (points : List Point) (resume cut : Nat) : Bool :=
  let starts := statesAt points resume
  !starts.isEmpty && starts.all (reachesCut spec cut points.length)

def bufferAt (spec : CallInputs) (points : List Point) (resume : Nat)
    (order : List Nat) : Option (Nat × Nat) :=
  points.findSome? fun point => do
    let base ← point.facts.lookup (.spill 32) >>= Atom.constant
    if (statesAt points point.pc).all (fun state => bufferFacts state.facts order base) &&
        continuationPublishes spec points resume point.pc then
      some (point.pc,base.toNat)
    else none

structure Route where
  site : CallSite
  order : List Nat
  published : Nat
  base : Nat

def certify (spec : CallInputs) (points : List Point) : Option (List Route) := do
  let sites := calls code points
  -- Every reached copy of a callee carries a continuation from a discovered transfer.
  if !points.all (fun point => !(sites.any (fun site => point.pc == site.callee)) ||
      sites.any (fun site => (entryStates points site).any (fun entry => decide (entry = point)))) then
    none
  else
    sites.mapM fun site => do
      let order ← orders.find? fun order => argumentsAt points site order &&
        stackAt points site.resume (order.map Atom.input)
      let (published,base) ← bufferAt spec points site.resume order
      some ⟨site,order,published,base⟩

def routes : List Route := (certify inputs graph).getD []

theorem closed : Closed inputs cfg code root graph = true := by decide +kernel

theorem twoRoutes :
    (certify inputs graph).isSome = true ∧ routes.length = 2 ∧
      (routes.map (·.order)).eraseDups.length = 2 := by decide +kernel

theorem resumeCuts :
    routes.all (fun route => stackAt graph route.site.resume (route.order.map Atom.input)) = true := by
  decide +kernel

theorem publicationCuts :
    routes.all (fun route =>
      continuationPublishes inputs graph route.site.resume route.published &&
        (statesAt graph route.published).all (fun state =>
          bufferFacts state.facts route.order (BitVec.ofNat 256 route.base))) = true := by
  decide +kernel

theorem resumePlacement (words : Nat → Word) (before after : Frame) (pcs : List Nat)
    (fromEntry : StackFrame.Path cfg code pcs before after)
    (initial : before.pc = 0) (binding : inputs.Valid words before.environment.input)
    (route : Route) (discovered : route ∈ routes) (arrived : after.pc = route.site.resume) :
    ∃ locations, readLocations after locations = some (route.order.map words) := by
  have keep := List.all_eq_true.mp resumeCuts route discovered
  have allPoints : ∀ point ∈ graph, point.pc = route.site.resume →
      (point.facts.results .stack (route.order.map Atom.input)).isSome = true := by
    intro point member here
    have covered := (Bool.and_eq_true_iff.mp keep).2
    apply List.all_eq_true.mp covered point
    simp [statesAt, member, here]
  have start : root.holds words before := by
    exact ⟨initial,by simp [root, PlacementFacts.matches, PlacementFacts.lookup]⟩
  obtain ⟨facts,live,seen⟩ := atCut words closed fromEntry binding start _ arrived
    (fun facts => (facts.results .stack (route.order.map Atom.input)).isSome = true) allPoints
  cases projected : facts.results .stack (route.order.map Atom.input) with
  | none => simp [projected] at seen
  | some locations =>
    exact ⟨locations,by simpa [Atom.eval, Function.comp_def] using PlacementFacts.results_sound live projected⟩

theorem publicationPlacement (words : Nat → Word) (before after : Frame) (pcs : List Nat)
    (path : StackFrame.Path cfg code pcs before after)
    (initial : before.pc = 0) (binding : inputs.Valid words before.environment.input)
    (route : Route) (discovered : route ∈ routes) (arrived : after.pc = route.published) :
    (WordLocation.spill 32).read after = some (BitVec.ofNat 256 route.base) ∧
      ∃ locations, readLocations after locations = some (route.order.map words) := by
  have check := (Bool.and_eq_true_iff.mp (List.all_eq_true.mp publicationCuts route discovered)).2
  have allPoints : ∀ point ∈ graph, point.pc = route.published →
      bufferFacts point.facts route.order (BitVec.ofNat 256 route.base) = true := by
    intro point member here
    apply List.all_eq_true.mp check point
    simp [statesAt, member, here]
  have start : root.holds words before := by
    exact ⟨initial,by simp [root, PlacementFacts.matches, PlacementFacts.lookup]⟩
  obtain ⟨facts,live,seen⟩ := atCut words closed path binding start _ arrived
    (fun facts => bufferFacts facts route.order (BitVec.ofNat 256 route.base) = true) allPoints
  simp only [bufferFacts, Bool.and_eq_true, decide_eq_true_eq] at seen
  refine ⟨PlacementFacts.read_sound live seen.1,?_⟩
  have values := seen.2
  cases projected : facts.results .buffer (route.order.map Atom.input) with
  | none => simp [projected] at values
  | some locations =>
    exact ⟨locations,by simpa [Atom.eval, Function.comp_def] using PlacementFacts.results_sound live projected⟩

def noPlacement (spec : CallInputs) (points : List Point) : Bool :=
  Closed spec cfg code root points && (certify spec points).isNone

theorem wordOverlap : noPlacement wordOverlapInputs wordGraph = true := by decide +kernel
theorem byteOverlap : noPlacement byteOverlapInputs byteGraph = true := by decide +kernel
theorem copyOverlap : noPlacement copyOverlapInputs copyGraph = true := by decide +kernel
theorem wrappingAddress :
    ({{bounds := [(5,⟨2^256-32,2^256-1⟩)]}} : CallInputs).range (.offset 5 32) = none := by
  decide +kernel

theorem emptyCopy :
    Closed emptyCopyInputs cfg code root emptyGraph = true ∧
      ((certify emptyCopyInputs emptyGraph).getD []).length = 2 := by decide +kernel

namespace Backedge
{loop_image}
theorem closes :
    (discover {{}} cfg code 4 root).map List.length = some 3 := by decide +kernel
end Backedge

#print axioms emptyCopy
#print axioms Backedge.closes
#print axioms resumePlacement
#print axioms publicationPlacement
#print axioms twoRoutes
#print axioms wordOverlap
#print axioms byteOverlap
#print axioms copyOverlap
#print axioms wrappingAddress
"""


def propose_graphs(directory, source):
    definitions, _, _ = source.partition("-- proposed graphs")
    render = r"""
def atomCode : Atom → String
  | .literal value => s!".literal {value.toNat}"
  | .input name => s!".input {name}"
  | .offset name delta => s!".offset {name} {delta.toNat}"

def listCode (items : List String) : String :=
  "[" ++ String.intercalate "," items ++ "]"

def pointCode (point : Point) : String :=
  let stack := point.facts.stack.map (fun word =>
    (word.map (fun atom => "some (" ++ atomCode atom ++ ")")).getD "none")
  let spills := point.facts.spills.map (fun (slot, value) =>
    "(" ++ toString slot ++ "," ++ atomCode value ++ ")")
  "⟨" ++ toString point.pc ++ ",⟨" ++ listCode stack ++ "," ++ listCode spills ++ "⟩⟩"

def outputGraph (name : String) (spec : CallInputs) : IO Unit :=
  match search spec with
  | none => throw (IO.userError ("call graph did not close for " ++ name))
  | some points =>
    IO.println ("def " ++ name ++ " : List Point := " ++ listCode (points.map pointCode))

#eval outputGraph "graph" inputs
#eval outputGraph "wordGraph" wordOverlapInputs
#eval outputGraph "byteGraph" byteOverlapInputs
#eval outputGraph "copyGraph" copyOverlapInputs
#eval outputGraph "emptyGraph" emptyCopyInputs
"""
    result = entry_proof.lean(
        directory, "CallGraphProposal", definitions + render, PROOF_TIMEOUT, memory=4096
    )
    (directory / "CallGraphProposal.log").write_text(result.stdout + result.stderr)
    graphs = entry_proof.success(result, "call graph discovery")
    entry_proof.require(len(graphs.splitlines()) == 5, "expected five call graphs")
    return source.replace("-- proposed graphs", graphs)


def discovered_routes(directory):
    source = f"""import CheckedCallGraph
{HEADER}
#eval IO.println (toString (graph.length,
  routes.map (fun r => ([r.site.start, r.site.callee, r.site.resume, r.published, r.base],r.order))))
"""
    result = entry_proof.lean(
        directory, "GraphReport", source, PROOF_TIMEOUT, memory=4096
    )
    output = entry_proof.success(result, "call graph report")
    # Lean prints pairs with parentheses and lists with brackets.
    nodes, pairs = json.loads(output.strip().replace("(", "[").replace(")", "]"))
    return nodes, [
        {
            **dict(
                zip(
                    ("start", "callee", "resume", "published", "buffer"),
                    cut,
                    strict=True,
                )
            ),
            "order": order,
        }
        for cut, order in pairs
    ]


def case(directory, solar, replay, image, text, route, name, words, expected):
    calldata = b"".join(word.to_bytes(32, "big") for word in words)
    request = {"version": 1, "calldata": "0x" + calldata.hex()}
    path = directory / f"{name}.json"
    path.write_text(json.dumps(request))
    fixture = world.read(path, solar, "exact")
    result = heap_entry.observe(image, fixture, FORK, replay, TIMEOUT)
    returned = b"".join(word.to_bytes(32, "big") for word in expected)
    entry_proof.require(
        result[:2] == ["success", list(returned)], "unexpected bytecode return"
    )
    callee = heap_entry.observe(
        image, fixture, FORK, replay, TIMEOUT, pc=route["callee"]
    )
    entry_proof.require(route["start"] in callee["pcs"], "call site was not reached")
    entry_proof.require(
        list(map(int, callee["stack"])) == [route["resume"], *expected],
        "unexpected callee stack",
    )
    resume = heap_entry.observe(
        image, fixture, FORK, replay, TIMEOUT, pc=route["resume"]
    )
    entry_proof.require(
        list(map(int, resume["stack"])) == list(expected), "unexpected resume stack"
    )
    publication = heap_entry.observe(
        image, fixture, FORK, replay, TIMEOUT, pc=route["published"]
    )
    memory = bytes(publication["memory"])
    base = route["buffer"]
    entry_proof.require(
        route["resume"] in publication["pcs"], "publication skipped its continuation"
    )
    entry_proof.require(
        int.from_bytes(memory[32:64], "big") == base, "unexpected buffer address"
    )
    entry_proof.require(
        memory[base + 32 : base + 128] == returned[32:], "unexpected buffer words"
    )
    path.write_text(
        json.dumps(
            {
                **request,
                "mir_layout": {"functions": {"ordered": {"return_buffer": base}}},
            }
        )
    )
    mir = replay_mir(text, world.read(path, solar, None, kind="mir"), replay)
    entry_proof.require(
        [mir["outcome"], mir["data"]] == result[:2], "MIR and bytecode disagree"
    )
    return {
        "case": name,
        "input": list(words),
        "returned": list(expected),
        "resume": route["resume"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solar", "replay", "output"):
        parser.add_argument("--" + flag, required=True, type=Path)
    args = parser.parse_args()
    directory = args.output.resolve()
    directory.mkdir(parents=True)
    solar, replay = str(args.solar.resolve()), str(args.replay.resolve())
    compiler, artifact = compile_mir(solar, directory, SOURCE)
    image = bytes.fromhex(artifact["bin-runtime"])
    text = SOURCE.read_text()
    catalog = native.catalog(replay, TIMEOUT)
    source = propose_graphs(directory, checked_source(text, image, catalog, replay))
    axioms = checked_module(
        directory,
        "CheckedCallGraph",
        source,
        9,
        timeout=PROOF_TIMEOUT,
        memory=4096,
    )
    nodes, routes = discovered_routes(directory)
    forward = next(route for route in routes if route["order"] == [1, 2, 3, 4])
    reverse = next(route for route in routes if route["order"] == [4, 3, 2, 1])
    cases = []
    for name, route, selector, offset, width, dest, expected in [
        ("lower-bound", reverse, 0, 160, 0, 64, VALUES[::-1]),
        ("upper-bound", forward, 1, 192, 32, 96, VALUES),
        ("empty-copy", forward, 1, 160, 0, 128, VALUES),
        ("word-overlap", forward, 1, 96, 32, 96, (22, 22, 33, 44)),
        ("byte-overlap", forward, 1, 128, 32, 96, ((255 << 248) + 11, 22, 33, 44)),
        ("copy-overlap", forward, 1, 160, 64, 96, (0, 22, 33, 44)),
    ]:
        cases.append(
            case(
                directory,
                solar,
                replay,
                image,
                text,
                route,
                name,
                [selector, *VALUES, offset, width, dest],
                expected,
            )
        )
    loop_path = directory / "loop.json"
    loop_path.write_text('{"version":1,"gas":20}')
    loop = heap_entry.observe(
        LOOP, world.read(loop_path, solar, "exact"), FORK, replay, TIMEOUT
    )
    entry_proof.require(
        loop[:3] == ["out-of-gas", [], 0], "backedge did not exhaust gas"
    )
    (directory / "report.json").write_text(
        json.dumps(
            {
                "compiler": compiler,
                "compiler_sha256": digest(Path(solar).read_bytes()),
                "replay_sha256": digest(Path(replay).read_bytes()),
                "mir_sha256": digest(text.encode()),
                "runtime_sha256": digest(image),
                "capture_neutral": True,
                "import_correspondence": source_mir.evidence(),
                "graph_points": nodes,
                "routes": routes,
                "cases": cases,
                "loop": {"graph_points": 3, "gas": 20, "rust": loop[:3]},
                "axioms": axioms,
            },
            indent=2,
        )
        + "\n"
    )
    print(
        f"Checked {nodes} graph points, {len(routes)} call paths and {len(cases)} Rust replays"
    )


if __name__ == "__main__":
    main()
