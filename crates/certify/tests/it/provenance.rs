//! The provenance check every route of a run passes before anything reads its export
//! ([`solar_certify::run::check_provenance`], inside [`solar_certify::run::compile_and_export`]),
//! on a plain source and on a loop-shaped one (a counted for loop, the loop erasure's shape,
//! whose route the driver then ends BLOCKED). Each compile runs through a solar that edits the
//! stage manifest, or a stage document, it just wrote, and each edit must be refused; the export
//! as solar wrote it passes.

use super::{DRIVER, Scratch, solar};
use snapbox::{assert_data_eq, str};
use solar_certify::run::{self, Layout, RunCompiler, Solar};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const PLAIN: &str = "contract Counter {\n    uint256 x;\n    function inc(uint256 d) external { x += d; }\n    function get() external view returns (uint256) { return x; }\n}\n";
const LOOP: &str = "contract Sum {\n    function sum(uint256 n) external pure returns (uint256 s) {\n        for (uint256 i = 0; i < n; i++) {\n            s += i;\n        }\n    }\n}\n";

/// A solar that runs `real` and then, on an export, runs `edit` with `$m` the stage manifest and
/// `$d` its directory.
fn tampering(dir: &Path, real: &Path, edit: &str) -> PathBuf {
    let path = dir.join("tampering-solar");
    let script = format!(
        "#!/bin/sh\n\"{}\" \"$@\" || exit $?\nd=\nfor a in \"$@\"; do case \"$a\" in -Zemit-lean-stages=*) d=\"${{a#-Zemit-lean-stages=}}\";; esac; done\n[ -n \"$d\" ] || exit 0\nfor m in \"$d\"/*/stages.json; do d=$(dirname \"$m\"); {edit}; done\n",
        real.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The solar `real` is, as the driver finds it: the commit its `--version` names and its SHA-256.
fn compiler(real: &Path, allow_unclean: bool) -> RunCompiler {
    let version = Command::new(real).arg("--version").output().unwrap();
    let version = String::from_utf8_lossy(&version.stdout);
    let commit = solar_certify::provenance::commit_from_version(&version).unwrap();
    let binary_sha256 = solar_certify::util::sha256_file(real).unwrap();
    RunCompiler { commit, binary_sha256, allow_unclean }
}

/// Exports `text` as run `name` in a fresh checkout under `dir` through `solar`.
fn export(
    dir: &Path,
    solar: &Path,
    ran: &RunCompiler,
    name: &str,
    text: &str,
) -> Result<(), String> {
    let inputs = format!("Examples/{name}");
    std::fs::create_dir_all(dir.join(&inputs)).unwrap();
    let source = format!("{inputs}/{name}.sol");
    std::fs::write(dir.join(&source), text).unwrap();
    let run = run::run_dir(name);
    std::fs::create_dir_all(dir.join(&run)).unwrap();
    let options: Vec<String> = run::DEFAULT_OPTIONS.iter().map(|s| s.to_string()).collect();
    let mut sink = Vec::new();
    let export = run::compile_and_export(
        &Solar { path: solar.to_path_buf() },
        dir,
        &inputs,
        &run,
        name,
        &source,
        None,
        &options,
        &Layout::default(),
        ran,
        &mut sink,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(export.provenance.options, options);
    Ok(())
}

#[test]
fn every_route_checks_the_export_s_provenance() {
    let Some(real) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let real = real.canonicalize().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let zeros = "0".repeat(64);
    let sed = |from: &str, to: &str| format!(r#"sed -i 's/"{from}/"{to}/' "$m""#);
    let cases: Vec<(&str, String, bool)> = vec![
        ("as written", ":".into(), true),
        ("options", sed(r#"-Ogas","#, r#"-Osize","#), true),
        ("evm_version", sed(r#"evm_version": "osaka""#, r#"evm_version": "prague""#), true),
        ("optimization", sed(r#"optimization": "gas""#, r#"optimization": "size""#), true),
        ("stage digest", r#"printf ' ' >> "$d/Stage0.json""#.into(), true),
        (
            "compiler commit",
            sed(r#"commit": "[0-9a-f]*""#, &format!(r#"commit": "{}""#, &zeros[..40])),
            true,
        ),
        (
            "compiler binary",
            sed(r#"binary_sha256": "[0-9a-f]*""#, &format!(r#"binary_sha256": "{zeros}""#)),
            true,
        ),
        ("unclean tree", sed(r#"tree_clean": true"#, r#"tree_clean": false"#), false),
        (
            "source closure",
            sed(
                r#"source_closure_sha256": "[0-9a-f]*""#,
                &format!(r#"source_closure_sha256": "{zeros}""#),
            ),
            true,
        ),
    ];
    let runs: Vec<_> = [("plain", PLAIN), ("loop", LOOP)]
        .into_iter()
        .flat_map(|s| cases.iter().enumerate().map(move |c| (s, c)))
        .collect();
    // Each case compiles twice in its own checkout, so they run side by side.
    let lines: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = runs
            .iter()
            .map(|((shape, text), (i, (case, edit, scratch)))| {
                let (tmp, real) = (tmp.path(), &real);
                scope.spawn(move || {
                    let dir = tmp.join(format!("{shape}{i}"));
                    std::fs::create_dir_all(&dir).unwrap();
                    let solar = tampering(&dir, real, edit);
                    // The workspace's solar may be a build of an unclean tree, which only a
                    // scratch run accepts; the clean-tree rule is its own case.
                    let ran = compiler(real, *scratch);
                    let got = export(&dir, &solar, &ran, &format!("{shape}_0000000{i}"), text);
                    let line = got.err().unwrap_or_else(|| "passes".into());
                    let line = line.replace(&ran.commit, "[COMMIT]");
                    let line = line.replace(&ran.binary_sha256.to_string(), "[SOLAR]");
                    format!("{shape} {case}: {}", redact(&line))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
plain as written: passes
plain options: the stage manifest does not match the run: argument 1 is "-Osize", not "-Ogas", the one the driver ran solar with
plain evm_version: the stage manifest does not match the run: evm_version prague, not osaka, the one the options state
plain optimization: the stage manifest does not match the run: optimization size, not gas, the one the options state
plain stage digest: the manifest does not match the compiled artifacts: Stage0.json
plain compiler commit: the stage manifest does not match the run: compiler commit 0000000000000000000000000000000000000000, not [COMMIT], the commit of the solar that ran
plain compiler binary: the stage manifest does not match the run: compiler binary 0000000000000000000000000000000000000000000000000000000000000000, not [SOLAR], the SHA-256 of the solar that ran
plain unclean tree: the stage manifest does not match the run: the compiler was built from an unclean tree (tree_clean false), which only a scratch run (--prepare-only with CERTIFY_ALLOW_FOREIGN_SOLAR=1) accepts
plain source closure: the stage manifest does not match the run: source_closure_sha256 0000000000000000000000000000000000000000000000000000000000000000, not [SHA256], the closure of its sources
loop as written: passes
loop options: the stage manifest does not match the run: argument 1 is "-Osize", not "-Ogas", the one the driver ran solar with
loop evm_version: the stage manifest does not match the run: evm_version prague, not osaka, the one the options state
loop optimization: the stage manifest does not match the run: optimization size, not gas, the one the options state
loop stage digest: the manifest does not match the compiled artifacts: Stage0.json
loop compiler commit: the stage manifest does not match the run: compiler commit 0000000000000000000000000000000000000000, not [COMMIT], the commit of the solar that ran
loop compiler binary: the stage manifest does not match the run: compiler binary 0000000000000000000000000000000000000000000000000000000000000000, not [SOLAR], the SHA-256 of the solar that ran
loop unclean tree: the stage manifest does not match the run: the compiler was built from an unclean tree (tree_clean false), which only a scratch run (--prepare-only with CERTIFY_ALLOW_FOREIGN_SOLAR=1) accepts
loop source closure: the stage manifest does not match the run: source_closure_sha256 0000000000000000000000000000000000000000000000000000000000000000, not [SHA256], the closure of its sources
"#]]
    );
}

/// Every word of 64 lowercase hex digits, not all zeros, as `[SHA256]`.
fn redact(s: &str) -> String {
    let digest = |t: &str| {
        t.len() == 64
            && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && t.bytes().any(|b| b != b'0')
    };
    s.split(' ')
        .map(|w| {
            let t = w.trim_end_matches(',');
            if digest(t) { w.replace(t, "[SHA256]") } else { w.to_string() }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A loop-shaped source passes the same provenance check and then ends BLOCKED before any
/// request: no loop route reaches Lean, so none writes a record.
#[test]
fn a_loop_source_is_blocked_after_the_provenance_check() {
    blocked_after_the_provenance_check(
        "sum.sol",
        LOOP,
        "a counted for loop, the source erasure's shape",
    );
}

/// So does one function calling itself with its measure: the driver has no recursion route.
#[test]
fn measured_recursion_is_blocked_after_the_provenance_check() {
    blocked_after_the_provenance_check(
        "rec_sum.sol",
        include_str!("../../../../tools/certify/testdata/rec_cuts/RecSum.sol"),
        "recursion (1x, first line 8: sum: one function calling itself, with @custom:decreases: the driver has no route that proves recursion)",
    );
}

/// Runs `text` as `file` with --prepare-only, which must export it, pass the provenance check
/// and end BLOCKED with `want` in its line, writing no request, verdict, record or manifest.
fn blocked_after_the_provenance_check(file: &str, text: &str, want: &str) {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    std::fs::write(s.tmp.path().join(file), text).unwrap();
    let mut cmd = Command::new(DRIVER);
    for var in solar_certify::cli::ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.env("SOLAR", &s.solar).args(["run", &s.path(file), "--prepare-only"]);
    for (k, v) in s.allow() {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stdout}\n{stderr}");
    assert!(stdout.lines().any(|l| l.starts_with("stages: ")), "{stdout}");
    let last = stdout.lines().last().unwrap_or_default();
    assert!(last.starts_with("BLOCKED: "), "{stdout}");
    assert!(last.contains(want), "{last}");
    let name = solar_certify::run::default_name(&s.tmp.path().join(file)).unwrap();
    let dir = s.tmp.path().join("lean").join(solar_certify::run::run_dir(&name));
    // A scratch run writes no verdict either.
    for file in ["certify_request.json", "verdict.json", "record.json", "MANIFEST.json"] {
        assert!(!dir.join(file).exists(), "{file}");
    }
}
