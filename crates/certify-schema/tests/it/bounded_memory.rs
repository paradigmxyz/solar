//! The route `boundedMemory` of `asm_cert`: the checker with bounded memory
//! (`SolidCore.Refinement.Solar.AssembleCtxMem.checkXM`), on the fields of `knownContexts` and
//! `mem`, and what the reader refuses of the fields each route reads.

use super::{examples, written::unwritable};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Int, Kind, ReadError,
    cert::{AsmCert, AsmRoute, LengthDecode},
};

pub(super) fn cert(document: Document) -> AsmCert {
    let Document::AsmCert(c) = document else { unreachable!() };
    c
}

pub(super) fn bounded() -> AsmCert {
    cert(examples::bounded_memory_asm_cert())
}

pub(super) fn known() -> AsmCert {
    cert(examples::known_contexts_asm_cert())
}

/// `c` is refused when written and when read, with `why`.
pub(super) fn refused(c: AsmCert, why: &str) {
    let err = Envelope::from_json(&unwritable(c, why)).unwrap_err();
    let message = err.to_string();
    assert!(
        matches!(err, ReadError::Json(_))
            && message.contains("an asm_cert whose route's fields do not hold: ")
            && message.contains(why),
        "{why}: {err}"
    );
}

#[test]
fn the_route_is_written_as_lean_reads_it() {
    assert_eq!(serde_json::to_string(&AsmRoute::BoundedMemory).unwrap(), r#""boundedMemory""#);
    let route: AsmRoute = serde_json::from_str(r#""boundedMemory""#).unwrap();
    assert_eq!(route, AsmRoute::BoundedMemory);
    assert_eq!(serde_json::to_string(&LengthDecode::SolidityBytes).unwrap(), r#""solidityBytes""#);
    for route in [
        AsmRoute::Loop,
        AsmRoute::Known,
        AsmRoute::Contexts,
        AsmRoute::Recursive,
        AsmRoute::RunContexts,
        AsmRoute::KnownContexts,
        AsmRoute::BoundedMemory,
    ] {
        assert_eq!(serde_json::to_string(&route).unwrap(), format!(r#""{}""#, route.name()));
    }
}

#[test]
fn a_bounded_memory_certificate_reads_back() {
    let document = examples::bounded_memory_asm_cert();
    let c = cert(document.clone());
    assert_eq!(c.route, AsmRoute::BoundedMemory);
    assert!(c.ctxs.is_some() && c.knowns.is_some() && c.gas_bound.is_none() && c.mem.is_some());
    let text = Envelope::new(document.clone()).to_json();
    assert_eq!(Envelope::from_json(&text).unwrap().document, document);
}

/// Every example holds: `mem` is null on every route but `boundedMemory`.
#[test]
fn every_example_holds() {
    for document in [
        examples::example(Kind::AsmCert),
        examples::recursive_asm_cert(),
        examples::run_contexts_asm_cert(),
        examples::known_contexts_asm_cert(),
        examples::bounded_memory_asm_cert(),
    ] {
        let c = cert(document);
        c.validate().unwrap_or_else(|e| panic!("{:?}: {e:?}", c.route));
        assert_eq!(c.mem.is_some(), c.route == AsmRoute::BoundedMemory, "{:?}", c.route);
    }
}

#[test]
fn a_memory_bound_on_another_route_is_refused() {
    let mem = bounded().mem;
    refused(
        AsmCert { mem: mem.clone(), ..known() },
        "route knownContexts has a memory bound, which only boundedMemory states",
    );
    for document in [
        examples::example(Kind::AsmCert),
        examples::recursive_asm_cert(),
        examples::run_contexts_asm_cert(),
    ] {
        let c = cert(document);
        let why = format!("route {} has a memory bound", c.route.name());
        refused(AsmCert { mem: mem.clone(), ..c }, &why);
    }
}

#[test]
fn bounded_memory_without_a_bound_is_refused() {
    refused(AsmCert { mem: None, ..bounded() }, "route boundedMemory has no memory bound");
}

#[test]
fn bounded_memory_with_a_gas_bound_is_refused() {
    refused(
        AsmCert { gas_bound: Some(Int::from(1502803)), ..bounded() },
        "route boundedMemory has a gas bound",
    );
}

#[test]
fn the_known_contexts_fields_are_required() {
    for c in [bounded(), known()] {
        let route = c.route.name();
        refused(AsmCert { ctxs: None, ..c.clone() }, &format!("route {route} has no ctxs"));
        refused(AsmCert { knowns: None, ..c }, &format!("route {route} has no knowns"));
    }
}

#[test]
fn a_bound_without_slots_or_blocks_is_refused() {
    let mut c = bounded();
    c.mem.as_mut().unwrap().slots.clear();
    refused(c, "the memory bound names no slot");
    let mut c = bounded();
    c.mem.as_mut().unwrap().blocks.clear();
    refused(c, "the memory bound names no block");
}

#[test]
fn a_bound_past_the_programs_blocks_is_refused() {
    // The example's program has two blocks, 0 and 1.
    let mut c = bounded();
    assert_eq!(c.ctxs.as_ref().unwrap().len(), 2);
    c.mem.as_mut().unwrap().blocks = vec![1, 2];
    refused(c, "the memory bound's block 2 is not one of the program's 2 blocks");
}

/// The contexts routes' `maxs` is, block by block, the largest `max` of that block's contexts,
/// as Lean's reader requires: an entry more or fewer than `ctxs` has blocks, or a block's entry
/// another number, is refused. The other routes' `maxs` is not read against `ctxs`.
#[test]
fn contexts_maxs_are_their_contexts_largest() {
    for c in [cert(examples::run_contexts_asm_cert()), known(), bounded()] {
        let route = c.route.name();
        let ctxs = c.ctxs.clone().unwrap();
        assert_eq!(ctxs.len(), 2);
        let mut longer = c.clone();
        longer.maxs.push(0);
        refused(longer, &format!("route {route}'s maxs has 3 entries for the 2 blocks of ctxs"));
        let mut shorter = c.clone();
        shorter.maxs.pop();
        refused(shorter, &format!("route {route}'s maxs has 1 entries for the 2 blocks of ctxs"));
        let largest = ctxs[1].iter().map(|x| x.max).max().unwrap();
        let mut other = c;
        other.maxs[1] = largest + 1;
        refused(
            other,
            &format!(
                "route {route}'s maxs gives block 1 {}, not {largest}, the largest max of its contexts",
                largest + 1
            ),
        );
    }
    let mut c = cert(examples::example(Kind::AsmCert));
    assert_eq!(c.route, AsmRoute::Contexts);
    c.maxs.push(0);
    c.validate().unwrap();
}

/// A slot is a storage key, a word: a negative one, or one at 2^256 or above, which would alias
/// a lower slot modulo 2^256, is refused.
#[test]
fn a_slot_outside_the_words_is_refused() {
    let two_256 = "115792089237316195423570985008687907853269984665640564039457584007913129639936";
    for (slot, why) in [
        ("-1", "the memory bound's slot -1 is negative".to_string()),
        (two_256, format!("the memory bound's slot {two_256} is not below 2^256")),
    ] {
        let mut c = bounded();
        c.mem.as_mut().unwrap().slots.push(slot.parse().unwrap());
        refused(c, &why);
    }
    let mut c = bounded();
    let top = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
    c.mem.as_mut().unwrap().slots.push(top.parse().unwrap());
    c.validate().unwrap();
}

/// The memory and the block fuel are sizes: a negative `base`, `per_word`, `entry`, `body` or
/// `exit` is refused.
#[test]
fn a_negative_size_is_refused() {
    let minus = || Int::from(-1);
    let mut c = bounded();
    c.mem.as_mut().unwrap().base = minus();
    refused(c, "the memory bound's base -1 is negative");
    let mut c = bounded();
    c.mem.as_mut().unwrap().per_word = minus();
    refused(c, "the memory bound's per_word -1 is negative");
    for field in ["entry", "body", "exit"] {
        let mut c = bounded();
        let fuel = &mut c.mem.as_mut().unwrap().fuel;
        *match field {
            "entry" => &mut fuel.entry,
            "body" => &mut fuel.body,
            _ => &mut fuel.exit,
        } = minus();
        refused(c, &format!("the memory bound's fuel {field} -1 is negative"));
    }
}

/// A memory bound is a struct of its fields: an unknown field, in it or its fuel, is refused.
#[test]
fn a_bound_with_an_unknown_field_is_refused() {
    let text = Envelope::new(bounded()).to_json();
    for (from, to) in [
        (r#""per_word": "32","#, r#""per_word": "32", "top": "0","#),
        (r#""exit": "0""#, r#""exit": "0", "loop": "0""#),
    ] {
        let edited = text.replacen(from, to, 1);
        assert_ne!(edited, text);
        let e = Envelope::from_json(&edited).unwrap_err().to_string();
        assert!(e.contains("unknown field"), "{e}");
    }
}

/// The versions before 2.5, which adds `mem`.
const EARLIER: [&str; 5] = ["2.0", "2.1", "2.2", "2.3", "2.4"];

/// `text` at an earlier `version`.
fn at(text: &str, version: &str) -> String {
    let current = format!(r#""version": "{BASE_VERSION}""#);
    let at = text.replacen(&current, &format!(r#""version": "{version}""#), 1);
    assert_ne!(at, text);
    at
}

/// An `asm_cert` before 2.5 has no `mem`: one without it reads with `mem` null.
#[test]
fn earlier_versions_read_without_a_memory_bound() {
    for document in [examples::example(Kind::AsmCert), examples::recursive_asm_cert()] {
        let text = Envelope::new(document.clone()).to_json();
        let old = text.replacen("\n    \"mem\": null,", "", 1);
        assert_ne!(old, text);
        for version in EARLIER {
            let read = Envelope::from_json(&at(&old, version)).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(read.version.to_string(), version);
            assert_eq!(read.document, document, "{version}");
        }
    }
}

/// Before 2.5 `mem` is no field: an `asm_cert` with one, null or a bound, is refused.
#[test]
fn earlier_versions_refuse_a_memory_bound() {
    for document in [examples::example(Kind::AsmCert), examples::bounded_memory_asm_cert()] {
        let text = Envelope::new(document).to_json();
        for version in EARLIER {
            let e = Envelope::from_json(&at(&text, version)).unwrap_err().to_string();
            assert!(e.contains("unknown field `mem`"), "{version}: {e}");
        }
    }
}
