//! The closure a `spec_export` or `loop_heads` names: what the reader refuses of it, and the
//! shapes before it.

use super::{examples, v2_4, written::unwritable};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Kind, ReadError, Sha256,
    loops::LoopHeads,
    manifest::Remapping,
    readable_versions,
    spec::{SpecClosure, SpecExport},
};

fn export() -> SpecExport {
    let Document::SpecExport(e) = examples::closure_spec_export() else { unreachable!() };
    e
}

fn heads() -> LoopHeads {
    let Document::LoopHeads(h) = examples::example(Kind::LoopHeads) else { unreachable!() };
    h
}

/// Asserts that `edit` makes each document's closure refused when written and when read, saying
/// `why`.
fn refused(edit: &dyn Fn(&mut SpecClosure), why: &str) {
    let mut e = export();
    edit(e.closure.as_mut().unwrap());
    let mut h = heads();
    edit(h.closure.as_mut().unwrap());
    for (kind, text) in [("spec_export", unwritable(e, why)), ("loop_heads", unwritable(h, why))] {
        let err = Envelope::from_json(&text).unwrap_err();
        let prefix = format!("a {kind} whose closure does not hold: ");
        let message = err.to_string();
        assert!(
            matches!(err, ReadError::Json(_)) && message.contains(&prefix) && message.contains(why),
            "{kind}: {why}: {err}"
        );
    }
}

/// The examples hold: an export of one file names no closure, and a closure run's export and the
/// loop heads name theirs.
#[test]
fn spec_closure_examples_hold() {
    let Document::SpecExport(one) = examples::example(Kind::SpecExport) else { unreachable!() };
    assert_eq!(one.closure, None);
    export().closure.unwrap().validate().unwrap();
    heads().closure.unwrap().validate().unwrap();
}

#[test]
fn spec_closure_refuses_a_path_listed_twice() {
    refused(&|c| c.sources.push(c.sources[0].clone()), " is listed twice");
}

#[test]
fn spec_closure_refuses_a_digest_of_other_sources() {
    refused(
        &|c| c.source_closure_sha256 = Sha256([7; 32]),
        "the digest of its sources and remappings",
    );
    // The digest covers the remappings, and every file.
    refused(
        &|c| {
            c.remappings.push(Remapping {
                context: String::new(),
                prefix: "x/".into(),
                path: "lib/".into(),
            });
        },
        "the digest of its sources and remappings",
    );
    refused(&|c| c.sources[0].sha256 = Sha256([8; 32]), "the digest of its sources and remappings");
}

/// A `spec_export` (2.1 to 2.3; 2.0 reads through its own shape) or `loop_heads` of a version
/// before the closure reads as one of a single file; the current shape is refused at those
/// versions, and the old shape at the current one.
#[test]
fn spec_closures_before_2_4_read_without_one() {
    let Document::SpecExport(one) = examples::example(Kind::SpecExport) else { unreachable!() };
    let one_heads = LoopHeads { closure: None, ..heads() };
    for (kind, plain, named) in [
        (Kind::SpecExport, Document::from(one), examples::closure_spec_export()),
        (Kind::LoopHeads, Document::from(one_heads), Document::from(heads())),
    ] {
        let text = Envelope::new(plain.clone()).to_json();
        // The body's keys are sorted, and `closure` sorts first in both.
        let field = "\"body\": {\n    \"closure\": null,";
        assert_eq!(text.matches(field).count(), 1, "{kind}");
        let old = text.replacen(field, "\"body\": {", 1);
        let at = |t: &str, version: &str| {
            t.replacen(
                &format!(r#""version": "{BASE_VERSION}""#),
                &format!(r#""version": "{version}""#),
                1,
            )
        };
        let earlier: Vec<String> = readable_versions(kind)
            .filter(|v| *v < v2_4() && (kind == Kind::LoopHeads || v.to_string() != "2.0"))
            .map(|v| v.to_string())
            .collect();
        assert!(!earlier.is_empty(), "{kind}");
        for version in &earlier {
            let read =
                Envelope::from_json(&at(&old, version)).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(&read.version.to_string(), version);
            assert_eq!(read.document, plain, "{kind} at {version}");
            let current = Envelope::new(named.clone()).to_json();
            let e = Envelope::from_json(&at(&current, version)).unwrap_err().to_string();
            assert!(e.contains("unknown field `closure`"), "{kind} at {version}: {e}");
        }
        let e = Envelope::from_json(&old).unwrap_err().to_string();
        assert!(e.contains("missing field `closure`"), "{kind}: {e}");
    }
}
