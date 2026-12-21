//! Each module's own Lean budget: a request's `lean.budgets`, what the reader refuses of it, and
//! the shapes before it.

use super::written::{Object, Written, edit_object, member, raw_text};
use snapbox::{assert_data_eq, str};
use solar_certify_schema::{
    BASE_VERSION, Body, Envelope, Kind, VERSION, Version,
    request::{Budget, CertifyRequest},
};

/// The request example (`tests/fixtures/certify_request.json`), its `lean` edited by `edit` and
/// written at `version`.
fn request_at(version: Version, edit: &dyn Fn(&mut Object)) -> String {
    let text = String::from_utf8(super::read("tests/fixtures/certify_request.json")).unwrap();
    let mut written: Written = Written::read(&text);
    edit_object(member(&mut written.body, "lean"), edit);
    written.version = version.to_string();
    written.to_json()
}

/// What reading `text` as a request gives: its `lean` as JSON, or why it is refused.
fn lean_of(text: &str) -> String {
    match CertifyRequest::read(text) {
        Ok(r) => serde_json::to_string(&r.lean).unwrap(),
        Err(e) => format!("refused: {e}"),
    }
}

/// An edit of a request's `lean`.
type Edit = Box<dyn Fn(&mut Object)>;

/// Sets `key` of a request's `lean` to the JSON `value`.
fn set(key: &'static str, value: &'static str) -> Edit {
    Box::new(move |lean: &mut Object| {
        lean.insert(key.into(), raw_text(value));
    })
}

/// The example names a module's own budget, and reads back with it.
#[test]
fn budgets_read_at_the_current_version() {
    assert_data_eq!(
        lean_of(&request_at(VERSION, &|_| {})),
        str![[
            r#"{"heartbeats":2000000,"max_rec_depth":null,"budgets":{"entry_f4f02513.Proofs.Runs.Evm1":{"heartbeats":8000000,"max_rec_depth":100000}}}"#
        ]]
    );
}

/// A request at the current version is refused when it names no `budgets`, when a budget is
/// not of a module or is above its cap or zero (no limit to Lean), when a module has two, when a
/// budget lacks a field or has another, and when the request's own values are zero or above
/// their caps.
#[test]
fn budgets_out_of_shape_or_cap_are_refused() {
    let one = |module: &str, heartbeats: u64, depth: u64| {
        format!(r#"{{"{module}": {{"heartbeats": {heartbeats}, "max_rec_depth": {depth}}}}}"#)
    };
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let cases: Vec<(&str, Edit)> = vec![
        (
            "no budgets",
            Box::new(|lean: &mut Object| {
                lean.remove("budgets");
            }),
        ),
        ("heartbeats 0", set("heartbeats", "0")),
        ("heartbeats over", set("heartbeats", "50000001")),
        ("depth 0", set("max_rec_depth", "0")),
        ("depth over", set("max_rec_depth", "100001")),
        ("empty module", set("budgets", leak(one("", 1, 1)))),
        ("empty component", set("budgets", leak(one("r..Evm1", 1, 1)))),
        ("budget heartbeats over", set("budgets", leak(one("r.Evm1", 50_000_001, 1)))),
        ("budget heartbeats 0", set("budgets", leak(one("r.Evm1", 0, 1)))),
        ("budget depth over", set("budgets", leak(one("r.Evm1", 1, 100_001)))),
        ("budget without depth", set("budgets", r#"{"r.Evm1": {"heartbeats": 1}}"#)),
        (
            "budget with more",
            set(
                "budgets",
                r#"{"r.Evm1": {"heartbeats": 1, "max_rec_depth": 1, "per_theorem": 1}}"#,
            ),
        ),
        (
            "module twice",
            set(
                "budgets",
                r#"{"r.Evm1": {"heartbeats": 1, "max_rec_depth": 1}, "r.Evm1": {"heartbeats": 2, "max_rec_depth": 1}}"#,
            ),
        ),
    ];
    let lines: Vec<String> = cases
        .iter()
        .map(|(case, edit)| format!("{case}: {}", lean_of(&request_at(VERSION, edit.as_ref()))))
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
no budgets: refused: not a solar-certify document: missing field `budgets` at line 32 column 56
heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit
heartbeats over: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats 50000001 is above the cap 50000000
depth 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.max_rec_depth is 0, which Lean reads as no limit
depth over: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.max_rec_depth 100001 is above the cap 100000
empty module: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.budgets names "", not a module name
empty component: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.budgets names "r..Evm1", not a module name
budget heartbeats over: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.budgets r.Evm1: heartbeats 50000001 is above the cap 50000000
budget heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.budgets r.Evm1: heartbeats is 0, which Lean reads as no limit
budget depth over: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.budgets r.Evm1: max_rec_depth 100001 is above the cap 100000
budget without depth: refused: not a solar-certify document: missing field `max_rec_depth` at line 32 column 52
budget with more: refused: not a solar-certify document: unknown field `per_theorem`, expected `heartbeats` or `max_rec_depth` at line 32 column 86
module twice: refused: not a solar-certify document: duplicate key `r.Evm1` at line 32 column 82
"#]]
    );
}

/// A 2.3 to 2.5 request names no budgets and reads with none, and one that names them is
/// refused; a 2.2 one, whose shape also had no `source_closure_sha256`, reads with none too.
#[test]
fn earlier_requests_read_without_budgets() {
    let drop = |lean: &mut Object| {
        lean.remove("budgets");
    };
    let v2_2 = {
        let mut written: Written =
            Written::read(&request_at(Version { major: 2, minor: 2 }, &drop));
        written.body.remove("source_closure_sha256");
        written.to_json()
    };
    let lines = [
        format!("2.3: {}", lean_of(&request_at(Version { major: 2, minor: 3 }, &drop))),
        format!(
            "2.3 with budgets: {}",
            lean_of(&request_at(Version { major: 2, minor: 3 }, &|_| {}))
        ),
        format!("2.4: {}", lean_of(&request_at(Version { major: 2, minor: 4 }, &drop))),
        format!(
            "2.4 with budgets: {}",
            lean_of(&request_at(Version { major: 2, minor: 4 }, &|_| {}))
        ),
        format!("2.5: {}", lean_of(&request_at(Version { major: 2, minor: 5 }, &drop))),
        format!(
            "2.5 with budgets: {}",
            lean_of(&request_at(Version { major: 2, minor: 5 }, &|_| {}))
        ),
        format!("2.2: {}", lean_of(&v2_2)),
    ];
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
2.3: {"heartbeats":2000000,"max_rec_depth":null,"budgets":{}}
2.3 with budgets: refused: not a solar-certify document: unknown field `budgets`, expected `heartbeats` or `max_rec_depth` at line 32 column 23
2.4: {"heartbeats":2000000,"max_rec_depth":null,"budgets":{}}
2.4 with budgets: refused: not a solar-certify document: unknown field `budgets`, expected `heartbeats` or `max_rec_depth` at line 32 column 23
2.5: {"heartbeats":2000000,"max_rec_depth":null,"budgets":{}}
2.5 with budgets: refused: not a solar-certify document: unknown field `budgets`, expected `heartbeats` or `max_rec_depth` at line 32 column 23
2.2: {"heartbeats":2000000,"max_rec_depth":null,"budgets":{}}
"#]]
    );
}

/// An edit of a request.
type RequestEdit = Box<dyn Fn(&mut CertifyRequest)>;

/// The writers refuse what the reader refuses: a request whose budget is zero, above its cap or
/// of a name that is not a module's, or whose own heartbeats are zero, is not written, by either
/// writer.
#[test]
fn a_request_out_of_cap_is_not_written() {
    let text = String::from_utf8(super::read("tests/fixtures/certify_request.json")).unwrap();
    let request = CertifyRequest::read(&text).unwrap();
    fn budget(heartbeats: u64, max_rec_depth: u64) -> Budget {
        Budget { heartbeats, max_rec_depth }
    }
    let cases: [(&str, RequestEdit); 4] = [
        (
            "lean.budgets r.Evm1: heartbeats is 0",
            Box::new(|r| {
                r.lean.budgets.insert("r.Evm1".into(), budget(0, 1));
            }),
        ),
        (
            "lean.budgets r.Evm1: max_rec_depth 100001 is above the cap 100000",
            Box::new(|r| {
                r.lean.budgets.insert("r.Evm1".into(), budget(1, 100_001));
            }),
        ),
        (
            "lean.budgets names \"r.\", not a module name",
            Box::new(|r| {
                r.lean.budgets.insert("r.".into(), budget(1, 1));
            }),
        ),
        ("lean.heartbeats is 0", Box::new(|r| r.lean.heartbeats = 0)),
    ];
    for (why, edit) in cases {
        let mut r = request.clone();
        edit(&mut r);
        let envelope = Envelope::new(r);
        for e in [envelope.try_to_json().unwrap_err(), envelope.try_to_json_compact().unwrap_err()]
        {
            assert_eq!(e.kind, Kind::CertifyRequest);
            assert_eq!(e.version, BASE_VERSION);
            assert!(e.why.contains(why), "{e}");
        }
    }
}

/// A 2.0 to 2.5 request is held to the same caps as it upgrades: one whose heartbeats are zero
/// or above the cap, or whose depth is zero, is refused at every version that reads it.
#[test]
fn earlier_requests_out_of_cap_are_refused() {
    let drop_and = |key: &'static str, value: &'static str| {
        move |lean: &mut Object| {
            lean.remove("budgets");
            lean.insert(key.into(), raw_text(value));
        }
    };
    let mut lines = Vec::new();
    for minor in [3, 4, 5] {
        let at = Version { major: 2, minor };
        for (key, value) in
            [("heartbeats", "0"), ("heartbeats", "50000001"), ("max_rec_depth", "0")]
        {
            let edit = drop_and(key, value);
            lines.push(format!("2.{minor} {key} {value}: {}", lean_of(&request_at(at, &edit))));
        }
    }
    let v2_2 = {
        let mut written: Written = Written::read(&request_at(
            Version { major: 2, minor: 2 },
            &drop_and("heartbeats", "0"),
        ));
        written.body.remove("source_closure_sha256");
        written.to_json()
    };
    lines.push(format!("2.2 heartbeats 0: {}", lean_of(&v2_2)));
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
2.3 heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit
2.3 heartbeats 50000001: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats 50000001 is above the cap 50000000
2.3 max_rec_depth 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.max_rec_depth is 0, which Lean reads as no limit
2.4 heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit
2.4 heartbeats 50000001: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats 50000001 is above the cap 50000000
2.4 max_rec_depth 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.max_rec_depth is 0, which Lean reads as no limit
2.5 heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit
2.5 heartbeats 50000001: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats 50000001 is above the cap 50000000
2.5 max_rec_depth 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.max_rec_depth is 0, which Lean reads as no limit
2.2 heartbeats 0: refused: not a solar-certify document: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit
"#]]
    );
}
