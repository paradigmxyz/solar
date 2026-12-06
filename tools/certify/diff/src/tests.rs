//! The harness's refusing controls. The unedited counter must agree on every leg, and each edit
//! must be caught. They run against real tools named by the environment and fail without them:
//! - `DIFF_LEAN_DIR`: a solidity-lean checkout at tools/certify/solidity-lean.rev, with
//!   SolidCore.Refinement.Statement and SolidCore.Refinement.Generic.StageFrom built;
//! - `DIFF_SOLC`: the pinned solc;
//! - `DIFF_SOLAR`: solar;
//! - `DIFF_LAKE`: lake.

use super::*;
use std::{collections::BTreeMap, time::SystemTime};

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| {
        panic!(
            "{k} is not set: the controls need DIFF_LEAN_DIR, DIFF_SOLC, DIFF_SOLAR and DIFF_LAKE"
        )
    })
}

fn here() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn counter() -> PathBuf {
    here().join("../examples/counter.sol")
}

fn work(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("solar-certify-diff-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn opts(name: &str, extra: &[String]) -> Opts {
    let mut a: Vec<String> = [
        "--source",
        &counter().to_string_lossy(),
        "--contract",
        "Counter",
        "--lean-dir",
        &env("DIFF_LEAN_DIR"),
        "--solc",
        &env("DIFF_SOLC"),
        "--solar",
        &env("DIFF_SOLAR"),
        "--lake",
        &env("DIFF_LAKE"),
        "--work",
        &work(name).to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.extend(extra.iter().cloned());
    parse(&a).0
}

/// The kinds of every divergence, read back from the report as `--out` writes it: the
/// serialized document must decode strictly into the same `Doc`.
fn kinds(r: &Doc) -> Vec<Kind> {
    let text = serde_json::to_string(r).unwrap();
    let back: Doc = serde_json::from_str(&text).expect("the report decodes strictly");
    assert_eq!(&back, r, "the report round-trips");
    back.ran()
        .map(|x| x.divergences.iter().flat_map(|d| d.kinds.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn baseline_agrees() {
    let (r, code) = check(&opts("baseline", &[]));
    assert_eq!(code, 0, "the unedited counter must agree: {r:?}");
    assert!(kinds(&r).is_empty());
    assert!(r.ran().expect("the check ran").compared > 0);
}

#[test]
fn solar_sub_for_add_is_refused() {
    let o = opts("sub", &[]);
    let solar =
        compile::solar(&o.solar, &counter().canonicalize().unwrap(), "Counter", &o.solar_options)
            .expect("solar compiles the counter");
    let runtime = hex(&solar.runtime);
    // inc's checked addition: SLOAD, PUSH1 4, CALLDATALOAD, DUP2, ADD, SWAP1, DUP2.
    let mutated = runtime.replacen("81019081", "81039081", 1);
    assert_ne!(mutated, runtime, "the ADD of inc is not where the control expects it");
    let (r, code) = check(&opts("sub", &["--solar-runtime".into(), mutated]));
    assert_eq!(code, 1, "a SUB for ADD in solar's bytes must diverge: {r:?}");
    assert!(kinds(&r).contains(&Kind::SolarVsSolidcore), "{r:?}");
}

#[test]
fn unchecked_source_is_refused() {
    let src = here().join("controls/counter_unchecked.sol");
    let (r, code) =
        check(&opts("unchecked", &["--lean-source".into(), src.to_string_lossy().into_owned()]));
    assert_eq!(code, 1, "SolidCore reading the counter unchecked must diverge: {r:?}");
    assert!(kinds(&r).contains(&Kind::SolcVsSolidcore), "{r:?}");
}

/// Retypes the first `uint256` identifier, as a front end that typed it differently would.
fn retype(u: &mut frontend::Unit) -> bool {
    u.main.visit_mut(&mut |n| {
        if n.node_type != "Identifier" {
            return false;
        }
        let uint = frontend::AstValue::Str("uint256".into());
        if n.at("typeDescriptions.typeString") != Some(&uint) {
            return false;
        }
        *n.at_mut("typeDescriptions.typeString").unwrap() =
            frontend::AstValue::Str("uint128".into());
        *n.at_mut("typeDescriptions.typeIdentifier").unwrap() =
            frontend::AstValue::Str("t_uint128".into());
        true
    })
}

#[test]
fn retyped_identifier_is_reported() {
    let lean = PathBuf::from(env("DIFF_LEAN_DIR"));
    let fields = frontend::fields(&lean).expect("the importer's fields");
    let sol = counter().canonicalize().unwrap();
    let a = frontend::ast(Path::new(&env("DIFF_SOLC")), &sol).expect("solc's AST");
    let mut b = frontend::ast(Path::new(&env("DIFF_SOLAR")), &sol).expect("solar's AST");
    assert!(frontend::compare(&fields, &a, &b).is_empty(), "the counter's ASTs must match");
    assert!(retype(&mut b), "the counter has a uint256 identifier");
    let m = frontend::compare(&fields, &a, &b);
    assert!(
        m.iter().any(|x| x.field == "typeDescriptions.typeString"),
        "a retyped identifier must be reported"
    );
}

fn newer(dir: &Path, since: SystemTime, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.path().symlink_metadata() else { continue };
        if md.modified().map(|t| t >= since).unwrap_or(false) {
            out.push(e.path());
        }
        if md.is_dir() {
            newer(&e.path(), since, out);
        }
    }
}

#[test]
fn writes_nothing_under_the_lean_checkout() {
    let lean = PathBuf::from(env("DIFF_LEAN_DIR"));
    let since = SystemTime::now() - std::time::Duration::from_secs(1);
    let o = opts("readonly", &[]);
    let (r, code) = check(&o);
    assert_eq!(code, 0, "{r:?}");
    let fields = frontend::fields(&lean).expect("the importer's fields");
    drop(fields);
    let mut changed = vec![];
    newer(&lean, since, &mut changed);
    assert!(changed.is_empty(), "the harness wrote under --lean-dir: {changed:?}");
}

fn done(word: u8) -> Outcome {
    Outcome::Done(obs::Obs {
        success: true,
        output: vec![word; 32],
        logs: vec![],
        storage: Default::default(),
    })
}

fn out_of_gas() -> Outcome {
    Outcome::Resource("OutOfGas(Basic)".into())
}

/// Without a completed solc result, solar and SolidCore agreeing is not agreement: the call is
/// left uncounted, never `Agree`.
#[test]
fn solc_resource_limit_is_not_agreement() {
    let (x, y) = (done(1), done(2));
    assert_eq!(compare_call(&out_of_gas(), &x, &x, &x, true), CallCheck::SolcResource);
    assert_eq!(compare_call(&out_of_gas(), &x, &x, &y, false), CallCheck::SolcResource);
    // A completed solc result agreeing is agreement.
    assert_eq!(compare_call(&x, &x, &x, &x, true), CallCheck::Agree);
}

/// With solc stopped, solar and SolidCore still diverge on their own.
#[test]
fn solc_resource_limit_keeps_other_divergences() {
    let (x, y) = (done(1), done(2));
    assert_eq!(
        compare_call(&out_of_gas(), &x, &y, &y, false),
        CallCheck::Diverge(vec![Kind::SolarVsSolidcore])
    );
    assert_eq!(
        compare_call(&out_of_gas(), &x, &Outcome::NoResult, &x, false),
        CallCheck::Diverge(vec![Kind::SolidcoreNoResult])
    );
    assert_eq!(
        compare_call(&out_of_gas(), &x, &x, &y, true),
        CallCheck::Diverge(vec![Kind::SolidcoreRuntimeVsSolidcore])
    );
}

/// solar's bytes stopped on a resource limit leave the call out, whatever the other legs say.
#[test]
fn solar_resource_limit_is_skipped() {
    let (x, y) = (done(1), done(2));
    assert_eq!(compare_call(&x, &out_of_gas(), &y, &y, true), CallCheck::SolarResource);
}

#[test]
fn every_leg_difference_is_named() {
    let (x, y, z) = (done(1), done(2), done(3));
    assert_eq!(
        compare_call(&x, &y, &z, &z, true),
        CallCheck::Diverge(vec![Kind::SolcVsSolidcore, Kind::SolarVsSolidcore, Kind::SolcVsSolar])
    );
    assert_eq!(
        compare_call(&x, &x, &y, &y, false),
        CallCheck::Diverge(vec![Kind::SolcVsSolidcore, Kind::SolarVsSolidcore])
    );
}

fn fe_report() -> frontend::FrontendReport {
    frontend::FrontendReport {
        source: "x.sol".into(),
        contract: "C".into(),
        error: None,
        ast_mismatches: Some(0),
        ast_classes: Some(Default::default()),
        ast_examples: Some(vec![]),
        acceptance: None,
        importer: Some(frontend::ImporterDiff {
            same: true,
            first_line: None,
            solc: None,
            solar: None,
            solc_refusal: None,
            solar_refusal: None,
            module_accepted: Some(true),
            module_error: None,
        }),
        verdict: Verdict::Agree,
    }
}

/// Only a clean report agrees; every difference between the front ends diverges.
#[test]
fn frontend_verdict_refuses_differences() {
    assert_eq!(frontend::verdict(&fe_report()), Verdict::Agree);
    let mut r = fe_report();
    r.ast_mismatches = Some(1);
    assert_eq!(frontend::verdict(&r), Verdict::Diverge, "an AST mismatch");
    let mut r = fe_report();
    r.importer.as_mut().unwrap().same = false;
    r.importer.as_mut().unwrap().first_line = Some(3);
    assert_eq!(frontend::verdict(&r), Verdict::Diverge, "different Lean text");
    let mut r = fe_report();
    r.ast_mismatches = None;
    r.acceptance = Some(frontend::Acceptance { solc: None, solar: Some("refuses".into()) });
    assert_eq!(frontend::verdict(&r), Verdict::Diverge, "only solc accepts");
    let mut r = fe_report();
    r.importer.as_mut().unwrap().same = false;
    r.importer.as_mut().unwrap().solar_refusal = Some("refuses".into());
    assert_eq!(frontend::verdict(&r), Verdict::Diverge, "only one importer run succeeds");
}

/// Coverage gaps are incomplete, not agreement.
#[test]
fn frontend_verdict_refuses_missing_coverage() {
    let mut r = fe_report();
    r.ast_mismatches = None;
    r.acceptance = Some(frontend::Acceptance { solc: Some("a".into()), solar: Some("b".into()) });
    assert_eq!(frontend::verdict(&r), Verdict::Incomplete, "both compilers refuse");
    let mut r = fe_report();
    r.importer.as_mut().unwrap().same = true;
    r.importer.as_mut().unwrap().solc_refusal = Some("a".into());
    r.importer.as_mut().unwrap().solar_refusal = Some("b".into());
    assert_eq!(frontend::verdict(&r), Verdict::Incomplete, "the importer refuses both");
    let mut r = fe_report();
    r.importer = None;
    assert_eq!(frontend::verdict(&r), Verdict::Incomplete, "no importer comparison");
    let mut r = fe_report();
    r.error = Some("no such file".into());
    assert_eq!(frontend::verdict(&r), Verdict::Error);
}

/// A run passes only when every entry agrees, and a divergence is never masked by an incomplete
/// entry.
#[test]
fn exit_status_ranks_divergence_over_incomplete() {
    use Verdict::*;
    assert_eq!(exit_status(&[Agree, Agree]), 0);
    assert_eq!(exit_status(&[Agree, Incomplete, Diverge]), 1);
    assert_eq!(exit_status(&[Agree, Incomplete]), 3);
    assert_eq!(exit_status(&[Diverge, Error]), 2);
    assert_eq!(exit_status(&[]), 3, "an empty list never passes");
}

/// Every non-comment row is checked or the list is refused: malformed rows are never dropped.
#[test]
fn list_refuses_malformed_rows() {
    let ok = "# id\tsource\tcontract\n\na\tA.sol\tA\nb\tB.sol\tB\n";
    let rows = parse_list(ok).expect("a well-formed list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1], Row { id: "b".into(), source: "B.sol".into(), contract: "B".into() });
    for (bad, why) in [
        ("a\tA.sol\tA\nb\tB.sol\n", "two fields"),
        ("a\tA.sol\tA\nb B.sol B\n", "spaces, not tabs"),
        ("a\tA.sol\tA\tx\n", "four fields"),
        ("a\t\tA\n", "an empty source"),
        ("a\tA.sol\tA \n", "a padded contract"),
        ("a\tA.sol\tA\na\tB.sol\tB\n", "a repeated id"),
    ] {
        let e = parse_list(bad).expect_err(why);
        assert!(e.starts_with("line "), "{why}: {e}");
    }
    assert_eq!(parse_list("# only comments\n\n").unwrap(), vec![]);
}

/// A record of only tabs or whitespace is malformed, not blank.
#[test]
fn list_refuses_whitespace_records() {
    for (bad, why) in [
        ("a\tA.sol\tA\n\t\t\n", "two tabs"),
        ("a\tA.sol\tA\n \t \t \n", "padded empty fields"),
        ("a\tA.sol\tA\n   \n", "spaces only"),
        ("\t\n", "one tab"),
    ] {
        let e = parse_list(bad).expect_err(why);
        assert!(e.starts_with("line "), "{why}: {e}");
    }
    assert_eq!(parse_list("a\tA.sol\tA\n\n# c\n").unwrap().len(), 1, "an empty line is skipped");
}

/// Every entry keeps its own report: ids that would share a report file, or take a run file, are
/// refused before anything runs.
#[test]
fn list_refuses_colliding_report_files() {
    for (bad, why) in [
        ("a/b\tA.sol\tA\na__b\tB.sol\tB\n", "a/b and a__b"),
        ("x\tA.sol\tA\nx\tB.sol\tB\n", "a repeated id"),
        ("all\tA.sol\tA\n", "the frontend run's all.json"),
        ("a b\tA.sol\tA\n", "a space in the id"),
        ("a/../b\tA.sol\tA\n", "a .. segment"),
        ("a//b\tA.sol\tA\n", "an empty segment"),
    ] {
        let e = parse_list(bad).expect_err(why);
        assert!(e.starts_with("line "), "{why}: {e}");
    }
    let ok = parse_list("lean/Certified/counter\tA.sol\tA\nforge/abi-coder-modes\tB.sol\tB\n")
        .expect("ids in the corpus's form");
    assert_eq!(report_file(&ok[0].id), "lean__Certified__counter.json");
}

const BODY: &str = "namespace DiffHarness
namespace Src

def importedSourceName : String := \"/x/C.sol\"

def importedContractDecl0 : ContractDecl :=
{ kind := ContractKind.contract
  name := \"C\"
  items := [(ContractItem.stateVar { name := \"x\", ty := (Ty.uint 256) })] }

def importedContract : ContractDecl :=
  importedContractDecl0

def importedContracts : List ContractDecl :=
  [importedContractDecl0]

def importedSourceUnit : SourceUnit :=
  { items := [SourceItem.contract importedContractDecl0] }

def importedContractAccepted : Bool :=
  TypeCheck.Result.isOk (TypeCheck.TypecheckedInput.checkedSourceUnit importedSourceUnit)

end Src
end DiffHarness
";

/// The importer's output must be the whole module it renders: a truncated, partial or empty
/// module is refused, even when two runs print the same text.
#[test]
fn importer_refuses_empty_output() {
    assert!(lean::importer_body(BODY, "C").is_ok());
    let truncated = &BODY[..BODY.find("items := [(ContractItem").unwrap() + 30];
    let cases: Vec<(String, &str)> = vec![
        (String::new(), "empty output"),
        ("\n\n".into(), "blank lines"),
        (BODY.replace("end Src\nend DiffHarness\n", ""), "no closing namespaces"),
        (truncated.to_string(), "cut inside a declaration"),
        (BODY.replace("ty := (Ty.uint 256) })] }", "ty := (Ty.uint 256) })]"), "an unclosed brace"),
        (BODY.replace("def importedContractAccepted : Bool :=\n  TypeCheck.Result.isOk (TypeCheck.TypecheckedInput.checkedSourceUnit importedSourceUnit)\n", ""), "a definition missing"),
        (BODY.replace("  importedContractDecl0\n\ndef importedContracts", "\n\ndef importedContracts"), "an empty value"),
        (BODY.replace("  [importedContractDecl0]", "  []"), "a declaration left out of the list"),
        (BODY.replace("def importedContract : ContractDecl :=\n  importedContractDecl0", "def importedContract : ContractDecl :=\n  importedContractDecl3"), "a contract that is not declared"),
        (BODY.replace("{ kind := ContractKind.contract", "sorry"), "a declaration that is not a contract"),
        (format!("{BODY}junk\n"), "text after the module"),
    ];
    for (bad, why) in &cases {
        assert!(lean::importer_body(bad, "C").is_err(), "{why}");
    }
    // Brackets inside string and character literals do not count.
    assert!(lean::balanced("f \"(]\" '(' '\\n' [x]").is_ok());
    assert!(lean::balanced("(]").is_err());
}

fn one_call() -> Vec<Call> {
    vec![Call { data: vec![], value: U256::ZERO, storage: vec![] }]
}

const RUN_OUT: &str =
    "DEPLOY returned st=\nR 0 ok 1 out=00 logs= st= ## ok 1 out=00 logs= st=\nEND\n";

/// A Lean run that printed everything but exited with an error is refused.
#[test]
fn lean_run_needs_a_successful_exit() {
    assert!(lean::parse_output(RUN_OUT, true, "", &one_call(), &[]).is_ok());
    let e = lean::parse_output(RUN_OUT, false, "error: x", &one_call(), &[]).expect_err("exit 1");
    assert!(e.contains("exited with an error"), "{e}");
}

/// Every result is printed once, for a call that exists.
#[test]
fn lean_run_refuses_stray_results() {
    let twice = RUN_OUT.replace("END", "R 0 ok 1 out=00 logs= st= ## ok 1 out=00 logs= st=\nEND");
    assert!(lean::parse_output(&twice, true, "", &one_call(), &[]).is_err(), "a result twice");
    let stray = RUN_OUT.replace("END", "R 7 ok 1 out=00 logs= st= ## ok 1 out=00 logs= st=\nEND");
    assert!(
        lean::parse_output(&stray, true, "", &one_call(), &[]).is_err(),
        "a result out of range"
    );
    let none = "DEPLOY returned st=\nEND\n";
    assert!(lean::parse_output(none, true, "", &one_call(), &[]).is_err(), "a missing result");
}

/// Report files that differ only by case are one file on a case-insensitive volume.
#[test]
fn list_refuses_case_colliding_report_files() {
    for (bad, why) in [
        ("Foo\tA.sol\tA\nfoo\tB.sol\tB\n", "Foo and foo"),
        ("a/B\tA.sol\tA\nA/b\tB.sol\tB\n", "a/B and A/b"),
        ("ALL\tA.sol\tA\n", "the run's all.json"),
    ] {
        let e = parse_list(bad).expect_err(why);
        assert!(e.contains("taken"), "{why}: {e}");
    }
}

/// A stopped check writes `functions` even when it has none, as the schema reads it.
#[test]
fn stopped_report_writes_functions() {
    let doc = Doc::Stopped(Stopped {
        contract: "C".into(),
        source: "C.sol".into(),
        verdict: Verdict::Error,
        error: "e".into(),
        functions: None,
    });
    let text = serde_json::to_string(&doc).unwrap();
    assert!(text.contains("\"functions\":null"), "{text}");
    let back: Doc = serde_json::from_str(&text).unwrap();
    assert_eq!(back, doc);
}

/// One deployment row per requested list of constructor words, and nothing after END.
#[test]
fn lean_run_refuses_stray_deployments() {
    let w = || vec!["1,0".to_string()];
    let with = |rows: &str| {
        RUN_OUT.replacen("DEPLOY returned st=\n", &format!("DEPLOY returned st=\n{rows}"), 1)
    };
    let ok = with("DEPLOYW 1,0 returned st=0:1\n");
    assert!(lean::parse_output(&ok, true, "", &one_call(), &w()).is_ok());
    assert!(lean::parse_output(RUN_OUT, true, "", &one_call(), &w()).is_err(), "a missing row");
    let twice = with("DEPLOYW 1,0 returned st=0:1\nDEPLOYW 1,0 returned st=0:2\n");
    assert!(lean::parse_output(&twice, true, "", &one_call(), &w()).is_err(), "a row twice");
    let stray = with("DEPLOYW 1,0 returned st=0:1\nDEPLOYW 2,0 returned st=\n");
    assert!(
        lean::parse_output(&stray, true, "", &one_call(), &w()).is_err(),
        "a row not asked for"
    );
    let deploy2 = with("DEPLOYW 1,0 returned st=0:1\nDEPLOY returned st=0:9\n");
    assert!(lean::parse_output(&deploy2, true, "", &one_call(), &w()).is_err(), "DEPLOY twice");
    for after in [
        "R 0 ok 1 out=00 logs= st= ## ok 1 out=00 logs= st=",
        "DEPLOYW 1,0 returned st=",
        "END",
        "x",
        "",
    ] {
        let late = format!("{ok}{after}\n");
        assert!(
            lean::parse_output(&late, true, "", &one_call(), &w()).is_err(),
            "after END: {after:?}"
        );
    }
}

/// Malformed result fields are refused rather than turned into observations.
#[test]
fn lean_run_refuses_malformed_results() {
    let run = |main: &str| {
        let out = format!("DEPLOY returned st=\nR 0 {main} ## ok 1 out=00 logs= st=\nEND\n");
        lean::parse_output(&out, true, "", &one_call(), &[])
    };
    assert!(run("ok 1 out=00 logs= st=1:2,3:4").is_ok());
    assert!(run("ok 0 out=00 logs= st=keep").is_ok());
    assert!(run("ok 1 out=00 logs=1,2/ab;/ st=").is_ok());
    for (bad, why) in [
        ("ok 2 out=00 logs= st=", "a success marker other than 0 or 1"),
        ("ok x out=00 logs= st=", "a non-numeric success marker"),
        ("ok 1 out=00 logs= st=1:2,1:3", "a slot twice"),
        ("ok 1 out=00 logs= st=1:0", "a zero value"),
        ("ok 1 out=00 logs= st=:2", "an empty slot"),
        ("ok 1 out=00 logs= st=1:2,", "a trailing comma"),
        ("ok 1 out=00 logs= st=1:G", "a non-hex value"),
        ("ok 1 out=00 logs= st=keep", "kept storage on a returned call"),
        ("ok 0 out=00 logs= st=1:2", "written storage on a failed call"),
        ("ok 0 out=00 logs=1/ab st=keep", "logs on a failed call"),
        ("ok 1 out=00 logs=1,,2/ab st=", "an empty topic"),
        ("ok 1 out=0 logs= st=", "odd-length output"),
    ] {
        assert!(run(bad).is_err(), "{why}");
    }
}

/// The source unit's contracts are its top-level items, not contract-shaped text elsewhere.
#[test]
fn importer_reads_top_level_items() {
    let unit = |items: &str| {
        BODY.replace(
            "{ items := [SourceItem.contract importedContractDecl0] }",
            &format!("{{ items := [{items}] }}"),
        )
    };
    let ok = [
        "SourceItem.pragma \"solidity\" \"^0.8.28\", SourceItem.contract importedContractDecl0",
        "SourceItem.freeConstant\n  { name := \"k\" }, SourceItem.contract importedContractDecl0",
    ];
    for items in ok {
        assert!(lean::importer_body(&unit(items), "C").is_ok(), "{items}");
    }
    for (items, why) in [
        (
            "SourceItem.pragma \"SourceItem.contract importedContractDecl0\" \"x\"",
            "the contract only inside a string",
        ),
        (
            "SourceItem.freeFunction\n  { body := [SourceItem.contract importedContractDecl0] }",
            "the contract only nested in another item",
        ),
        (
            "SourceItem.contract importedContractDecl0 importedContractDecl0",
            "a contract item with extra words",
        ),
        ("SourceItem.contract (importedContractDecl0)", "a contract item that is not a name"),
        (
            "SourceItem.importPath \"a.sol\" none, SourceItem.contract importedContractDecl0",
            "an item the importer never renders",
        ),
        ("foo, SourceItem.contract importedContractDecl0", "an item that is not a SourceItem"),
        ("SourceItem.contract importedContractDecl0,", "an empty item"),
    ] {
        assert!(lean::importer_body(&unit(items), "C").is_err(), "{why}");
    }
}

/// Lean's hex is canonical, and malformed hex of any kind is refused, never a panic.
#[test]
fn lean_run_refuses_noncanonical_hex() {
    let run = |main: &str| {
        let out = format!("DEPLOY returned st=\nR 0 {main} ## ok 1 out=00 logs= st=\nEND\n");
        lean::parse_output(&out, true, "", &one_call(), &[])
    };
    assert!(run("ok 1 out=00ff logs=0,a/ab st=0:1").is_ok());
    for (bad, why) in [
        ("ok 1 out=00FF logs= st=", "uppercase bytes"),
        ("ok 1 out=0x00 logs= st=", "a 0x prefix"),
        ("ok 1 out=+f logs= st=", "a sign"),
        ("ok 1 out=\u{e9}\u{e9} logs= st=", "non-ASCII bytes"),
        ("ok 1 out= 0 logs= st=", "a space"),
        ("ok 1 out=00 logs=01/ab st=", "a topic with a leading zero"),
        ("ok 1 out=00 logs=A/ab st=", "an uppercase topic"),
        ("ok 1 out=00 logs=1/\u{e9}a st=", "non-ASCII log data"),
        ("ok 1 out=00 logs= st=01:1", "a slot with a leading zero"),
        ("ok 1 out=00 logs= st=1:0x1", "a 0x value"),
        ("ok 1 out=00 logs= st=1:+1", "a signed value"),
        (&format!("ok 1 out=00 logs= st=1{}:1", "0".repeat(64)), "a slot over 64 digits"),
    ] {
        assert!(run(bad).is_err(), "{why}");
    }
    for bad in ["\u{e9}\u{e9}", "+f", " 0", "0g"] {
        assert!(obs::unhex(bad).is_err(), "{bad:?}");
    }
}

/// The module's source unit holds exactly its declared contracts, and the selected declaration is
/// the contract under test.
#[test]
fn importer_refuses_inconsistent_module() {
    let cases = [
        (BODY.replace("SourceItem.contract importedContractDecl0", "SourceItem.pragma \"x\" \"y\""), "C", "a source unit without the contract"),
        (BODY.replace("SourceItem.contract importedContractDecl0]", "SourceItem.contract importedContractDecl0, SourceItem.contract importedContractDecl0]"), "C", "the contract twice"),
        (BODY.replace("SourceItem.contract importedContractDecl0]", "SourceItem.contract importedContractDecl0, SourceItem.contract importedContractDecl1]"), "C", "an undeclared contract"),
        (BODY.to_string(), "D", "another contract selected"),
        (BODY.replace("{ items := [SourceItem.contract importedContractDecl0] }", "{ items := [SourceItem.contract importedContractDecl0] } ++ []"), "C", "a source unit that is not a literal"),
    ];
    for (bad, contract, why) in &cases {
        assert!(lean::importer_body(bad, contract).is_err(), "{why}");
    }
}

fn two_calls() -> Vec<Call> {
    vec![one_call().remove(0), one_call().remove(0)]
}

/// Lean prints its records in one order, and nothing else: an unrecognized or blank line, a
/// record out of order, or a noncanonical index is refused.
#[test]
fn lean_run_refuses_unrecognized_lines() {
    let r = |i: &str| format!("R {i} ok 1 out=00 logs= st= ## ok 1 out=00 logs= st=\n");
    let w = || vec!["1".to_string()];
    let ok = format!("DEPLOY returned st=\nDEPLOYW 1 returned st=\n{}{}END\n", r("0"), r("1"));
    assert!(lean::parse_output(&ok, true, "", &two_calls(), &w()).is_ok());
    let bad = [
        (ok.replace("END", "hello\nEND"), "an unrecognized line before END"),
        (ok.replace("END", "\nEND"), "a blank line"),
        (
            ok.replacen("DEPLOY returned st=\n", "warning: x\nDEPLOY returned st=\n", 1),
            "a line before DEPLOY",
        ),
        (
            format!("DEPLOY returned st=\nDEPLOYW 1 returned st=\n{}{}END\n", r("1"), r("0")),
            "results out of order",
        ),
        (
            format!("DEPLOY returned st=\n{}DEPLOYW 1 returned st=\n{}END\n", r("0"), r("1")),
            "a deployment row after a result",
        ),
        (
            format!("DEPLOYW 1 returned st=\nDEPLOY returned st=\n{}{}END\n", r("0"), r("1")),
            "a deployment row before DEPLOY",
        ),
        (
            format!("DEPLOY returned st=\nDEPLOYW 1 returned st=\n{}{}END\n", r("+0"), r("1")),
            "a signed index",
        ),
        (
            format!("DEPLOY returned st=\nDEPLOYW 1 returned st=\n{}{}END\n", r("00"), r("1")),
            "a padded index",
        ),
        (
            format!(
                "DEPLOY returned st=\nDEPLOYW 1 returned st=\n{}{}{}END\n",
                r("0"),
                r("1"),
                r("2")
            ),
            "a result for no call",
        ),
    ];
    for (out, why) in &bad {
        assert!(lean::parse_output(out, true, "", &two_calls(), &w()).is_err(), "{why}");
    }
}

/// The module run's output is exactly one MODULE line after a successful exit.
#[test]
fn module_check_reads_one_line() {
    assert_eq!(lean::module_output("MODULE true\n", true, ""), Ok(true));
    assert_eq!(lean::module_output("MODULE false\n", true, ""), Ok(false));
    for (out, ok, why) in [
        ("MODULE true\n", false, "a failed exit"),
        ("", true, "no output"),
        ("x.lean:3:0: error: unknown constant\nMODULE true\n", true, "an error before the line"),
        ("MODULE true\nMODULE true\n", true, "the line twice"),
        ("MODULE yes\n", true, "another value"),
    ] {
        assert!(lean::module_output(out, ok, "").is_err(), "{why}");
    }
}

/// The same module from both front ends agrees only once Lean elaborated it.
#[test]
fn frontend_needs_an_elaborated_module() {
    let mut r = fe_report();
    let i = r.importer.as_mut().unwrap();
    i.module_accepted = None;
    i.module_error = Some("Lean does not elaborate the importer's module".into());
    assert_eq!(frontend::verdict(&r), Verdict::Incomplete);
    let mut r = fe_report();
    r.importer.as_mut().unwrap().module_accepted = None;
    assert_eq!(frontend::verdict(&r), Verdict::Incomplete, "never elaborated");
    let mut r = fe_report();
    r.importer.as_mut().unwrap().module_accepted = Some(false);
    assert_eq!(
        frontend::verdict(&r),
        Verdict::Agree,
        "the checker refusing it is not a front-end difference"
    );
}

/// The source-name line the comparison leaves out must be nothing but a string literal.
#[test]
fn importer_source_name_is_one_literal() {
    let name = |v: &str| BODY.replace("\"/x/C.sol\"", v);
    assert!(lean::importer_body(&name("\"/a \\\" b.sol\""), "C").is_ok());
    for (v, why) in [
        ("\"a\" ++ \"b\"", "an expression"),
        ("x", "a name"),
        ("\"a\"\n  (sorry : String)", "a literal and a continuation line"),
        ("\"a", "an unterminated literal"),
        ("\"a\" \"b\"", "two literals"),
    ] {
        assert!(lean::importer_body(&name(v), "C").is_err(), "{why}");
    }
}

/// The module check computes SolidCore's verdict itself, not from the module's own Boolean.
#[test]
fn module_check_computes_the_verdict() {
    let f = lean::module_file(BODY);
    let eval = f.lines().find(|l| l.starts_with("#eval")).expect("one #eval");
    assert!(
        eval.contains("TypecheckedInput.checkedSourceUnit DiffHarness.Src.importedSourceUnit"),
        "{eval}"
    );
    assert!(!eval.contains("importedContractAccepted"), "{eval}");
    assert_eq!(f.lines().filter(|l| l.starts_with("#eval")).count(), 1);
}

/// Both front ends' modules are elaborated, and their verdicts must agree.
#[test]
fn module_agreement_needs_both() {
    use frontend::module_agreement as m;
    assert_eq!(m(Ok(true), Ok(true)), Ok(true));
    assert_eq!(m(Ok(false), Ok(false)), Ok(false));
    assert!(m(Ok(true), Ok(false)).is_err());
    assert!(m(Ok(true), Err("x".into())).is_err(), "solar's module fails to elaborate");
    assert!(m(Err("x".into()), Ok(true)).is_err(), "solc's module fails to elaborate");
}

/// Two invocations sharing a work root get distinct scratch directories.
#[test]
fn each_invocation_gets_its_own_scratch() {
    let root = work("fresh");
    let a = fresh_dir(&root).unwrap();
    let b = fresh_dir(&root).unwrap();
    assert_ne!(a, b);
    assert!(a.starts_with(&root) && b.starts_with(&root) && a != root);
    assert!(a.is_dir() && b.is_dir());
    let _ = std::fs::remove_dir_all(&root);
}

/// Relative paths are resolved against the harness's own directory, before any tool runs in
/// another one.
#[test]
fn relative_paths_become_absolute() {
    let cwd = std::env::current_dir().unwrap();
    let a: Vec<String> = [
        "--source",
        "a/C.sol",
        "--contract",
        "C",
        "--lean-dir",
        "lean",
        "--solc",
        "./solc",
        "--solar",
        "bin/solar",
        "--lake",
        "lake",
        "--work",
        "w",
        "--out",
        "r.json",
        "--lean-source",
        "b/C.sol",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (o, _) = parse(&a);
    assert_eq!(o.work, cwd.join("w"));
    assert_eq!(o.lean_dir, cwd.join("lean"));
    assert_eq!(o.solc, cwd.join("solc"));
    assert_eq!(o.solar, cwd.join("bin/solar"));
    assert_eq!(o.source, cwd.join("a/C.sol"));
    assert_eq!(o.lean_source, Some(cwd.join("b/C.sol")));
    assert_eq!(o.out, Some(cwd.join("r.json")));
    assert!(
        o.lake == PathBuf::from("lake") || o.lake.is_absolute(),
        "a bare name is resolved on PATH or kept"
    );
    // A scratch directory made from a relative root is absolute too.
    let rel = PathBuf::from(format!("target/scratch-rel-{}", std::process::id()));
    let d = fresh_dir(&absolute(&rel)).unwrap();
    assert!(d.is_absolute(), "{d:?}");
    let _ = std::fs::remove_dir_all(cwd.join(&rel));
}

/// A bare --solc is resolved once on PATH, so the file the pin hashes is the file that runs; a
/// file of that name in the current directory is not used, and a path that is not absolute is
/// refused before it is hashed.
#[test]
fn bare_solc_is_resolved_once() {
    let dir = work("bare-solc");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let real = dir.join("bin/mysolc");
    std::fs::write(&real, "#!/bin/sh\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths([dir.join("empty"), dir.join("bin")]).unwrap();
    let resolved = resolve_program(Path::new("mysolc"), &path);
    assert_eq!(resolved, real, "resolved to the PATH file");
    assert!(resolved.is_absolute());
    let e = compile::check_pin(Path::new("mysolc"), "00").expect_err("a bare path is refused");
    assert!(e.contains("not an absolute path"), "{e}");
    let e =
        compile::check_pin(Path::new("bin/mysolc"), "00").expect_err("a relative path is refused");
    assert!(e.contains("not an absolute path"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tool that does not resolve to an executable file is refused, never run by name.
#[test]
fn unresolved_tools_are_refused() {
    let dir = work("tools");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("tool");
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plain = dir.join("plain");
    std::fs::write(&plain, "x").unwrap();
    let e = exe.to_string_lossy().into_owned();
    let mk = |solc: &str, solar: &str, lake: &str| {
        let a: Vec<String> = [
            "--source",
            "x.sol",
            "--contract",
            "C",
            "--lean-dir",
            "l",
            "--solc",
            solc,
            "--solar",
            solar,
            "--lake",
            lake,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        parse(&a).0
    };
    assert!(check_tools(&mk(&e, &e, &e)).is_ok());
    let bare = "no-such-tool-on-path-7f3e";
    assert!(check_tools(&mk(bare, &e, &e)).is_err(), "a bare --solc PATH lacks");
    assert!(check_tools(&mk(&e, bare, &e)).is_err(), "a bare --solar PATH lacks");
    assert!(check_tools(&mk(&e, &e, bare)).is_err(), "a bare --lake PATH lacks");
    assert!(
        check_tools(&mk(&plain.to_string_lossy(), &e, &e)).is_err(),
        "a file that is not executable"
    );
    assert!(
        check_tools(&mk(&dir.join("missing").to_string_lossy(), &e, &e)).is_err(),
        "a missing file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// frontend checks the compiler pin as check does: a solc that is not the pinned one is refused.
#[test]
fn frontend_checks_the_solc_pin() {
    let dir = work("fe-pin");
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("solc");
    std::fs::write(&fake, "#!/bin/sh\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("list.tsv"), "a\tx.sol\tC\n").unwrap();
    let a: Vec<String> = vec![
        "--solc".into(),
        fake.to_string_lossy().into(),
        "--solar".into(),
        fake.to_string_lossy().into(),
        "--lake".into(),
        fake.to_string_lossy().into(),
        "--lean-dir".into(),
        "/nonexistent".into(),
        "--solc-sha256".into(),
        "0".repeat(64),
        "--work".into(),
        dir.join("w").to_string_lossy().into(),
        "--list".into(),
        dir.join("list.tsv").to_string_lossy().into(),
        "--out-dir".into(),
        dir.join("out").to_string_lossy().into(),
    ];
    let (o, extra) = parse(&a);
    assert_eq!(run_frontend(&o, &extra), 2, "a solc that is not the pinned one");
    assert!(!dir.join("out").join("a.json").exists(), "nothing was compared");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The harness refuses, before making any call, the checks the report's reader refuses to
/// regenerate, and admits those it reads: it admits its check through the reader's bound
/// ([`generator::admit`]) with the inputs the reader takes from the report.
#[test]
fn the_harness_admits_what_the_reader_regenerates() {
    // `ctor_agree`'s deployments with its constructor padded to 32 words, whose trials may have
    // taken any of 393 numbers of draws.
    let st = |pairs: &[(u64, u64)]| -> BTreeMap<U256, U256> {
        pairs.iter().map(|(k, v)| (U256::from(*k), U256::from(*v))).collect()
    };
    let (a, b, c) = (st(&[]), st(&[(0, 1), (1, 1)]), st(&[(0, 2), (1, 2)]));
    let ctor = vec![abi::Param::Word(generator::Scalar::Uint(256)); 32];
    let trials = generator::trials(&ctor, &mut generator::Rng(1));
    // With 18 functions without parameters, 339 calls: the reader reads it
    // (the_reader_reads_what_the_harness_admits).
    admit(1, &trials, &[&a, &b, &c], 21, 339).unwrap();
    // With 80, 1269 calls: the reader refuses it.
    let e = admit(1, &trials, &[&a, &b, &c], 83, 1269).unwrap_err();
    assert_eq!(
        e,
        "regenerating the check takes 1243452 steps, more than the 1048576 the reader takes: two \
         schedules for each of the 393 numbers of draws the constructor's trials may take, each \
         of 1269 calls, 4 starting storages of 16 slots and 83 functions on each of 3 deployments"
    );
    // A deployment leaving 500000 slots.
    let slots: BTreeMap<U256, U256> =
        (1..=500_000u64).map(|k| (U256::from(k), U256::from(1))).collect();
    let e = admit(1, &[vec![]], &[&slots], 2, 70).unwrap_err();
    assert!(e.contains("4 starting storages of 500004 slots"), "{e}");
    // The counter's check, as the harness makes it.
    admit(1, &[vec![]], &[&a], 2, 70).unwrap();
}
