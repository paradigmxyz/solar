//! The deployment check-final reports binding an assumed storage invariant
//! (`invariant_deployment`): Lean's shape reads, and a report of another shape does not.

use serde_json::json;
use snapbox::{assert_data_eq, str};
use solar_certify_schema::{
    Sha256,
    invariant_deployment::{InvariantDeployment, LibraryRow},
    library_pins::PinnedFile,
};

/// The probe as check-final writes it for a run with the creation bytes 0x0102, the argument word
/// 5 and one library declaration.
fn written() -> serde_json::Value {
    json!({
        "init_sha256": "ab".repeat(32),
        "init_bytes": 2,
        "ctor_args": ["5"],
        "lifecycle": ["Certified.n.Final.initCode [5]"],
        "library": [{
            "name": "Verify.ShapeCleanHigh.CleanHigh",
            "module": "Verify.ShapeCleanHigh",
            "files": [{ "part": "olean", "sha256": "01".repeat(32) }],
        }],
        "library_pins_sha256": "cd".repeat(32),
    })
}

#[test]
fn invariant_deployment_reads_lean_s_shape() {
    let read: InvariantDeployment = serde_json::from_value(written()).unwrap();
    assert_eq!(
        read,
        InvariantDeployment {
            init_sha256: Sha256([0xab; 32]),
            init_bytes: 2,
            ctor_args: vec![5.into()],
            lifecycle: vec!["Certified.n.Final.initCode [5]".into()],
            library: vec![LibraryRow {
                name: "Verify.ShapeCleanHigh.CleanHigh".into(),
                module: "Verify.ShapeCleanHigh".into(),
                files: vec![PinnedFile { part: "olean".into(), sha256: Sha256([1; 32]) }],
            }],
            library_pins_sha256: Sha256([0xcd; 32]),
        }
    );
    assert_eq!(serde_json::to_value(&read).unwrap(), written());
}

#[test]
fn invariant_deployment_of_another_shape_is_refused() {
    let edited = |f: fn(&mut serde_json::Value)| {
        let mut v = written();
        f(&mut v);
        v
    };
    let cases = [
        ("unknown field", edited(|v| v["init_hex"] = json!("0102"))),
        ("unknown row field", edited(|v| v["library"][0]["instance"] = json!(null))),
        ("unknown file field", edited(|v| v["library"][0]["files"][0]["path"] = json!("a"))),
        (
            "missing pins",
            edited(|v| drop(v.as_object_mut().unwrap().remove("library_pins_sha256"))),
        ),
        ("hex argument", edited(|v| v["ctor_args"] = json!(["0x5"]))),
        ("short digest", edited(|v| v["init_sha256"] = json!("ab".repeat(31)))),
    ];
    let lines: Vec<String> = cases
        .into_iter()
        .map(|(what, v)| match serde_json::from_value::<InvariantDeployment>(v) {
            Ok(_) => format!("{what}: read"),
            Err(e) => format!("{what}: {e}"),
        })
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
unknown field: unknown field `init_hex`, expected one of `init_sha256`, `init_bytes`, `ctor_args`, `lifecycle`, `library`, `library_pins_sha256`
unknown row field: unknown field `instance`, expected one of `name`, `module`, `files`
unknown file field: unknown field `path`, expected `part` or `sha256`
missing pins: missing field `library_pins_sha256`
hex argument: "0x5" is not a decimal integer
short digest: "ababababababababababababababababababababababababababababababab" is not a SHA-256 digest (64 hex digits)
"#]]
    );
}
