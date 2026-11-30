//! `solar-certify bind` exits non-zero on every failure and still writes its report.

use super::{DRIVER, git};
use snapbox::{assert_data_eq, str};
use std::{path::Path, process::Command};

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bind").join(name)
}

fn sha256(path: &Path) -> String {
    use std::fmt::Write;
    let digest = <sha2::Sha256 as sha2::Digest>::digest(std::fs::read(path).unwrap());
    digest.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// An inventory of one job over a checkout of one commit.
fn inventory(dir: &Path, source_sha256: &str, extra_job: bool) -> String {
    let checkout = dir.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    git(&checkout, &["init", "-q"]);
    git(&checkout, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let out =
        Command::new("git").arg("-C").arg(&checkout).args(["rev-parse", "HEAD"]).output().unwrap();
    let base = String::from_utf8(out.stdout).unwrap().trim().to_string();
    std::fs::copy(fixture("Counter.sol"), dir.join("Counter.sol")).unwrap();
    let job = format!(
        r#"{{"id":"counter","source":"Counter.sol","source_sha256":"{source_sha256}","input":"sol","contract":"Counter","options":[],"expect":"compiles","source_closure_sha256":null,"sources":[]}}"#
    );
    let jobs = if extra_job { format!("{job},{job}") } else { job };
    let zero = "0".repeat(64);
    format!(
        r#"{{"schema":"solar-certify","version":"2.0","kind":"binding_inventory","body":{{"bases":[{{"repository":"paradigmxyz/solar","commit":"{base}"}}],"allowed_patches":[],"compiler":{{"commit":"{base}","binary_sha256":"{zero}"}},"checker":{{"repository":"checker","commit":"{base}","executable_sha256":"{zero}","imports_sha256":"{zero}","theorems":[{{"name":"WPGatePair.refines","statement":"Refines {{before}} {{after}}"}}]}},"jobs":[{jobs}],"pairs":[]}}}}"#
    )
}

fn bind(dir: &Path, text: &str) -> (Option<i32>, String, Option<serde_json::Value>) {
    std::fs::write(dir.join("inventory.json"), text).unwrap();
    let out = Command::new(DRIVER)
        .arg("bind")
        .arg(dir.join("inventory.json"))
        .arg("--report")
        .arg(dir.join("report.json"))
        .args(["--inventory-sha256", &sha256(&dir.join("inventory.json"))])
        .args(["--solar", "/bin/true", "--no-sandbox", "--checkout"])
        .arg(dir.join("checkout"))
        .env_remove("CI")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("CERTIFY_CGROUP_PARENT")
        .output()
        .unwrap();
    let report = std::fs::read_to_string(dir.join("report.json"))
        .ok()
        .map(|t| serde_json::from_str::<serde_json::Value>(&t).unwrap());
    (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned(), report)
}

#[test]
fn refuses_an_invalid_inventory() {
    let tmp = tempfile::tempdir().unwrap();
    let text = inventory(tmp.path(), &sha256(&fixture("Counter.sol")), true);
    let (code, stderr, report) = bind(tmp.path(), &text);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("bind: job id `counter` is not unique"), "{stderr}");
    let body = &report.unwrap()["body"];
    assert_eq!((body["ok"].as_bool(), body["exit"].as_i64()), (Some(false), Some(1)));
}

#[test]
fn refuses_a_changed_source() {
    let tmp = tempfile::tempdir().unwrap();
    let text = inventory(tmp.path(), &"0".repeat(64), false);
    let (code, stderr, report) = bind(tmp.path(), &text);
    assert_eq!(code, Some(1));
    // NOTE: since 1.11 a job lists its source closure; one without it is refused before any
    // compile.
    assert!(stderr.contains("its sources omit its source Counter.sol"), "{stderr}");
    let body = &report.unwrap()["body"];
    assert_eq!(body["jobs"].as_array().map(Vec::len), Some(0));
    assert_eq!(body["exit"], 1);
}

#[test]
fn refuses_a_missing_inventory() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("checkout")).unwrap();
    let out = Command::new(DRIVER)
        .arg("bind")
        .arg(tmp.path().join("missing.json"))
        .arg("--report")
        .arg(tmp.path().join("report.json"))
        .args(["--solar", "/bin/true"])
        .env_remove("CI")
        .env_remove("GITHUB_ACTIONS")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_data_eq!(
        stderr.replace(tmp.path().to_str().unwrap(), "[ROOT]"),
        str![[r#"
error: the following required arguments were not provided:
  --inventory-sha256 <SHA256>

Usage: solar-certify bind --report <PATH> --inventory-sha256 <SHA256> --solar <PATH> <INVENTORY>

For more information, try '--help'.

"#]]
    );
}
