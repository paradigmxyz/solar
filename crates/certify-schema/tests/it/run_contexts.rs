//! The route `runContexts` of `asm_cert`: the execution route's checker with contexts
//! (`AssembleCtx.checkX`), on the contexts certificate's fields.

use super::examples;
use solar_certify_schema::{
    Document, Envelope, Kind, VERSION,
    cert::{AsmCert, AsmRoute},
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

/// The current shape at an earlier `version`: an `asm_cert` without `mem`, which 2.5 adds.
fn at(text: &str, version: &str) -> String {
    let at = text.replacen(
        &format!(r#""version": "{VERSION}""#),
        &format!(r#""version": "{version}""#),
        1,
    );
    assert_ne!(at, text);
    at.replacen("\n    \"mem\": null,", "", 1)
}

/// 2.5 adds the routes `runContexts`, `knownContexts` and `boundedMemory`: an `asm_cert` of one
/// is refused at every earlier version, with why, and one of another route reads there as the
/// same document.
#[test]
fn earlier_versions_refuse_the_routes() {
    let Document::AsmCert(bounded) = examples::bounded_memory_asm_cert() else { unreachable!() };
    // The 2.4 shape of a boundedMemory certificate: its fields without `mem`.
    let bounded = AsmCert { mem: None, ..bounded };
    for (document, route) in [
        (examples::run_contexts_asm_cert(), "runContexts"),
        (examples::known_contexts_asm_cert(), "knownContexts"),
        (bounded.into(), "boundedMemory"),
    ] {
        let text = Envelope::new(document).to_json();
        for version in ["2.0", "2.1", "2.2", "2.3", "2.4"] {
            let e = Envelope::from_json(&at(&text, version)).unwrap_err().to_string();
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

/// Every other kind's 2.4 shape is its 2.5 shape, and an `asm_cert`'s is its 2.5 shape without
/// `mem`: each example reads at 2.4 as itself.
#[test]
fn every_other_kind_reads_at_2_4() {
    for &kind in Kind::ALL {
        let document = examples::example(kind);
        let read = Envelope::from_json(&at(&Envelope::new(document.clone()).to_json(), "2.4"))
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(read.version.to_string(), "2.4");
        assert_eq!(read.document, document, "{kind}");
    }
}
