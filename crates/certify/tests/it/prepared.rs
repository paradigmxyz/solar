//! `run --prepare-only` in a scratch checkout whose runs are under `Certified/`, as the pinned
//! checkout's are: what it leaves in the checkout and how it exits.

use super::{DRIVER, Scratch, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::provenance::{CleanTree, clean_tree};
use std::{
    os::unix::fs::PermissionsExt,
    process::{Command, Output},
};

impl Scratch {
    /// Runs `run --prepare-only` on `counter.sol` with the escape hatches a scratch checkout
    /// needs, its run in `Certified/counter`.
    fn prepare_command(&self) -> Command {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("SOLAR", &self.solar)
            .env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .args(["run", &self.path("counter.sol"), "--prepare-only"]);
        cmd
    }

    fn prepare_certified(&self) -> Output {
        self.prepare_command().output().unwrap()
    }
}

/// What a prepared run writes in `Certified/counter`, its copy of the source and the bytecode pin
/// among them, is the driver's own output, which the checkout's provenance does not count; a file
/// the driver does not write there still counts.
#[test]
fn a_prepared_run_leaves_the_checkout_clean() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let lean = s.tmp.path().join("lean");
    let dirty = || {
        let allow: &dyn Fn(&str) -> bool = &solar_certify::cli::is_driver_output;
        clean_tree(&lean, &CleanTree { allow: Some(allow), ..Default::default() }).unwrap()
    };
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    let run = lean.join("Certified/counter");
    assert!(run.join("counter.sol").is_file() && run.join("bytecode.hex").is_file());
    let mut lines = vec![format!("prepared: {:?}", dirty())];
    std::fs::write(run.join("extra.sol"), "contract Extra {}\n").unwrap();
    lines.push(format!("an extra file: {:?}", dirty()));
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
prepared: []
an extra file: ["untracked or ignored: Certified/counter/extra.sol"]
"#]]
    );
}

/// A prepared run ends with its `PREPARED` line and exits 0: what was asked, the inputs and the
/// request, holds.
#[test]
fn a_prepared_run_exits_zero() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let out = s.prepare_certified();
    let (stdout, stderr) =
        (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let last = stdout.lines().last().unwrap_or("");
    assert!(last.starts_with("PREPARED: "), "{stdout}\n{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
}

#[test]
fn a_requested_cross_check_binds_the_source_and_runtime() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        return;
    };
    let s = Scratch::new(solar);
    let prepare = s.prepare_certified();
    assert!(prepare.status.success(), "{}", String::from_utf8_lossy(&prepare.stderr));
    let run = s.tmp.path().join("lean/Certified/counter");
    let source = run.join("counter.sol").canonicalize().unwrap();
    let runtime = std::fs::read_to_string(run.join("bytecode.hex")).unwrap();
    let runtime = runtime.trim();
    let runtime_bytes =
        alloy_primitives::hex::decode(runtime.strip_prefix("0x").unwrap_or(runtime)).unwrap();
    let hash = solar_certify::util::sha256;
    let solc_sha256 = hash(b"solc");
    let report = serde_json::json!({
        "engine": "evm2",
        "contract": "Counter",
        "source_sha256": hash(&std::fs::read(&source).unwrap()),
        "solidcore_source": source,
        "solc_sha256": solc_sha256,
        "solar_runtime_sha256": hash(&runtime_bytes),
        "solar_runtime_overridden": true,
        "solar_deployed_runtime_matches": true,
        "compared": 1,
        "functions": [{ "compared": 1 }],
        "incomplete_functions": [],
        "deployment": { "divergences": [] },
        "divergences": [],
        "verdict": "agree"
    });
    let tool = s.tmp.path().join("diff-tool");
    std::fs::write(
        &tool,
        r#"#!/bin/sh
set -eu
test "$1" = check
shift
while [ "$#" -gt 0 ]; do
    case "$1" in
        --source) snapshot="$2"; test "$snapshot" != "$EXPECTED_SOURCE"
                  cmp -s "$snapshot" "$EXPECTED_SOURCE" ;;
        --solar-runtime) test "$2" = "$EXPECTED_RUNTIME" ;;
        --solc-sha256) test "$2" = "$EXPECTED_SOLC" ;;
        --out) out="$2" ;;
    esac
    shift 2
done
: > /dev/null
test "$out" = -
if (printf 'unexpected write\n' > "$BLOCKED_OUTPUT") 2>/dev/null ||
   (printf 'unexpected write\n' > "$snapshot") 2>/dev/null; then
    exit 1
fi
python3 - "$snapshot" <<'PY'
import json
import os
from pathlib import Path
import sys

report = json.loads(os.environ["REPORT"])
report["solidcore_source"] = sys.argv[1]
if os.environ.get("CHECK_LINUX_SOCKETS"):
    import socket

    try:
        socket.socket(socket.AF_UNIX)
    except PermissionError:
        pass
    else:
        raise AssertionError("offline runner could open a Unix socket")
if os.environ.get("FILE_ONLY"):
    Path("report.json").write_text(json.dumps(report))
else:
    print(json.dumps(report))
PY
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let blocked = run.join("outside-diff-scratch");
    let check = |report: &serde_json::Value, file_only: bool| {
        let mut command = s.prepare_command();
        command
            .arg("--diff-tool")
            .arg(&tool)
            .arg("--diff-solc")
            .arg("solc")
            .arg("--diff-solc-sha256")
            .arg(solc_sha256.to_string())
            .env("EXPECTED_SOURCE", &source)
            .env("EXPECTED_RUNTIME", runtime)
            .env("EXPECTED_SOLC", solc_sha256.to_string())
            .env("BLOCKED_OUTPUT", &blocked)
            .env("TMPDIR", s.tmp.path())
            .env("REPORT", report.to_string());
        #[cfg(target_os = "linux")]
        command.env("CHECK_LINUX_SOCKETS", "1");
        command.env_remove("FILE_ONLY");
        if file_only {
            command.env("FILE_ONLY", "1");
        }
        command.output().unwrap()
    };
    let mut changed = report.clone();
    changed["solar_runtime_sha256"] = serde_json::json!(hash(b"different bytes"));
    let refused = check(&changed, false);
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    #[cfg(target_os = "linux")]
    if let Err(unavailable) = solar_certify::sandbox::check_userns() {
        assert!(stderr.contains(&unavailable.to_string()), "{stderr}");
        assert!(!run.join("diff.json").exists());
        return;
    }
    assert!(stderr.contains("does not attest agreement for the request's inputs"), "{stderr}");
    assert!(!run.join("diff.json").exists());
    let refused = check(&report, true);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success());
    assert!(stderr.contains("invalid differential report"), "{stderr}");
    assert!(!run.join("diff.json").exists());
    let agreed = check(&report, false);
    assert!(agreed.status.success(), "{}", String::from_utf8_lossy(&agreed.stderr));
    assert!(!blocked.exists());
    let mut receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(run.join("diff.json")).unwrap()).unwrap();
    assert_eq!(receipt["source"], serde_json::json!(&source));
    assert_ne!(receipt["report"]["solidcore_source"], receipt["source"]);
    receipt["report"]["solidcore_source"] = serde_json::json!(&source);
    assert_eq!(receipt["report"], report);
    assert_eq!(receipt["tool_sha256"], serde_json::json!(hash(&std::fs::read(tool).unwrap())));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn native_proof_step_refuses_before_starting_a_command() {
    let tmp = tempfile::tempdir().unwrap();
    let output = tmp.path().join("started");
    let run = Command::new(DRIVER)
        .args(["step", "--unit", "test", "--", "/usr/bin/touch"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(!run.status.success());
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("full certification requires a Linux worker")
    );
    assert!(!output.exists());
}
