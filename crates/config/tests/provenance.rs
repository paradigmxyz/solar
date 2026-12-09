//! A provenance build (`SOLAR_BUILD_PROVENANCE=1`) takes its commit and tree state from git
//! alone: a variable that overrides them never makes it name another commit or claim a clean
//! tree.

#![cfg(feature = "version")]

use std::{path::Path, process::Command};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The variables that stand in for what git says of a build, as the build script lists them.
const OVERRIDES: &[&str] = &[
    "VERGEN_GIT_SHA",
    "VERGEN_GIT_DIRTY",
    "VERGEN_GIT_DESCRIBE",
    "SOLAR_COMMIT_SHA",
    "SOLAR_TREE_CLEAN",
    "SOLAR_BUILD_PROVENANCE_TRACKED",
    "SOLAR_BUILD_PROFILE",
    "SOLAR_PROVENANCE_OVERRIDES",
];

/// What a provenance build of this crate with `envs` set records: its commit, whether its tree
/// was clean, and the overrides it saw, as the build script emits them.
fn record(envs: &[(&str, &str)]) -> [String; 3] {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command
        .current_dir(ROOT)
        .args(["check", "--offline", "-p", "solar-config", "--features", "version"])
        .arg("--message-format=json")
        .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("provenance"))
        .env("SOLAR_BUILD_PROVENANCE", "1");
    for name in OVERRIDES {
        command.env_remove(name);
    }
    let output = command.envs(envs.iter().copied()).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let message = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|message| {
            message["reason"] == "build-script-executed"
                && message["package_id"].as_str().is_some_and(|id| id.contains("solar-config"))
        })
        .expect("the build script ran");
    let var = |name: &str| {
        let pairs = message["env"].as_array().unwrap();
        let pair = pairs.iter().find(|pair| pair[0] == name);
        pair.and_then(|pair| pair[1].as_str()).map(ToOwned::to_owned)
    };
    let [commit, tree_clean] =
        ["SOLAR_COMMIT_SHA", "SOLAR_TREE_CLEAN"].map(|name| var(name).expect(name));
    [commit, tree_clean, var("SOLAR_PROVENANCE_OVERRIDES").unwrap_or_default()]
}

/// Runs git in the workspace, or `None` outside git.
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").current_dir(ROOT).args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8(output.stdout).unwrap())
}

#[test]
fn overrides_never_claim_a_clean_tree() {
    // NOTE: outside git (a published crate), there is no checkout to compare with.
    let Some(head) = git(&["rev-parse", "HEAD"]) else { return };
    let head = head.trim().to_string();
    let sources = ["crates", "Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain.toml"];
    let status = [&["status", "--porcelain", "--untracked-files=all", "--"][..], &sources].concat();
    let clean = git(&status).unwrap().is_empty().to_string();
    assert_eq!(record(&[]), [head.clone(), clean.clone(), String::new()]);
    // NOTE: git reads the checkout, never a repository the environment points it at.
    assert_eq!(record(&[("GIT_DIR", "/nonexistent")]), [head.clone(), clean, String::new()]);
    let other = "0123456789abcdef0123456789abcdef01234567";
    for (name, value) in [
        ("VERGEN_GIT_SHA", other),
        ("VERGEN_GIT_DIRTY", "false"),
        ("SOLAR_COMMIT_SHA", other),
        ("SOLAR_TREE_CLEAN", "true"),
    ] {
        let expected = [head.clone(), "false".to_string(), name.to_string()];
        assert_eq!(record(&[(name, value)]), expected, "{name}");
    }
}
