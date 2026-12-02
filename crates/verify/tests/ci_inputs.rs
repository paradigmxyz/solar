//! The mutation job in `.github/workflows/ci.yml` runs on a pull request only when one of its
//! `inputs` changed. Each workspace crate solar-verify builds from must be one, or a change to it
//! alone would skip the job.

#![allow(clippy::disallowed_methods)] // The test reads the workflow file directly.

use serde::Deserialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_root: String,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    /// The directory of a path dependency.
    path: Option<String>,
}

/// The workspace directories of solar-verify and every path dependency it reaches, of any kind,
/// relative to the workspace root. `--no-deps` reads only the workspace's manifests, so a fresh
/// checkout needs no download.
fn verify_crates() -> BTreeSet<String> {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let m: Metadata = serde_json::from_slice(&out.stdout).expect("decode cargo metadata");
    let dir = |p: &Package| Path::new(&p.manifest_path).parent().unwrap().to_path_buf();
    let start = m.packages.iter().find(|p| p.name == "solar-verify").expect("solar-verify");
    let mut seen = BTreeSet::new();
    let mut todo = vec![dir(start)];
    while let Some(d) = todo.pop() {
        if !seen.insert(d.clone()) {
            continue;
        }
        // A path dependency outside the workspace's packages would be read by no list: refuse.
        let p = m.packages.iter().find(|p| dir(p) == d).unwrap_or_else(|| {
            panic!("path dependency {} is not a workspace package", d.display())
        });
        todo.extend(p.dependencies.iter().filter_map(|x| x.path.as_ref()).map(PathBuf::from));
    }
    let root = Path::new(&m.workspace_root);
    seen.iter().map(|d| d.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect()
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
    assert!(
        crates.contains("crates/verify") && crates.contains("crates/certify-schema"),
        "{crates:?}"
    );
    // Cargo reads its configuration and toolchain from these, which set compiler flags and
    // versions: the repository has `.cargo/config.toml`, so the check sees one of them.
    assert!(root.join(".cargo/config.toml").is_file(), "no .cargo/config.toml to check");
    let build = BUILD_CONFIG.iter().copied().filter(|p| root.join(p).exists());
    let need = crates.iter().map(String::as_str).chain(["Cargo.toml", "Cargo.lock"]).chain(build);
    assert_eq!(missing(&inputs, need), Vec::<&str>::new(), "inputs: {inputs:?}");
}

/// The files outside the crates that change how Cargo builds them.
const BUILD_CONFIG: [&str; 4] =
    [".cargo/config.toml", ".cargo/config", "rust-toolchain", "rust-toolchain.toml"];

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
