//! The non-vacuity fields: a report's companions and capabilities and a replay's companion,
//! what the reader refuses of them, and the shapes before them.

use super::{
    examples, v2_4,
    written::{Object, Written, edit_array, edit_object, member, raw_text},
};
use solar_certify_schema::{
    Document, Envelope, Kind, ReadError, VERSION, Version,
    lean::{
        LeanReport, NONVACUITY, NONVACUITY_CLASSES, ReplayReceipt, TheoremResult, TheoremStatus,
    },
    readable_versions,
    run::Record,
};

const FINAL: &str = "Certified.entry_f4f02513.Final.final";
const SATISFIABLE: &str = "Certified.entry_f4f02513.Final.satisfiable";

fn report() -> LeanReport {
    let Document::LeanReport(r) = examples::nonvacuity_report() else { unreachable!() };
    r
}

/// A companion of `of`, named `name`.
fn companion(name: &str, of: &str) -> TheoremResult {
    TheoremResult {
        name: name.into(),
        companion_of: Some(of.into()),
        ..report().theorems[1].clone()
    }
}

/// Asserts that `edit` makes the report refused when written and when read, saying `why`.
fn refused(edit: &dyn Fn(&mut LeanReport), why: &str) {
    let mut r = report();
    edit(&mut r);
    let err = Envelope::from_json(&super::written::unwritable(r, why)).unwrap_err();
    let message = err.to_string();
    assert!(
        matches!(err, ReadError::Json(_))
            && message.contains("a lean_report whose companions or capabilities do not hold: ")
            && message.contains(why),
        "{why}: {err}"
    );
}

/// The versions before 2.4, which added the non-vacuity fields, at which `kind` reads.
fn earlier(kind: Kind) -> Vec<Version> {
    let versions: Vec<Version> = readable_versions(kind).filter(|v| *v < v2_4()).collect();
    assert!(!versions.is_empty(), "{kind}");
    versions
}

/// `document` written at the current version, its body edited by `edit` as a JSON object, and
/// marked as written at `version`.
fn written_at(document: Document, version: Version, edit: &dyn Fn(&mut Object)) -> String {
    // A receipt without a statement digest is not written at the current version: write it with
    // the example's digest, then clear it.
    let (document, clear) = match document {
        Document::ReplayReceipt(r) if r.statement_sha256.is_none() => {
            let Document::ReplayReceipt(e) = examples::example(Kind::ReplayReceipt) else {
                unreachable!()
            };
            (ReplayReceipt { statement_sha256: e.statement_sha256, ..r }.into(), true)
        }
        document => (document, false),
    };
    let mut v: Written = Written::of(document);
    if clear {
        *member(&mut v.body, "statement_sha256") = raw_text("null");
    }
    edit(&mut v.body);
    v.version = version.to_string();
    v.to_json()
}

fn remove(object: &mut Object, key: &str) {
    assert!(object.remove(key).is_some(), "no {key}");
}

/// A report's body in the shape before the non-vacuity fields.
fn old_report(body: &mut Object) {
    remove(body, "capabilities");
    edit_array(member(body, "theorems"), |theorems| {
        for t in theorems {
            edit_object(t, |t| remove(t, "companion_of"));
        }
    });
}

/// Edits with `edit` the replay a document of `kind` holds: the body of a `replay_receipt`, else
/// its `replay`.
fn edit_replay(kind: Kind, body: &mut Object, edit: &dyn Fn(&mut Object)) {
    if kind == Kind::ReplayReceipt { edit(body) } else { edit_object(member(body, "replay"), edit) }
}

/// The examples hold: the headline theorem names no companion, its companion names it, the report
/// has the non-vacuity capability, and the replay names the companion; the plain examples name
/// none.
#[test]
fn nonvacuity_examples_hold() {
    let r = report();
    r.validate().unwrap();
    assert_eq!(r.capabilities, [NONVACUITY]);
    let [headline, companion] = &r.theorems[..] else { panic!("two theorems") };
    assert_eq!((headline.name.as_str(), headline.companion_of.as_deref()), (FINAL, None));
    assert_eq!(
        (companion.name.as_str(), companion.companion_of.as_deref()),
        (SATISFIABLE, Some(FINAL))
    );
    let Document::ReplayReceipt(receipt) = examples::companion_replay() else { unreachable!() };
    assert_eq!(
        (receipt.theorem.as_str(), receipt.companion.as_deref()),
        (FINAL, Some(SATISFIABLE))
    );

    let Document::LeanReport(plain) = examples::example(Kind::LeanReport) else { unreachable!() };
    assert!(plain.capabilities.is_empty());
    assert!(plain.theorems.iter().all(|t| t.companion_of.is_none()));
    let Document::ReplayReceipt(plain) = examples::example(Kind::ReplayReceipt) else {
        unreachable!()
    };
    assert_eq!(plain.companion, None);
}

#[test]
fn lean_report_refuses_a_dangling_companion() {
    refused(
        &|r| r.theorems[1].companion_of = Some("Certified.entry_f4f02513.Final.other".into()),
        "Certified.entry_f4f02513.Final.satisfiable is the companion of Certified.entry_f4f02513.Final.other, which the report does not hold",
    );
    // The headline theorem is one of the same report.
    refused(
        &|r| drop(r.theorems.remove(0)),
        "Certified.entry_f4f02513.Final.satisfiable is the companion of Certified.entry_f4f02513.Final.final, which the report does not hold",
    );
}

#[test]
fn lean_report_refuses_a_companion_of_a_companion() {
    refused(
        &|r| r.theorems.push(companion("Certified.entry_f4f02513.Final.again", SATISFIABLE)),
        "Certified.entry_f4f02513.Final.again is the companion of Certified.entry_f4f02513.Final.satisfiable, which is itself a companion",
    );
    // Nor is a theorem its own companion.
    refused(
        &|r| r.theorems[1].companion_of = Some(SATISFIABLE.into()),
        "Certified.entry_f4f02513.Final.satisfiable is the companion of Certified.entry_f4f02513.Final.satisfiable, which is itself a companion",
    );
}

#[test]
fn lean_report_refuses_two_companions_for_one_headline() {
    refused(
        &|r| r.theorems.push(companion("Certified.entry_f4f02513.Final.inhabited", FINAL)),
        "Certified.entry_f4f02513.Final.final has two companions, Certified.entry_f4f02513.Final.satisfiable and Certified.entry_f4f02513.Final.inhabited",
    );
}

#[test]
fn lean_report_refuses_a_capability_twice() {
    refused(&|r| r.capabilities.push(NONVACUITY.into()), "capability nonvacuity is listed twice");
}

/// Capabilities are an open list: one this crate does not know is carried as written.
#[test]
fn lean_report_carries_unknown_capabilities() {
    let mut r = report();
    r.capabilities.push("termination".into());
    let read = Envelope::from_json(&Envelope::new(r.clone()).to_json()).unwrap();
    assert_eq!(read.document, Document::LeanReport(r));
}

/// A `lean_report` of a version before the non-vacuity fields reads with no companion and no
/// capability; the current shape is refused at those versions, and the old shape at the current
/// one.
#[test]
fn lean_reports_before_2_4_read_without_companions() {
    let plain = examples::example(Kind::LeanReport);
    for version in earlier(Kind::LeanReport) {
        let read = Envelope::from_json(&written_at(plain.clone(), version, &old_report))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(read.version, version);
        assert_eq!(read.document, plain, "{version}");
        let current = written_at(examples::nonvacuity_report(), version, &|_| {});
        let e = Envelope::from_json(&current).unwrap_err().to_string();
        assert!(e.contains("unknown field `capabilities`"), "{version}: {e}");
    }
    let e = Envelope::from_json(&written_at(plain, VERSION, &old_report)).unwrap_err().to_string();
    assert!(e.contains("missing field `companion_of`"), "{e}");
}

/// A `lean_report` of a version before 2.4 whose theorem has a class 2.4 adds is refused, with
/// why; one with an earlier class reads. The current version reads both.
#[test]
fn lean_reports_before_2_4_refuse_the_nonvacuity_classes() {
    let Document::LeanReport(mut failed) = examples::example(Kind::LeanReport) else {
        unreachable!()
    };
    let t = &mut failed.theorems[0];
    t.status = TheoremStatus::Failed;
    t.statement = None;
    t.why = Some("the companion does not check".into());
    for version in earlier(Kind::LeanReport) {
        for class in NONVACUITY_CLASSES {
            failed.theorems[0].class = Some(class.into());
            let old = written_at(failed.clone().into(), version, &old_report);
            let e = Envelope::from_json(&old).unwrap_err().to_string();
            let why = format!(
                "a version {version} lean_report that the current version cannot state: {FINAL} has the class {class}, which version 2.4 adds"
            );
            assert!(e.contains(&why), "{version}: {e}");
        }
        failed.theorems[0].class = Some("statement_check".into());
        let old = written_at(failed.clone().into(), version, &old_report);
        let read = Envelope::from_json(&old).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(read.document, Document::LeanReport(failed.clone()), "{version}");
    }
    for class in NONVACUITY_CLASSES {
        failed.theorems[0].class = Some(class.into());
        let read = Envelope::from_json(&Envelope::new(failed.clone()).to_json()).unwrap();
        assert_eq!(read.document, Document::LeanReport(failed.clone()), "{class}");
    }
}

/// 2.3, the version before the non-vacuity fields, refuses a report whose theorem has a class
/// 2.4 adds.
#[test]
fn lean_report_at_2_3_refuses_the_nonvacuity_classes() {
    let v2_3: Version = "2.3".parse().unwrap();
    assert!(earlier(Kind::LeanReport).contains(&v2_3));
    let Document::LeanReport(mut failed) = examples::example(Kind::LeanReport) else {
        unreachable!()
    };
    failed.theorems[0].status = TheoremStatus::Failed;
    for class in NONVACUITY_CLASSES {
        failed.theorems[0].class = Some(class.into());
        let old = written_at(failed.clone().into(), v2_3, &old_report);
        let e = Envelope::from_json(&old).unwrap_err().to_string();
        assert!(e.contains(&format!("has the class {class}, which version 2.4 adds")), "{e}");
    }
}

/// A `replay_receipt`, and the replay a `record` or `run_manifest` holds, of a version before 2.4
/// reads as a replay of the theorem alone, binding no statement digest; the current shape is
/// refused at those versions, and the old shape at the current one.
#[test]
fn replay_receipts_before_2_4_read_without_a_companion() {
    for kind in [Kind::ReplayReceipt, Kind::Record, Kind::RunManifest] {
        let plain = examples::example(kind);
        for version in earlier(kind) {
            let plain = super::statement::without_statement_digest(plain.clone());
            // A record before 2.3 also has no source_closure_sha256.
            let before_closures = kind == Kind::Record && version < "2.3".parse().unwrap();
            let expected = match plain {
                Document::Record(r) if before_closures => {
                    Record { source_closure_sha256: None, ..r }.into()
                }
                other => other,
            };
            let closures = |body: &mut Object| {
                if before_closures {
                    remove(body, "source_closure_sha256");
                }
            };
            let old = |body: &mut Object| {
                edit_replay(kind, body, &|r| {
                    remove(r, "companion");
                    remove(r, "statement_sha256");
                });
                closures(body);
            };
            let read = Envelope::from_json(&written_at(expected.clone(), version, &old))
                .unwrap_or_else(|e| panic!("{kind} at {version}: {e}"));
            assert_eq!(read.version, version);
            assert_eq!(read.document, expected, "{kind} at {version}");
            let current = written_at(expected, version, &closures);
            let e = Envelope::from_json(&current).unwrap_err().to_string();
            assert!(e.contains("unknown field `companion`"), "{kind} at {version}: {e}");
        }
        let old = |body: &mut Object| edit_replay(kind, body, &|r| remove(r, "companion"));
        let e = Envelope::from_json(&written_at(plain, VERSION, &old)).unwrap_err().to_string();
        assert!(e.contains("missing field `companion`"), "{kind}: {e}");
    }
}
