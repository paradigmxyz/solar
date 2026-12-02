//! `--spec-check` fails when it tested nothing: no target, or a target no sample exercised.
//!
//! The tests need z3 and are skipped without it (set `SOLAR_VERIFY_Z3`, or
//! `SOLAR_VERIFY_REQUIRE_Z3=1` to fail instead).
#![allow(unused_crate_dependencies)]

use std::process::Command;

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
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

/// A file with nothing the spec check can test exits 4.
#[test]
fn no_target_fails() {
    let (code, out, err) =
        run(&["--spec-check", "--spec-check-runs", "16", "examples/Counter.sol"]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(err.contains("no target to test"), "{err}");
}

/// A target whose requires no sample satisfies tested nothing: exit 4, naming it.
#[test]
fn vacuous_target_fails() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/vacuous_trusted.sol",
    ]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(
        err.contains(
            "no sample exercised 1 of 1 targets (it exercised nothing): VacuousTrusted.pick"
        ),
        "{err}"
    );
}

/// Control: targets that samples exercise pass.
#[test]
fn exercised_targets_pass() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&["--spec-check", "tests/cases/speccheck_oz.sol"]);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// Samples that return with every postcondition undecided test nothing: exit 4.
#[test]
fn undecided_postconditions_fail() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/undecided_trusted.sol",
    ]);
    assert_eq!(
        code,
        Some(4),
        "{out}
{err}"
    );
    assert!(err.contains("UndecidedTrusted.bump"), "{err}");
    assert!(out.contains("returned undecided"), "{out}");
}

/// A target whose only spec is a succeeds-if no sample satisfies tested nothing: exit 4.
#[test]
fn unestablished_succeeds_if_fails() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/succeeds_only_trusted.sol",
    ]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(err.contains("SucceedsOnly.pick"), "{err}");
}

/// Unobserved state after the call is unknown, so a spec relating it to its old value is
/// undecided (exit 4), not violated.
#[test]
fn unobserved_post_state_is_undecided() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/unobserved_trusted.sol",
    ]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(!out.contains('\u{2718}'), "{out}");
    assert!(err.contains("UnobservedTrusted.bump"), "{err}");
}

/// A spec that does not parse fails the check (exit 2): checking only the rest would hide it.
#[test]
fn spec_errors_fail() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/spec_error_trusted.sol",
    ]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("errors in the files' sources or specs"), "{err}");
    // no verdict for the target whose spec parsed either: the run failed before sampling
    assert!(!out.contains('\u{2714}') && !out.contains('\u{2718}'), "{out}");
}

/// A succeeds-if limited by succeeds-to-here is neither violated by a revert nor evidence.
#[test]
fn succeeds_to_here_is_no_evidence() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "32",
        "tests/spec_check_gate/partial_trusted.sol",
    ]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(!out.contains('\u{2718}'), "{out}");
}

/// A spec the lexer rejects part of fails the check (exit 2), though the parser recovers an
/// expression past the error.
#[test]
fn lexer_errors_fail() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "--spec-check-runs",
        "16",
        "tests/spec_check_gate/lexer_error_trusted.sol",
    ]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("errors in the files' sources or specs"), "{err}");
    assert!(!out.contains("spec-check results"), "{out}");
}

/// Each file needs a target: one that passes doesn't stand in for one with nothing to test.
#[test]
fn every_file_needs_a_target() {
    if z3_missing() {
        return;
    }
    let (code, out, err) =
        run(&["--spec-check", "tests/cases/speccheck_oz.sol", "examples/Counter.sol"]);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(err.contains("Counter.sol"), "{err}");
}

/// A spec error in a later file fails the check before an earlier file's verdicts are printed.
#[test]
fn spec_error_in_any_file_prints_no_verdict() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(&[
        "--spec-check",
        "tests/cases/speccheck_oz.sol",
        "tests/spec_check_gate/spec_error_trusted.sol",
    ]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(!out.contains('\u{2714}') && !out.contains('\u{2718}'), "{out}");
}
