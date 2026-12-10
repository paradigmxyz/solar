//! The replayed statement's digest: a replay receipt's `statement_sha256`, what the reader refuses
//! of it, and the shapes before it.

use super::{
    examples, v2_4,
    written::{Object, Written, edit_object, member, raw_text},
};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Kind, ReadError, VERSION, Version, lean::ReplayReceipt,
    readable_versions,
};

/// The kinds that hold a replay: the receipt itself, and the record and run manifest.
const HOLDERS: [Kind; 3] = [Kind::ReplayReceipt, Kind::Record, Kind::RunManifest];

/// `document` with its replay binding no statement digest, as a receipt of a version before the
/// digest reads.
pub(crate) fn without_statement_digest(document: Document) -> Document {
    let clear = |r: ReplayReceipt| ReplayReceipt { statement_sha256: None, ..r };
    match document {
        Document::ReplayReceipt(r) => clear(r).into(),
        Document::Record(mut r) => {
            r.replay = r.replay.map(clear);
            r.into()
        }
        Document::RunManifest(mut m) => {
            m.replay = m.replay.map(clear);
            m.into()
        }
        other => other,
    }
}

/// Edits with `edit` the replay a document of `kind` holds: the body of a `replay_receipt`, else
/// its `replay`.
fn edit_replay(kind: Kind, body: &mut Object, edit: &dyn Fn(&mut Object)) {
    if kind == Kind::ReplayReceipt { edit(body) } else { edit_object(member(body, "replay"), edit) }
}

/// `kind`'s example written at `version`, its replay edited by `edit` as a JSON object.
fn written_at(kind: Kind, version: Version, edit: &dyn Fn(&mut Object)) -> String {
    let mut v: Written = Written::of(examples::example(kind));
    edit_replay(kind, &mut v.body, edit);
    v.version = version.to_string();
    v.to_json()
}

fn remove(object: &mut Object, key: &str) {
    assert!(object.remove(key).is_some(), "no {key}");
}

/// Sets `object`'s `statement_sha256` to `null`.
fn null_statement_digest(object: &mut Object) {
    object.insert("statement_sha256".into(), raw_text("null"));
}

/// The examples bind the statement's digest, and read back with it.
#[test]
fn replay_examples_bind_the_statement_digest() {
    for kind in HOLDERS {
        let text = written_at(kind, VERSION, &|r| {
            assert!(serde_json::from_str::<String>(r["statement_sha256"].get()).is_ok())
        });
        let read = Envelope::from_json(&text).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(read.document, examples::example(kind), "{kind}");
    }
}

/// A `replay_receipt` of the current version whose `statement_sha256` is `null` is refused.
#[test]
fn replay_receipt_refuses_a_null_statement_digest() {
    let text = written_at(Kind::ReplayReceipt, VERSION, &null_statement_digest);
    let err = Envelope::from_json(&text).unwrap_err();
    assert!(
        matches!(err, ReadError::Json(_))
            && err.to_string().contains("a replay_receipt whose statement_sha256 is null"),
        "{err}"
    );
}

/// A replay of the current version without `statement_sha256` is refused, in a receipt and in
/// the record and run manifest that hold one.
#[test]
fn replays_refuse_a_missing_statement_digest() {
    for kind in HOLDERS {
        let text = written_at(kind, VERSION, &|r| remove(r, "statement_sha256"));
        let err = Envelope::from_json(&text).unwrap_err().to_string();
        assert!(err.contains("missing field `statement_sha256`"), "{kind}: {err}");
    }
}

/// A replay of a version before the digest reads without one, and one that writes it is refused
/// at those versions.
#[test]
fn replays_before_the_digest_read_without_one() {
    for kind in HOLDERS {
        let earlier: Vec<Version> = readable_versions(kind).filter(|v| *v < v2_4()).collect();
        assert!(!earlier.is_empty(), "{kind}");
        for version in earlier {
            // A record before 2.3 also has no source_closure_sha256.
            let before_closures = kind == Kind::Record && version < "2.3".parse().unwrap();
            let old = |r: &mut Object| {
                remove(r, "companion");
                remove(r, "statement_sha256");
            };
            let mut v: Written = Written::read(&written_at(kind, version, &old));
            let mut expected = without_statement_digest(examples::example(kind));
            if before_closures {
                remove(&mut v.body, "source_closure_sha256");
                let Document::Record(r) = &mut expected else { unreachable!() };
                r.source_closure_sha256 = None;
            }
            let read = Envelope::from_json(&v.to_json())
                .unwrap_or_else(|e| panic!("{kind} at {version}: {e}"));
            assert_eq!(read.document, expected, "{kind} at {version}");

            let mut with = v.clone();
            edit_replay(kind, &mut with.body, &null_statement_digest);
            let err = Envelope::from_json(&with.to_json()).unwrap_err().to_string();
            assert!(err.contains("unknown field `statement_sha256`"), "{kind} at {version}: {err}");
        }
    }
}

/// The committed 2.3 `replay_receipt`, which binds no statement digest.
fn receipt_2_3() -> String {
    String::from_utf8(super::read("tests/fixtures/v2.3/replay_receipt.json")).unwrap()
}

/// A `replay_receipt` read at a version before the digest writes back at that version, in its
/// shape and byte for byte, and reads back as itself: the current version cannot state it.
#[test]
fn replay_receipts_before_the_digest_write_back_at_their_version() {
    let committed = receipt_2_3();
    for version in readable_versions(Kind::ReplayReceipt).filter(|v| *v < v2_4()) {
        let text =
            committed.replacen(r#""version": "2.3""#, &format!(r#""version": "{version}""#), 1);
        let read = Envelope::from_json(&text).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(read.version, version);
        let written = read.to_json();
        assert_eq!(written, text, "{version}");
        assert_eq!(Envelope::from_json(&written).unwrap(), read, "{version}");
    }
}

/// Every replay read at a version before the digest, in a receipt, a record or a run manifest,
/// writes back as a document that reads as itself.
#[test]
fn replays_before_the_digest_write_back_readably() {
    for kind in HOLDERS {
        for version in readable_versions(kind).filter(|v| *v < v2_4()) {
            let mut v: Written = Written::read(&written_at(kind, version, &|r| {
                remove(r, "companion");
                remove(r, "statement_sha256");
            }));
            if kind == Kind::Record && version < "2.3".parse().unwrap() {
                remove(&mut v.body, "source_closure_sha256");
            }
            let read = Envelope::from_json(&v.to_json()).unwrap();
            let written = read.to_json();
            let again = Envelope::from_json(&written)
                .unwrap_or_else(|e| panic!("{kind} at {version} rewritten: {e}"));
            assert_eq!(again.document, read.document, "{kind} at {version}");
        }
    }
}

/// A `replay_receipt` without a statement digest is not written at the current version, whose
/// reader would refuse it: writing one refuses.
#[test]
fn replay_receipt_without_a_digest_is_not_written_at_the_current_version() {
    let envelope = Envelope::new(without_statement_digest(examples::example(Kind::ReplayReceipt)));
    let err = envelope.try_to_json().unwrap_err();
    assert_eq!((err.kind, err.version), (Kind::ReplayReceipt, BASE_VERSION));
    assert!(err.why.contains("binds no statement digest"), "{err}");
    let written = std::panic::catch_unwind(|| envelope.to_json());
    assert!(written.is_err(), "written: {}", written.unwrap());
}

/// A `replay_receipt` read at a version before the digest is not written at it once it names a
/// companion, which that version cannot state.
#[test]
fn replay_receipt_with_what_its_version_cannot_state_is_not_written() {
    let mut read = Envelope::from_json(&receipt_2_3()).unwrap();
    let Document::ReplayReceipt(r) = &mut read.document else { unreachable!() };
    r.companion = Some("T_nonvacuous".into());
    let err = read.try_to_json().unwrap_err();
    assert!(err.why.contains("companion T_nonvacuous"), "{err}");
}
