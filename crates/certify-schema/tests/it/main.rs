//! The interchange's schema, versions and examples.

mod examples;
mod strict;

use snapbox::assert_data_eq;
use solar_certify_schema::{
    Body, DECODERS, Document, Envelope, Kind, ReadError, VERSION, Version, stage::Stage,
};
use std::{collections::BTreeMap, path::PathBuf};

/// Every released version and the SHA-256 of its schema file in `schema/history/`. A released
/// version's entry here, in `schema/versions.json` and its history file never change; a new
/// version adds a line here when it is released.
const RELEASED: &[(&str, &str)] =
    &[("2.0", "dd791a6c99a8b715d5eb88606387c1eee87f030f919cd7a27b02f45a0f44de11")];

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn crate_file(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// The bytes of a committed file of the crate, exactly as they are on disk.
#[allow(clippy::disallowed_methods)] // A committed file, not a source the compiler loads.
fn read(path: &str) -> Vec<u8> {
    let file = crate_file(path);
    std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

fn history_file(version: &str) -> String {
    format!("schema/history/{version}.schema.json")
}

fn schema_text() -> String {
    solar_certify_schema::json_schema_text()
}

fn versions() -> BTreeMap<Version, String> {
    let text = read("schema/versions.json");
    let map: BTreeMap<String, String> = serde_json::from_slice(&text).unwrap();
    map.into_iter().map(|(k, v)| (k.parse().unwrap(), v)).collect()
}

/// The committed schema is, byte for byte, the one the types generate. With
/// `CERTIFY_SCHEMA_BLESS=1` the test writes the generated schema to the file instead.
#[test]
fn schema_is_committed() {
    let path = "schema/solar-certify.schema.json";
    let generated = schema_text();
    if std::env::var("CERTIFY_SCHEMA_BLESS").as_deref() == Ok("1") {
        std::fs::write(crate_file(path), &generated).unwrap();
    }
    assert_eq!(
        read(path),
        generated.as_bytes(),
        "{path} is not the generated schema: rerun with CERTIFY_SCHEMA_BLESS=1 and raise VERSION"
    );
}

/// The current schema is the history file of `VERSION`.
#[test]
fn schema_is_its_versions_history() {
    let history = history_file(&VERSION.to_string());
    assert_eq!(
        read("schema/solar-certify.schema.json"),
        read(&history),
        "the schema differs from {history}: a released schema never changes, raise VERSION"
    );
}

/// Every entry of `versions.json` is the SHA-256 of its history file's bytes, and every history
/// file has an entry.
#[test]
fn versions_are_their_history_digests() {
    let versions = versions();
    for (version, recorded) in &versions {
        let history = history_file(&version.to_string());
        assert_eq!(&sha256_hex(&read(&history)), recorded, "{history}");
    }
    for entry in std::fs::read_dir(crate_file("schema/history")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let version = name.strip_suffix(".schema.json").unwrap_or_else(|| panic!("{name}"));
        assert!(
            versions.contains_key(&version.parse().unwrap()),
            "{name} has no versions.json entry"
        );
    }
}

/// The released versions this test was compiled with are `versions.json`'s, digest for digest:
/// rewriting a released entry, or a released history file and its entry, fails here. An entry
/// that is not released yet can only be `VERSION`'s.
#[test]
fn released_versions_never_change() {
    let versions = versions();
    for (version, digest) in RELEASED {
        let version: Version = version.parse().unwrap();
        assert_eq!(
            versions.get(&version).map(String::as_str),
            Some(*digest),
            "versions.json changed released version {version}"
        );
    }
    for version in versions.keys() {
        let released = RELEASED.iter().any(|(v, _)| v.parse::<Version>().unwrap() == *version);
        assert!(released || *version == VERSION, "versions.json records unreleased {version}");
    }
}

/// No version above `VERSION` is recorded, and `VERSION` is.
#[test]
fn no_version_above_the_current_one() {
    let versions = versions();
    assert_eq!(versions.keys().max(), Some(&VERSION), "versions.json: {versions:?}");
}

/// Every kind has a decoder at exactly `VERSION`, no (kind, version) twice, none above it.
#[test]
fn decoders_cover_every_kind_once() {
    for &kind in Kind::ALL {
        assert!(solar_certify_schema::decoder(kind, VERSION).is_some(), "{kind}");
    }
    let mut rows: Vec<_> = DECODERS.iter().map(|(k, v, _)| (k.name(), *v)).collect();
    assert!(rows.iter().all(|(_, v)| *v <= VERSION && v.major >= 2));
    rows.sort();
    let all = rows.len();
    rows.dedup();
    assert_eq!(rows.len(), all, "a (kind, version) has two decoders");
}

fn example_file(name: &str) -> PathBuf {
    crate_file(&format!("tests/fixtures/{name}.json"))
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
    let compact = Envelope::new(document.clone()).to_json_compact();
    assert_eq!(Envelope::from_json(&compact).unwrap().document, document, "{name} compact");
}

/// Every kind has an example that writes as committed and reads back as itself. Bless the
/// examples with `SNAPSHOTS=overwrite`.
#[test]
fn examples_round_trip() {
    for &kind in Kind::ALL {
        let document = examples::example(kind);
        assert_eq!(document.kind(), kind);
        check_example(kind.name(), document);
    }
    check_example("stage_evm", examples::evm_stage());
    check_example("asm_cert_recursive", examples::recursive_asm_cert());
    check_example("verdict_blocked", examples::blocked_verdict());
}

/// Entry's runtime digest is the SHA-256 of its runtime bytecode.
#[test]
fn entry_values_agree() {
    let bytes: solar_certify_schema::Hex = examples::ENTRY_RUNTIME.parse().unwrap();
    assert_eq!(sha256_hex(&bytes.0), examples::ENTRY_RUNTIME_SHA256);
    assert_eq!(bytes.0.len(), 53);
}

fn body_of(document: Document) -> serde_json::Value {
    let text = Envelope::new(document).to_json();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["body"].take()
}

/// Lean writes a product of three components as right-nested pairs: `[a, [b, c]]`.
#[test]
fn triples_nest_as_lean_writes_them() {
    let spec = body_of(examples::example(Kind::SpecExport));
    let contract = &spec["contracts"][0];
    let set = &contract["bundle"]["spec"]["specs"][0]["ghostSets"][0];
    assert_eq!(set[0], "calls");
    assert_eq!(set.as_array().unwrap().len(), 2);
    assert_eq!(set[1][0], serde_json::json!([{"env": {"v": "sender"}}]));
    assert!(set[1][1].get("bin").is_some(), "{set}");
    assert_eq!(
        contract["ctor_ghost_sets"],
        serde_json::json!([["deployed", [[], {"lit": {"v": "1"}}]]])
    );

    let cert = body_of(examples::recursive_asm_cert());
    assert_eq!(
        cert["frames"]["calls"],
        serde_json::json!([[2, [[true, null, false], 0]], [3, [[], null]]])
    );

    // A flat triple is refused.
    let mut flat = serde_json::from_str::<serde_json::Value>(
        &Envelope::new(examples::recursive_asm_cert()).to_json(),
    )
    .unwrap();
    flat["body"]["frames"]["calls"] = serde_json::json!([[2, [true], 0]]);
    assert!(Envelope::from_json(&flat.to_string()).is_err());
}

fn envelope(version: &str, kind: &str, body: &str) -> String {
    format!(
        r#"{{"schema": "solar-certify", "version": "{version}", "kind": "{kind}", "body": {body}}}"#
    )
}

fn admission_body() -> String {
    body_of(examples::example(Kind::Admission)).to_string()
}

/// A version reads only with its own decoder: every other version is refused, older or newer.
#[test]
fn versions_without_a_decoder_are_refused() {
    let body = admission_body();
    let ok = envelope(&VERSION.to_string(), "admission", &body);
    assert_eq!(Envelope::from_json(&ok).unwrap().version, VERSION);

    let newer_minor = format!("{}.{}", VERSION.major, VERSION.minor + 1);
    let newer_major = format!("{}.0", VERSION.major + 1);
    for v in ["1.0", "1.13", "0.1", newer_minor.as_str(), newer_major.as_str()] {
        let e = Envelope::from_json(&envelope(v, "admission", &body)).unwrap_err();
        let ReadError::Version(e) = e else { panic!("{v}: {e}") };
        assert_eq!((e.kind, e.version.to_string()), (Kind::Admission, v.to_string()));
    }
    for bad in ["2", "2.0.0", "02.0", "v2.0", ""] {
        assert!(Envelope::from_json(&envelope(bad, "admission", &body)).is_err(), "{bad}");
    }
}

#[test]
fn readers_refuse_other_documents() {
    let body = admission_body();
    let v = VERSION.to_string();
    let ok = envelope(&v, "admission", &body);

    let e = Envelope::from_json(&ok.replace("solar-certify", "other")).unwrap_err();
    assert!(matches!(e, ReadError::Schema(_)), "{e}");

    let extra = body.replacen('{', r#"{"surplus": 1, "#, 1);
    assert!(Envelope::from_json(&envelope(&v, "admission", &extra)).is_err());
    let outer = ok.replacen('{', r#"{"surplus": 1, "#, 1);
    assert!(Envelope::from_json(&outer).is_err());
    for missing in ["schema", "version", "kind", "body"] {
        let mut value: serde_json::Value = serde_json::from_str(&ok).unwrap();
        value.as_object_mut().unwrap().remove(missing);
        assert!(Envelope::from_json(&value.to_string()).is_err(), "{missing}");
    }

    assert!(Envelope::from_json(&envelope(&v, "verdict", &body)).is_err());
    assert!(Envelope::from_json(&envelope(&v, "no_such_kind", &body)).is_err());
    assert!(Envelope::from_json(&envelope(&v, "fixed_fuel", &body)).is_err());

    let e = Stage::read(&ok).unwrap_err();
    assert!(matches!(e, ReadError::Kind { .. }), "{e}");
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
