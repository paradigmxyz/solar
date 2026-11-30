//! The interchange's schema, versions and examples.

mod examples;

use snapbox::{assert_data_eq, file};
use solar_certify_schema::{Body, Document, Envelope, Kind, ReadError, VERSION, stage::Stage};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn schema_text() -> String {
    let mut s = serde_json::to_string_pretty(&solar_certify_schema::json_schema()).unwrap();
    s.push('\n');
    s
}

/// The committed JSON Schema is the one the types generate. Bless with `SNAPSHOTS=overwrite`.
#[test]
fn json_schema_is_committed() {
    assert_data_eq!(schema_text(), file!["../../schema/solar-certify.schema.json"].raw());
}

/// The schema never changes without a new version: `schema/versions.json` holds the digest of the
/// schema of every released version, and this version's must be the current schema's. A change to
/// the types needs a new entry, at a raised minor version for an addition and a raised major
/// version otherwise; a released entry is never edited.
#[test]
fn schema_changes_raise_the_version() {
    let versions: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(include_str!("../../schema/versions.json")).unwrap();
    let current = sha256_hex(schema_text().as_bytes());
    let recorded =
        versions.get(&VERSION.to_string()).and_then(|v| v.as_str()).unwrap_or_else(|| {
            panic!(
                "schema/versions.json has no entry for {VERSION}: add \"{VERSION}\": \"{current}\""
            )
        });
    assert_eq!(
        recorded, current,
        "the schema changed but version {VERSION} is released: raise VERSION and record the new digest"
    );
    let latest = versions.keys().map(|k| k.parse::<solar_certify_schema::Version>().unwrap()).max();
    assert_eq!(latest, Some(VERSION), "schema/versions.json records a version above {VERSION}");
}

fn example_file(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"))
}

fn check_example(name: &str, document: Document) {
    let text = Envelope::new(document.clone()).to_json();
    assert_data_eq!(
        &text,
        snapbox::Data::read_from(&example_file(name), Some(snapbox::data::DataFormat::Text)).raw()
    );
    let read = Envelope::from_json(&text).unwrap();
    assert_eq!(read.version, VERSION);
    assert_eq!(read.document, document, "{name} does not read back as written");
}

/// Every kind has an example that writes as committed and reads back as itself.
#[test]
fn examples_round_trip() {
    for &kind in Kind::ALL {
        let document = examples::example(kind);
        assert_eq!(document.kind(), kind);
        check_example(kind.name(), document);
    }
    check_example("stage_evm", examples::evm_stage());
}

fn envelope(version: &str, kind: &str, body: &str) -> String {
    format!(
        r#"{{"schema": "solar-certify", "version": "{version}", "kind": "{kind}", "body": {body}}}"#
    )
}

fn admission_body() -> String {
    let text = Envelope::new(examples::example(Kind::Admission)).to_json();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["body"].to_string()
}

#[test]
fn readers_refuse_what_they_cannot_read() {
    let body = admission_body();
    let ok = envelope(&VERSION.to_string(), "admission", &body);
    assert!(Envelope::from_json(&ok).is_ok());

    // A document of an earlier minor version of this major version stays readable.
    for minor in 0..VERSION.minor {
        let older = envelope(&format!("{}.{minor}", VERSION.major), "admission", &body);
        assert_eq!(Envelope::from_json(&older).unwrap().version.minor, minor);
    }

    let newer = format!("{}.{}", VERSION.major, VERSION.minor + 1);
    let other = format!("{}.0", VERSION.major + 1);
    for v in [newer.as_str(), other.as_str()] {
        let e = Envelope::from_json(&envelope(v, "admission", &body)).unwrap_err();
        assert!(matches!(e, ReadError::Version(_)), "{v}: {e}");
    }
    for bad in ["1", "1.0.0", "01.0", "v1.0"] {
        assert!(Envelope::from_json(&envelope(bad, "admission", &body)).is_err(), "{bad}");
    }

    let e = Envelope::from_json(&ok.replace("solar-certify", "other")).unwrap_err();
    assert!(matches!(e, ReadError::Schema(_)), "{e}");

    let extra = body.replacen('{', r#"{"surplus": 1, "#, 1);
    assert!(Envelope::from_json(&envelope(&VERSION.to_string(), "admission", &extra)).is_err());
    let outer = ok.replacen('{', r#"{"surplus": 1, "#, 1);
    assert!(Envelope::from_json(&outer).is_err());

    assert!(Envelope::from_json(&envelope(&VERSION.to_string(), "verdict", &body)).is_err());
    assert!(Envelope::from_json(&envelope(&VERSION.to_string(), "no_such_kind", &body)).is_err());

    let e = Stage::read(&ok).unwrap_err();
    assert!(matches!(e, ReadError::Kind { .. }), "{e}");
}

/// A 1.1 request, without the fields 1.2 added, reads with their defaults.
#[test]
fn requests_of_1_1_read_at_1_2() {
    let text = Envelope::new(examples::example(Kind::CertifyRequest)).to_json();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["version"] = "1.1".into();
    let body = v["body"].as_object_mut().unwrap();
    for added in ["succeeds_witness", "routes", "any_caller", "constructor_widths", "negative"] {
        body.remove(added).unwrap();
    }
    let read = Envelope::from_json(&v.to_string()).unwrap();
    let Document::CertifyRequest(r) = read.document else { panic!("not a request") };
    assert!(
        r.succeeds_witness.is_none()
            && r.routes.is_empty()
            && !r.any_caller
            && r.negative.is_none()
    );
}

/// The closure digest is the documented text's SHA-256, independent of the sources' order.
#[test]
fn closure_digest() {
    use solar_certify_schema::manifest::{Remapping, SourceFile, closure_sha256};
    let a = SourceFile { path: "a.sol".into(), sha256: "11".repeat(32).parse().unwrap() };
    let b = SourceFile { path: "B.sol".into(), sha256: "22".repeat(32).parse().unwrap() };
    let r = Remapping { context: String::new(), prefix: "lib/".into(), path: "deps/lib/".into() };
    let one = closure_sha256(&[a.clone(), b.clone()], std::slice::from_ref(&r));
    assert_eq!(one, closure_sha256(&[b.clone(), a.clone()], std::slice::from_ref(&r)));
    let text =
        format!("{}  B.sol\n{}  a.sol\nremap :lib/=deps/lib/\n", "22".repeat(32), "11".repeat(32));
    assert_eq!(one.to_string(), sha256_hex(text.as_bytes()));
    assert_ne!(one, closure_sha256(&[a, b], &[]));
}

#[test]
fn kinds_are_named_once() {
    let mut names: Vec<_> = Kind::ALL.iter().map(|k| k.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Kind::ALL.len());
}
