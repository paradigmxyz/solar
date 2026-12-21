//! The library pins Lean's `certify pin-library` writes (`certify_library_pins_v2`): read
//! strictly, and refused when they are of another kind, pin nothing, pin a module twice or
//! without its `.olean`, or pin a part Lean never loads or a part twice.

use snapbox::{IntoData, assert_data_eq, str};
use solar_certify_schema::{
    Sha256,
    library_pins::{KIND, LibraryPins, Pin, PinnedFile},
};

fn file(part: &str, byte: u8) -> PinnedFile {
    PinnedFile { part: part.into(), sha256: Sha256([byte; 32]) }
}

/// Pins of two modules, as `certify pin-library` writes them: imports first, each module's files
/// in Lean's order.
fn pins() -> LibraryPins {
    LibraryPins {
        kind: KIND.into(),
        modules: vec![
            Pin { module: "Verify.ShapeGeneric".into(), files: vec![file("olean", 1)] },
            Pin {
                module: "Verify.ShapeCleanHigh".into(),
                files: vec![
                    file("olean", 2),
                    file("olean.server", 3),
                    file("olean.private", 4),
                    file("ir.sig", 5),
                    file("ir", 6),
                ],
            },
        ],
    }
}

/// The text of `pins` edited by `f`, compact as Lean writes it.
fn edited(f: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value = serde_json::to_value(pins()).unwrap();
    f(&mut value);
    serde_json::to_string(&value).unwrap()
}

#[test]
fn library_pins_read_back() {
    let text = serde_json::to_string(&pins()).unwrap();
    assert_eq!(LibraryPins::read(&text).unwrap(), pins());
    assert_data_eq!(
        serde_json::to_string_pretty(&pins()).unwrap(),
        str![[r#"
{
  "kind": "certify_library_pins_v2",
  "modules": [
    {
      "files": [
        {
          "part": "olean",
          "sha256": "0101010101010101010101010101010101010101010101010101010101010101"
        }
      ],
      "module": "Verify.ShapeGeneric"
    },
    {
      "files": [
        {
          "part": "olean",
          "sha256": "0202020202020202020202020202020202020202020202020202020202020202"
        },
        {
          "part": "olean.server",
          "sha256": "0303030303030303030303030303030303030303030303030303030303030303"
        },
        {
          "part": "olean.private",
          "sha256": "0404040404040404040404040404040404040404040404040404040404040404"
        },
        {
          "part": "ir.sig",
          "sha256": "0505050505050505050505050505050505050505050505050505050505050505"
        },
        {
          "part": "ir",
          "sha256": "0606060606060606060606060606060606060606060606060606060606060606"
        }
      ],
      "module": "Verify.ShapeCleanHigh"
    }
  ]
}
"#]]
        .is_json()
    );
}

#[test]
fn library_pins_refusals() {
    use serde_json::json;
    let cases: Vec<(&str, String)> = vec![
        ("unknown field", edited(|v| v["at"] = json!("lib"))),
        ("unknown module field", edited(|v| v["modules"][0]["olean"] = json!("x"))),
        ("unknown file field", edited(|v| v["modules"][0]["files"][0]["path"] = json!("x"))),
        ("missing kind", edited(|v| drop(v.as_object_mut().unwrap().remove("kind")))),
        (
            "missing files",
            edited(|v| drop(v["modules"][1].as_object_mut().unwrap().remove("files"))),
        ),
        (
            "missing digest",
            edited(|v| drop(v["modules"][0]["files"][0].as_object_mut().unwrap().remove("sha256"))),
        ),
        ("version 1", edited(|v| v["kind"] = json!("certify_library_pins_v1"))),
        ("no module", edited(|v| v["modules"] = json!([]))),
        (
            "module twice",
            edited(|v| {
                let m = v["modules"][0].clone();
                v["modules"].as_array_mut().unwrap().push(m);
            }),
        ),
        (
            "part twice",
            edited(|v| {
                let f = v["modules"][1]["files"][4].clone();
                v["modules"][1]["files"].as_array_mut().unwrap().push(f);
            }),
        ),
        ("unknown part", edited(|v| v["modules"][1]["files"][4]["part"] = json!("c"))),
        ("no olean", edited(|v| drop(v["modules"][1]["files"].as_array_mut().unwrap().remove(0)))),
        ("no files", edited(|v| v["modules"][0]["files"] = json!([]))),
        ("not hex", edited(|v| v["modules"][0]["files"][0]["sha256"] = json!("zz".repeat(32)))),
        ("uppercase", edited(|v| v["modules"][0]["files"][0]["sha256"] = json!("AB".repeat(32)))),
        (
            "short digest",
            edited(|v| v["modules"][0]["files"][0]["sha256"] = json!("ab".repeat(31))),
        ),
        ("key twice", {
            let text = serde_json::to_string(&pins()).unwrap();
            text.replacen(r#""kind":"#, r#""kind":"certify_library_pins_v2","kind":"#, 1)
        }),
    ];
    let lines: Vec<String> = cases
        .iter()
        .map(|(what, text)| match LibraryPins::read(text) {
            Ok(_) => format!("{what}: read"),
            Err(e) => format!("{what}: {e}"),
        })
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
unknown field: library pins: unknown field `at`, expected `kind` or `modules` at line 1 column 5
unknown module field: library pins: unknown field `olean`, expected `module` or `files` at line 1 column 187
unknown file field: library pins: unknown field `path`, expected `part` or `sha256` at line 1 column 77
missing kind: library pins: missing field `kind` at line 1 column 672
missing files: library pins: missing field `files` at line 1 column 215
missing digest: library pins: missing field `sha256` at line 1 column 71
version 1: library pins: the kind is "certify_library_pins_v1", not "certify_library_pins_v2"
no module: library pins: no module is pinned
module twice: library pins: Verify.ShapeGeneric is pinned twice
part twice: library pins: Verify.ShapeCleanHigh pins its ir twice
unknown part: library pins: Verify.ShapeCleanHigh pins the part "c", which Lean never loads
no olean: library pins: Verify.ShapeCleanHigh pins no olean
no files: library pins: Verify.ShapeGeneric pins no olean
not hex: library pins: "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz" is not a SHA-256 digest at line 1 column 147
uppercase: library pins: "ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB" is not a SHA-256 digest at line 1 column 147
short digest: library pins: "ababababababababababababababababababababababababababababababab" is not a SHA-256 digest (64 hex digits) at line 1 column 145
key twice: library pins: duplicate key `kind` at line 1 column 40
"#]]
    );
}
