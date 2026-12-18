//! The closure a `solc_ast` of a closure run carries: its listing, root and units, what the
//! reader refuses of them, the document against its request, and the shape before the closure.

use super::{examples, v2_4};
use solar_certify_schema::{
    BASE_VERSION, Document, Envelope, Kind, ReadError, Sha256,
    manifest::{SourceFile, closure_sha256},
    readable_versions,
    request::CertifyRequest,
    source::{ClosureUnit, SolcAst},
};

fn closure_ast() -> SolcAst {
    let Document::SolcAst(a) = examples::closure_solc_ast() else { unreachable!() };
    a
}

fn plain_ast() -> SolcAst {
    let Document::SolcAst(a) = examples::example(Kind::SolcAst) else { unreachable!() };
    a
}

fn request() -> CertifyRequest {
    let Document::CertifyRequest(r) = examples::example(Kind::CertifyRequest) else {
        unreachable!()
    };
    r
}

/// The listing's digest recomputed after an edit, so only the rule under test is broken.
fn redigest(a: &mut SolcAst) {
    let l = &mut a.closure.as_mut().unwrap().listing;
    l.source_closure_sha256 = closure_sha256(&l.sources, &l.remappings).unwrap();
}

/// Adds the listed source `path` and its unit with source id `id`.
fn add_source(a: &mut SolcAst, path: &str, id: u64) {
    let c = a.closure.as_mut().unwrap();
    c.listing.sources.push(SourceFile { path: path.into(), sha256: Sha256([0xb0; 32]) });
    let ast = c.units[0].ast.clone();
    c.units.push(ClosureUnit { path: path.into(), source_id: id, ast });
    redigest(a);
}

/// Asserts that the closure example, edited, is refused when written and when read, saying
/// `why`.
fn refused(edit: &dyn Fn(&mut SolcAst), why: &str) {
    let mut a = closure_ast();
    edit(&mut a);
    assert!(a.validate().is_err(), "{why}");
    let e = Envelope::from_json(&super::written::unwritable(a, why)).unwrap_err();
    assert!(matches!(e, ReadError::Json(_)) && e.to_string().contains(why), "{why}: {e}");
}

/// The examples hold: a closure run's carries the listing and its one unit, whose AST is the
/// source's, and a run of one source's none.
#[test]
fn solc_ast_examples_hold() {
    let a = closure_ast();
    a.validate().unwrap();
    let c = a.closure.as_ref().unwrap();
    assert_eq!(a.source.path, format!("{}/{}", c.root, c.listing.entry));
    assert_eq!(c.units[0].ast, a.ast);
    plain_ast().validate().unwrap();
    assert_eq!(plain_ast().closure, None);
}

#[test]
fn solc_ast_refuses_a_path_listed_twice() {
    refused(
        &|a| {
            let l = &mut a.closure.as_mut().unwrap().listing;
            l.sources.push(l.sources[0].clone());
        },
        "a solc_ast whose closure does not hold: source Entry.sol is listed twice",
    );
}

#[test]
fn solc_ast_refuses_paths_that_are_not_plain() {
    refused(
        &|a| add_source(a, "/abs/A.sol", 1),
        r#"source "/abs/A.sol" is not a relative path inside closure/"#,
    );
    refused(
        &|a| add_source(a, "lib/../A.sol", 1),
        r#"source "lib/../A.sol" is not a relative path inside closure/"#,
    );
    refused(
        &|a| {
            a.closure.as_mut().unwrap().root = "../closure".into();
            a.source.path = "../closure/Entry.sol".into();
        },
        r#"the root "../closure" is not a plain relative path"#,
    );
}

#[test]
fn solc_ast_refuses_an_entry_not_listed() {
    refused(
        &|a| {
            a.closure.as_mut().unwrap().listing.entry = "Other.sol".into();
            a.source.path = "closure/Other.sol".into();
        },
        "the entry Other.sol is not listed among the sources",
    );
}

/// A digest anywhere in the closure is 64 lowercase hex digits: an uppercase one is refused.
#[test]
fn solc_ast_refuses_digests_not_lowercase_hex() {
    let a = closure_ast();
    let digest = a.closure.as_ref().unwrap().listing.source_closure_sha256.to_string();
    assert!(digest.bytes().any(|b| b.is_ascii_lowercase()));
    let text = Envelope::new(a).to_json();
    let upper = text.replace(&digest, &digest.to_ascii_uppercase());
    assert_ne!(upper, text);
    let e = Envelope::from_json(&upper).unwrap_err().to_string();
    assert!(e.contains(&digest.to_ascii_uppercase()), "{e}");
}

#[test]
fn solc_ast_refuses_a_digest_of_other_sources() {
    refused(
        &|a| a.closure.as_mut().unwrap().listing.source_closure_sha256 = Sha256([7; 32]),
        "the digest of the listed sources and remappings",
    );
    // The digest covers the remappings too.
    refused(
        &|a| {
            let r = solar_certify_schema::manifest::Remapping {
                context: String::new(),
                prefix: "x/".into(),
                path: "lib/".into(),
            };
            a.closure.as_mut().unwrap().listing.remappings.push(r);
        },
        "the digest of the listed sources and remappings",
    );
}

#[test]
fn solc_ast_refuses_units_that_are_not_the_listed_sources() {
    refused(
        &|a| a.closure.as_mut().unwrap().units.clear(),
        "the listed source Entry.sol has no unit",
    );
    refused(
        &|a| {
            let c = a.closure.as_mut().unwrap();
            let ast = c.units[0].ast.clone();
            c.units.push(ClosureUnit { path: "Other.sol".into(), source_id: 1, ast });
        },
        "unit Other.sol is not a listed source",
    );
    refused(
        &|a| {
            let c = a.closure.as_mut().unwrap();
            let unit = ClosureUnit { source_id: 1, ..c.units[0].clone() };
            c.units.push(unit);
        },
        "unit Entry.sol is given twice",
    );
}

#[test]
fn solc_ast_refuses_units_out_of_source_id_order() {
    refused(
        &|a| {
            add_source(a, "B.sol", 0);
            a.closure.as_mut().unwrap().units[0].source_id = 1;
        },
        "unit B.sol (source id 0) comes after Entry.sol (source id 1): units are sorted by source id",
    );
    refused(&|a| add_source(a, "B.sol", 0), "units Entry.sol and B.sol have the same source id 0");
}

#[test]
fn solc_ast_refuses_a_source_other_than_the_entry() {
    refused(
        &|a| a.source.path = "Entry.sol".into(),
        "the source is Entry.sol, not the closure's entry closure/Entry.sol",
    );
    refused(&|a| a.source.sha256 = Sha256([9; 32]), "the source's SHA-256 is 0909");
}

#[test]
fn solc_ast_refuses_an_ast_other_than_the_entry_unit() {
    refused(
        &|a| a.ast = serde_json::json!({ "nodeType": "SourceUnit", "nodes": [1] }).into(),
        "the ast is not the unit of the entry Entry.sol",
    );
}

/// A `solc_ast` carries a closure exactly when its request names one, with the request's digest.
#[test]
fn solc_ast_closure_is_the_requests() {
    let with = request();
    let without = CertifyRequest { source_closure_sha256: None, ..request() };
    closure_ast().check_request(&with).unwrap();
    plain_ast().check_request(&without).unwrap();
    let lines = [
        closure_ast().check_request(&without).unwrap_err(),
        plain_ast().check_request(&with).unwrap_err(),
        closure_ast()
            .check_request(&CertifyRequest {
                source_closure_sha256: Some(Sha256([3; 32])),
                ..request()
            })
            .unwrap_err(),
    ];
    let digest = with.source_closure_sha256.unwrap();
    let other = Sha256([3; 32]);
    assert_eq!(
        lines,
        [
            format!(
                "the solc_ast carries a closure ({digest}), and the request's source_closure_sha256 is null"
            ),
            format!(
                "the solc_ast carries no closure, and the request's source_closure_sha256 is {digest}"
            ),
            format!(
                "the solc_ast's closure digest is {digest}, not the request's source_closure_sha256 {other}"
            ),
        ]
    );
}

/// A `solc_ast` of a version before the closure reads as a run of one source; the current
/// shape is refused at those versions, and the old shape at the current one.
#[test]
fn solc_ast_before_closures_reads_without_one() {
    let text = Envelope::new(plain_ast()).to_json();
    let field = "\n    \"closure\": null,";
    assert_eq!(text.matches(field).count(), 1);
    let old = text.replacen(field, "", 1);
    let at = |t: &str, version: &str| {
        t.replacen(
            &format!(r#""version": "{BASE_VERSION}""#),
            &format!(r#""version": "{version}""#),
            1,
        )
    };
    let earlier: Vec<_> = readable_versions(Kind::SolcAst).filter(|v| *v < v2_4()).collect();
    assert!(!earlier.is_empty());
    for version in earlier.iter().map(ToString::to_string) {
        let read = Envelope::from_json(&at(&old, &version)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read.version.to_string(), version);
        assert_eq!(read.document, plain_ast().into(), "{version}");
        let current = Envelope::new(closure_ast()).to_json();
        let e = Envelope::from_json(&at(&current, &version)).unwrap_err().to_string();
        assert!(e.contains("unknown field `closure`"), "{version}: {e}");
    }
    let e = Envelope::from_json(&old).unwrap_err().to_string();
    assert!(e.contains("missing field `closure`"), "{e}");
}
