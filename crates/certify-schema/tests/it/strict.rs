//! Strict reading: duplicate keys and shapes the interchange does not write are refused, at
//! every depth.

use super::{
    examples,
    written::{Array, Object, Written, decode, edit_array, edit_object, member, raw, raw_text},
};
use solar_certify_schema::{Envelope, Kind, spec::Term};

/// The compact text of the example of `kind`.
fn compact(kind: Kind) -> String {
    let text = Envelope::new(examples::example(kind)).to_json_compact();
    Envelope::from_json(&text).unwrap_or_else(|e| panic!("{kind}: {e}"));
    text
}

/// `text` with `from` replaced by `to` exactly once.
fn edit(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
    text.replacen(from, to, 1)
}

#[track_caller]
fn refused(text: &str, why: &str) {
    match Envelope::from_json(text) {
        Ok(_) => panic!("read: {text}"),
        Err(e) => assert!(e.to_string().contains(why), "{e} does not say {why:?}"),
    }
}

/// `text` with its body edited by `f`.
fn edit_body(text: &str, f: impl FnOnce(&mut Object)) -> String {
    let mut written: Written = Written::read(text);
    f(&mut written.body);
    written.to_json()
}

#[test]
fn duplicate_envelope_key() {
    let text = compact(Kind::Admission);
    refused(
        &edit(&text, r#""kind":"admission""#, r#""kind":"admission","kind":"admission""#),
        "duplicate key `kind`",
    );
    refused(
        &edit(&text, r#""version":"2.5""#, r#""version":"2.5","version":"2.5""#),
        "duplicate key `version`",
    );
    let body = text.find(r#""body":"#).unwrap();
    let doubled = format!("{}\"body\":{{}},{}", &text[..body], &text[body..]);
    refused(&doubled, "duplicate key `body`");
}

#[test]
fn duplicate_body_field() {
    let text = compact(Kind::Admission);
    refused(&edit(&text, r#""pid":20587"#, r#""pid":20587,"pid":20587"#), "duplicate key `pid`");
    let text = compact(Kind::Stage);
    refused(&edit(&text, r#""entry":0"#, r#""entry":0,"entry":1"#), "duplicate key `entry`");
}

#[test]
fn duplicate_map_key() {
    let text = compact(Kind::RunManifest);
    refused(
        &edit(&text, r#""LEAN_MEMORY":"6000""#, r#""LEAN_MEMORY":"6000","LEAN_MEMORY":"7000""#),
        "duplicate key `LEAN_MEMORY`",
    );
    let text = compact(Kind::ReplayReceipt);
    refused(
        &edit(&text, r#""theorem":14825"#, r#""theorem":14825,"theorem":0"#),
        "duplicate key `theorem`",
    );
    let text = compact(Kind::Record);
    refused(
        &edit(&text, r#""strongest":true"#, r#""strongest":true,"strongest":false"#),
        "duplicate key `strongest`",
    );
    // A key of the record's free-form rest, twice.
    refused(
        &edit(
            &text,
            r#""requested_tier":"certified""#,
            r#""requested_tier":"certified","requested_tier":"x""#,
        ),
        "duplicate key `requested_tier`",
    );
    // A typed field of the record, twice.
    refused(
        &edit(&text, r#""contract":"Entry""#, r#""contract":"Entry","contract":"Other""#),
        "duplicate key `contract`",
    );
}

#[test]
fn duplicate_key_inside_a_free_form_value() {
    let text = compact(Kind::SolcAst);
    refused(&edit(&text, r#""nodes":[]"#, r#""nodes":[{"id":1,"id":2}]"#), "duplicate key `id`");
    let text = compact(Kind::LeanReport);
    refused(&edit(&text, r#"{"bytes":53}"#, r#"{"bytes":53,"bytes":54}"#), "duplicate key `bytes`");
    let text = compact(Kind::Record);
    refused(
        &edit(&text, r#""provenance":"clean""#, r#""provenance":{"a":[{"b":1,"b":1}]}"#),
        "duplicate key `b`",
    );
    refused(
        &edit(&text, r#""requested_tier":"certified""#, r#""requested_tier":{"x":1,"x":2}"#),
        "duplicate key `x`",
    );
}

#[test]
fn array_where_a_struct_belongs() {
    // The body.
    let text = compact(Kind::Admission);
    let Written { schema, version, kind, body } = Written::<Object>::read(&text);
    // The fields in declaration order, as plain serde_json would read them.
    let fields = ["unit", "cgroup", "memory_max", "swap_max", "pid", "processes", "memory_peak"];
    let array: Array = fields.iter().map(|f| body[*f].clone()).collect();
    let as_array = Written { schema, version, kind, body: array }.to_json();
    refused(&as_array, "invalid type: sequence, expected");

    // Nested: the stage manifest's compiler.
    let text = compact(Kind::StageManifest);
    let nested = edit_body(&text, |body| {
        let compiler = member(body, "compiler");
        let c: Object = decode(compiler);
        let array: Array = ["version", "commit", "tree_clean", "binary_sha256", "profile"]
            .iter()
            .map(|f| c[*f].clone())
            .collect();
        *compiler = raw(&array);
    });
    refused(&nested, "invalid type: sequence, expected");
}

#[test]
fn array_for_a_constructor_with_fields() {
    let as_array = r#"{"bin": ["eq", {"ret": {"i": 0}}, {"arg": {"i": 1}}]}"#;
    // Plain serde_json would read it.
    assert!(serde_json::from_str::<Term>(as_array).is_ok());
    assert!(solar_certify_schema::strict::from_str::<Term>(as_array).is_err());

    let text = compact(Kind::SpecExport);
    let in_document = edit_body(&text, |body| {
        edit_array(member(body, "contracts"), |contracts| {
            edit_object(&mut contracts[0], |contract| {
                edit_object(member(contract, "bundle"), |bundle| {
                    edit_object(member(bundle, "spec"), |spec| {
                        edit_array(member(spec, "specs"), |specs| {
                            edit_object(&mut specs[0], |s| {
                                edit_array(member(s, "ensures"), |ensures| {
                                    ensures[0] = raw_text(as_array);
                                })
                            })
                        })
                    })
                })
            })
        })
    });
    refused(&in_document, "invalid type: sequence, expected");
}

#[test]
fn constructors_in_other_shapes() {
    let strict = |s: &str| solar_certify_schema::strict::from_str::<Term>(s);
    assert!(strict(r#"{"env": {"v": "sender"}}"#).is_ok());
    // A constructor without fields is its name, not an object.
    assert!(serde_json::from_str::<Term>(r#"{"env": {"v": {"sender": null}}}"#).is_ok());
    assert!(strict(r#"{"env": {"v": {"sender": null}}}"#).is_err());
    // One with fields is an object, not its name.
    assert!(strict(r#""env""#).is_err());
    // The object has one key.
    assert!(strict(r#"{"env": {"v": "sender"}, "arg": {"i": 0}}"#).is_err());
    assert!(strict("{}").is_err());
}

#[test]
fn every_field_is_required() {
    // An `Option` field plain serde would read as `None` when missing.
    let text = compact(Kind::Verdict);
    let missing = edit_body(&text, |body| {
        body.remove("tier");
    });
    refused(&missing, "missing field `tier`");
    // In a constructor's fields.
    let text = compact(Kind::Stage);
    refused(&edit(&text, r#""dst":null,"#, ""), "missing field `dst`");
    // In the record, whose rest is free-form.
    let text = compact(Kind::Record);
    let missing = edit_body(&text, |body| {
        body.remove("replay");
    });
    refused(&missing, "missing field `replay`");
}

#[test]
fn trailing_text_is_refused() {
    let text = compact(Kind::Admission);
    refused(&format!("{} {{}}", text.trim_end()), "trailing characters");
}
