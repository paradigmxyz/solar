//! The route `knownContexts` of `asm_cert`: the checker with contexts and known constants
//! (`AssembleCtxKnown.checkXK`), on the contexts certificate's fields and `knowns`.

use super::{
    bounded_memory::{known, refused},
    examples,
};
use solar_certify_schema::{
    Document, Envelope,
    cert::{AsmCert, AsmRoute},
};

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

/// `knownContexts` states its gas bound: Lean's reader refuses the fixture with gas null.
#[test]
fn known_contexts_without_a_gas_bound_is_refused() {
    refused(
        AsmCert { gas_bound: None, ..known() },
        "the route knownContexts states its gas bound at the final EVM IR's fixed fuel, and \
         gas_bound is null",
    );
}
