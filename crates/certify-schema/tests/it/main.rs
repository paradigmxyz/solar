//! The interchange's schema, versions and examples.

mod binop_mod;
mod bounded_memory;
mod budgets;
mod creation;
mod differential;
mod differential_sweep;
mod examples;
mod invariant_deployment;
mod known_contexts;
mod library_pins;
mod loops;
mod nonvacuity;
mod run_contexts;
mod solc_closure;
mod spec_closure;
mod statement;
mod strict;
mod written;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use snapbox::assert_data_eq;
use solar_certify_schema::{
    BASE_VERSION, Body, DECODERS, Document, Envelope, Kind, ReadError, VERSION, Version,
    cert::FrameCall,
    spec::{EnvVar, Term},
    stage::Stage,
};
use std::{collections::BTreeMap, path::PathBuf};
use written::{Object, Written, edit_array, edit_object, member, raw, raw_text};

/// Every released version and the SHA-256 of its schema file in `schema/history/`. A released
/// version's entry here, in `schema/versions.json` and its history file never change; a new
/// version adds a line here when it is released.
const RELEASED: &[(&str, &str)] = &[
    ("2.0", "0466be22cee6df88abdda7fc5d5b819dcb5f642c43b644398df900e64947a159"),
    ("2.1", "8a3304a64f36ac155c93e23a3942f5234daa7e91c6f5c358d3516797b1a88774"),
    ("2.2", "4b8d513015e3a0acf71d398b08a6ff2aa741f3657f00848494d5095e802ac50a"),
    ("2.3", "eaeb1c826cce7fdd3962d4216313f3984a95cae4afc3c1f3a9d540ba52e41cef"),
    ("2.4", "475e61dfe8a78b9aef73646c70b11e8a035a64b00f942cdd65b7cb9c1063849f"),
    ("2.5", "2b2b9222db19663a446f294bfeae3f05ce99f901cb8ed16ecb7035fd4c70524c"),
    ("2.6", "7fea3c819f09e5904271c8b9d576c3a9f9ac9fb8752a93d85b71f5e6d5ccfd24"),
];

/// Version 2.4, which the tests of the fields it added read earlier versions against.
fn v2_4() -> Version {
    "2.4".parse().unwrap()
}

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
    assert_eq!(read.version, document.version());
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
    check_example("asm_cert_run_contexts", examples::run_contexts_asm_cert());
    check_example("asm_cert_known_contexts", examples::known_contexts_asm_cert());
    check_example("asm_cert_bounded_memory", examples::bounded_memory_asm_cert());
    check_example("verdict_blocked", examples::blocked_verdict());
    check_example("solc_ast_closure", examples::closure_solc_ast());
    check_example("spec_export_closure", examples::closure_spec_export());
    check_example("source_differential_diverge", examples::diverging_differential());
    check_example("source_differential_stopped", examples::stopped_differential());
    check_example("lean_report_nonvacuity", examples::nonvacuity_report());
    check_example("replay_receipt_companion", examples::companion_replay());
    check_example("creation_code_args", examples::creation_code_with_arguments());
    check_example("certify_request_creation_code", examples::request_with_creation_code());
}

/// Entry's runtime digest is the SHA-256 of its runtime bytecode.
#[test]
fn entry_values_agree() {
    let bytes: solar_certify_schema::Hex = examples::ENTRY_RUNTIME.parse().unwrap();
    assert_eq!(sha256_hex(&bytes.0), examples::ENTRY_RUNTIME_SHA256);
    assert_eq!(bytes.0.len(), 53);
}

/// `document`'s body as written, read as a `B`.
fn body_of<B: DeserializeOwned>(document: Document) -> B {
    Written::of(document).body
}

/// One ghost assignment as written: `[ghost, [keys, value]]`.
type WrittenGhostSet = (String, (Vec<Term>, Term));

/// One function's ghost transition as written: `[name, [selector, sets]]`.
type WrittenFnGhostSets = (String, (u32, Vec<WrittenGhostSet>));

/// The members of a `spec_export`'s body that hold triples.
#[derive(Deserialize)]
struct SpecExportTriples {
    contracts: Vec<ContractTriples>,
}

#[derive(Deserialize)]
struct ContractTriples {
    bundle: BundleTriples,
    ghost_sets: Vec<WrittenFnGhostSets>,
    ctor_ghost_sets: Vec<WrittenGhostSet>,
}

#[derive(Deserialize)]
struct BundleTriples {
    spec: SpecTriples,
}

#[derive(Deserialize)]
struct SpecTriples {
    specs: Vec<FnSpecTriples>,
}

#[derive(Deserialize)]
struct FnSpecTriples {
    #[serde(rename = "ghostSets")]
    ghost_sets: Vec<WrittenGhostSet>,
}

/// The frames of an assembly certificate's body.
#[derive(Deserialize)]
struct AsmCertFrames {
    frames: FramesCalls,
}

/// One call as written: `[block, [kept, position]]`.
type WrittenFrameCall = (u32, (Vec<Option<bool>>, Option<u32>));

#[derive(Deserialize)]
struct FramesCalls {
    calls: Vec<WrittenFrameCall>,
}

/// Lean writes a product of three components as right-nested pairs: `[a, [b, c]]`.
#[test]
fn triples_nest_as_lean_writes_them() {
    let spec: SpecExportTriples = body_of(examples::example(Kind::SpecExport));
    let contract = &spec.contracts[0];
    assert!(contract.bundle.spec.specs[0].ghost_sets.is_empty());
    // A pair reads only from an array of two.
    let (name, (selector, sets)) = &contract.ghost_sets[0];
    assert_eq!(name, "Entry.echo");
    assert_eq!(*selector, 0x8f51edf8u32);
    let (ghost, (keys, value)) = &sets[0];
    assert_eq!(ghost, "calls");
    assert_eq!(keys, &[Term::Env { v: EnvVar::Sender }]);
    assert!(matches!(value, Term::Bin { .. }), "{value:?}");
    assert_eq!(
        contract.ctor_ghost_sets,
        [("deployed".to_string(), (vec![], Term::Lit { v: "1".parse().unwrap() }))]
    );

    let cert: AsmCertFrames = body_of(examples::recursive_asm_cert());
    let calls: [FrameCall; 2] =
        [(2, (vec![Some(true), None, Some(false)], Some(0))), (3, (vec![], None))];
    assert_eq!(cert.frames.calls, calls);

    // A flat triple is refused.
    let mut flat: Written = Written::of(examples::recursive_asm_cert());
    edit_object(member(&mut flat.body, "frames"), |frames| {
        frames.insert("calls".into(), raw_text("[[2, [true], 0]]"));
    });
    assert!(Envelope::from_json(&flat.to_json()).is_err());
}

fn envelope(version: &str, kind: &str, body: &str) -> String {
    format!(
        r#"{{"schema": "solar-certify", "version": "{version}", "kind": "{kind}", "body": {body}}}"#
    )
}

fn admission_body() -> String {
    body_of::<Box<RawValue>>(examples::example(Kind::Admission)).get().into()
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
        let mut envelope: Object = serde_json::from_str(&ok).unwrap();
        envelope.remove(missing);
        assert!(
            Envelope::from_json(&serde_json::to_string(&envelope).unwrap()).is_err(),
            "{missing}"
        );
    }

    assert!(Envelope::from_json(&envelope(&v, "verdict", &body)).is_err());
    assert!(Envelope::from_json(&envelope(&v, "no_such_kind", &body)).is_err());
    assert!(Envelope::from_json(&envelope(&v, "fixed_fuel", &body)).is_err());

    let e = Stage::read(&ok).unwrap_err();
    assert!(matches!(e, ReadError::Kind { .. }), "{e}");
}

/// The closure digest is the SHA-256 of its length-prefixed encoding, independent of the order
/// of the sources, and two closures whose old line-joined texts collide differ.
#[test]
fn closure_digest() {
    use solar_certify_schema::manifest::{Remapping, SourceFile, closure_sha256};
    let d = |b: &str| b.repeat(32).parse().unwrap();
    let a = SourceFile { path: "a.sol".into(), sha256: d("11") };
    let b = SourceFile { path: "B.sol".into(), sha256: d("22") };
    let r = Remapping { context: String::new(), prefix: "lib/".into(), path: "deps/lib/".into() };
    let one = closure_sha256(&[a.clone(), b.clone()], std::slice::from_ref(&r)).unwrap();
    assert_eq!(one, closure_sha256(&[b.clone(), a.clone()], std::slice::from_ref(&r)).unwrap());
    let mut enc = b"solar-certify closure 2\x00".to_vec();
    let field = |enc: &mut Vec<u8>, s: &str| {
        enc.extend((s.len() as u64).to_be_bytes());
        enc.extend(s.as_bytes());
    };
    enc.extend(2u64.to_be_bytes());
    field(&mut enc, "B.sol");
    enc.extend([0x22; 32]);
    field(&mut enc, "a.sol");
    enc.extend([0x11; 32]);
    enc.extend(1u64.to_be_bytes());
    field(&mut enc, "");
    field(&mut enc, "lib/");
    field(&mut enc, "deps/lib/");
    assert_eq!(one.to_string(), sha256_hex(&enc));
    assert_ne!(one, closure_sha256(&[a.clone(), b.clone()], &[]).unwrap());

    // A path holding what used to be a separator no longer aliases two sources.
    let joined = SourceFile { path: format!("a.sol\n{}  B.sol", "22".repeat(32)), sha256: d("11") };
    assert_ne!(
        closure_sha256(&[joined], &[]).unwrap(),
        closure_sha256(&[a.clone(), b], &[]).unwrap()
    );
    // Remapping fields cannot trade bytes.
    let r1 = Remapping { context: "x:".into(), prefix: "y".into(), path: "z".into() };
    let r2 = Remapping { context: "x".into(), prefix: ":y".into(), path: "z".into() };
    assert_ne!(closure_sha256(&[], &[r1]).unwrap(), closure_sha256(&[], &[r2]).unwrap());
    // One path twice has no digest.
    assert!(closure_sha256(&[a.clone(), a], &[]).is_err());
}

/// `EVM.Op.exchange` takes `Fin 32` indices.
#[test]
fn exchange_indices_are_fin_32() {
    use solar_certify_schema::stage::evm::Op;
    let ok: Op = serde_json::from_str(r#"{"exchange":{"first":31,"second":0}}"#).unwrap();
    assert_eq!(serde_json::to_string(&ok).unwrap(), r#"{"exchange":{"first":31,"second":0}}"#);
    for bad in
        [r#"{"exchange":{"first":32,"second":0}}"#, r#"{"exchange":{"first":0,"second":255}}"#]
    {
        assert!(serde_json::from_str::<Op>(bad).is_err(), "{bad}");
    }
}

/// A record's route-specific keys live under `rest` and cannot shadow a typed field.
#[test]
fn record_rest_cannot_shadow_typed_fields() {
    let Document::Record(mut record) = examples::example(Kind::Record) else {
        panic!("not a record")
    };
    record.rest.insert("name".into(), "another".into());
    let text = Envelope::new(record).to_json();
    let Document::Record(r) = Envelope::from_json(&text).unwrap().document else {
        panic!("not a record")
    };
    assert_ne!(r.name, "another");
    assert_eq!(r.rest["name"], "another");
    // A route key at the top level is an unknown field, not an extension.
    let mut top: Written = Written::of(examples::example(Kind::Record));
    top.body.insert("requested_tier".into(), raw(&"certified"));
    assert!(Envelope::from_json(&top.to_json()).is_err());
}

/// The binding examples are a consistent pair, and the check refuses a report that does not
/// match its inventory.
#[test]
fn binding_report_matches_its_inventory() {
    use solar_certify_schema::binding::BindingReport;
    let inv = examples::inventory();
    let Document::BindingReport(report) = examples::example(Kind::BindingReport) else {
        panic!("not a report")
    };
    report.check_against(&inv).unwrap();
    let refuse = |edit: &dyn Fn(&mut BindingReport)| {
        let mut r = report.clone();
        edit(&mut r);
        assert!(r.check_against(&inv).is_err());
    };
    refuse(&|r| r.checker = None);
    refuse(&|r| r.checker.as_mut().unwrap().imports_sha256 = "00".repeat(32).parse().unwrap());
    refuse(&|r| {
        r.jobs[0].chain.as_mut().unwrap().compiler_sha256 = "00".repeat(32).parse().unwrap()
    });
    refuse(&|r| {
        r.pairs.pop();
    });
    refuse(&|r| r.exit = 1);
    refuse(&|r| r.pairs[0].fresh_imports = false);
    refuse(&|r| r.jobs[0].chain = None);
    refuse(&|r| r.jobs[0].exit = 1);
    refuse(&|r| r.jobs[1].exit = 0);
    refuse(&|r| r.jobs[1].leftovers = vec!["gen/Unsupported/Stage0.json".into()]);
}

/// A report whose run read no pair report records no checker (`checker: null`), as the pair
/// checker's own gate writes one: it reads, and is consistent while it fails, but the same report
/// claiming success is refused for the checker it never observed.
#[test]
fn binding_report_without_a_checker() {
    use solar_certify_schema::binding::BindingReport;
    let inv = examples::inventory();
    let Document::BindingReport(mut report) = examples::example(Kind::BindingReport) else {
        panic!("not a report")
    };
    report.checker = None;
    report.pairs.clear();
    report.ok = false;
    report.exit = 1;
    report.why = vec!["the checker executable is missing".into()];
    let text = report.clone().write();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["body"]["checker"], serde_json::Value::Null);
    let read = BindingReport::read(&text).unwrap();
    assert_eq!(read, report);
    read.check_against(&inv).unwrap();
    let claimed = BindingReport { ok: true, exit: 0, why: Vec::new(), ..read };
    assert_eq!(
        claimed.check_against(&inv),
        Err(vec![
            "a successful report observed no checker".to_string(),
            "the pair results are not the inventory's pairs in order".to_string(),
        ])
    );
}

/// The documents Lean's own writers wrote at 2.3 (`frames`, the while route's header leaves and
/// a spec export with ghost sets, copied from its golden files) read at their version and write
/// back at the current one byte for byte, but for the version and the spec export's `closure`,
/// `null` for an export of one file, which 2.4 adds.
#[test]
fn lean_written_documents_round_trip() {
    for name in ["frames", "while_header", "ghost_sets"] {
        let text = String::from_utf8(read(&format!("tests/lean/{name}.json"))).unwrap();
        let doc = Envelope::from_json(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(doc.version.to_string(), "2.3", "{name}");
        let mut now =
            text.replacen(r#""version": "2.3""#, &format!(r#""version": "{BASE_VERSION}""#), 1);
        if doc.document.kind() == Kind::SpecExport {
            now = now.replacen("\"body\": {\n", "\"body\": {\n    \"closure\": null,\n", 1);
        }
        if doc.document.kind() == Kind::AsmCert {
            now = now.replacen("\n    \"route\": ", "\n    \"mem\": null,\n    \"route\": ", 1);
        }
        assert_eq!(doc.to_json(), now, "{name} does not write back as Lean wrote it");
    }

    let text = String::from_utf8(read("tests/lean/while_header.json")).unwrap();
    let Document::LoopLeaves(leaves) = Envelope::from_json(&text).unwrap().document else {
        panic!("not loop leaves")
    };
    assert_eq!(leaves.r#loop, 0);
    assert_eq!(leaves.header.as_ref().unwrap().exits.len(), 2);

    // The function's ghost assignments are its ghost transition beside the bundle; the
    // constructor spec, which no `ctor_export` holds, stays in the bundle.
    let text = String::from_utf8(read("tests/lean/ghost_sets.json")).unwrap();
    let Document::SpecExport(doc) = Envelope::from_json(&text).unwrap().document else {
        panic!("not a spec export")
    };
    let c = &doc.contracts[0];
    assert!(c.bundle.spec.specs.iter().all(|s| s.ghost_sets.is_empty()));
    assert_eq!(c.ghost_sets.len(), 1);
    let (name, (selector, sets)) = &c.ghost_sets[0];
    assert_eq!(
        (name.as_str(), *selector, sets.len()),
        ("Vault.deposit", c.bundle.spec.specs[0].selector, 2)
    );
    assert!(c.bundle.spec.ctor.is_some());
}

/// The 2.0 `spec_export` example (`tests/fixtures/v2.0/spec_export.json`) reads as the current
/// example states it: the function's ghost assignments become its ghost transition beside the
/// bundle, with its name and selector, and the facts list no unclassified mapping read.
#[test]
fn spec_export_2_0_reads_as_2_1() {
    let text = String::from_utf8(read("tests/fixtures/v2.0/spec_export.json")).unwrap();
    let doc = Envelope::from_json(&text).unwrap();
    assert_eq!(doc.version.to_string(), "2.0");
    assert_eq!(doc.document, examples::example(Kind::SpecExport));
}

/// What a 2.0 `spec_export` cannot carry over to 2.1 is refused, with why; a constructor spec
/// `ctor_export` holds leaves the bundle.
#[test]
fn spec_export_2_0_refuses_what_2_1_cannot_state() {
    let text = String::from_utf8(read("tests/fixtures/v2.0/spec_export.json")).unwrap();
    let base: Written = Written::read(&text);
    let read = |edit: &dyn Fn(&mut Object)| {
        let mut v = base.clone();
        edit_array(member(&mut v.body, "contracts"), |contracts| {
            edit_object(&mut contracts[0], edit)
        });
        Envelope::from_json(&v.to_json())
    };
    let refused = |edit: &dyn Fn(&mut Object), why: &str| {
        let e = read(edit).unwrap_err();
        assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{e}");
    };
    // The contract's `bundle.spec`, edited by `f`.
    let edit_spec = |c: &mut Object, f: &dyn Fn(&mut Object)| {
        edit_object(member(c, "bundle"), |bundle| edit_object(member(bundle, "spec"), f));
    };
    // A function the Lean module refuses, or of a contract without ghosts, with assignments.
    refused(
        &|c| {
            c.insert("ghost_refused".into(), raw(&[("Entry.echo(bool,uint256)", "why")]));
        },
        "Entry.echo has ghost assignments the Lean module does not state",
    );
    refused(
        &|c| {
            edit_spec(c, &|spec| {
                spec.insert("ghosts".into(), raw_text("[]"));
            })
        },
        "Entry.echo has ghost assignments the Lean module does not state",
    );
    // A mapping read in a struct, which 2.0's facts do not report.
    let requires = r#"[{"load": {
        "place": {"entry": {
            "base": {"offset": {"base": {"slot": {"n": "3"}}, "k": {"lit": {"v": "1"}}}},
            "key": {"arg": {"i": 0}}
        }},
        "offset": {"lit": {"v": "0"}}, "size": 32, "ty": "bool"
    }}]"#;
    refused(
        &|c| {
            edit_spec(c, &|spec| {
                edit_array(member(spec, "specs"), |specs| {
                    edit_object(&mut specs[0], |s| {
                        s.insert("requires".into(), raw_text(requires));
                    })
                })
            })
        },
        "reads a mapping held in a struct field",
    );
    // A constructor spec `ctor_export` holds leaves the bundle; one it does not hold is refused.
    let ctor = r#"{"params": [], "requires": [], "ensures": []}"#;
    let ctor_export = r#"{
        "fns": [], "fuel": 0, "params": [], "requires": [], "ensures": [], "succeeds_if": []
    }"#;
    let doc = read(&|c| {
        edit_spec(c, &|spec| {
            spec.insert("ctor".into(), raw_text(ctor));
        });
        c.insert("ctor_export".into(), raw_text(ctor_export));
    })
    .unwrap();
    let Document::SpecExport(doc) = doc.document else { panic!("not a spec export") };
    assert!(doc.contracts[0].bundle.spec.ctor.is_none());
    assert!(doc.contracts[0].ctor_export.is_some());
    refused(
        &|c| {
            edit_spec(c, &|spec| {
                let ctor = r#"{"params": ["bool"], "requires": [], "ensures": []}"#;
                spec.insert("ctor".into(), raw_text(ctor));
            });
            c.insert("ctor_export".into(), raw_text(ctor_export));
        },
        "the bundle's constructor spec is not `ctor_export`'s",
    );
    // The current shape is not 2.0's, and 2.0's is not the current one.
    let current = Envelope::new(examples::example(Kind::SpecExport)).to_json();
    assert!(
        Envelope::from_json(&current.replacen(
            &format!(r#""version": "{BASE_VERSION}""#),
            r#""version": "2.0""#,
            1
        ))
        .is_err()
    );
    assert!(
        Envelope::from_json(&text.replacen(r#""version": "2.0""#, r#""version": "2.1""#, 1))
            .is_err()
    );
}

/// Every kind whose shape 2.4 kept (all but `spec_export`, `pins`, `certify_request`, `record`,
/// the loop kinds `source_facts`, `loop_leaves` and `loop_candidate`, `solc_ast`, `loop_heads`,
/// `lean_report`, `replay_receipt` and `run_manifest`, whose earlier versions their own tests
/// read, and `source_differential` and `creation_code`, new at 2.4 and 2.7) reads at 2.0, 2.1,
/// 2.2 and 2.3 as the same document it is at the current version.
#[test]
fn other_kinds_read_at_earlier_versions() {
    let mut examples: Vec<Document> = Kind::ALL.iter().map(|&k| examples::example(k)).collect();
    examples.extend([
        examples::evm_stage(),
        examples::recursive_asm_cert(),
        examples::blocked_verdict(),
    ]);
    let changed = [
        Kind::SpecExport,
        Kind::Pins,
        Kind::CertifyRequest,
        Kind::Record,
        Kind::SourceFacts,
        Kind::LoopLeaves,
        Kind::LoopCandidate,
        Kind::SolcAst,
        Kind::LoopHeads,
        Kind::LeanReport,
        Kind::ReplayReceipt,
        Kind::RunManifest,
        // `mem` is new: `bounded_memory` reads the earlier shape.
        Kind::AsmCert,
        // New at their versions, with no earlier shape.
        Kind::SourceDifferential,
        Kind::CreationCode,
    ];
    for document in examples.into_iter().filter(|d| !changed.contains(&d.kind())) {
        let text = Envelope::new(document.clone()).to_json();
        for version in ["2.0", "2.1", "2.2", "2.3"] {
            let current = format!(r#""version": "{BASE_VERSION}""#);
            let old = text.replacen(&current, &format!(r#""version": "{version}""#), 1);
            assert_ne!(old, text);
            let read =
                Envelope::from_json(&old).unwrap_or_else(|e| panic!("{}: {e}", document.kind()));
            assert_eq!(read.version.to_string(), version);
            assert_eq!(read.document, document, "{}", document.kind());
        }
    }
}

/// A 2.0 or 2.1 `pins` reads as 2.2 states it when it pins no package, and is refused, with
/// why, when it pins one: 2.2 cannot state a package without its digest.
#[test]
fn pins_before_2_2_read_without_packages() {
    let Document::Pins(mut pins) = examples::example(Kind::Pins) else { panic!("not pins") };
    let text = Envelope::new(pins.clone()).to_json();
    let mut v: Written = Written::read(&text);
    edit_array(member(&mut v.body, "packages"), |packages| {
        for p in packages {
            edit_object(p, |p| {
                p.remove("sha256");
            });
        }
    });
    for version in ["2.0", "2.1"] {
        v.version = version.into();
        let e = Envelope::from_json(&v.to_json()).unwrap_err();
        assert!(
            e.to_string().contains(
                "a version 2.1 pins that 2.2 cannot state: package mathlib has no sha256 (and 1 packages in all); regenerate the pins"
            ),
            "{version}: {e}"
        );
        let mut empty = v.clone();
        empty.body.insert("packages".into(), raw_text("[]"));
        let read = Envelope::from_json(&empty.to_json()).unwrap();
        pins.packages.clear();
        assert_eq!(read.document, Document::Pins(pins.clone()), "{version}");
    }
    // The current shape is not 2.1's: a 2.1 pins with a digest is refused.
    let current = Envelope::new(examples::example(Kind::Pins)).to_json();
    assert!(
        Envelope::from_json(&current.replacen(
            &format!(r#""version": "{BASE_VERSION}""#),
            r#""version": "2.1""#,
            1
        ))
        .is_err()
    );
    // And a 2.2 pins without one is refused.
    v.version = "2.2".into();
    assert!(Envelope::from_json(&v.to_json()).is_err());
}

/// A `certify_request` or `record` written at 2.0, 2.1 or 2.2, which has no
/// `source_closure_sha256`, reads as a run without a frozen closure; the current shape, which has
/// one, is refused at those versions, and the old shape at the current one. A record's replay
/// names no companion and binds no statement digest at those versions
/// (`replay_receipts_before_2_4_read_without_a_companion` reads it), so both are left out of the
/// old shapes here.
#[test]
fn requests_and_records_before_closures_read_without_one() {
    use solar_certify_schema::{
        lean::ReplayReceipt,
        request::{CertifyRequest, LeanOptions},
        run::Record,
    };
    let without = |document: Document| -> Document {
        match document {
            Document::CertifyRequest(r) => {
                let lean = LeanOptions::new(r.lean.heartbeats, r.lean.max_rec_depth);
                CertifyRequest { source_closure_sha256: None, lean, ..r }.into()
            }
            Document::Record(r) => Record {
                source_closure_sha256: None,
                replay: r.replay.map(|p| ReplayReceipt { statement_sha256: None, ..p }),
                ..r
            }
            .into(),
            other => other,
        }
    };
    // NOTE: the shapes before closures name no module budgets either.
    let old_replay = |t: &str| {
        let t = drop_line(&drop_line(t, "\"companion\": null,"), "\"statement_sha256\": null,");
        drop_line(&t, "\"budgets\": {},")
    };
    for kind in [Kind::CertifyRequest, Kind::Record] {
        let document = without(examples::example(kind));
        let text = Envelope::new(document.clone()).to_json();
        let field = "  \"source_closure_sha256\": null,\n";
        assert_eq!(text.matches(field).count(), 1, "{kind}");
        let without_closure = text.replacen(field, "", 1);
        let old = old_replay(&without_closure);
        for version in ["2.0", "2.1", "2.2"] {
            let at = |t: &str| {
                t.replacen(
                    &format!(r#""version": "{BASE_VERSION}""#),
                    &format!(r#""version": "{version}""#),
                    1,
                )
            };
            let read = Envelope::from_json(&at(&old)).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(read.version.to_string(), version);
            assert_eq!(read.document, document, "{kind} at {version}");
            let current = old_replay(&text);
            let err = Envelope::from_json(&at(&current)).unwrap_err().to_string();
            assert!(err.contains("unknown field `source_closure_sha256`"), "{kind}: {err}");
        }
        if VERSION.to_string() != "2.1" {
            let err = Envelope::from_json(&without_closure).unwrap_err().to_string();
            assert!(err.contains("missing field `source_closure_sha256`"), "{kind}: {err}");
        }
    }
}

/// The compact writer keeps the envelope's fixed key order and sorted body keys, and holds the
/// same document as the pretty one.
#[test]
fn compact_documents_keep_the_key_order() {
    for &kind in Kind::ALL {
        let doc = Envelope::new(examples::example(kind));
        let compact = doc.to_json_compact();
        let head = format!(
            r#"{{"schema":"solar-certify","version":"{}","kind":"{}","body":"#,
            doc.document.version(),
            kind.name()
        );
        assert!(compact.starts_with(&head), "{kind}: {}", &compact[..compact.len().min(120)]);
        assert!(compact.ends_with("}\n") && !compact[..compact.len() - 1].contains('\n'));
        let pretty = Envelope::from_json(&doc.to_json()).unwrap();
        let again = Envelope::from_json(&compact).unwrap();
        assert_eq!(pretty, again, "{kind}");
        assert_eq!(Envelope::from_json(&compact).unwrap(), doc, "{kind}");
    }
    let admission = Envelope::new(examples::example(Kind::Admission)).to_json_compact();
    assert_eq!(
        admission,
        concat!(
            r#"{"schema":"solar-certify","version":"2.6","kind":"admission","body":"#,
            r#"{"cgroup":"/system.slice/entry-ship.service","memory_max":42949672960,"#,
            r#""memory_peak":null,"pid":20587,"processes":4,"swap_max":0,"unit":"certify"}}"#,
            "\n"
        )
    );
}

#[test]
fn kinds_are_named_once() {
    let mut names: Vec<_> = Kind::ALL.iter().map(|k| k.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Kind::ALL.len());
}

/// `text` without its lines that read `line` once trimmed.
fn drop_line(text: &str, line: &str) -> String {
    text.split_inclusive('\n').filter(|l| l.trim() != line).collect()
}
