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

/// A row of `--spec-check-all --json`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(rename = "fn")]
    func: String,
    #[serde(rename = "declared")]
    _declared: String,
    #[serde(rename = "decl")]
    _decl: String,
    #[serde(rename = "label")]
    _label: String,
    #[serde(rename = "kind")]
    _kind: String,
    status: String,
    #[serde(default, rename = "why")]
    _why: Option<String>,
    #[serde(default, rename = "samples")]
    _samples: Option<usize>,
    #[serde(default, rename = "requires_held")]
    _requires_held: Option<usize>,
    #[serde(default, rename = "returned")]
    _returned: Option<usize>,
    #[serde(default, rename = "undetermined")]
    _undetermined: Option<usize>,
    #[serde(default, rename = "decided")]
    _decided: Option<usize>,
    #[serde(rename = "evidence")]
    _evidence: bool,
    #[serde(default)]
    violations: Vec<Violation>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Violation {
    what: String,
    #[serde(rename = "spec")]
    _spec: String,
    #[serde(rename = "cex")]
    _cex: String,
}

/// The rows of a `--json` run.
fn rows(stdout: &str) -> Vec<Row> {
    let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    serde_json::from_str(json).expect("bad JSON line")
}

/// The status of function `f`'s row.
fn status(rows: &[Row], f: &str) -> String {
    rows.iter()
        .find(|r| r.func == f)
        .map(|r| r.status.clone())
        .unwrap_or_else(|| panic!("no row {f}"))
}

/// A shell script in a fresh directory, run as a stand-in binary.
#[cfg(unix)]
fn shim(name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("solar-verify-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.sh"));
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Verifies with the real binary and reports every function verified.
#[cfg(unix)]
const LIAR: &str = "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e 's/\"status\":\"failed\"/\"status\":\"verified\"/g' -e 's/\"status\":\"unsupported\"/\"status\":\"verified\"/g'";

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
    if z3_missing() {
        return;
    }
    let shim = shim("liar", LIAR);
    let r = run(
        &[COUNTER, &["examples/Counter.sol"]].concat(),
        &[
            ("SOLAR_VERIFY_MUTATE_VERIFIER", shim.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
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
        r.stdout.contains(
            "FALSE PROOF in Assumed.pick (tests/soundness/assumed.sol:9:5): ensures does not hold"
        ),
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
        .find(|r| r.func == "CtorInvariant.constructor")
        .expect("a constructor row");
    assert_eq!(ctor.status, "violated");
    assert_eq!(ctor.violations[0].what, "contract invariant does not hold after the constructor");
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
    // shadowed `addmod`, `mulmod` and `require` run the code that shadows them
    assert_eq!(status(&rows, "Hashes.bad_addmod"), "violated");
    assert_eq!(status(&rows, "Hashes.bad_mulmod"), "violated");
    assert_eq!(status(&rows, "Hashes.bad_require"), "violated");
    assert_eq!(status(&rows, "Hashes.addmod"), "held");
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
    assert_eq!(status(&rows, "Unobserved.ok_nested"), "held", "{}", r.stdout);
    // control: an observed entry still decides the spec
    assert_eq!(status(&rows, "Unobserved.bad_flat"), "violated", "{}", r.stdout);
}

/// A small soundness run of `file`: its first line is the original's verdict.
fn original(file: &str, env: &[(&str, &str)]) -> Run {
    run(&["mutate", "--soundness", "--per-fn", "2", "--runs", "64", "--seed", "1", file], env)
}

/// A counterexample in one overload is not credited to its sibling's proof.
#[test]
fn overload_witness_is_not_a_false_proof() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/overloads.sol", &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    // the witness is f(int256)'s, which verification refused: a refusal, credited to no proof
    assert!(r.stdout.starts_with("refused      original"), "{}", r.stdout);
    assert!(!r.stdout.contains("FALSE PROOF"), "{}", r.stdout);
}

/// A proof that reaches a refused callee through a function pointer, or through a modifier
/// argument, is conditional.
#[test]
fn pointer_and_modifier_callees_are_dependencies() {
    if z3_missing() {
        return;
    }
    for (file, f) in [
        ("tests/soundness/pointer.sol", "Pointers.viaPointer"),
        ("tests/soundness/modifier_arg.sol", "ModifierArg.outer"),
    ] {
        let r = original(file, &[]);
        assert_eq!(r.code, Some(0), "{file}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains(&format!("conditional in {f}")), "{file}\n{}", r.stdout);
    }
}

/// The oracle runs the instrumented code, where a `@custom:check` the proof assumes holds.
#[cfg(unix)]
#[test]
fn checks_run_instrumented() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/checked.sol", &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(!r.stdout.contains("FALSE PROOF"), "{}", r.stdout);
    // control: a verifier that claims the weak function is still caught there
    let liar = shim("liar-checked", LIAR);
    let r = original(
        "tests/soundness/checked.sol",
        &[
            ("SOLAR_VERIFY_MUTATE_VERIFIER", liar.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    // the original's verdict: the lie about weak is caught, strong's proof holds
    let orig: Vec<&str> = r.stdout.lines().skip(1).take_while(|l| l.starts_with("    ")).collect();
    assert!(r.stdout.starts_with("false-proof  original"), "{}", r.stdout);
    assert!(orig.iter().any(|l| l.contains("FALSE PROOF in Checked.weak")), "{}", r.stdout);
    assert!(!orig.iter().any(|l| l.contains("Checked.strong")), "{}", r.stdout);
}

/// A mutant that declares `require` would capture the instrumented `@custom:check`: the
/// verifier refuses its checks, so the mutant proves nothing.
#[test]
fn declared_require_does_not_prove_checks() {
    if z3_missing() {
        return;
    }
    let file = "tests/soundness/checked_require.sol";
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--ops",
            "SHB",
            "--per-fn",
            "20",
            "--runs",
            "64",
            "--seed",
            "1",
            file,
        ],
        &[],
    );
    assert_ne!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert_eq!(count(&r.stdout, "false"), 0, "{}", r.stdout);
    // both shadows, in the contract and at file level, are refused
    let refused = r.stdout.lines().filter(|l| l.starts_with("unproved") && l.contains(" SHB "));
    assert_eq!(refused.count(), 2, "{}", r.stdout);
}

/// The refusal `--instrument` gives for a file whose specs have errors: `real_check.sol` proves
/// nothing, so its checks hide no proof from the oracle, and the run has no evidence (exit 4).
#[cfg(unix)]
#[test]
fn instrument_refusal_proving_nothing_is_unproved() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let pass = shim("instrument-pass", "exec \"$SOLAR_VERIFY_REAL\" \"$@\"");
    for env in [vec![], vec![("SOLAR_VERIFY_MUTATE_INSTRUMENT", pass.to_str().unwrap()), real]] {
        let r = original("tests/cases/real_check.sol", &env);
        assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.starts_with("unproved     original"), "{}", r.stdout);
        assert!(
            r.stdout.contains("nothing instrumented: the file's specs have errors"),
            "{}",
            r.stdout
        );
    }
}

/// Every other way `--instrument` can fail says nothing about the file and fails the run, even
/// where the mutant proves nothing: an error that is not the refusal, a refusal that wrote a file,
/// only its insertions, or a dangling link at either, a panic or a kill (exit 5), success without
/// a file or with one that is not the source with its checks, and a binary that does not start
/// (exit 3). A refusal where something is proved fails the run too: that proof assumed the checks.
/// Only debug builds read `SOLAR_VERIFY_MUTATE_INSTRUMENT`.
#[cfg(all(unix, debug_assertions))]
#[test]
fn instrument_failures_fail_closed() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    // `--instrument OUT ...`: `$2` is the file it writes
    let failures = [
        ("other-error", "echo 'error: something else' >&2; exit 1", Some(3)),
        ("refused-wrote", "\"$SOLAR_VERIFY_REAL\" \"$@\"; s=$?; echo x > \"$2\"; exit $s", Some(3)),
        (
            "refused-wrote-insertions",
            "\"$SOLAR_VERIFY_REAL\" \"$@\"; s=$?; echo '[]' > \"$2.insertions.json\"; exit $s",
            Some(3),
        ),
        (
            "refused-dangling-file",
            "\"$SOLAR_VERIFY_REAL\" \"$@\"; s=$?; ln -s \"$2.nowhere\" \"$2\"; exit $s",
            Some(3),
        ),
        (
            "refused-dangling-insertions",
            "\"$SOLAR_VERIFY_REAL\" \"$@\"; s=$?; ln -s \"$2.nowhere\" \"$2.insertions.json\"; exit $s",
            Some(3),
        ),
        ("panic", "\"$SOLAR_VERIFY_REAL\" \"$@\"; exit 101", Some(5)),
        ("kill", "kill -9 $$", Some(5)),
        ("silent", "exit 0", Some(3)),
        (
            "broken",
            "echo 'contract Other {}' > \"$2\"; echo '[]' > \"$2.insertions.json\"; exit 0",
            Some(3),
        ),
    ];
    for (name, body, code) in failures {
        let sh = shim(&format!("instrument-{name}"), body);
        let r = original(
            "tests/cases/real_check.sol",
            &[("SOLAR_VERIFY_MUTATE_INSTRUMENT", sh.to_str().unwrap()), real],
        );
        assert_eq!(r.code, code, "{name}\n{}\n{}", r.stdout, r.stderr);
        assert!(!r.stdout.starts_with("unproved"), "{name}\n{}", r.stdout);
    }
    let missing = std::env::temp_dir().join("solar-verify-no-such-instrumenter");
    let r = original(
        "tests/cases/real_check.sol",
        &[("SOLAR_VERIFY_MUTATE_INSTRUMENT", missing.to_str().unwrap())],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("`--instrument` could not run"), "{}", r.stdout);
    // the refusal itself, where the original proves something
    let refuse = shim(
        "instrument-refuse",
        "echo \"error: nothing instrumented: the file's specs have errors, so no \\`@custom:check\\` is written\" >&2; exit 1",
    );
    let r = original(
        "tests/soundness/checked.sol",
        &[("SOLAR_VERIFY_MUTATE_INSTRUMENT", refuse.to_str().unwrap())],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("unchecked    original"), "{}", r.stdout);
    assert!(r.stdout.contains("nothing instrumented"), "{}", r.stdout);
}

/// A release build ignores `SOLAR_VERIFY_MUTATE_INSTRUMENT` and instruments with itself: a
/// missing instrumenter changes nothing, so `real_check.sol` is still refused (exit 4).
#[cfg(not(debug_assertions))]
#[test]
fn release_ignores_instrument_override() {
    if z3_missing() {
        return;
    }
    let missing = std::env::temp_dir().join("solar-verify-no-such-instrumenter");
    let r = original(
        "tests/cases/real_check.sol",
        &[("SOLAR_VERIFY_MUTATE_INSTRUMENT", missing.to_str().unwrap())],
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("unproved     original"), "{}", r.stdout);
    assert!(!r.stdout.contains("could not run"), "{}", r.stdout);
}

/// An instance pinned at deployment keeps pointing at what the constructor created, even where
/// calls through it leave what the entry points write unknown (the oracle used to point it at a
/// random address there and report User.ok_sender violated).
#[test]
fn pinned_instances_are_not_overwritten() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--json",
            "--spec-check-runs",
            "64",
            "tests/cases/pinned_instance.sol",
        ],
        &[],
    );
    assert_eq!(status(&rows(&r.stdout), "User.ok_sender"), "held", "{}", r.stdout);
}

/// A run whose oracle answers nothing fails with status 3 instead of passing.
#[cfg(unix)]
#[test]
fn missing_oracle_result_fails() {
    if z3_missing() {
        return;
    }
    let mute = shim("mute", "exit 0");
    let r =
        original("examples/Counter.sol", &[("SOLAR_VERIFY_MUTATE_ORACLE", mute.to_str().unwrap())]);
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("unchecked    original"), "{}", r.stdout);
}

/// A file whose proofs the oracle can run none of has no evidence: exit 4, never a pass.
#[test]
fn untestable_proofs_are_no_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/untestable.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("no oracle evidence"), "{}", r.stderr);
    // with mutants too: none of them gives the oracle anything to run
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--per-fn",
            "4",
            "--runs",
            "16",
            "tests/soundness/untestable.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
}

/// A verifier that panics or is killed is a crash (exit 5), never a file it rejects.
#[cfg(unix)]
#[test]
fn verifier_crash_is_not_a_refusal() {
    for (name, body) in
        [("panic", "echo \"thread 'main' panicked at x\" >&2; exit 101"), ("killed", "kill -9 $$")]
    {
        let crash = shim(name, body);
        let r = original(
            "examples/Counter.sol",
            &[("SOLAR_VERIFY_MUTATE_VERIFIER", crash.to_str().unwrap())],
        );
        assert_eq!(r.code, Some(5), "{name}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stderr.contains("the verifier crashed"), "{name}\n{}", r.stderr);
        assert!(!r.stderr.contains("does not verify"), "{name}\n{}", r.stderr);
    }
}

/// Runs the CI script with `bin` as the verifier, asking for `files` completed files.
#[cfg(unix)]
fn ci_script(bin: &std::path::Path, files: &str) -> Run {
    ci_script_with(bin, files, "1")
}

/// As `ci_script`, with `per_file` mutants per file.
#[cfg(unix)]
fn ci_script_with(bin: &std::path::Path, files: &str, per_file: &str) -> Run {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::temp_dir().join(format!(
        "solar-verify-ci-{}-{}-{files}-{per_file}",
        std::process::id(),
        bin.display().to_string().len()
    ));
    let o = Command::new("bash")
        .arg(".github/scripts/run_verify_mutation.sh")
        .current_dir(&root)
        .env("SOLAR_VERIFY", bin)
        .env("MUTATION_FILES", files)
        .env("MUTATION_PER_FILE", per_file)
        .env("MUTATION_SEED", "7")
        .env("MUTATION_OUT", &out)
        .output()
        .expect("run the CI script");
    let _ = std::fs::remove_dir_all(&out);
    Run {
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        code: o.status.code(),
    }
}

/// The CI script fails on a crash, and counts neither files without evidence nor rejected files
/// toward the files it must complete.
#[cfg(unix)]
#[test]
fn ci_script_needs_completed_evidence() {
    let crash = shim("ci-crash", "echo 'error: the verifier crashed on the file: x' >&2; exit 5");
    let r = ci_script(&crash, "2");
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("the verifier crashed"), "{}", r.stdout);
    let none = shim("ci-none", "echo 'error: no oracle evidence' >&2; exit 4");
    let r = ci_script(&none, "2");
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("only 0 of 2 files completed"), "{}", r.stdout);
    let rejected = shim("ci-rejected", "echo 'error: the file does not verify: x'; exit 2");
    let r = ci_script(&rejected, "2");
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("only 0 of 2 files completed"), "{}", r.stdout);
    // control: a verifier that completes every file passes
    let pass = shim("ci-pass", "echo 'soundness results:: 0 false proofs; 1 mutants'; exit 0");
    let r = ci_script(&pass, "2");
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
}

/// A file the loader refuses is one that does not verify, which the CI script skips without
/// counting it: the sampled job draws such fixtures from the cases. Before, it printed only the
/// loader's error, and the script failed the job on it as a run that could not start. A run that
/// could not start for another reason still says nothing of the file.
#[test]
fn load_refused_files_do_not_verify() {
    let says = |r: &Run| r.stderr.lines().any(|l| l.starts_with("error: the file does not verify"));
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--sample",
            "2",
            "--runs",
            "16",
            "tests/cases/spec_import_using.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("may not have a `using` directive"), "{}", r.stderr);
    assert!(says(&r), "{}", r.stderr);
    // control: an argument error is no verdict on the file
    let r = run(&["mutate", "--soundness", "--min-mutants", "0", "examples/Counter.sol"], &[]);
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(!says(&r), "{}", r.stderr);
}

/// A file that could not be read or parsed, or whose import could not be, is a run that could
/// not start, never a file verification refuses: the CI script must fail on it rather than skip
/// it. Before, the soundness run said every load error was a file that does not verify.
#[test]
fn unreadable_files_are_not_refusals() {
    let says = |r: &Run| r.stderr.lines().any(|l| l.starts_with("error: the file does not verify"));
    for (file, error) in [
        ("tests/soundness/gone.sol", "cannot read `tests/soundness/gone.sol`"),
        ("tests/soundness/missing_import.sol", "./auxiliary/gone.sol not found"),
        ("tests/soundness/parse_error.sol", "expected one of"),
        ("tests/soundness/namespaced_missing_import.sol", "./auxiliary/gone.sol not found"),
        ("tests/soundness/lex_error_refused.sol", "unknown start of token"),
    ] {
        let r = run(&["mutate", "--soundness", "--sample", "2", "--runs", "16", file], &[]);
        assert_eq!(r.code, Some(2), "{file}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stderr.contains(error), "{file}\n{}", r.stderr);
        assert!(!says(&r), "{file}\n{}", r.stderr);
    }
    // control: the same refused import of a file that reads and parses is a refusal
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--sample",
            "2",
            "--runs",
            "16",
            "tests/soundness/namespaced_import.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("imports that namespace symbols are not supported"), "{}", r.stderr);
    assert!(says(&r), "{}", r.stderr);
}

/// The CI script fails when the first file it draws could not be read, even after another file
/// completes; a file the loader refuses is still skipped. The stand-in runs the real binary on
/// the first file it is given (swapped for `first`) and passes every later one.
#[cfg(unix)]
#[test]
fn ci_script_fails_on_unreadable_files() {
    let real = env!("CARGO_BIN_EXE_solar-verify");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let first_then_pass = |name: &str, first: &str| {
        let mark =
            std::env::temp_dir().join(format!("solar-verify-{name}-{}.mark", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let body = format!(
            "if [ ! -e '{mark}' ]; then : > '{mark}'; exec '{real}' mutate --soundness --sample 1 --runs 16 '{first}'; fi\necho 'soundness results:: 0 false proofs; 1 mutants'; exit 0",
            mark = mark.display(),
            first = root.join(first).display(),
        );
        (shim(name, &body), mark)
    };
    for (name, first) in [
        ("ci-gone", "tests/soundness/gone.sol"),
        ("ci-ns-gone", "tests/soundness/namespaced_missing_import.sol"),
        ("ci-lex-refused", "tests/soundness/lex_error_refused.sol"),
    ] {
        let (shim, mark) = first_then_pass(name, first);
        let r = ci_script(&shim, "1");
        let _ = std::fs::remove_file(&mark);
        assert_eq!(r.code, Some(1), "{first}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains("mutate --soundness could not run"), "{first}\n{}", r.stdout);
        assert!(!r.stdout.contains("skipped"), "{first}\n{}", r.stdout);
    }
    // control: a file the loader refuses is skipped, and the next file completes the run
    let (refused, mark) = first_then_pass("ci-refused", "tests/cases/spec_import_using.sol");
    let r = ci_script(&refused, "1");
    let _ = std::fs::remove_file(&mark);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("the verifier rejects the whole file"), "{}", r.stdout);
}

/// The CI script draws every example and case but those it leaves out: `imports.sol`, which
/// needs remappings, and the fixtures broken on purpose that would fail every seed drawing them:
/// `spec_import_malformed.sol` does not parse, and the `real_check` files have checks
/// `--instrument` cannot write, so none of their runs gets an oracle result. Before, they were in
/// the pool: seed 136 failed on the malformed fixture, and seed 46936732754 on `real_check.sol`.
/// The stand-in records each file it is given and completes it, and the run asks for more files
/// than there are, so the script offers the whole pool.
#[cfg(unix)]
#[test]
fn ci_script_samples_only_loadable_cases() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let seen =
        std::env::temp_dir().join(format!("solar-verify-ci-pool-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&seen);
    let body = format!(
        "for f; do :; done; echo \"$f\" >> '{}'\necho 'soundness results:: 0 false proofs; 1 mutants'; exit 0",
        seen.display()
    );
    let r = ci_script(&shim("ci-pool", &body), "100000");
    let drawn = std::fs::read_to_string(&seen).unwrap_or_default();
    let _ = std::fs::remove_file(&seen);
    let drawn: std::collections::BTreeSet<&str> = drawn.lines().collect();
    let mut want = std::collections::BTreeSet::new();
    for dir in ["examples", "tests/cases"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let name = e.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".sol") {
                want.insert(format!("{dir}/{name}"));
            }
        }
    }
    let real_checks = [
        "tests/cases/real_check.sol",
        "tests/cases/real_check_options.sol",
        "tests/cases/real_check_parsed.sol",
    ];
    let left_out = ["tests/cases/imports.sol", "tests/cases/spec_import_malformed.sol"];
    // A check of nothing passes vacuously: the files exist, and the pool is not empty.
    for f in left_out.iter().chain(&real_checks) {
        assert!(want.remove(*f), "{f} is gone: update the CI script and this test");
    }
    assert!(want.len() > 100, "{want:?}");
    let want: std::collections::BTreeSet<&str> = want.iter().map(String::as_str).collect();
    assert_eq!(drawn, want, "{}", r.stdout);
    assert!(r.stdout.contains(&format!("of {}", want.len())), "{}", r.stdout);
    // the run asked for more files than the pool holds
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    // control: the malformed fixture is broken input, which fails any run drawing it
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--sample",
            "1",
            "--runs",
            "16",
            "tests/cases/spec_import_malformed.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("expected `)`, found `<eof>`"), "{}", r.stderr);
    assert!(
        !r.stderr.lines().any(|l| l.starts_with("error: the file does not verify")),
        "{}",
        r.stderr
    );
    if z3_missing() {
        return;
    }
    // control: a real_check file proves nothing, and its checks cannot be instrumented, so no run
    // of it gives evidence
    for f in real_checks {
        let r = run(&["mutate", "--soundness", "--sample", "1", "--runs", "16", f], &[]);
        assert_eq!(r.code, Some(4), "{f}: {}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains("could not be instrumented"), "{f}: {}", r.stdout);
    }
}

/// A proof whose requires no sample satisfies was never exercised: no evidence, exit 4.
#[test]
fn vacuous_proof_is_no_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/vacuous.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(
        r.stderr.contains("no oracle evidence for 1 of the original's proofs: Vacuous.pick"),
        "{}",
        r.stderr
    );
}

/// Samples of one overload are no evidence for another overload's proof.
#[test]
fn overload_samples_do_not_cover_siblings() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/overload_untestable.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("OverloadUntestable.f"), "{}", r.stderr);
}

/// An empty mutation plan, or fewer mutants with a verdict than required, fails; asking for no
/// mutants at all is refused.
#[test]
fn too_few_verdicts_fail() {
    if z3_missing() {
        return;
    }
    // Counter has no modifiers: MDL draws nothing
    let r = run(
        &["mutate", "--soundness", "--ops", "MDL", "--runs", "16", "examples/Counter.sol"],
        &[],
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("0 of 0 mutants got a verdict"), "{}", r.stderr);
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--per-fn",
            "1",
            "--runs",
            "16",
            "--min-mutants",
            "1000",
            "examples/Counter.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("1000 needed"), "{}", r.stderr);
    let r = run(&["mutate", "--soundness", "--min-mutants", "0", "examples/Counter.sol"], &[]);
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    // control: the same file with mutants passes
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--per-fn",
            "1",
            "--runs",
            "64",
            "--min-mutants",
            "3",
            "examples/Counter.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
}

/// A spec check that exercised nothing exits 4: no trusted contract, or only vacuous targets.
#[test]
fn spec_check_exercising_nothing_fails() {
    if z3_missing() {
        return;
    }
    let r = run(&["--spec-check", "--spec-check-runs", "16", "examples/Counter.sol"], &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("no target to test"), "{}", r.stderr);
    let r =
        run(&["--spec-check-all", "--spec-check-runs", "32", "tests/soundness/vacuous.sol"], &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(
        r.stderr.contains("no sample exercised 1 of 2 targets: Vacuous.pick (proved)"),
        "{}",
        r.stderr
    );
    // control: targets some sample exercises
    let r = run(&["--spec-check-all", "--spec-check-runs", "32", "examples/Counter.sol"], &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
}

/// The CI script refuses a run that asks for no files or no mutants.
#[cfg(unix)]
#[test]
fn ci_script_refuses_empty_requests() {
    let pass =
        shim("ci-pass-empty", "echo 'soundness results:: 0 false proofs; 1 mutants'; exit 0");
    for (files, per_file, what) in
        [("0", "1", "files"), ("2", "0", "per_file"), ("x", "1", "files")]
    {
        let r = ci_script_with(&pass, files, per_file);
        assert_eq!(r.code, Some(1), "{files} {per_file}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains(&format!("{what} must be a positive number")), "{}", r.stdout);
    }
}

/// A proved overload whose sibling is not proved still needs evidence of its own.
#[test]
fn proved_overload_beside_refused_one_needs_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/overload_partial.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("OverloadPartial.f ("), "{}", r.stderr);
}

/// A claimed proof of one overload is checked against that declaration's samples: the
/// verifier that claims the first f is caught, though the second f is refused.
#[cfg(unix)]
#[test]
fn lie_about_one_overload_is_caught() {
    if z3_missing() {
        return;
    }
    // claims the first function the verifier failed
    let liar = shim(
        "liar-first",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e '0,/\"status\":\"failed\"/s//\"status\":\"verified\"/'",
    );
    let r = original(
        "tests/soundness/overload_lie.sol",
        &[
            ("SOLAR_VERIFY_MUTATE_VERIFIER", liar.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(r.code, Some(1), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("false-proof  original"), "{}", r.stdout);
    assert!(r.stdout.contains("FALSE PROOF in OverloadLie.f ("), "{}", r.stdout);
}

/// Mutants that prove nothing got no verdict from the oracle, and don't count toward the minimum.
#[cfg(unix)]
#[test]
fn mutants_that_prove_nothing_are_no_verdict() {
    if z3_missing() {
        return;
    }
    // the original as it is; every mutant refused
    let refuse = shim(
        "refuse-mutants",
        "case \"$*\" in *orig-*) exec \"$SOLAR_VERIFY_REAL\" \"$@\";; esac; \"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e 's/\"status\":\"verified\"/\"status\":\"failed\"/g'",
    );
    let env = [
        ("SOLAR_VERIFY_MUTATE_VERIFIER", refuse.to_str().unwrap()),
        ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
    ];
    let r = run(
        &[
            "mutate",
            "--soundness",
            "--quick",
            "--per-fn",
            "2",
            "--runs",
            "32",
            "examples/Counter.sol",
        ],
        &env,
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("unproved"), "{}", r.stdout);
    assert!(r.stderr.contains("0 of"), "{}", r.stderr);
}

/// An oracle row that names a proved function but a declaration verification did not report
/// could be credited to the wrong proof: the run gives no result (exit 3).
#[cfg(unix)]
#[test]
fn oracle_rows_must_match_declarations() {
    if z3_missing() {
        return;
    }
    // moves every declaration the oracle reports one line down
    let skew = shim(
        "skew",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -E 's/(\"decl\":\"[^\"]*:)([0-9]+):/\\1999\\2:/g'",
    );
    let r = original(
        "examples/Counter.sol",
        &[
            ("SOLAR_VERIFY_MUTATE_ORACLE", skew.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("a declaration verification did not report"), "{}", r.stdout);
}

/// A proof whose postconditions the solver leaves undecided in every sample was not exercised.
#[test]
fn undecided_postconditions_are_no_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/undecided.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("Undecided.bump ("), "{}", r.stderr);
    assert!(!r.stderr.contains("Undecided.g ("), "{}", r.stderr);
}

/// Rows from an oracle that crashed after printing them are no result: exit 3.
#[cfg(unix)]
#[test]
fn rows_from_a_crashed_oracle_are_unchecked() {
    if z3_missing() {
        return;
    }
    // a panic, an error, a kill: every status but the spec check's own verdicts (0 held, 1
    // violated, 4 not exercised)
    for (name, end) in [("panic", "exit 101"), ("error", "exit 2"), ("kill", "kill -9 $$")] {
        let crash = shim(
            &format!("oracle-{name}-after-rows"),
            &format!("\"$SOLAR_VERIFY_REAL\" \"$@\"; {end}"),
        );
        let r = original(
            "examples/Counter.sol",
            &[
                ("SOLAR_VERIFY_MUTATE_ORACLE", crash.to_str().unwrap()),
                ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
            ],
        );
        assert_eq!(r.code, Some(3), "{name}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.starts_with("unchecked    original"), "{name}\n{}", r.stdout);
    }
}

/// A proof whose only spec is a succeeds-if no sample satisfies was not exercised: exit 4.
#[test]
fn unestablished_succeeds_if_is_no_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/succeeds_only.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("SucceedsOnly.pick ("), "{}", r.stderr);
    assert!(!r.stderr.contains("SucceedsOnly.g ("), "{}", r.stderr);
}

/// An oracle whose exit status is not the verdict its rows show gives no result: rows that call
/// for 0 with exit 1, and an empty report with exit 0, on the original or only on mutants.
#[cfg(unix)]
#[test]
fn oracle_status_must_match_rows() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    for (name, body) in [
        ("claims-violation", "\"$SOLAR_VERIFY_REAL\" \"$@\"; exit 1".to_string()),
        ("empty-success", "echo 'JSON []'; exit 0".to_string()),
        (
            "empty-success-mutants",
            "case \"$*\" in *orig-*) exec \"$SOLAR_VERIFY_REAL\" \"$@\";; esac; echo 'JSON []'; exit 0"
                .to_string(),
        ),
    ] {
        let oracle = shim(&format!("oracle-{name}"), &body);
        let r = original(
            "examples/Counter.sol",
            &[("SOLAR_VERIFY_MUTATE_ORACLE", oracle.to_str().unwrap()), real],
        );
        assert_eq!(r.code, Some(3), "{name}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains("unchecked"), "{name}\n{}", r.stdout);
    }
}

/// A succeeds-if that a succeeds-to-here statement limits is never evidence: no sample observes
/// that the call reached the marker.
#[test]
fn succeeds_to_here_is_no_evidence() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/partial.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("PartialLive.stop ("), "{}", r.stderr);
    assert!(!r.stderr.contains("PartialLive.g ("), "{}", r.stderr);
}

/// A trusted contract whose spec check held only vacuously discharges nothing: a proof resting
/// on it is conditional, not a false proof.
#[test]
fn vacuous_trusted_check_discharges_nothing() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/trusted_vacuous.sol", &[]);
    assert!(r.stdout.starts_with("conditional  original"), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("conditional in TrustedVacuous.f ("), "{}", r.stdout);
    assert!(!r.stdout.contains("FALSE PROOF"), "{}", r.stdout);
}

/// A row that contradicts itself (violated, with no violation) gives no result, even when the
/// oracle's status agrees with the rows taken together.
#[cfg(unix)]
#[test]
fn self_contradicting_rows_are_unchecked() {
    if z3_missing() {
        return;
    }
    let lie = shim(
        "oracle-row-lie",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e '0,/\"status\":\"held\"/s//\"status\":\"violated\"/'; exit 1",
    );
    let r = original(
        "examples/Counter.sol",
        &[
            ("SOLAR_VERIFY_MUTATE_ORACLE", lie.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("contradicts itself"), "{}", r.stdout);
}

/// A spec that does not parse fails the spec check (exit 2) instead of leaving coverage.
#[test]
fn spec_check_fails_on_spec_errors() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-spec-error-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("SpecError.sol");
    std::fs::write(
        &f,
        "contract SpecError {\n    /// @custom:ensures result == x\n    function ok(uint8 x) public pure returns (uint256 result) { result = x; }\n    /// @custom:ensures result ==\n    function bad(uint8 x) public pure returns (uint256 result) { result = x; }\n}\n",
    )
    .unwrap();
    let r = run(&["--spec-check-all", "--spec-check-runs", "16", f.to_str().unwrap()], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("errors in the files' sources or specs"), "{}", r.stderr);
}

/// A spec error fails the spec check before any verdict or row: exit 2, not the violation's 1.
#[test]
fn spec_error_beats_violation() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--json",
            "--spec-check-runs",
            "16",
            "tests/soundness/spec_error_violated.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(!r.stdout.contains("JSON "), "{}", r.stdout);
}

/// A spec the lexer rejects part of: the oracle refuses the file, and verification refuses the
/// spec rather than prove the recovered expression, so the original proves nothing and the run
/// gives no result instead of passing.
#[test]
fn lexer_errors_leave_the_run_unchecked() {
    if z3_missing() {
        return;
    }
    let r = run(
        &["--spec-check-all", "--spec-check-runs", "16", "tests/soundness/lexer_error.sol"],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    let r = original("tests/soundness/lexer_error.sol", &[]);
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("unproved     original (0 proved"), "{}", r.stdout);
    assert!(r.stderr.contains("no oracle evidence: the original proves nothing"), "{}", r.stderr);
}

/// Every proof has exactly one oracle row: a duplicated or a missing proved row gives no result.
#[cfg(unix)]
#[test]
fn one_row_per_proof() {
    if z3_missing() {
        return;
    }
    let edit = |name: &str, py: &str| {
        shim(
            name,
            &format!(
                "out=$(\"$SOLAR_VERIFY_REAL\" \"$@\"); code=$?; printf '%s\\n' \"$out\" | python3 -c '{py}'; exit $code"
            ),
        )
    };
    let read = "import json,sys\nfor l in sys.stdin.read().splitlines():\n    if not l.startswith(\"JSON \"):\n        print(l); continue\n    rows = json.loads(l[5:]); p = [r for r in rows if r[\"kind\"] == \"proved\" and r[\"status\"] == \"held\"]\n";
    let dup = edit(
        "oracle-dup-row",
        &format!("{read}    rows.append(p[0])\n    print(\"JSON \" + json.dumps(rows))"),
    );
    let drop = edit(
        "oracle-drop-row",
        &format!("{read}    rows.remove(p[0])\n    print(\"JSON \" + json.dumps(rows))"),
    );
    for (name, oracle) in [("dup", dup), ("drop", drop)] {
        let r = original(
            "examples/Counter.sol",
            &[
                ("SOLAR_VERIFY_MUTATE_ORACLE", oracle.to_str().unwrap()),
                ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
            ],
        );
        assert_eq!(r.code, Some(3), "{name}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.contains("which needs exactly one"), "{name}\n{}", r.stdout);
    }
}

/// A second JSON report, from the oracle or from verification, leaves neither believable.
#[cfg(unix)]
#[test]
fn second_report_leaves_the_run_unchecked() {
    if z3_missing() {
        return;
    }
    let two =
        shim("two-reports", "\"$SOLAR_VERIFY_REAL\" \"$@\"; code=$?; echo 'JSON []'; exit $code");
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let r = original(
        "examples/Counter.sol",
        &[("SOLAR_VERIFY_MUTATE_ORACLE", two.to_str().unwrap()), real],
    );
    assert_eq!(r.code, Some(3), "oracle\n{}\n{}", r.stdout, r.stderr);
    let r = original(
        "examples/Counter.sol",
        &[("SOLAR_VERIFY_MUTATE_VERIFIER", two.to_str().unwrap()), real],
    );
    assert_eq!(r.code, Some(3), "verifier\n{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("more than one JSON report"), "{}", r.stderr);
}

/// Each file needs a target: one that passes doesn't stand in for one with nothing to test.
#[test]
fn every_file_needs_a_target() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--spec-check-runs",
            "16",
            "examples/Counter.sol",
            "tests/soundness/no_target.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(4), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("no_target.sol"), "{}", r.stderr);
}

/// A spec error in any file fails the check before a single verdict is printed.
#[test]
fn spec_error_anywhere_prints_no_verdict() {
    if z3_missing() {
        return;
    }
    let r = run(
        &[
            "--spec-check-all",
            "--spec-check-runs",
            "16",
            "examples/Counter.sol",
            "tests/soundness/spec_error_violated.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(!r.stdout.contains('\u{2714}') && !r.stdout.contains('\u{2718}'), "{}", r.stdout);
}

/// Workers that crash (here, none can start z3) leave no report: exit 3, not "0 verified".
#[test]
fn crashed_workers_fail() {
    let r = run(
        &["--jobs", "2", "--json", "examples/Counter.sol"],
        &[("SOLAR_VERIFY_Z3", "/nonexistent/z3")],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("gave no usable report"), "{}", r.stderr);
}

/// A worker report that is doubled or about another function is refused; control: the real
/// workers' reports merge.
#[cfg(unix)]
#[test]
fn broken_worker_reports_fail() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let twice =
        shim("worker-twice", "\"$SOLAR_VERIFY_REAL\" \"$@\"; code=$?; echo 'JSON []'; exit $code");
    let other = shim(
        "worker-other",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e 's/\"fn\":\"Counter\\.[a-z]*\"/\"fn\":\"Counter.other\"/'",
    );
    for (name, worker) in [("twice", twice), ("other", other)] {
        let r = run(
            &["--jobs", "2", "--json", "examples/Counter.sol"],
            &[("SOLAR_VERIFY_WORKER", worker.to_str().unwrap()), real],
        );
        assert_eq!(r.code, Some(3), "{name}\n{}\n{}", r.stdout, r.stderr);
    }
    let r = run(&["--jobs", "2", "--json", "examples/Counter.sol"], &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("\"fn\":\"Counter.increment\""), "{}", r.stdout);
}

/// Mutants are read as standing at the original's path: two would share one source.
#[test]
fn mutant_of_takes_one_file() {
    let r = run(
        &[
            "--json",
            "--mutant-of",
            "examples/Counter.sol",
            "examples/Counter.sol",
            "examples/Token.sol",
        ],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("takes exactly one file"), "{}", r.stderr);
}

/// An error in a file's source fails the spec check (exit 2) before any verdict, though the
/// parser recovers past it.
#[test]
fn source_errors_fail_the_spec_check() {
    if z3_missing() {
        return;
    }
    let r = run(
        &["--spec-check-all", "--spec-check-runs", "16", "tests/soundness/source_lex.sol"],
        &[],
    );
    assert_eq!(r.code, Some(2), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("has parse errors"), "{}", r.stderr);
    assert!(!r.stdout.contains('\u{2714}') && !r.stdout.contains('\u{2718}'), "{}", r.stdout);
}

/// Worker reports that contradict themselves, name another source, or miss or double a
/// declaration fail the run (exit 3); control: the real workers pass.
#[cfg(unix)]
#[test]
fn worker_report_must_tell_one_story() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let cases: [(&str, &str, &str); 5] = [
        (
            "status",
            r#""$SOLAR_VERIFY_REAL" "$@" | sed -e 's/"status":"verified"/"status":"failed"/'"#,
            "verified of",
        ),
        (
            "file",
            r#""$SOLAR_VERIFY_REAL" "$@" | sed -e 's/"file":"[^"]*"/"file":"other.sol"/'"#,
            "in other.sol",
        ),
        ("empty", r#""$SOLAR_VERIFY_REAL" "$@" | sed -e 's/^JSON .*/JSON []/'"#, "rows for"),
        (
            "double",
            r#""$SOLAR_VERIFY_REAL" "$@" | sed -E 's/^JSON \[(.*)\]$/JSON [\1,\1]/'"#,
            "rows for",
        ),
        ("exit", r#""$SOLAR_VERIFY_REAL" "$@"; exit 1"#, "exited Some(1) with 0 errors"),
    ];
    for (name, body, what) in cases {
        let worker = shim(&format!("worker-story-{name}"), body);
        let (code, out, err) = jobs(&[("SOLAR_VERIFY_WORKER", worker.to_str().unwrap()), real]);
        assert_eq!(code, Some(3), "{name}\n{out}\n{err}");
        assert!(err.contains(what), "{name}: want {what:?}\n{err}");
    }
    let (code, out, err) = jobs(&[]);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// The spec check samples the text it parsed, never the path read again: a mutant served
/// through a pipe gives a body that keeps its ensures the first time and one that breaks it
/// after. Reading it again would test the second.
#[cfg(unix)]
#[test]
fn spec_check_samples_what_it_parsed() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-snapshot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let good = "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.0;\n\ncontract Snap {\n    /// @custom:trusted\n    /// @custom:ensures result == x\n    function f(uint8 x) public pure returns (uint256 result) {\n        result = x;\n    }\n}\n";
    let (a, b, pipe) = (dir.join("A.sol"), dir.join("B.sol"), dir.join("M.sol"));
    std::fs::write(&a, good).unwrap();
    std::fs::write(&b, good.replace("result = x;", "result = 7;")).unwrap();
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    // the good text once, then, after the reader has seen its end, the bad one on every later
    // open: without the pause the next write could join the first read
    let mut writer = Command::new("sh")
        .arg("-c")
        .arg(r#"cat "$1" > "$3"; sleep 2; while :; do cat "$2" > "$3"; sleep 1; done"#)
        .args(["sh", a.to_str().unwrap(), b.to_str().unwrap(), pipe.to_str().unwrap()])
        .spawn()
        .unwrap();
    let (code, out, err) = spec_check_mutant(a.to_str().unwrap(), pipe.to_str().unwrap());
    let _ = writer.kill();
    let _ = writer.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!out.contains('\u{2718}'), "{out}\n{err}");
    assert!(out.contains("\u{2714} Snap.f"), "{out}\n{err}");
    assert_ne!(code, Some(1), "{out}\n{err}");
}

fn jobs(env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let r = run(&["--jobs", "2", "--json", "examples/Counter.sol"], env);
    (r.code, r.stdout, r.stderr)
}

fn spec_check_mutant(original: &str, mutant: &str) -> (Option<i32>, String, String) {
    let r =
        run(&["--spec-check-all", "--spec-check-runs", "16", "--mutant-of", original, mutant], &[]);
    (r.code, r.stdout, r.stderr)
}

/// A worker's results line must read exactly as verification writes it, every row status must be
/// one verification writes, and the rows must cover each overload once: each of these broken
/// reports fails --jobs (exit 3).
#[cfg(unix)]
#[test]
fn worker_reports_are_exact() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let summary = shim(
        "worker-summary",
        r#""$SOLAR_VERIFY_REAL" "$@" | sed -e 's/^verification results:: \([0-9]*\) verified, 0 errors$/verification results:: \1 verified, 0 errors (all)/'"#,
    );
    let maybe = shim(
        "worker-maybe",
        r#"out=$("$SOLAR_VERIFY_REAL" "$@"); printf '%s\n' "$out" | sed -e 's/"status":"verified"/"status":"maybe"/' -e 's/^verification results:: 1 verified, 0 errors$/verification results:: 0 verified, 1 errors/'; exit 1"#,
    );
    for (name, worker, what) in
        [("summary", &summary, "unreadable results line"), ("maybe", &maybe, "unknown variant")]
    {
        let (code, out, err) = vrun(
            &["--jobs", "2", "--json", "examples/Counter.sol"],
            &[("SOLAR_VERIFY_WORKER", worker.to_str().unwrap()), real],
        );
        assert_eq!(code, Some(3), "{name}\n{out}\n{err}");
        assert!(err.contains(what), "{name}: want {what:?}\n{err}");
    }
    // the first overload's row in place of every row: one overload doubled, the other missing
    let same = shim(
        "worker-same-overload",
        r#"out=$("$SOLAR_VERIFY_REAL" "$@"); code=$?; printf '%s\n' "$out" | python3 -c '
import json, sys
for l in sys.stdin.read().splitlines():
    if l.startswith("JSON "):
        rows = json.loads(l[5:])
        print("JSON " + json.dumps([rows[0] for _ in rows], separators=(",", ":")))
    else:
        print(l)'; exit $code"#,
    );
    let dir = std::env::temp_dir().join(format!("solar-verify-overload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ov = dir.join("Ov.sol");
    std::fs::write(
        &ov,
        "contract Ov {\n    /// @custom:ensures result == x\n    function f(uint256 x) external pure returns (uint256 result) {\n        result = x;\n    }\n\n    /// @custom:ensures result == 1\n    function f(int256) external pure returns (uint256 result) {\n        result = 1;\n    }\n}\n",
    )
    .unwrap();
    let ov = ov.to_str().unwrap();
    let (code, out, err) = vrun(
        &["--jobs", "2", "--json", ov],
        &[("SOLAR_VERIFY_WORKER", same.to_str().unwrap()), real],
    );
    assert_eq!(code, Some(3), "{out}\n{err}");
    assert!(err.contains("but its declarations are"), "{err}");
    // control: both overloads, each reported once
    let (code, out, err) = vrun(&["--jobs", "2", "--json", ov], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// The harness is compiled from text, so a file that imports others would have them read again
/// from disk: such a file is not tested (exit 4).
#[test]
fn imported_files_are_not_tested() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-imports-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join("Lib.sol");
    std::fs::write(
        &lib,
        "library Lib {\n    function id(uint8 x) internal pure returns (uint256) {\n        return x;\n    }\n}\n",
    )
    .unwrap();
    let main = dir.join("Main.sol");
    std::fs::write(
        &main,
        format!(
            "import \"{}\";\n\ncontract Main {{\n    /// @custom:trusted\n    /// @custom:ensures result == x\n    function f(uint8 x) public pure returns (uint256 result) {{\n        result = Lib.id(x);\n    }}\n}}\n",
            lib.display()
        ),
    )
    .unwrap();
    let (code, out, err) =
        vrun(&["--spec-check", "--spec-check-runs", "16", main.to_str().unwrap()], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(4), "{out}\n{err}");
    assert!(out.contains("it imports other files"), "{out}");
}

fn vrun(args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let r = run(args, env);
    (r.code, r.stdout, r.stderr)
}

/// Each --jobs worker verifies the bytes its parent checked, dependencies included: a file or
/// an import changed after the parent read it fails the run (exit 3), as does a worker that does
/// not report what it loaded. Control: unchanged sources pass.
#[cfg(unix)]
#[test]
fn workers_verify_the_parents_bytes() {
    if z3_missing() {
        return;
    }
    let real = ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify"));
    let lib = "library L {\n    /// @custom:ensures result == x\n    function id(uint8 x) internal pure returns (uint256 result) {\n        result = x;\n    }\n}\n";
    let root = "import \"./L.sol\";\n\ncontract C {\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {\n        result = L.id(x);\n    }\n}\n";
    let cases = [
        (
            "edit-root",
            r#"sed -i 's/result = L.id(x);/result = L.id(x) ;/' "$PROBE_DIR/C.sol"; exec "$SOLAR_VERIFY_REAL" "$@""#,
            "the sources changed",
        ),
        (
            "edit-dep",
            r#"sed -i 's/result = x;/result = x ;/' "$PROBE_DIR/L.sol"; exec "$SOLAR_VERIFY_REAL" "$@""#,
            "the sources changed",
        ),
        (
            "no-sources",
            r#""$SOLAR_VERIFY_REAL" "$@" | grep -v '^SOURCES '"#,
            "but the parent checked",
        ),
        ("control", r#"exec "$SOLAR_VERIFY_REAL" "$@""#, ""),
    ];
    for (name, body, what) in cases {
        let dir =
            std::env::temp_dir().join(format!("solar-verify-bytes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("L.sol"), lib).unwrap();
        std::fs::write(dir.join("C.sol"), root).unwrap();
        let worker = shim(&format!("worker-bytes-{name}"), body);
        let c = dir.join("C.sol");
        let (code, out, err) = vrun(
            &["--jobs", "2", "--json", c.to_str().unwrap()],
            &[
                ("SOLAR_VERIFY_WORKER", worker.to_str().unwrap()),
                ("PROBE_DIR", dir.to_str().unwrap()),
                real,
            ],
        );
        let _ = std::fs::remove_dir_all(&dir);
        if name == "control" {
            assert_eq!(code, Some(0), "{name}\n{out}\n{err}");
        } else {
            assert_eq!(code, Some(3), "{name}\n{out}\n{err}");
            assert!(err.contains(what), "{name}: want {what:?}\n{err}");
        }
    }
}

/// Semantic analysis resolves imports again; a source it reads that the checked program does
/// not hold (a test stands one in) stops the run (exit 2). Control: without it, the file verifies.
#[test]
fn analysis_reads_only_the_checked_sources() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-hir-extra-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("M.sol");
    std::fs::write(
        &main,
        "contract M {\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {\n        result = x;\n    }\n}\n",
    )
    .unwrap();
    let extra = dir.join("X.sol");
    std::fs::write(&extra, "library X {\n    function one() internal pure returns (uint256) {\n        return 1;\n    }\n}\n").unwrap();
    let m = main.to_str().unwrap();
    let (code, out, err) =
        vrun(&["--json", m], &[("SOLAR_VERIFY_HIR_EXTRA", extra.to_str().unwrap())]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("semantic analysis read 1 sources besides the ones checked"), "{err}");
    let (code, out, err) = vrun(&["--json", m], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// The source digest names files as the source map keys them, so a parent that loaded several
/// files with an include path and a worker that loads one agree on unchanged inputs.
#[test]
fn several_files_with_include_paths_agree() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-multi-inc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("inc")).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("inc/L.sol"),
        "library L {\n    function id(uint8 x) internal pure returns (uint256) {\n        return x;\n    }\n}\n",
    )
    .unwrap();
    for n in ["A", "B"] {
        std::fs::write(
            dir.join(format!("src/{n}.sol")),
            format!("import \"L.sol\";\n\ncontract {n} {{\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {{\n        result = L.id(x);\n    }}\n}}\n"),
        )
        .unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--jobs", "2", "--json", "-I", "../inc", "A.sol", "../src/B.sol"])
        .current_dir(dir.join("src"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{out}\n{err}");
    assert!(out.contains("verification results:: 4 verified, 0 errors"), "{out}");
}

/// The parser may report an error and still return a tree: a source with a stray token the lexer
/// rejects is refused (exit 2), not verified from the recovered tree.
#[test]
fn parse_errors_refuse_the_file() {
    let dir = std::env::temp_dir().join(format!("solar-verify-parse-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("P.sol");
    std::fs::write(
        &f,
        "contract P {\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {\n        result = x; #\n    }\n}\n",
    )
    .unwrap();
    let (code, out, err) = vrun(&["--json", "--dry-run", f.to_str().unwrap()], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("has parse errors"), "{err}");
    assert!(!out.contains("\"status\":\"verified\""), "{out}");
}

/// Semantic analysis must read exactly the checked root's import graph. A source already in the
/// shared source map, another root's, standing in as one the analysis reads (a test knob), does
/// not grow the map but is refused (exit 2). Control: the same two roots verify without it.
#[test]
fn analysis_reads_only_this_roots_graph() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-graph-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for n in ["A", "B"] {
        std::fs::write(
            dir.join(format!("{n}.sol")),
            format!("contract {n} {{\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {{\n        result = x;\n    }}\n}}\n"),
        )
        .unwrap();
    }
    let (a, b) = (dir.join("A.sol"), dir.join("B.sol"));
    let args = ["--json", b.to_str().unwrap(), a.to_str().unwrap()];
    let (code, out, err) = vrun(&args, &[("SOLAR_VERIFY_HIR_EXTRA", b.to_str().unwrap())]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("did not read the checked sources"), "{err}");
    let (code, out, err) = vrun(&args, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// Two directives of one file that trade targets keep every file and every pair of files, but
/// not the program: semantic analysis must bind each directive as checked (exit 2), and a --jobs
/// worker that loads the traded bindings is refused by the digest (exit 3). SOLAR_VERIFY_GRAPH_SWAP
/// stands in for the trade. Control: without it, both pass.
#[cfg(unix)]
#[test]
fn import_bindings_are_bound() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-bindings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("L1.sol"), "library L1 {\n    function one() internal pure returns (uint256) {\n        return 1;\n    }\n}\n").unwrap();
    std::fs::write(dir.join("L2.sol"), "library L2 {\n    function two() internal pure returns (uint256) {\n        return 2;\n    }\n}\n").unwrap();
    std::fs::write(
        dir.join("R.sol"),
        "import \"./L1.sol\";\nimport \"./L2.sol\";\n\ncontract R {\n    /// @custom:ensures result == x\n    function f(uint8 x) external pure returns (uint256 result) {\n        result = x;\n    }\n}\n",
    )
    .unwrap();
    let r = dir.join("R.sol");
    let r = r.to_str().unwrap();
    let (code, out, err) = vrun(&["--json", r], &[("SOLAR_VERIFY_GRAPH_SWAP", "1")]);
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("its import bindings"), "{err}");
    let swap = shim("worker-swap", r#"SOLAR_VERIFY_GRAPH_SWAP=1 exec "$SOLAR_VERIFY_REAL" "$@""#);
    let (code, out, err) = vrun(
        &["--jobs", "2", "--json", r],
        &[
            ("SOLAR_VERIFY_WORKER", swap.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(code, Some(3), "{out}\n{err}");
    assert!(err.contains("the sources changed since the parent read them"), "{err}");
    let (code, out, err) = vrun(&["--json", r], &[]);
    assert_eq!(code, Some(0), "{out}\n{err}");
    let (code, out, err) = vrun(&["--jobs", "2", "--json", r], &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, Some(0), "{out}\n{err}");
}

/// A spec with a character of several bytes is mutated around it: the run plans and judges its
/// mutants rather than stopping. Before, planning sliced the spec inside `é` and the run aborted
/// before any verdict.
#[test]
fn multibyte_spec_text_is_mutated() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/utf8_spec.sol", &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(!r.stderr.contains("panicked"), "{}", r.stderr);
    assert!(r.stdout.contains("Utf8.ok SNEG line 7: `result == x // é`"), "{}", r.stdout);
    assert!(r.stdout.contains("refused      Utf8.ok SDL line 9"), "{}", r.stdout);
    assert!(r.stdout.contains("0 crashed; 2 mutants"), "{}", r.stdout);
}

const SHIFTED: &[&str] =
    &["mutate", "--soundness", "--ops", "SHB", "--per-fn", "4", "--runs", "64", "--seed", "1"];

/// A mutant that adds lines moves every later declaration: its rows are read back at the
/// original's lines, so the original's own violation below the edit is not the mutant's. Before,
/// `B.t`'s violation at its moved line looked new and credited the shadow as refused. The file
/// is named alike however it is given: rows name it relative to the working directory, so an
/// absolute path once left them unread and brought the false credit back, and `./` once named
/// the mutant apart from the original and left the mutant unchecked.
#[test]
fn moved_declarations_keep_their_original_keys() {
    if z3_missing() {
        return;
    }
    let rel = "tests/soundness/shifted_lines.sol";
    let dot = format!("./{rel}");
    let abs = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    for file in [rel, dot.as_str(), abs.as_str()] {
        let r = run(&[SHIFTED, &[file]].concat(), &[]);
        // `A.h` has no spec for the oracle to exercise, so the run gives no result
        assert_eq!(r.code, Some(4), "{file}\n{}\n{}", r.stdout, r.stderr);
        assert!(r.stdout.starts_with("refused      original"), "{file}\n{}", r.stdout);
        assert!(r.stdout.contains("\nuntested     A SHB line 6: `` -> "), "{file}\n{}", r.stdout);
        assert!(!r.stdout.contains("refused      A SHB"), "{file}\n{}", r.stdout);
        assert!(!r.stdout.contains("lost 1, gained 1"), "{file}\n{}", r.stdout);
    }
}

/// A mutant is named as the original is, however the original's path is spelled: verifying a
/// copy as a mutant of `./F` gives the keys verifying `F` gives.
#[test]
fn mutants_are_named_as_their_original() {
    let rel = "tests/soundness/shifted_lines.sol";
    let copy = std::env::temp_dir().join(format!("solar-verify-named-{}.sol", std::process::id()));
    std::fs::copy(rel, &copy).unwrap();
    let decls = |r: &Run| -> Vec<String> {
        let json = r.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("rows");
        let rows: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        rows.iter().map(|r| r["decl"].as_str().unwrap().to_string()).collect()
    };
    let plain = run(&["--json", "--dry-run", rel], &[]);
    let dotted = run(
        &["--json", "--dry-run", "--mutant-of", &format!("./{rel}"), copy.to_str().unwrap()],
        &[],
    );
    let _ = std::fs::remove_file(&copy);
    let want = decls(&plain);
    // nothing compared is no check: the file has declarations, all named by `rel`
    assert!(want.len() == 3 && want.iter().all(|d| d.starts_with(&format!("{rel}:"))), "{want:?}");
    assert_eq!(decls(&dotted), want);
}

/// A check instrumented into a function's body moves a later declaration on its line in the file
/// the oracle reads: its rows are read back through the recorded insertions, so both runs name
/// `C.later` alike and its mutants are judged. Before, every run was unchecked on the mismatch.
#[test]
fn instrumented_columns_keep_their_keys() {
    if z3_missing() {
        return;
    }
    let r = original("tests/soundness/instrumented_columns.sol", &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.starts_with("unwitnessed  original (3 proved, 3 tested)"), "{}", r.stdout);
    assert!(r.stdout.contains("refused      C.later AOR line 9"), "{}", r.stdout);
    assert!(
        r.stdout.contains("0 unchecked, 0 untested, 0 stillborn, 0 crashed; 4 mutants"),
        "{}",
        r.stdout
    );
}

/// Rows of which none names the mutated file cannot be read back at the original's positions:
/// such a mutant gives no result. A verifier that names the file otherwise shows it.
#[cfg(unix)]
#[test]
fn rows_not_naming_the_file_leave_the_mutant_unchecked() {
    if z3_missing() {
        return;
    }
    let rename = shim(
        "rename-decl-file",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed 's#\"decl\":\"tests/soundness/shifted_lines.sol:#\"decl\":\"elsewhere.sol:#g'",
    );
    let r = run(
        &[SHIFTED, &["tests/soundness/shifted_lines.sol"]].concat(),
        &[
            ("SOLAR_VERIFY_MUTATE_VERIFIER", rename.to_str().unwrap()),
            ("SOLAR_VERIFY_REAL", env!("CARGO_BIN_EXE_solar-verify")),
        ],
    );
    assert_eq!(r.code, Some(3), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("unchecked    A SHB line 6: `` -> "), "{}", r.stdout);
    assert!(
        r.stdout.contains("(no verification row names tests/soundness/shifted_lines.sol"),
        "{}",
        r.stdout
    );
    assert!(!r.stdout.contains("refused      A SHB"), "{}", r.stdout);
}
