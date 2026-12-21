//! Loops in the interchange: each loop's parent and exits in `source_facts`, the loop a
//! `loop_leaves` or `loop_candidate` is about, and the earlier versions of the three kinds.

use super::{envelope, examples};
use serde::Serialize;
use solar_certify_schema::{
    Document, Envelope, Kind, ReadError, VERSION, Version,
    interface::Interface,
    invariant::{self, LoopCandidate, LoopLeaves},
    readable_versions,
    source::{self, LoopExit, SourceFacts, check_loop_ref, loop_label, loop_owner},
    strict,
};

fn facts() -> SourceFacts {
    let Document::SourceFacts(f) = examples::example(Kind::SourceFacts) else { unreachable!() };
    f
}

fn leaves() -> LoopLeaves {
    let Document::LoopLeaves(l) = examples::example(Kind::LoopLeaves) else { unreachable!() };
    l
}

fn candidate() -> LoopCandidate {
    let Document::LoopCandidate(c) = examples::example(Kind::LoopCandidate) else { unreachable!() };
    c
}

/// Bump's interface: `bump(uint256)` (the leaves' and candidate's selector) holds the first loop,
/// `find(uint256)` the other two.
fn iface() -> Interface {
    let Document::Interface(mut i) = examples::example(Kind::Interface) else { unreachable!() };
    i.contract = "Bump".into();
    let f = i.functions[0].clone();
    let at = |name: &str, signature: &str, selector: u32, start: u32, end: u32| {
        let mut g = f.clone();
        g.name = name.into();
        g.signature = signature.into();
        g.selector = selector;
        g.declared_in = "Bump".into();
        g.span.file = "Bump.sol".into();
        (g.span.start, g.span.end) = (start, end);
        g
    };
    i.functions = vec![
        at("bump", "bump(uint256)", 0x6bb7b1d9, 100, 190),
        at("find", "find(uint256)", 0x2a0bd5d4, 195, 295),
    ];
    i
}

/// A loop as 2.1 states it: without its parent and exits.
fn old_loop(l: source::SourceLoop) -> source::v2_1::SourceLoop {
    source::v2_1::SourceLoop {
        function: l.function,
        kind: l.kind,
        span: l.span,
        depth: l.depth,
        creation_only: l.creation_only,
        counter: l.counter,
        trip_count: l.trip_count,
        body: l.body,
        invariants: l.invariants,
    }
}

/// The source facts as 2.1 states them.
fn old_facts(f: SourceFacts) -> source::v2_1::SourceFacts {
    let SourceFacts { contract, loops, recursion, features } = f;
    let loops = loops.into_iter().map(old_loop).collect();
    source::v2_1::SourceFacts { contract, loops, recursion, features }
}

/// The leaves as 2.1 states them: without `loop`.
fn old_leaves(l: LoopLeaves) -> invariant::v2_1::LoopLeaves {
    let LoopLeaves {
        function,
        r#loop: _,
        selector,
        nargs,
        nhw,
        cases,
        entry,
        iteration,
        tree,
        tree_source,
        header,
    } = l;
    invariant::v2_1::LoopLeaves {
        function,
        selector,
        nargs,
        nhw,
        cases,
        entry,
        iteration,
        tree,
        tree_source,
        header,
    }
}

/// The candidate as 2.1 states it: without `loop`.
fn old_candidate(c: LoopCandidate) -> invariant::v2_1::LoopCandidate {
    let LoopCandidate { function, r#loop: _, selector, source, source_invariant, invariant } = c;
    invariant::v2_1::LoopCandidate { function, selector, source, source_invariant, invariant }
}

/// A body read as a `source_facts` at `version`.
fn read_body(version: Version, body: &impl Serialize) -> Result<Envelope, ReadError> {
    let body = serde_json::to_string(body).unwrap();
    Envelope::from_json(&envelope(&version.to_string(), "source_facts", &body))
}

/// The example `source_facts`, edited, read at `version`.
fn read_facts(version: Version, edit: &dyn Fn(&mut SourceFacts)) -> Result<Envelope, ReadError> {
    let mut f = facts();
    edit(&mut f);
    read_body(version, &f)
}

/// Asserts that the edited example `source_facts` is refused at the current version, saying `why`.
fn refused(edit: &dyn Fn(&mut SourceFacts), why: &str) {
    let e = read_facts(VERSION, edit).unwrap_err();
    assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{why}: {e}");
}

/// Every version before 2.3, which named loops' parents and exits and the loop of leaves and
/// candidates, that reads `kind`.
fn earlier(kind: Kind) -> Vec<Version> {
    let named: Version = "2.3".parse().unwrap();
    let versions: Vec<Version> = readable_versions(kind).filter(|v| *v < named).collect();
    assert!(!versions.is_empty(), "{kind}");
    versions
}

/// The examples hold: the nested loop's parent is the loop around it, and the leaves and the
/// candidate are about Bump.bump's loop.
#[test]
fn examples_name_their_loops() {
    let f = facts();
    f.validate().unwrap();
    assert_eq!(f.loops[2].parent, Some(1));
    assert_eq!(f.loops[2].exits.len(), 2);
    assert_eq!(leaves().check_loop(&f, &iface()).unwrap().function, "Bump.bump");
    assert_eq!(candidate().check_loop(&f, &iface()).unwrap().function, "Bump.bump");
}

#[test]
fn source_facts_refuse_a_parent_not_listed_before() {
    refused(
        &|f| f.loops[2].parent = Some(2),
        "loop 2 (Bump.find): its parent, loop 2, is not listed before it",
    );
    refused(
        &|f| {
            f.loops[1].depth = 1;
            f.loops[1].parent = Some(2);
        },
        "loop 1 (Bump.find): its parent, loop 2, is not listed before it",
    );
    refused(&|f| f.loops[2].parent = Some(7), "its parent, loop 7, is not a loop of the document");
}

#[test]
fn source_facts_refuse_a_parent_at_another_depth() {
    refused(
        &|f| f.loops[2].depth = 2,
        "loop 2 (Bump.find): its parent, loop 1, is at depth 0, not 1",
    );
}

#[test]
fn source_facts_refuse_a_parent_exactly_off_depth_0() {
    refused(&|f| f.loops[2].parent = None, "loop 2 (Bump.find): at depth 1 it has no parent");
    refused(
        &|f| f.loops[1].parent = Some(0),
        "loop 1 (Bump.find): at depth 0 it has a parent, loop 0",
    );
    // The field is never omitted, even at depth 0.
    #[derive(Serialize)]
    struct LoopWithoutParent {
        #[serde(flatten)]
        rest: source::v2_1::SourceLoop,
        exits: Vec<LoopExit>,
    }
    #[derive(Serialize)]
    struct FactsWithoutParent {
        contract: String,
        loops: Vec<LoopWithoutParent>,
        recursion: Vec<source::Recursion>,
        features: Vec<source::Feature>,
    }
    let SourceFacts { contract, loops, recursion, features } = facts();
    let loops = loops
        .into_iter()
        .map(|l| LoopWithoutParent { exits: l.exits.clone(), rest: old_loop(l) })
        .collect();
    let body = FactsWithoutParent { contract, loops, recursion, features };
    let e = read_body(VERSION, &body).unwrap_err();
    assert!(e.to_string().contains("missing field `parent`"), "{e}");
}

#[test]
fn source_facts_refuse_a_parent_in_another_function() {
    refused(
        &|f| f.loops[2].parent = Some(0),
        "loop 2 (Bump.find): its parent, loop 0, is in Bump.bump",
    );
}

#[test]
fn source_facts_refuse_a_parent_that_does_not_hold_the_loop() {
    refused(
        &|f| f.loops[2].span.end = 295,
        "loop 2 (Bump.find): its parent, loop 1, at Bump.sol:200..290, does not hold it",
    );
    refused(
        &|f| f.loops[2].span.file = "Other.sol".into(),
        "its parent, loop 1, at Bump.sol:200..290, does not hold it",
    );
}

#[test]
fn source_facts_refuse_empty_spans() {
    refused(
        &|f| f.loops[0].span.end = 120,
        "loop 0 (Bump.bump): its span Bump.sol:120..120 is empty",
    );
    refused(&|f| f.loops[0].span.end = 100, "its span Bump.sol:120..100 is empty");
    refused(
        &|f| f.loops[2].exits[0].span.end = 250,
        "loop 2 (Bump.find): exit 0's span Bump.sol:250..250 is empty",
    );
}

#[test]
fn source_facts_refuse_exits_out_of_source_order() {
    refused(
        &|f| f.loops[2].exits.swap(0, 1),
        "loop 2 (Bump.find): exit 1, at Bump.sol:250..256, does not start after exit 0, at Bump.sol:262..271",
    );
    refused(
        &|f| {
            let e = f.loops[2].exits[1].clone();
            f.loops[2].exits = vec![e.clone(), e];
        },
        "exit 1, at Bump.sol:262..271, does not start after exit 0",
    );
}

#[test]
fn source_facts_refuse_exits_outside_the_loop() {
    refused(
        &|f| f.loops[1].exits[0].span.end = 291,
        "loop 1 (Bump.find): exit 0, at Bump.sol:262..291, is outside the loop",
    );
}

/// `validate` lists every way a document does not hold, not only the first.
#[test]
fn source_facts_validate_lists_every_problem() {
    let mut f = facts();
    f.loops[2].parent = None;
    f.loops[0].span.end = f.loops[0].span.start;
    assert_eq!(
        f.validate().unwrap_err(),
        [
            "loop 0 (Bump.bump): its span Bump.sol:120..120 is empty",
            "loop 2 (Bump.find): at depth 1 it has no parent",
        ]
    );
}

/// A leaves' or candidate's `loop` is a loop of the contract's source facts, named by its label
/// and in its selector's function.
#[test]
fn loop_refs_are_checked() {
    let (f, i) = (facts(), iface());
    assert_eq!(check_loop_ref(&f, &i, Some("Bump.find"), None, 2).unwrap().depth, 1);
    assert_eq!(check_loop_ref(&f, &i, None, Some(0x2a0bd5d4), 2).unwrap().depth, 1);
    assert_eq!(
        check_loop_ref(&f, &i, Some("Bump.bump"), None, 3).unwrap_err(),
        "loop 3 is not a loop of Bump's source_facts, which lists 3"
    );
    assert_eq!(
        check_loop_ref(&f, &i, Some("Bump.bump"), None, 1).unwrap_err(),
        "loop 1 of Bump's source_facts is in Bump.find (declared as Bump.find), not Bump.bump"
    );
    let other = LoopLeaves { r#loop: 1, ..leaves() };
    assert_eq!(
        other.check_loop(&f, &i).unwrap_err(),
        "loop 1 of Bump's source_facts is in Bump.find (declared as Bump.find), not Bump.bump"
    );
    let unnamed = LoopLeaves { function: None, r#loop: 2, selector: 0x2a0bd5d4, ..leaves() };
    assert_eq!(unnamed.check_loop(&f, &i).unwrap().function, "Bump.find");
    let out = LoopCandidate { r#loop: 9, ..candidate() };
    assert_eq!(
        out.check_loop(&f, &i).unwrap_err(),
        "loop 9 is not a loop of Bump's source_facts, which lists 3"
    );
}

/// Overloads share a label: a leaves' or candidate's selector must be that of the external
/// function whose definition holds its loop, which the interface gives (the facts carry no
/// selector), and a loop that no external function holds takes none.
#[test]
fn loop_refs_check_the_selector() {
    let (mut f, mut i) = (facts(), iface());
    // bump(uint256, uint256), an overload of bump(uint256), holds the second and third loops.
    f.loops[1].function = "Bump.bump".into();
    f.loops[2].function = "Bump.bump".into();
    i.functions[1].name = "bump".into();
    i.functions[1].signature = "bump(uint256,uint256)".into();
    let overload = LoopLeaves { r#loop: 1, ..leaves() };
    assert_eq!(
        overload.check_loop(&f, &i).unwrap_err(),
        "loop 1 of Bump's source_facts is in bump(uint256,uint256) (0x2a0bd5d4), not 0x6bb7b1d9"
    );
    let candidate = LoopCandidate { r#loop: 1, ..candidate() };
    assert_eq!(
        candidate.check_loop(&f, &i).unwrap_err(),
        "loop 1 of Bump's source_facts is in bump(uint256,uint256) (0x2a0bd5d4), not 0x6bb7b1d9"
    );
    let right = LoopCandidate { r#loop: 1, selector: 0x2a0bd5d4, ..candidate };
    assert_eq!(right.check_loop(&f, &i).unwrap().depth, 0);
    // An internal function of the same name holds the first loop.
    i.functions[0].span.end = 110;
    assert_eq!(
        leaves().check_loop(&f, &i).unwrap_err(),
        "loop 0 of Bump's source_facts is in Bump.bump, which no external function of selector 0x6bb7b1d9 holds"
    );
}

/// A loop a base declares and the contract inherits: the facts name it by its declaring contract,
/// the routes, leaves and candidates by the contract's label (`Child.f`), and the interface's
/// `declared_in` and span join the two.
#[test]
fn inherited_loops_are_named_by_the_contract() {
    let (mut f, mut i) = (facts(), iface());
    f.contract = "Child".into();
    for l in &mut f.loops {
        l.function = l.function.replacen("Bump.", "Base.", 1);
    }
    i.contract = "Child".into();
    for g in &mut i.functions {
        g.declared_in = "Base".into();
    }
    let l = &f.loops[0];
    assert_eq!(loop_label(&i, l), "Child.bump");
    assert_eq!(loop_owner(&i, l).unwrap().selector, 0x6bb7b1d9);
    let c = LoopCandidate { function: "Child.bump".into(), ..candidate() };
    assert_eq!(c.check_loop(&f, &i).unwrap().function, "Base.bump");
    let declared = LoopCandidate { function: "Base.bump".into(), ..candidate() };
    assert_eq!(
        declared.check_loop(&f, &i).unwrap_err(),
        "loop 0 of Child's source_facts is in Child.bump (declared as Base.bump), not Base.bump"
    );
    // An override in Child does not hold Base's loop.
    i.functions[0].declared_in = "Child".into();
    assert!(c.check_loop(&f, &i).unwrap_err().contains("no external function"));
}

/// A loop index means something only in the facts of the interface's contract: Base's facts with
/// Child's interface are refused before any index is read, and Child's own are the control.
#[test]
fn loop_refs_need_one_contract() {
    let (mut child, mut base, mut i) = (facts(), facts(), iface());
    i.contract = "Child".into();
    child.contract = "Child".into();
    base.contract = "Base".into();
    // Child's facts list find's two loops at 1 and 2 (find is declared in Child) and bump's at 0;
    // Base's list bump's loop at 0.
    i.functions[0].declared_in = "Base".into();
    child.loops[0].function = "Base.bump".into();
    base.loops = vec![child.loops[0].clone()];
    for l in &mut child.loops[1..] {
        l.function = l.function.replacen("Bump.", "Child.", 1);
    }
    i.functions[1].declared_in = "Child".into();
    let c = LoopCandidate { function: "Child.bump".into(), ..candidate() };
    assert_eq!(c.check_loop(&child, &i).unwrap().function, "Base.bump");
    assert_eq!(
        c.check_loop(&base, &i).unwrap_err(),
        "the source facts are Base's and the interface Child's: they describe two contracts"
    );
    let g = LoopLeaves {
        function: Some("Child.find".into()),
        r#loop: 1,
        selector: 0x2a0bd5d4,
        ..leaves()
    };
    assert_eq!(g.check_loop(&child, &i).unwrap().depth, 0);
}

/// At every earlier version, a `source_facts` without loops reads as the current version's; one
/// with loops is refused, since those versions name neither a loop's parent nor its exits; and the
/// current shape is not an earlier one.
#[test]
fn earlier_source_facts_read_only_without_loops() {
    for v in earlier(Kind::SourceFacts) {
        let doc = read_facts(v, &|f| f.loops.clear()).unwrap();
        assert_eq!(doc.version, v);
        assert_eq!(doc.document, SourceFacts { loops: vec![], ..facts() }.into());

        let e = read_body(v, &old_facts(facts())).unwrap_err();
        let why = format!(
            "a version {v} source_facts that the current version cannot state: Bump lists 3 loops, and names neither a loop's parent nor its exits"
        );
        assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(&why), "{v}: {e}");

        let e = read_facts(v, &|_| {}).unwrap_err();
        assert!(e.to_string().contains("unknown field `parent`"), "{v}: {e}");
    }
}

/// At every earlier version, a `loop_leaves` or `loop_candidate` is refused, since it names no
/// loop, and the current shape is not an earlier one: the old shape is read strictly before it is
/// refused. Given the loop, an earlier one is the current document (`about`).
#[test]
fn earlier_loop_leaves_and_candidates_are_refused() {
    for (kind, document, current, old) in [
        (
            Kind::LoopLeaves,
            Document::from(leaves()),
            serde_json::to_string(&leaves()).unwrap(),
            serde_json::to_string(&old_leaves(leaves())).unwrap(),
        ),
        (
            Kind::LoopCandidate,
            Document::from(candidate()),
            serde_json::to_string(&candidate()).unwrap(),
            serde_json::to_string(&old_candidate(candidate())).unwrap(),
        ),
    ] {
        for v in earlier(kind) {
            let at = |body: &str| Envelope::from_json(&envelope(&v.to_string(), kind.name(), body));
            let e = at(&old).unwrap_err();
            let why = format!("a version {v} {kind} names no loop");
            assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(&why), "{v}: {e}");
            let e = at(&current).unwrap_err();
            assert!(e.to_string().contains("unknown field `loop`"), "{v}: {e}");
        }
        let again: Document = match kind {
            Kind::LoopLeaves => {
                strict::from_str::<invariant::v2_1::LoopLeaves>(&old).unwrap().about(0).into()
            }
            _ => strict::from_str::<invariant::v2_1::LoopCandidate>(&old).unwrap().about(0).into(),
        };
        assert_eq!(again, document);
    }
}
