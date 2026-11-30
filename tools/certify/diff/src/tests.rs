//! The harness's refusing controls. The unedited counter must agree on every leg, and each edit
//! must be caught. They run against real tools named by the environment and fail without them:
//! - `DIFF_LEAN_DIR`: a solidity-lean checkout at tools/certify/solidity-lean.rev, with
//!   SolidCore.Refinement.Statement and SolidCore.Refinement.Generic.StageFrom built;
//! - `DIFF_SOLC`: the pinned solc;
//! - `DIFF_SOLAR`: solar;
//! - `DIFF_LAKE`: lake.

use super::*;
use std::time::SystemTime;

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
