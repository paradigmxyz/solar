//! Tests of `solar-verify mutate --soundness` and its oracle, `--spec-check-all`.
//!
//! Each check comes with a control that shows it bites: a verifier that proves too much is
//! caught, a proof resting on a broken assumption is caught, a broken constructor is caught, and
//! a mutant whose counterexample rests on a callee the verifier refused is not called a false
//! proof. They need z3 and are skipped without it (set `SOLAR_VERIFY_Z3`, or
//! `SOLAR_VERIFY_REQUIRE_Z3=1` to fail instead).
#![allow(unused_crate_dependencies)]
#![allow(clippy::disallowed_methods)] // The tests write a verifier shim.

use std::process::Command;

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run(args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
    cmd.args(args).env("NO_COLOR", "1");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run solar-verify");
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    }
}

fn z3_missing() -> bool {
    let z3 = std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into());
    if Command::new(&z3).arg("-version").output().is_ok() {
        return false;
    }
    assert!(
        std::env::var_os("SOLAR_VERIFY_REQUIRE_Z3").is_none(),
        "z3 not found (`{z3}`) and SOLAR_VERIFY_REQUIRE_Z3 is set"
    );
    eprintln!("skipped: z3 not found (`{z3}`); set SOLAR_VERIFY_Z3 to run this test");
    true
}

/// The count before `label` in the results line.
fn count(stdout: &str, label: &str) -> usize {
    let line = stdout.lines().find(|l| l.starts_with("soundness results::")).expect("no results");
    let words: Vec<&str> = line.split_whitespace().collect();
    let i = words.iter().position(|w| w.trim_end_matches([',', ';']) == label).expect(label);
    words[i - 1].parse().expect("a count")
}

/// The JSON rows of a `--json` run.
fn rows(stdout: &str) -> Vec<serde_json::Value> {
    let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    serde_json::from_str(json).expect("bad JSON line")
}

const COUNTER: &[&str] =
    &["mutate", "--soundness", "--per-fn", "6", "--runs", "64", "--seed", "1", "--jobs", "4"];

#[test]
fn counter_has_no_false_proof() {
    if z3_missing() {
        return;
    }
    let r = run(&[COUNTER, &["examples/Counter.sol"]].concat(), &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert_eq!(count(&r.stdout, "false"), 0, "{}", r.stdout);
    // The oracle bites: most mutants that change what Counter does are refused with a sample
    // that shows the spec they break.
    assert!(count(&r.stdout, "refused") >= 15, "{}", r.stdout);
}

/// Control: a verifier that reports every function verified is caught.
#[cfg(unix)]
#[test]
fn lying_verifier_is_caught() {
    use std::os::unix::fs::PermissionsExt;
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-liar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let shim = dir.join("liar.sh");
    std::fs::write(
        &shim,
        "#!/bin/sh\n\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e 's/\"status\":\"failed\"/\"status\":\"verified\"/g' -e 's/\"status\":\"unsupported\"/\"status\":\"verified\"/g'\n",
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = run(
        &[COUNTER, &["examples/Counter.sol"]].concat(),
        &[
            ("SOLAR_VERIFY_MUTATE_VERIFIER", shim.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(count(&r.stdout, "false") >= 10, "{}", r.stdout);
    assert!(r.stdout.contains("FALSE PROOF in Counter.increment"), "{}", r.stdout);
}

/// Control: a proof that rests on an assumption the code breaks is reported on the original.
#[test]
fn broken_assumption_is_caught() {
    if z3_missing() {
        return;
    }
    let r = run(
        &["mutate", "--soundness", "--per-fn", "1", "--runs", "32", "tests/soundness/assumed.sol"],
        &[],
    );
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("false-proof  original"), "{}", r.stdout);
    assert!(
        r.stdout.contains("FALSE PROOF in Assumed.pick: ensures does not hold"),
        "{}",
        r.stdout
    );
}

/// A counterexample that rests on a callee the verifier refused is conditional: `ok_kept_state`
/// is proved from `g`'s contract, and the mutant breaks `g`.
#[test]
fn refused_callee_is_conditional() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--ops",
            "ROR",
            "--only",
            "EntryCallInvs.g",
            "--runs",
            "64",
            "tests/cases/entry_call_invs.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert_eq!(count(&r.stdout, "false"), 0, "{}", r.stdout);
    assert_eq!(count(&r.stdout, "conditional"), 1, "{}", r.stdout);
    assert!(r.stdout.contains("conditional in EntryCallInvs.ok_kept_state"), "{}", r.stdout);
}

/// The oracle deploys contracts with sampled constructor arguments.
#[test]
fn oracle_checks_constructors() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--json",
            "--spec-check-runs",
            "32",
            "tests/soundness/ctor_invariant.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    let ctor = rows(&r.stdout)
        .into_iter()
        .find(|r| r["fn"] == "CtorInvariant.constructor")
        .expect("a constructor row");
    assert_eq!(ctor["status"], "violated");
    assert_eq!(
        ctor["violations"][0]["what"],
        "contract invariant does not hold after the constructor"
    );
}

/// The oracle reports an `assert` that fails where the requires hold.
#[test]
fn oracle_checks_asserts() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--json",
            "--spec-check-runs",
            "16",
            "tests/cases/builtin_shadow.sol",
        ],
        &[],
    );
    let rows = rows(&r.stdout);
    let status = |f: &str| rows.iter().find(|r| r["fn"] == f).map(|r| r["status"].clone());
    // shadowed `addmod`, `mulmod` and `require` run the code that shadows them
    assert_eq!(status("Hashes.bad_addmod").unwrap(), "violated");
    assert_eq!(status("Hashes.bad_mulmod").unwrap(), "violated");
    assert_eq!(status("Hashes.bad_require").unwrap(), "violated");
    assert_eq!(status("Hashes.addmod").unwrap(), "held");
}

/// State the harness does not observe is not the same before and after the call.
#[test]
fn oracle_leaves_unobserved_state_open() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--json",
            "--spec-check-runs",
            "32",
            "tests/soundness/unobserved.sol",
        ],
        &[],
    );
    let rows = rows(&r.stdout);
    let row = |f: &str| rows.iter().find(|r| r["fn"] == f).cloned().unwrap();
    assert_eq!(row("Unobserved.ok_nested")["status"], "held", "{}", r.stdout);
    // control: an observed entry still decides the spec
    assert_eq!(row("Unobserved.bad_flat")["status"], "violated", "{}", r.stdout);
}
