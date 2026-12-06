//! The source differential's report: the three shapes of its examples, and what the reader
//! refuses of it.

use super::{envelope, examples};
use solar_certify_schema::{
    Document, Envelope, Kind, ReadError, VERSION,
    differential::{SourceDifferential, Verdict},
    readable_versions,
};

fn body(document: Document) -> String {
    let Document::SourceDifferential(d) = document else { unreachable!() };
    serde_json::to_string(&d).unwrap()
}

/// `body`, read as a `source_differential` at the current version.
fn read(body: &str) -> Result<Envelope, ReadError> {
    Envelope::from_json(&envelope(&VERSION.to_string(), "source_differential", body))
}

/// Asserts that `body` is refused, saying `why`.
fn refused(body: &str, why: &str) {
    let e = read(body).unwrap_err();
    assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{why}: {e}");
}

/// A check that agreed, one whose deployment alone diverges and one the front end stopped read
/// back as the shapes they are.
#[test]
fn source_differential_examples_read_as_their_shapes() {
    let shapes = [
        (examples::example(Kind::SourceDifferential), Verdict::Agree, true),
        (examples::diverging_differential(), Verdict::Diverge, true),
        (examples::stopped_differential(), Verdict::Incomplete, false),
    ];
    for (document, verdict, ran) in shapes {
        let Document::SourceDifferential(d) = read(&body(document.clone())).unwrap().document
        else {
            panic!("not a source_differential")
        };
        assert_eq!(d.verdict(), verdict);
        assert_eq!(matches!(d, SourceDifferential::Ran(_)), ran);
        assert_eq!(Document::from(d), document);
    }
    let Document::SourceDifferential(SourceDifferential::Ran(r)) =
        examples::diverging_differential()
    else {
        unreachable!()
    };
    assert!(r.divergences.is_empty() && !r.deployment.divergences.is_empty());
}

/// Either shape is read strictly: an unknown or a missing field, a key twice, a verdict,
/// pipeline or divergence kind outside its closed set, and a struct written as an array are
/// refused.
#[test]
fn source_differential_refuses_what_it_does_not_write() {
    let ran = body(examples::example(Kind::SourceDifferential));
    let stopped = body(examples::stopped_differential());
    refused(&ran.replacen('{', r#"{"extra":1,"#, 1), "unknown field `extra`");
    refused(&ran.replacen(r#""fuel":4096,"#, "", 1), "missing field `fuel`");
    refused(&ran.replacen('{', r#"{"fuel":1,"#, 1), "duplicate key `fuel`");
    refused(
        &ran.replacen(r#""verdict":"agree""#, r#""verdict":"agreed""#, 1),
        "unknown variant `agreed`",
    );
    refused(
        &ran.replacen(r#""solc_pipeline":"legacy""#, r#""solc_pipeline":"via_ir""#, 1),
        "unknown variant `via_ir`",
    );
    let diverge = body(examples::diverging_differential());
    refused(&diverge.replacen("solc-vs-solar", "solc-vs-solc", 1), "solc-vs-solc");
    refused(&diverge.replacen(r#""reverted""#, r#""aborted""#, 1), "did not match any variant");
    // A check that stopped always writes `functions`, `null` when it has none.
    let Document::SourceDifferential(SourceDifferential::Stopped(s)) =
        examples::stopped_differential()
    else {
        unreachable!()
    };
    let without = solar_certify_schema::differential::Stopped { functions: None, ..s };
    let text = serde_json::to_string(&without).unwrap();
    assert!(text.contains(r#""functions":null"#), "{text}");
    read(&text).unwrap();
    refused(&text.replacen(r#","functions":null"#, "", 1), "missing field `functions`");
    refused(
        &stopped.replacen(r#""verdict":"incomplete""#, r#""verdict":"stopped""#, 1),
        "unknown variant `stopped`",
    );
    refused(r#"["Vault","Vault.sol","error","no",null]"#, "neither the report of a check that ran");
}

/// A deployment's arguments are `0x` and lowercase hex of whole bytes, `"0x"` when there are
/// none: without the prefix, with an odd digit, uppercase or another character, they are refused.
#[test]
fn source_differential_refuses_unprefixed_arguments() {
    let ran = body(examples::example(Kind::SourceDifferential));
    assert!(ran.contains(r#""args":"0x""#), "{ran}");
    let diverge = body(examples::diverging_differential());
    let args = format!("{:064x}", 7);
    assert!(diverge.contains(&format!(r#""args":"0x{args}""#)), "{diverge}");
    for bad in ["", "0x7", "0X07", "0x0A", "07", "0xzz"] {
        refused(
            &ran.replacen(r#""args":"0x""#, &format!(r#""args":"{bad}""#), 1),
            "are not 0x and lowercase hex of whole bytes",
        );
    }
    refused(
        &diverge.replacen(&format!(r#""args":"0x{args}""#), &format!(r#""args":"{args}""#), 1),
        "deployment run 0's args",
    );
}

/// The kind is new at its version: no earlier version reads it.
#[test]
fn source_differential_reads_only_at_its_version() {
    assert_eq!(readable_versions(Kind::SourceDifferential).collect::<Vec<_>>(), [VERSION]);
}
