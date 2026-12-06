//! The route `knownContexts` of `asm_cert`: the checker with contexts and known constants
//! (`AssembleCtxKnown.checkXK`), on the contexts certificate's fields and `knowns`.

use super::examples;
use solar_certify_schema::{Document, Envelope, cert::AsmRoute};

#[test]
fn the_route_is_written_as_lean_reads_it() {
    assert_eq!(serde_json::to_string(&AsmRoute::KnownContexts).unwrap(), r#""knownContexts""#);
    let route: AsmRoute = serde_json::from_str(r#""knownContexts""#).unwrap();
    assert_eq!(route, AsmRoute::KnownContexts);
}

#[test]
fn a_known_contexts_certificate_reads_back() {
    let document = examples::known_contexts_asm_cert();
    let Document::AsmCert(cert) = &document else { unreachable!() };
    assert_eq!(cert.route, AsmRoute::KnownContexts);
    assert!(cert.ctxs.is_some() && cert.knowns.is_some() && cert.gas_bound.is_some());
    let text = Envelope::new(document.clone()).to_json();
    assert_eq!(Envelope::from_json(&text).unwrap().document, document);
}
