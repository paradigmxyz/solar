//! The mutation job in `.github/workflows/ci.yml` runs on a pull request only when one of its
//! `inputs` changed. Each workspace crate solar-verify builds from must be one, or a change to it
//! alone would skip the job.

use serde::Deserialize;
use std::{collections::BTreeSet, path::Path, process::Command};

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    resolve: Resolve,
    workspace_root: String,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: String,
    source: Option<String>,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Dep>,
}

#[derive(Deserialize)]
struct Dep {
    pkg: String,
}

/// The workspace directories of solar-verify and every path dependency it reaches, relative to
/// the workspace root.
fn verify_crates() -> BTreeSet<String> {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let m: Metadata = serde_json::from_slice(&out.stdout).expect("decode cargo metadata");
    let local = |id: &str| m.packages.iter().find(|p| p.id == id && p.source.is_none());
    let start = m.packages.iter().find(|p| p.name == "solar-verify").expect("solar-verify");
    let mut seen = BTreeSet::new();
    let mut todo = vec![start.id.clone()];
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let node = m.resolve.nodes.iter().find(|n| n.id == id).expect("resolved package");
        todo.extend(node.deps.iter().filter(|d| local(&d.pkg).is_some()).map(|d| d.pkg.clone()));
    }
    let root = Path::new(&m.workspace_root);
    seen.iter()
        .map(|id| {
            let p = local(id).expect("local package");
            let dir = Path::new(&p.manifest_path).parent().unwrap();
            dir.strip_prefix(root).unwrap().to_string_lossy().into_owned()
        })
        .collect()
}

/// The entries of the job's `inputs=( ... )` list; none when it has no such list.
fn job_inputs(ci: &str) -> Vec<String> {
    let Some(job) = ci.split("\n  verify-mutation:\n").nth(1) else { return vec![] };
    let Some((_, rest)) = job.split_once("inputs=(") else { return vec![] };
    let Some((list, _)) = rest.split_once(')') else { return vec![] };
    list.split_whitespace().map(str::to_string).collect()
}

/// What `inputs` misses of `need`: an entry covers itself and every path under it.
fn missing<'a>(inputs: &[String], need: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let covers = |i: &str, p: &str| p == i || p.starts_with(&format!("{i}/"));
    need.into_iter().filter(|p| !inputs.iter().any(|i| covers(i, p))).collect()
}

#[test]
fn mutation_job_selects_every_verify_input() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ci = std::fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("read ci.yml");
    let inputs = job_inputs(&ci);
    let crates = verify_crates();
    // A check of nothing passes vacuously: there must be a list and crates to check against it.
    assert!(!inputs.is_empty(), "the verify-mutation job has no inputs list");
    assert!(crates.contains("crates/verify") && crates.len() > 1, "{crates:?}");
    let need = crates.iter().map(String::as_str).chain(["Cargo.toml", "Cargo.lock"]);
    assert_eq!(missing(&inputs, need), Vec::<&str>::new(), "inputs: {inputs:?}");
}

/// Control: a list without one of the crates, or with no list at all, is refused.
#[test]
fn incomplete_inputs_are_refused() {
    let full = ["crates/verify", "crates/certify-schema", "Cargo.lock"];
    let inputs: Vec<String> = vec!["crates/verify".into(), "Cargo.lock".into()];
    assert_eq!(missing(&inputs, full), ["crates/certify-schema"]);
    // a parent directory covers what is under it, but a sibling with a shared prefix does not
    let wide: Vec<String> = vec!["crates".into()];
    assert_eq!(missing(&wide, ["crates/verify"]), Vec::<&str>::new());
    let near: Vec<String> = vec!["crates/certify".into()];
    assert_eq!(missing(&near, ["crates/certify-schema"]), ["crates/certify-schema"]);
    assert!(job_inputs("jobs:\n  verify-mutation:\n    steps: []\n").is_empty());
}
