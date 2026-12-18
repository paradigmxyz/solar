//! The route `runContexts` of `asm_cert`: the execution route's checker with contexts
//! (`AssembleCtx.checkX`), on the contexts certificate's fields.

use super::{
    bounded_memory::{cert, refused},
    examples,
    written::Written,
};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Int, Kind,
    cert::{AsmCert, AsmRoute, Frames},
    request::{CertifyRequest, LeanOptions},
};

#[test]
fn the_route_is_written_as_lean_reads_it() {
    assert_eq!(serde_json::to_string(&AsmRoute::RunContexts).unwrap(), r#""runContexts""#);
    let route: AsmRoute = serde_json::from_str(r#""runContexts""#).unwrap();
    assert_eq!(route, AsmRoute::RunContexts);
}

#[test]
fn a_run_contexts_certificate_reads_back() {
    let document = examples::run_contexts_asm_cert();
    let Document::AsmCert(cert) = &document else { unreachable!() };
    assert_eq!(cert.route, AsmRoute::RunContexts);
    assert!(cert.ctxs.is_some() && cert.gas_bound.is_none());
    let text = Envelope::new(document.clone()).to_json();
    assert_eq!(Envelope::from_json(&text).unwrap().document, document);
}

/// The current shape at an earlier `version`: an `asm_cert` without `mem`, which 2.5 adds, and a
/// `certify_request` without empty `budgets`, which 2.6 adds.
fn at(text: &str, version: &str) -> String {
    let at = text.replacen(
        &format!(r#""version": "{BASE_VERSION}""#),
        &format!(r#""version": "{version}""#),
        1,
    );
    assert_ne!(at, text);
    let at = at.replacen("\n    \"mem\": null,", "", 1);
    at.replacen("\n      \"budgets\": {},", "", 1)
}

/// 2.5 adds the routes `runContexts`, `knownContexts` and `boundedMemory`: an `asm_cert` of one
/// is refused at every earlier version, with why, and one of another route reads there as the
/// same document.
#[test]
fn earlier_versions_refuse_the_routes() {
    for (document, route) in [
        (examples::run_contexts_asm_cert(), "runContexts"),
        (examples::known_contexts_asm_cert(), "knownContexts"),
        (examples::bounded_memory_asm_cert(), "boundedMemory"),
    ] {
        // The 2.4 shape: the certificate's fields without `mem`.
        let mut written: Written = Written::of(document);
        written.body.remove("mem").unwrap();
        for version in ["2.0", "2.1", "2.2", "2.3", "2.4"] {
            written.version = version.to_string();
            let e = Envelope::from_json(&written.to_json()).unwrap_err().to_string();
            assert!(
                e.contains(&format!(
                    "a version {version} asm_cert has the route {route}, which version 2.5 adds"
                )),
                "{route} at {version}: {e}"
            );
        }
    }
    for document in [examples::example(Kind::AsmCert), examples::recursive_asm_cert()] {
        let text = Envelope::new(document.clone()).to_json();
        for version in ["2.0", "2.1", "2.2", "2.3", "2.4"] {
            let read = Envelope::from_json(&at(&text, version)).unwrap();
            assert_eq!(read.version.to_string(), version);
            assert_eq!(read.document, document, "{version}");
        }
    }
}

/// Every other kind's 2.4 shape is its current shape, an `asm_cert`'s is its current shape
/// without `mem`, and a `certify_request`'s without `budgets`: each example, a request's without
/// its module budgets, reads at 2.4 as itself.
#[test]
fn every_other_kind_reads_at_2_4() {
    // `creation_code` is new at 2.7, and no earlier version reads it.
    for &kind in Kind::ALL.iter().filter(|&&k| k != Kind::CreationCode) {
        let document = match examples::example(kind) {
            Document::CertifyRequest(r) => {
                let lean = LeanOptions::new(r.lean.heartbeats, r.lean.max_rec_depth);
                CertifyRequest { lean, ..r }.into()
            }
            other => other,
        };
        let read = Envelope::from_json(&at(&Envelope::new(document.clone()).to_json(), "2.4"))
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(read.version.to_string(), "2.4");
        assert_eq!(read.document, document, "{kind}");
    }
}

fn run_contexts() -> AsmCert {
    cert(examples::run_contexts_asm_cert())
}

/// Lean's reader refuses each refusal fixture of `runContexts`
/// (`Certify/Tests/Stages/RunContextsControls.lean`), each the certificate with one field
/// changed: with ctxs null, with a gas bound, with knowns, with frames, skipping a block, or with
/// calls.
#[test]
fn the_lean_refusal_fixtures_are_refused() {
    let c = run_contexts();
    let blocks = c.ctxs.as_ref().unwrap().len();
    refused(AsmCert { ctxs: None, ..c.clone() }, "the route runContexts without ctxs");
    refused(
        AsmCert { gas_bound: Some(Int::from(1502803)), ..c.clone() },
        "the route runContexts states no gas bound",
    );
    refused(
        AsmCert { knowns: Some(vec![vec![]; blocks]), ..c.clone() },
        "the route runContexts takes no knowns",
    );
    refused(
        AsmCert { frames: Some(Frames { blocks: vec![], calls: vec![] }), ..c.clone() },
        "the route runContexts takes no frames",
    );
    refused(
        AsmCert { skipped: vec![1], ..c.clone() },
        "the route runContexts checks every block, so it skips none",
    );
    let mut calls = c;
    calls.cert.calls = true;
    refused(
        calls,
        "the route runContexts is for code without calls; code with calls takes certify_ctx",
    );
}

/// Each route with contexts checks every block of code without calls, against contexts that state
/// each block's needs, types and creations, and reads no frames.
#[test]
fn the_contexts_routes_share_their_rules() {
    for c in [
        run_contexts(),
        cert(examples::known_contexts_asm_cert()),
        cert(examples::bounded_memory_asm_cert()),
    ] {
        let route = c.route.name();
        refused(
            AsmCert { skipped: vec![0], ..c.clone() },
            &format!("the route {route} checks every block, so it skips none"),
        );
        let mut calls = c.clone();
        calls.cert.calls = true;
        refused(
            calls,
            &format!(
                "the route {route} is for code without calls; code with calls takes certify_ctx"
            ),
        );
        refused(
            AsmCert { frames: Some(Frames { blocks: vec![], calls: vec![] }), ..c.clone() },
            &format!("the route {route} takes no frames"),
        );
        let base = "the base of a certificate with contexts has no needs, types or creations";
        let mut needs = c.clone();
        needs.cert.needs.push(1);
        refused(needs, base);
        let mut types = c.clone();
        types.cert.types.push(vec![Some(true)]);
        refused(types, base);
        let mut creates = c;
        creates.cert.creates = true;
        refused(creates, base);
    }
}

/// The writers refuse what the reader refuses: a `boundedMemory` certificate without its bound
/// is not written, by either writer.
#[test]
fn a_bounded_memory_certificate_without_its_bound_is_not_written() {
    let c = AsmCert { mem: None, ..cert(examples::bounded_memory_asm_cert()) };
    let envelope = Envelope::new(c);
    for e in [envelope.try_to_json().unwrap_err(), envelope.try_to_json_compact().unwrap_err()] {
        assert_eq!(e.kind, Kind::AsmCert);
        assert_eq!(e.version, BASE_VERSION);
        assert!(e.why.contains("route boundedMemory has no memory bound"), "{e}");
    }
}

/// The routes with contexts, each certificate.
fn contexts_routes() -> [AsmCert; 3] {
    [
        run_contexts(),
        cert(examples::known_contexts_asm_cert()),
        cert(examples::bounded_memory_asm_cert()),
    ]
}

// The checker reads `cert.top`, each word of `knowns` and `gas_bound` as natural numbers
// (`AsmCertJ.toDoc`'s `parseDec`); every other number of a certificate is a `u32` or a `u64`,
// and the memory bound's are checked on their own. On each route with contexts, each of the three
// that the route reads is refused at -1, when written and when read.

#[test]
fn the_contexts_routes_refuse_a_negative_top() {
    for mut c in contexts_routes() {
        let route = c.route.name();
        c.cert.top = Int::from(-1);
        refused(c, &format!("the route {route}'s cert.top -1 is negative"));
    }
}

#[test]
fn the_contexts_routes_refuse_a_negative_known_word() {
    for mut c in contexts_routes().into_iter().filter(|c| c.knowns.is_some()) {
        let route = c.route.name();
        c.knowns.as_mut().unwrap()[1][0] = Some(Int::from(-1));
        refused(
            c,
            &format!("the route {route}'s knowns give block 1 the word -1, which is negative"),
        );
    }
}

#[test]
fn the_contexts_routes_refuse_a_negative_gas_bound() {
    for c in contexts_routes().into_iter().filter(|c| c.gas_bound.is_some()) {
        let route = c.route.name();
        refused(
            AsmCert { gas_bound: Some(Int::from(-1)), ..c },
            &format!("the route {route}'s gas bound -1 is negative"),
        );
    }
}

/// The routes before 2.5 read as they did: a `contexts` certificate with a negative `top` is
/// still written and read.
#[test]
fn earlier_routes_keep_their_numbers() {
    let mut c = cert(examples::example(Kind::AsmCert));
    assert_eq!(c.route, AsmRoute::Contexts);
    c.cert.top = Int::from(-1);
    let text = Envelope::new(c.clone()).to_json();
    assert_eq!(Envelope::from_json(&text).unwrap().document, c.into());
}
