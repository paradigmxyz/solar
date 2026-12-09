//! The `creation_code` document (2.7): read for its request, strictly, and refused when its hex,
//! digest, contract or arguments are not the request's; written at 2.7, and named only by a
//! request of 2.7, at most once.

use super::{
    envelope, examples,
    written::{Written, edit_object, member, unwritable},
};
use snapbox::{assert_data_eq, str};
use solar_certify_schema::{
    BASE_VERSION, Body, Document, Envelope, Int, Kind, VERSION,
    creation::{CreationCode, args_hex},
    request::{CertifyRequest, DocumentRef},
};

/// The example request (Entry's), with `args` as its constructor arguments, naming no
/// `creation_code`.
fn plain(args: &[Int]) -> CertifyRequest {
    let Document::CertifyRequest(mut r) = examples::example(Kind::CertifyRequest) else {
        unreachable!()
    };
    r.constructor_args = args.to_vec();
    r
}

/// The example request with `args`, naming the `creation_code` document `text` once, by the
/// SHA-256 of its bytes.
fn request(text: &str, args: &[Int]) -> CertifyRequest {
    let mut r = plain(args);
    r.documents.push(DocumentRef {
        kind: Kind::CreationCode,
        path: "creation_code.json".into(),
        sha256: super::sha256_hex(text.as_bytes()).parse().unwrap(),
    });
    r
}

/// A `creation_code` document's text at `version` whose body is `body` (its fields in order).
fn text(version: &str, body: [(&str, String); 4]) -> String {
    let fields: Vec<String> = body.iter().map(|(k, v)| format!("{k:?}: {v:?}")).collect();
    envelope(version, "creation_code", &format!("{{{}}}", fields.join(", ")))
}

const INIT: &str = "60806040525f5ffd";
const SHA: &str = "f3c6fc43c1f10289edb55b06a8f672e7addb0955487f8eb7a308e2e347995b6c";

fn word(n: &str) -> String {
    format!("{n:0>64}")
}

/// A valid document reads back for its request, with and without arguments, and is written at
/// 2.7; the writer refuses an empty creation code and arguments that are not static words.
#[test]
fn creation_code_reads_for_its_request() {
    let doc = CreationCode::new("Entry", INIT.parse().unwrap(), &[]).unwrap();
    let written = doc.clone().write();
    assert!(written.contains(r#""version": "2.7""#), "{written}");
    assert_eq!(CreationCode::read_for(&written, &request(&written, &[])).unwrap(), doc);
    assert_eq!(doc.init_sha256.to_string(), SHA);

    let max = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
    let args: Vec<Int> = vec![7.into(), max.parse().unwrap()];
    let doc = CreationCode::new("Entry", INIT.parse().unwrap(), &args).unwrap();
    assert_eq!(doc.args_hex.to_string(), format!("{}{}", word("7"), "f".repeat(64)));
    let written = doc.clone().write();
    assert_eq!(CreationCode::read_for(&written, &request(&written, &args)).unwrap(), doc);

    let refused = [
        CreationCode::new("Entry", "".parse().unwrap(), &[]).unwrap_err(),
        args_hex(&["-1".parse().unwrap()]).unwrap_err(),
        args_hex(&[format!("{max}0").parse().unwrap()]).unwrap_err(),
    ];
    assert_data_eq!(
        refused.join("\n"),
        str![[r#"
creation_code: init_hex is empty
constructor_args[0] -1 is not a static word (0 <= v < 2^256), so it is not one word of args_hex
constructor_args[0] 1157920892373161954235709850086879078532699846656405640394575840079131296399350 is not a static word (0 <= v < 2^256), so it is not one word of args_hex
"#]]
    );
}

/// Each way a document is not its request's creation code is refused: its shape (an unknown or a
/// missing field, a key twice), its hex (uppercase, `0x`, odd, empty), its digest, its contract,
/// its version and its arguments.
#[test]
fn creation_code_refusals() {
    let w7 = word("7");
    let seven = [Int::from(7)];
    let negative = [Int::from(-1)];
    let good = |k: &str| match k {
        "contract" => "Entry",
        "init_hex" => INIT,
        "init_sha256" => SHA,
        _ => "",
    };
    let body = |edits: &[(&str, &str)]| {
        ["args_hex", "contract", "init_hex", "init_sha256"].map(|k| {
            let value = edits.iter().find(|(e, _)| *e == k).map_or_else(|| good(k), |(_, v)| *v);
            (k, value.to_string())
        })
    };
    let at = |edits: &[(&str, &str)]| text("2.7", body(edits));
    let unknown = at(&[]).replacen("{\"args_hex\"", "{\"deployer\": \"x\", \"args_hex\"", 1);
    let missing = at(&[]).replacen("\"args_hex\": \"\", ", "", 1);
    let twice = at(&[]).replacen("{\"args_hex\"", "{\"contract\": \"Entry\", \"args_hex\"", 1);
    let short = &w7[2..];
    let more = format!("{w7}{w7}");
    let max = "f".repeat(64);
    let cases: Vec<(&str, String, &[Int])> = vec![
        ("unknown field", unknown, &[]),
        ("missing field", missing, &[]),
        ("a key twice", twice, &[]),
        ("uppercase init_hex", at(&[("init_hex", "60806040525F5FFD")]), &[]),
        ("uppercase init_sha256", at(&[("init_sha256", &SHA.to_uppercase())]), &[]),
        ("0x-prefixed init_hex", at(&[("init_hex", &format!("0x{INIT}"))]), &[]),
        ("0x-prefixed args_hex", at(&[("args_hex", &format!("0x{w7}"))]), &seven),
        ("odd init_hex", at(&[("init_hex", &INIT[1..])]), &[]),
        ("empty init_hex", at(&[("init_hex", "")]), &[]),
        ("digest mismatch", at(&[("init_sha256", &"ab".repeat(32))]), &[]),
        ("another contract", at(&[("contract", "Other")]), &[]),
        ("version 2.6", text("2.6", body(&[])), &[]),
        ("version 2.8", text("2.8", body(&[])), &[]),
        ("args_hex without arguments", at(&[("args_hex", &w7)]), &[]),
        ("no args_hex for an argument", at(&[]), &seven),
        ("args_hex another word", at(&[("args_hex", &max)]), &seven),
        ("args_hex short", at(&[("args_hex", short)]), &seven),
        ("args_hex a word more", at(&[("args_hex", &more)]), &seven),
        ("a negative argument", at(&[("args_hex", &max)]), &negative),
    ];
    let lines: Vec<String> = cases
        .into_iter()
        .map(|(case, text, args)| {
            let why = CreationCode::read_for(&text, &request(&text, args)).unwrap_err();
            format!("{case}: {why}")
        })
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
unknown field: creation_code: not a solar-certify document: unknown field `deployer`, expected one of `contract`, `init_hex`, `init_sha256`, `args_hex` at line 1 column 11
missing field: creation_code: not a solar-certify document: missing field `args_hex` at line 1 column 136
a key twice: creation_code: not a solar-certify document: duplicate key `contract` at line 1 column 48
uppercase init_hex: creation_code: not a solar-certify document: "60806040525F5FFD" is not lowercase hex bytes at line 1 column 68
uppercase init_sha256: creation_code: not a solar-certify document: "F3C6FC43C1F10289EDB55B06A8F672E7ADDB0955487F8EB7A308E2E347995B6C" is not a SHA-256 digest at line 1 column 152
0x-prefixed init_hex: creation_code: not a solar-certify document: "0x60806040525f5ffd" is not lowercase hex bytes at line 1 column 70
0x-prefixed args_hex: creation_code: not a solar-certify document: "0x0000000000000000000000000000000000000000000000000000000000000007" is not lowercase hex bytes at line 1 column 81
odd init_hex: creation_code: not a solar-certify document: "0806040525f5ffd" is not lowercase hex bytes at line 1 column 67
empty init_hex: creation_code: not a solar-certify document: creation_code: init_hex is empty
digest mismatch: creation_code: not a solar-certify document: creation_code: init_sha256 abababababababababababababababababababababababababababababababab is not the SHA-256 of init_hex's bytes, f3c6fc43c1f10289edb55b06a8f672e7addb0955487f8eb7a308e2e347995b6c
another contract: the creation_code document is about "Other"; the request certifies "Entry"
version 2.6: creation_code: solar-certify has no decoder for a creation_code document at version 2.6 (it reads one at 2.7)
version 2.8: creation_code: solar-certify has no decoder for a creation_code document at version 2.8 (it reads one at 2.7)
args_hex without arguments: creation_code: args_hex "0000000000000000000000000000000000000000000000000000000000000007" is not the request's constructor_args as words, ""
no args_hex for an argument: creation_code: args_hex "" is not the request's constructor_args as words, "0000000000000000000000000000000000000000000000000000000000000007"
args_hex another word: creation_code: args_hex "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff" is not the request's constructor_args as words, "0000000000000000000000000000000000000000000000000000000000000007"
args_hex short: creation_code: args_hex "00000000000000000000000000000000000000000000000000000000000007" is not the request's constructor_args as words, "0000000000000000000000000000000000000000000000000000000000000007"
args_hex a word more: creation_code: args_hex "00000000000000000000000000000000000000000000000000000000000000070000000000000000000000000000000000000000000000000000000000000007" is not the request's constructor_args as words, "0000000000000000000000000000000000000000000000000000000000000007"
a negative argument: creation_code: constructor_args[0] -1 is not a static word (0 <= v < 2^256), so it is not one word of args_hex
"#]]
    );
}

/// A document is read only for a request that names it once, by its bytes: a request that names
/// none or two is refused, and so is a document whose bytes are not the ones the request lists,
/// even one that holds by itself (another creation code with its own digest) or the same body
/// written with other whitespace.
#[test]
fn creation_code_is_the_one_its_request_names() {
    let text = CreationCode::new("Entry", INIT.parse().unwrap(), &[]).unwrap().write();
    let named = request(&text, &[]);
    let other = CreationCode::new("Entry", "60806040525f5ffe".parse().unwrap(), &[]).unwrap();
    let replaced = other.clone().write();
    // The replacement holds by itself, and reads for a request that names it.
    assert_eq!(CreationCode::read_for(&replaced, &request(&replaced, &[])).unwrap(), other);
    let respaced = text.replacen("{", "{ ", 1);
    assert!(CreationCode::read_for(&respaced, &request(&respaced, &[])).is_ok());
    let mut two = named.clone();
    let again = DocumentRef { path: "again.json".into(), ..two.documents.last().unwrap().clone() };
    two.documents.push(again);
    let cases = [
        ("names none", &text, &plain(&[])),
        ("names two", &text, &two),
        ("another creation code", &replaced, &named),
        ("the same body respaced", &respaced, &named),
    ];
    let lines: Vec<String> = cases
        .into_iter()
        .map(|(case, text, request)| {
            format!("{case}: {}", CreationCode::read_for(text, request).unwrap_err())
        })
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
names none: the request names no creation_code document
names two: the request names 2 creation_code documents; it names at most one
another creation code: creation_code creation_code.json: its bytes' SHA-256 is 865a1484e08c5e1eaf1615542bbdb2f3eee4c0bc60689b93910e78d93fdbddd7; the request lists 7ce11db08bd73aa5c0b6a7507d05e836000126bcafe0ef9d37370da84d2b1c87
the same body respaced: creation_code creation_code.json: its bytes' SHA-256 is b8c01a9073799f7e6f5da5251625c6c7efb8fa8ed765d8b8fab468bcf3df999d; the request lists 7ce11db08bd73aa5c0b6a7507d05e836000126bcafe0ef9d37370da84d2b1c87
"#]]
    );
}

/// A request that names a `creation_code` is written at 2.7 and read there; one of 2.6 or before
/// that names one is refused, and so is one of 2.7 that names two. A request that names none is
/// still written at 2.6, as every other document is.
#[test]
fn only_a_2_7_request_names_one_creation_code() {
    let plain = examples::example(Kind::CertifyRequest);
    assert_eq!(plain.version(), BASE_VERSION);
    assert_eq!(Envelope::new(plain).version, BASE_VERSION);
    let named = examples::request_with_creation_code();
    assert_eq!(named.version(), VERSION);
    let text = Envelope::new(named.clone()).to_json();
    assert!(text.contains(r#""version": "2.7""#), "{text}");
    assert_eq!(Envelope::from_json(&text).unwrap().document, named);

    let Document::CertifyRequest(mut two) = named.clone() else { unreachable!() };
    let again = DocumentRef { path: "again.json".into(), ..two.documents.last().unwrap().clone() };
    two.documents.push(again);
    // The writers refuse it, as the reader does.
    let unchecked = unwritable(two, "it names at most one");
    let mut lines = vec![Envelope::from_json(&unchecked).unwrap_err().to_string()];
    for version in ["2.6", "2.5", "2.2"] {
        // Before 2.6 a request has no `budgets`, and before 2.3 no closure digest.
        let mut old = Written::of(named.clone());
        old.version = version.into();
        if version != "2.6" {
            edit_object(member(&mut old.body, "lean"), |lean| {
                lean.remove("budgets");
            });
        }
        if version == "2.2" {
            old.body.remove("source_closure_sha256");
        }
        lines.push(format!("{version}: {}", Envelope::from_json(&old.to_json()).unwrap_err()));
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
not a solar-certify document: a certify_request names 2 creation_code documents; it names at most one
2.6: not a solar-certify document: a version 2.6 certify_request names a creation_code document, which version 2.7 adds
2.5: not a solar-certify document: a version 2.5 certify_request names a creation_code document, which version 2.7 adds
2.2: not a solar-certify document: a version 2.2 certify_request names a creation_code document, which version 2.7 adds
"#]]
    );
}
