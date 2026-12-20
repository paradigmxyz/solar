//! Tests of the `solar-verify` binary.
//!
//! The snapshot tests need no solver: they run `--dry-run`, `--instrument` or `mutate --list` and
//! pin the frontend's diagnostics, the SMT-LIB obligations of a function, the instrumented source
//! and the mutants drawn for a file.
//!
//! The other tests need z3 and are skipped, with a message on stderr, when it is missing (set
//! `SOLAR_VERIFY_Z3`, or `SOLAR_VERIFY_REQUIRE_Z3=1` to fail instead). In each case file every
//! function named `ok_*` must verify and every `bad_*` must fail with a definite verdict: a
//! counterexample or an unsupported construct, not an unknown from the solver. `// expect: text`
//! comments right above a function pin text in its diagnostics; `// expect: solver returned
//! unknown` is the one way to accept an unknown, for claims the solver cannot refute. A leading
//! `// args: ...` line passes more arguments, such as import remappings.
#![allow(unused_crate_dependencies)]
#![allow(clippy::disallowed_methods)] // The tests read their Solidity sources directly.

use snapbox::{assert_data_eq, file};
use std::{collections::BTreeMap, path::Path, process::Command};

/// Per-query solver timeout in milliseconds.
const TIMEOUT: &str = "5000";

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run_verifier(args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    }
}

/// `s` ending in exactly one newline, as snapshot files do.
fn tidy(s: &str) -> String {
    format!("{}\n", s.trim_end())
}

/// The diagnostics (errors, warnings, notes) that name function `name`.
fn blocks_of(stderr: &str, name: &str) -> String {
    let mut blocks: Vec<String> = vec![];
    for l in stderr.lines() {
        if l.starts_with("error") || l.starts_with("warning") || l.starts_with("note") {
            blocks.push(String::new());
        }
        if let Some(b) = blocks.last_mut() {
            b.push_str(l);
            b.push('\n');
        }
    }
    let note = format!(".{name}");
    let header = format!(".{name}: ");
    blocks
        .into_iter()
        .filter(|b| {
            b.lines().next().is_some_and(|h| h.contains(&header))
                || b.lines().any(|l| {
                    l.split_once("note: in ").is_some_and(|(_, f)| f.trim_end().ends_with(&note))
                })
        })
        .collect()
}

/// One function's row of the `--json` output, as the verifier writes it (a closed schema).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // every field of the row is parsed; tests read some of them
struct Row {
    file: String,
    #[serde(rename = "fn")]
    func: String,
    decl: String,
    status: String,
    ms: u64,
    checks: u64,
    msgs: Vec<String>,
    sig: String,
    obligations: Vec<Obligation>,
}

/// One obligation of a `--json` row.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Obligation {
    id: String,
    kind: String,
    spec: Option<String>,
}

/// The rows of a `--json` run's output.
fn rows(stdout: &str) -> Vec<Row> {
    let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    serde_json::from_str(json).expect("bad JSON line")
}

/// Each function's signature in a `--dry-run --json` run of `file`, to its obligations'
/// (id, kind, spec), sorted.
fn obligation_ids(file: &str) -> BTreeMap<String, Vec<(String, String, Option<String>)>> {
    let run = run_verifier(&["--dry-run", "--json", file]);
    let mut out = BTreeMap::new();
    for row in rows(&run.stdout) {
        assert_eq!(row.msgs.len(), row.obligations.len(), "{file}: {}", row.sig);
        let mut v: Vec<_> = row.obligations.into_iter().map(|o| (o.id, o.kind, o.spec)).collect();
        v.sort();
        assert!(out.insert(row.sig, v).is_none(), "{file}: two rows of one signature");
    }
    out
}

/// `fn -> status` from `--json` output.
fn statuses(stdout: &str) -> BTreeMap<String, Vec<String>> {
    let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let mut out = BTreeMap::<String, Vec<String>>::new();
    for row in rows {
        let name = row.func.as_str().rsplit('.').next().unwrap().to_string();
        out.entry(name).or_default().push(row.status.as_str().to_string());
    }
    out
}

/// `fn -> status` (by `Contract.fn`) and stderr of `file` in name mode (`SOLAR_VERIFY_NO_HIR`),
/// where types are keyed by name.
fn name_mode(file: &str) -> (BTreeMap<String, String>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--json", "--timeout", TIMEOUT, file])
        .env("NO_COLOR", "1")
        .env("SOLAR_VERIFY_NO_HIR", "1")
        .output()
        .expect("run solar-verify");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).unwrap_or("[]");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got =
        rows.iter().map(|r| (r.func.as_str().to_string(), r.status.as_str().to_string())).collect();
    (got, stderr)
}

/// In name mode, each of `fns` (`Contract.fn`) of `file` is refused, saying `why`.
fn name_mode_refuses(file: &str, fns: &[&str], why: &str) {
    let (got, stderr) = name_mode(file);
    for f in fns {
        assert_eq!(got.get(*f).map(String::as_str), Some("unsupported"), "{f}\n{stderr}");
    }
    assert!(stderr.contains(why), "missing `{why}`\n{stderr}");
}

fn check(file: &str) {
    if z3_missing() {
        return;
    }
    let src = std::fs::read_to_string(file).unwrap();
    let extra: Vec<&str> = src
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("// args:"))
        .map(|args| args.split_whitespace().collect())
        .unwrap_or_default();
    let run = |flags: &[&str]| {
        let mut args = vec!["--json", "--timeout", TIMEOUT];
        args.extend(flags);
        args.extend(&extra);
        args.push(file);
        run_verifier(&args)
    };
    // Every proof here takes well under a second; the timeout bounds the queries a case expects
    // the solver to give up on.
    let plain = run(&[]);
    let strict = src.contains("strict_only").then(|| run(&["--strict"]));
    let mut problems = vec![];
    let lines: Vec<&str> = src.lines().collect();
    for (ln, line) in lines.iter().enumerate() {
        let Some(pos) = line.find("function ") else { continue };
        let name: String =
            line[pos + 9..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let mut expects = vec![];
        let mut k = ln;
        while k > 0 && lines[k - 1].trim_start().starts_with("//") {
            k -= 1;
            if let Some(want) = lines[k].trim_start().strip_prefix("// expect:") {
                expects.push(want.trim());
            }
        }
        let want_ok = name.starts_with("ok_");
        // A function with `// expect:` lines must fail, whatever its name (an implementation
        // keeps its interface's name).
        if !want_ok && !name.starts_with("bad_") && expects.is_empty() {
            continue;
        }
        let run = if name.contains("strict_only") { strict.as_ref().unwrap() } else { &plain };
        let st = statuses(&run.stdout).remove(&name).unwrap_or_default();
        let ok = if want_ok {
            !st.is_empty() && st.iter().all(|s| s == "verified")
        } else {
            // Unknown counts only where the test says so, by expecting it.
            let unknown_ok = expects.iter().any(|e| e.contains("solver returned unknown"));
            st.iter().any(|s| s == "failed" || s == "unsupported" || unknown_ok && s == "unknown")
        };
        if !ok {
            let want = if want_ok { "verified" } else { "a definite failure" };
            problems.push(format!("{name}: expected {want}, got {st:?}"));
        }
        let blocks = blocks_of(&run.stderr, &name);
        for want in expects {
            if !blocks.contains(want) {
                problems.push(format!("{name}: output does not say `{want}`"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{file}:\n{}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        problems.join("\n"),
        plain.stdout,
        plain.stderr
    );
}

/// Whether z3 is missing, in which case the calling test is skipped.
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

#[test]
fn spec_errors() {
    let run = run_verifier(&["--dry-run", "tests/snapshots/spec_errors.sol"]);
    assert_data_eq!(tidy(&run.stdout), file!["snapshots/spec_errors.stdout"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/spec_errors.stderr"]);
}

/// Ghost code that is not erasable: one error per broken non-interference rule, and nothing is
/// verified.
#[test]
fn ghost_errors() {
    let run = run_verifier(&["--dry-run", "tests/snapshots/ghost_errors.sol"]);
    assert_data_eq!(tidy(&run.stdout), file!["snapshots/ghost_errors.stdout"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/ghost_errors.stderr"]);
}

#[test]
fn smt_obligations() {
    let out = std::env::temp_dir()
        .join(format!("solar-verify-counter-increment-{}.smt2", std::process::id()));
    let out_s = out.to_str().unwrap();
    let run = run_verifier(&[
        "--dry-run",
        "--only",
        "Counter.increment",
        "--dump-smt",
        out_s,
        "examples/Counter.sol",
    ]);
    let smt = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    assert_data_eq!(tidy(&smt), file!["snapshots/counter_increment.smt2"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/counter_increment.stderr"]);
}

#[test]
fn instrument() {
    let out =
        std::env::temp_dir().join(format!("solar-verify-instrument-{}.sol", std::process::id()));
    let run =
        run_verifier(&["--instrument", out.to_str().unwrap(), "tests/snapshots/instrument.sol"]);
    let src = std::fs::read_to_string(&out).unwrap();
    assert!(run.stderr.contains("(4 checks as require)"), "{}", run.stderr);
    assert_data_eq!(tidy(&src), file!["snapshots/instrument.instrumented.sol"]);
    // The instrumented file verifies alike.
    let in_tests = Path::new("tests/snapshots/instrument.instrumented.sol");
    check(in_tests.to_str().unwrap());
    let _ = std::fs::remove_file(&out);
}

#[test]
fn mutate_list() {
    let run = run_verifier(&["mutate", "--list", "--per-fn", "100", "tests/snapshots/mutants.sol"]);
    assert_data_eq!(tidy(&run.stdout), file!["snapshots/mutants.list"]);
}

/// Counter's specs kill every drawn mutant but one: `>=` -> `>` in `max`, which no spec
/// constrains.
#[test]
fn mutate_counter() {
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["mutate", "--per-fn", "3", "--no-tce", "examples/Counter.sol"]);
    assert_data_eq!(tidy(&run.stdout), file!["snapshots/counter.mutate.stdout"]);
}

/// `--spec-check`: every tested target named `ok_*` holds and every `bad_*` is violated, with
/// a counterexample; a `Math.mulDiv` that rounds up violates the built-in summary, and
/// OpenZeppelin's satisfies it.
/// Pool's `bad_quote` is false of the deployed contract as well: plain verification (with the
/// inferred invariants of constructor-only state) gives a counterexample, since `setFee` writes
/// `fee` after deployment.
#[test]
fn spec_check_pool_plain() {
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "tests/cases/speccheck.sol"]);
    let ctx = format!("--- stdout ---\n{}\n--- stderr ---\n{}", run.stdout, run.stderr);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect(&ctx);
    let rows: Vec<Row> = serde_json::from_str(json).unwrap();
    let status = rows.iter().find(|r| r.func == "Pool.bad_quote").map(|r| r.status.clone());
    assert_eq!(status.as_deref(), Some("failed"), "{ctx}");
}

#[test]
fn spec_check() {
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--spec-check", "tests/cases/speccheck.sol"]);
    let ctx = format!("--- stdout ---\n{}\n--- stderr ---\n{}", run.stdout, run.stderr);
    assert_eq!(run.code, Some(1), "{ctx}");
    let verdicts: BTreeMap<String, bool> = run
        .stdout
        .lines()
        .filter_map(|l| {
            let held = l.starts_with('✔');
            if !held && !l.starts_with('✘') {
                return None;
            }
            let name = l.split_whitespace().nth(1)?.rsplit('.').next()?.to_string();
            Some((name, held))
        })
        .collect();
    let want = [
        ("bad_inc", false),
        ("ok_max", true),
        ("ok_burnLocal", true),
        ("bad_withdraw", false),
        ("ok_vacuous", true),
        ("mulDiv", false),
        ("bad_quote", false),
        ("ok_half", true),
    ];
    for (name, held) in want {
        assert_eq!(verdicts.get(name), Some(&held), "{name}\n{ctx}");
    }
    assert_eq!(verdicts.len(), want.len(), "{ctx}");
    for cex in [
        "counterexample: x = 7; returned result = 7",
        "call reverts where @custom:succeeds-if says it returns",
        "failing spec: result <= amount",
        "Vault.ok_vacuous (@custom:trusted): no sample satisfied the requires",
    ] {
        assert!(run.stderr.contains(cex), "missing `{cex}`\n{ctx}");
    }
    assert!(run.stdout.contains("spec-check results:: 4 held, 4 violated, 0 not tested"), "{ctx}");

    let run = run_verifier(&["--spec-check", "tests/cases/speccheck_oz.sol"]);
    assert_eq!(run.code, Some(0), "{}\n{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("spec-check results:: 2 held, 0 violated"), "{}", run.stdout);

    let run = run_verifier(&["--spec-check", "tests/cases/speccheck_scopes.sol"]);
    let ctx = format!("--- stdout ---\n{}\n--- stderr ---\n{}", run.stdout, run.stderr);
    assert!(!run.stderr.contains("unknown constant"), "{ctx}");
    assert!(run.stdout.contains("✘ Tagged.bad_tag"), "{ctx}");
    assert!(run.stdout.contains("✔ Tagged.ok_tag"), "{ctx}");
    assert!(run.stdout.contains("spec-check results:: 1 held, 1 violated"), "{ctx}");
}

#[test]
fn examples() {
    if z3_missing() {
        return;
    }
    let mut out = String::new();
    for f in [
        "examples/ArrayMax.sol",
        "examples/Bugs.sol",
        "examples/Counter.sol",
        "examples/Token.sol",
        "examples/Vault.sol",
        "examples/struct_slot.sol",
    ] {
        out.push_str(&format!("$ solar-verify {f}\n{}\n", run_verifier(&[f]).stdout));
    }
    assert_data_eq!(tidy(&out), file!["snapshots/examples.stdout"]);
}

/// Errors that stop a file with imports from being verified, which need no solver.
#[test]
fn import_errors() {
    let run = run_verifier(&["--dry-run", "tests/snapshots/imports/errors.sol"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/imports/errors.stderr"]);
}

/// An interface two files declare is one only where no file sees both, as solc requires, and
/// only when the declarations read alike.
#[test]
fn import_shared_interface() {
    let run = run_verifier(&["--dry-run", "tests/snapshots/imports/clash.sol"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/imports/clash.stderr"]);
    let run = run_verifier(&["--dry-run", "tests/snapshots/imports/unlike.sol"]);
    assert_data_eq!(tidy(&run.stderr), file!["snapshots/imports/unlike.stderr"]);
}

/// `--instrument` rewrites only the verified file, so it refuses a check in an imported one.
#[test]
fn instrument_imported_check() {
    let out = std::env::temp_dir()
        .join(format!("solar-verify-instrument-imported-{}.sol", std::process::id()));
    let run = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--instrument", out.to_str().unwrap(), "tests/snapshots/imports/instrument.sol"])
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    assert_eq!(run.status.code(), Some(1));
    assert!(!out.exists(), "wrote {}", out.display());
    assert_data_eq!(
        tidy(&String::from_utf8_lossy(&run.stderr)),
        file!["snapshots/imports/instrument.stderr"]
    );
}

/// Imported contracts are not verified themselves, though the functions a verified contract
/// inherits from them are, and mutation testing reads the imports too.
#[test]
fn imports_scope() {
    let remap = "shapes/=tests/cases/auxiliary/imports/shapes/";
    let run = run_verifier(&["--dry-run", "--json", remap, "tests/cases/imports.sol"]);
    let contracts: std::collections::BTreeSet<String> = run
        .stdout
        .lines()
        .find_map(|l| l.strip_prefix("JSON "))
        .map(|json| serde_json::from_str::<Vec<Row>>(json).unwrap())
        .unwrap()
        .iter()
        .map(|row| row.func.as_str().split('.').next().unwrap().to_string())
        .collect();
    assert_eq!(contracts.into_iter().collect::<Vec<_>>(), ["Imports"], "{}", run.stderr);
    let list =
        run_verifier(&["mutate", "--list", "--per-fn", "1", remap, "tests/cases/imports.sol"]);
    assert!(list.stdout.contains("mutants in"), "{}{}", list.stdout, list.stderr);
    assert!(!list.stdout.contains("Base."), "{}", list.stdout);
}

#[test]
fn arith() {
    check("tests/cases/arith.sol")
}

#[test]
fn asm() {
    check("tests/cases/asm.sol")
}

#[test]
fn asm_memory_paths() {
    check("tests/cases/asm_memory_paths.sol")
}

#[test]
fn memory_alias() {
    check("tests/cases/memory_alias.sol")
}

#[test]
fn mem_call_loop() {
    check("tests/cases/mem_call_loop.sol")
}

#[test]
fn boolkeys() {
    check("tests/cases/boolkeys.sol")
}

#[test]
fn broadcast() {
    check("tests/cases/broadcast.sol")
}

#[test]
fn control() {
    check("tests/cases/control.sol")
}

#[test]
fn created() {
    check("tests/cases/created.sol")
}

#[test]
fn created_view() {
    check("tests/cases/created_view.sol")
}

#[test]
fn pinned_instance() {
    check("tests/cases/pinned_instance.sol")
}

#[test]
fn eth() {
    check("tests/cases/eth.sol")
}

#[test]
fn features() {
    check("tests/cases/features.sol")
}

#[test]
fn fnptr() {
    check("tests/cases/fnptr.sol")
}

#[test]
fn fixedarrays() {
    check("tests/cases/fixedarrays.sol")
}

#[test]
fn imports() {
    check("tests/cases/imports.sol");
}

#[test]
fn ghost() {
    check("tests/cases/ghost.sol")
}

#[test]
fn liveness() {
    check("tests/cases/liveness.sol")
}

#[test]
fn lockinternal() {
    check("tests/cases/lockinternal.sol")
}

#[test]
fn reentrancy() {
    check("tests/cases/reentrancy.sol")
}

#[test]
fn rewrites() {
    check("tests/cases/rewrites.sol")
}

#[test]
fn slots() {
    check("tests/cases/slots.sol")
}

#[test]
fn speclang() {
    check("tests/cases/speclang.sol")
}

#[test]
fn storage() {
    check("tests/cases/storage.sol")
}

#[test]
fn struct_invariant() {
    check("tests/cases/struct_invariant.sol")
}

#[test]
fn structs() {
    check("tests/cases/structs.sol")
}

/// Constructor verdicts, which `check` (keyed by function name) cannot tell apart.
#[test]
fn ctor_calls() {
    let file = "tests/cases/ctor_calls.sol";
    check(file);
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, file]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    for (c, want) in [
        ("CtorCall", "verified"),
        ("CtorLowCall", "verified"),
        ("CtorStatic", "verified"),
        ("CtorHelper", "verified"),
        ("CtorAsm", "verified"),
        ("CtorBalanceGrows", "verified"),
        ("CtorGasOk", "verified"),
        ("CtorGasOrderOk", "verified"),
        ("CtorRecvOrderOk", "verified"),
        ("CtorNestedOptsOk", "verified"),
        ("CtorDelegate", "failed"),
        ("CtorBalance", "failed"),
        ("CtorGasWrite", "failed"),
        ("CtorNewBytes", "failed"),
        ("CtorComputedTarget", "failed"),
        ("CtorGasOrderBad", "failed"),
        ("CtorRecvOrderBad", "failed"),
        ("CtorNestedOptsBad", "failed"),
    ] {
        let f = format!("{c}.constructor");
        assert_eq!(got.get(f.as_str()), Some(&want), "{f}\n{}\n{}", run.stdout, run.stderr);
    }
}

/// Two interfaces' structs of one name are told apart by qualified name: the contract's layout
/// is known, so its functions are verified (and these two fail).
#[test]
fn struct_names() {
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, "tests/cases/struct_names.sol"]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    for f in ["Names.add", "Names.clobber"] {
        assert_eq!(got.get(f), Some(&"failed"), "{f}\n{}\n{}", run.stdout, run.stderr);
    }
}

#[test]
fn const_unsized() {
    // Refused before any query, so this needs no z3.
    let run = run_verifier(&["--json", "tests/cases/const_unsized.sol"]);
    let want = "fixed array size is not a known constant";
    assert!(
        run.stderr.contains(want),
        "missing `{want}`
{}",
        run.stderr
    );
    assert!(!run.stdout.contains("\"verified\""), "{}", run.stdout);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
}

#[test]
fn const_unsized_local() {
    // Refused before any query, so this needs no z3.
    let run = run_verifier(&["--json", "tests/cases/const_unsized_local.sol"]);
    let want = "fixed array size is not a known constant";
    assert!(run.stderr.contains(want), "missing `{want}`\n{}", run.stderr);
    assert!(!run.stdout.contains("\"verified\""), "{}", run.stdout);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
}

/// Two alike declarations of `Item` are two types: the invariant one states is not the other's.
#[test]
fn struct_shared_inv() {
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, "tests/cases/struct_shared_inv.sol"]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    assert_eq!(got.get("B.f"), Some(&"failed"), "{}\n{}", run.stdout, run.stderr);
}

#[test]
fn mem_struct_array_field() {
    // The struct's head word is the pointer to `a` (0xa0 when compiled), not a[0]: the spec
    // `r == x` is false, and the assembly is modelled, so it fails with a counterexample.
    // A dry run shows the assembly is modelled without z3, which CI's test job lacks.
    let run = run_verifier(&["--dry-run", "tests/cases/mem_struct_array_field.sol"]);
    assert!(!run.stderr.contains("non-value field"), "{}", run.stderr);
    if z3_missing() {
        return;
    }
    let run =
        run_verifier(&["--json", "--timeout", TIMEOUT, "tests/cases/mem_struct_array_field.sol"]);
    let st = statuses(&run.stdout).remove("head").unwrap_or_default();
    assert_eq!(st, vec!["failed".to_string()], "{}\n{}", run.stdout, run.stderr);
}

#[test]
fn asm_struct_ref_field() {
    check("tests/cases/asm_struct_ref_field.sol")
}

#[test]
fn asm_symbolic_copy() {
    check("tests/cases/asm_symbolic_copy.sol")
}

#[test]
fn sound_asm_fmp_clobber() {
    check("tests/cases/sound_asm_fmp_clobber.sol")
}

#[test]
fn vox() {
    check("tests/cases/vox.sol")
}

#[test]
fn horn() {
    check("tests/cases/horn.sol")
}

/// The loops of the examples carry no invariants: inference finds them, and without it the
/// postconditions that need them fail.
#[test]
fn inferred() {
    if z3_missing() {
        return;
    }
    let mut out = String::new();
    for file in ["examples/ArrayMax.sol", "examples/Counter.sol"] {
        let run = run_verifier(&[
            "--show-inferred",
            "--only",
            if file.contains("Array") { "ArrayMax.max" } else { "Counter.bump" },
            file,
        ]);
        out.push_str(&format!(
            "$ solar-verify --show-inferred {file}
{}
",
            run.stdout
        ));
        let off = run_verifier(&["--no-infer", file]);
        out.push_str(&format!(
            "$ solar-verify --no-infer {file}
{}
",
            off.stdout
        ));
    }
    assert_data_eq!(tidy(&out), file!["snapshots/inferred.stdout"]);
}

/// A scratch directory for one test's output, empty.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solar-verify-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// `--emit-lean` without a solver: the module of a function is stable (format version 2), and
/// the manifest binds it to the source and names the spec clause each obligation discharges.
#[test]
fn emit_lean() {
    let dir = scratch("emit-lean");
    let out = dir.to_str().unwrap();
    // Without a solver every obligation is unknown, so the run fails; the export does not.
    let run = run_verifier(&["--dry-run", "--emit-lean", out, "examples/Counter.sol"]);
    assert!(!run.stderr.contains("--emit-lean"), "{}", run.stderr);
    let module = std::fs::read_to_string(dir.join("Counter/increment.lean")).unwrap();
    assert_data_eq!(module, file!["snapshots/emit_lean/Counter/increment.lean"]);
    let manifest = read_manifest(&dir);
    assert_eq!(manifest.format, "solar-verify-lean");
    assert_eq!(manifest.version, 2);
    assert!(manifest.errors.is_empty(), "{:?}", manifest.errors);
    assert_eq!(
        specs(&manifest, "Counter.increment"),
        [
            ("postcondition not satisfied", "count == old(count) + 1"),
            ("contract invariant not preserved", "count <= limit"),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--emit-lean` on the other examples: mappings (Token), a reentrancy lock and `assert`
/// (Vault), and a loop with an invariant and a `decreases` clause over an array (ArrayMax), one
/// run per file.
#[test]
fn emit_lean_examples() {
    let dir = scratch("emit-lean-examples");
    for example in ["Token", "Vault", "ArrayMax"] {
        let src = format!("examples/{example}.sol");
        let out = dir.join(example);
        let run = run_verifier(&["--dry-run", "--emit-lean", out.to_str().unwrap(), &src]);
        assert!(!run.stderr.contains("--emit-lean"), "{}", run.stderr);
        assert!(read_manifest(&out).errors.is_empty(), "{example}");
    }
    let read = |m: &str| std::fs::read_to_string(dir.join(m)).unwrap();
    assert_data_eq!(
        read("Token/Token/transfer.lean"),
        file!["snapshots/emit_lean/Token/transfer.lean"]
    );
    assert_data_eq!(
        read("Vault/Vault/withdraw.lean"),
        file!["snapshots/emit_lean/Vault/withdraw.lean"]
    );
    assert_data_eq!(
        read("ArrayMax/ArrayMax/max.lean"),
        file!["snapshots/emit_lean/ArrayMax/max.lean"]
    );
    let manifests: Vec<_> =
        ["Token", "Vault", "ArrayMax"].iter().map(|e| read_manifest(&dir.join(e))).collect();
    let units: Vec<&str> =
        manifests.iter().flat_map(|m| &m.units).map(|u| u.name.as_str()).collect();
    for name in [
        "Token.constructor",
        "Token.mint",
        "Token.transfer",
        "Token.burn",
        "Vault.constructor",
        "Vault.deposit",
        "Vault.withdraw",
        "ArrayMax.max",
        "ArrayMax.clamp",
    ] {
        assert!(units.contains(&name), "{name} missing from {units:?}");
    }
    // Without a solver inference keeps no candidate: the loop has only the postconditions.
    let kinds: Vec<_> = specs(&manifests[2], "ArrayMax.max").into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, ["postcondition not satisfied", "postcondition not satisfied"]);
    let kinds: Vec<_> =
        specs(&manifests[1], "Vault.withdraw").into_iter().map(|(k, _)| k).collect();
    assert!(kinds.contains(&"assertion failed"), "{kinds:?}");
    assert!(
        kinds.iter().any(|k| k.contains("reentrancy guard `locked`")),
        "Vault.withdraw: no lock obligation in {kinds:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `--emit-lean` manifest (`manifest.json`), a closed schema.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // every field is parsed; tests read some of them
struct LeanManifest {
    compiler: String,
    errors: Vec<String>,
    format: String,
    lean: LeanLibrary,
    options: LeanOptions,
    solvers: Option<LeanSolvers>,
    sources: Vec<LeanSource>,
    units: Vec<LeanUnit>,
    version: u32,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanLibrary {
    library: String,
    smt_sha256: String,
    toolchain: String,
    vc_sha256: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanOptions {
    dry_run: bool,
    only: Option<String>,
    strict: bool,
    timeout_ms: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanSolvers {
    bitwuzla: Option<String>,
    cvc5: Option<String>,
    z3: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanSource {
    path: String,
    sha256: String,
}

/// A unit: exported (module, namespace, scripts, obligations) or not (error).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanUnit {
    error: Option<String>,
    module: Option<String>,
    name: String,
    namespace: Option<String>,
    #[serde(default)]
    obligations: Vec<LeanObligation>,
    #[serde(default)]
    scripts: Vec<LeanScript>,
    status: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanScript {
    commands: usize,
    decls: Vec<String>,
    lean: String,
    smt: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanObligation {
    answer: String,
    asserts: usize,
    commands: usize,
    goal: String,
    guard: String,
    id: String,
    kind: Option<String>,
    lean: String,
    parent: Option<String>,
    reason: Option<String>,
    required: bool,
    role: String,
    script: usize,
    site: Option<LeanLocation>,
    smt_sha256: String,
    solver: Option<String>,
    spec: Option<LeanSpec>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanLocation {
    column: usize,
    file: String,
    line: usize,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanSpec {
    column: usize,
    file: String,
    line: usize,
    text: String,
}

/// What an export leaves out of its manifest (`run.json`).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeanRunInfo {
    arguments: Vec<String>,
    cwd: Option<String>,
    output: String,
}

fn read_manifest(dir: &std::path::Path) -> LeanManifest {
    serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap()
}

impl LeanManifest {
    /// The unit named `name`.
    fn unit(&self, name: &str) -> &LeanUnit {
        self.units.iter().find(|u| u.name == name).unwrap_or_else(|| panic!("no unit {name}"))
    }
}

/// The kind and spec text of a unit's obligations, in order.
fn specs<'a>(manifest: &'a LeanManifest, unit: &str) -> Vec<(&'a str, &'a str)> {
    manifest
        .unit(unit)
        .obligations
        .iter()
        .filter(|o| o.role == "obligation")
        .map(|o| {
            let kind = o.kind.as_deref().expect("an obligation has a kind");
            (kind, o.spec.as_ref().map_or("", |s| s.text.as_str()))
        })
        .collect()
}

/// The exported terms agree with the SMT-LIB solar-verify sends: on random models, z3 and the
/// Lean kernel evaluate them alike (`scripts/roundtrip.py`). Needs z3 and a solidity-lean checkout
/// in `SOLIDITY_LEAN`; skipped without one unless `SOLAR_VERIFY_REQUIRE_LEAN=1`.
#[test]
fn emit_lean_round_trip() {
    if z3_missing() {
        return;
    }
    let Some(lean_root) = solidity_lean() else { return };
    let lean_root = lean_root.as_path();
    let build = Command::new("lake")
        .args(["build", "Verify.Obligation"])
        .current_dir(lean_root)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stdout));
    for example in ["Counter", "Token", "Vault", "ArrayMax"] {
        let dir = scratch(&format!("round-trip-{example}"));
        let out = dir.to_str().unwrap();
        let src = format!("examples/{example}.sol");
        let run = run_verifier(&["--timeout", TIMEOUT, "--emit-lean", out, &src]);
        assert_eq!(run.code, Some(0), "{}\n{}", run.stdout, run.stderr);
        let rt = Command::new("python3")
            .arg("scripts/roundtrip.py")
            .arg(out)
            .env("SOLIDITY_LEAN", lean_root)
            .output()
            .expect("run python3");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&rt.stdout),
            String::from_utf8_lossy(&rt.stderr)
        );
        assert!(rt.status.success(), "{example}:\n{text}");
        assert!(text.contains(" 0 failures"), "{example}:\n{text}");
        // Every exported module elaborates against the library.
        for unit in std::fs::read_dir(&dir).unwrap() {
            let unit = unit.unwrap().path();
            if !unit.is_dir() {
                continue;
            }
            for module in std::fs::read_dir(&unit).unwrap() {
                let module = module.unwrap().path();
                if module.extension().is_none_or(|e| e != "lean") {
                    continue;
                }
                let lean = Command::new("lake")
                    .args(["env", "lean"])
                    .arg(&module)
                    .env("LEAN_NUM_THREADS", "1")
                    .current_dir(lean_root)
                    .output()
                    .unwrap();
                assert!(
                    lean.status.success(),
                    "{}:\n{}{}",
                    module.display(),
                    String::from_utf8_lossy(&lean.stdout),
                    String::from_utf8_lossy(&lean.stderr)
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Several input files in one run verify as they do one at a time: each file's specs are its own
/// (spec source names were once reused across files, which parsed the first file's specs in
/// place of the later ones').
#[test]
fn several_files_in_one_run() {
    let files =
        ["examples/Token.sol", "examples/Vault.sol", "examples/ArrayMax.sol", "examples/Bugs.sol"];
    let marks = |out: &str| -> Vec<String> {
        out.lines()
            .filter(|l| l.starts_with('\u{2714}') || l.starts_with('\u{2718}'))
            .map(str::to_string)
            .collect()
    };
    let mut alone = vec![];
    for file in files {
        alone.extend(marks(&run_verifier(&["--dry-run", file]).stdout));
    }
    let mut args = vec!["--dry-run"];
    args.extend(files);
    let together = run_verifier(&args);
    assert!(!together.stderr.contains("not erasable"), "{}", together.stderr);
    assert_eq!(marks(&together.stdout), alone);
}

/// The solidity-lean checkout in `SOLIDITY_LEAN` (the Lean library exported modules import), or
/// `None` to skip a test that needs it; with `SOLAR_VERIFY_REQUIRE_LEAN` set, a missing one fails.
fn solidity_lean() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("SOLIDITY_LEAN").map(std::path::PathBuf::from);
    let lake = root.as_ref().is_some_and(|r| {
        Command::new("lake")
            .arg("--version")
            .current_dir(r)
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if !lake {
        assert!(
            std::env::var_os("SOLAR_VERIFY_REQUIRE_LEAN").is_none(),
            "SOLIDITY_LEAN or lake not found and SOLAR_VERIFY_REQUIRE_LEAN is set"
        );
        eprintln!("skipping: set SOLIDITY_LEAN to a solidity-lean checkout with lake installed");
        return None;
    }
    root
}

/// The library hashes `--emit-lean` records are those of the solidity-lean checkout in
/// `SOLIDITY_LEAN`: an exporter and a Lean library that disagree on the format fail here.
#[test]
fn emit_lean_library_pins() {
    let Some(root) = solidity_lean() else { return };
    let dir = scratch("emit-lean-pins");
    let out = dir.to_str().unwrap();
    run_verifier(&["--dry-run", "--emit-lean", out, "examples/Counter.sol"]);
    let manifest = read_manifest(&dir);
    for (key, file) in
        [(&manifest.lean.smt_sha256, "Smt.lean"), (&manifest.lean.vc_sha256, "Vc.lean")]
    {
        let path = root.join("Verify/Obligation").join(file);
        let sum = Command::new("sha256sum").arg(&path).output().expect("run sha256sum");
        let text = String::from_utf8_lossy(&sum.stdout);
        let got = text.split_whitespace().next().unwrap_or("");
        assert_eq!(key, got, "{}", path.display());
    }
    assert_eq!(manifest.lean.library, "Verify.Obligation");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--emit-lean-spec` writes every form it translates (storage places, packed fields, mappings,
/// dynamic and packed arrays, struct fields and struct invariants, quantifiers, spec functions
/// plain and opaque, ghost state, `old`, named returns, `__time` and the call's environment) as a
/// Lean module over solidity-lean's `SolidCore.Spec`.
#[test]
fn emit_lean_spec() {
    let out = std::env::temp_dir().join(format!("solar-verify-lean-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--emit-lean-spec",
        out.to_str().unwrap(),
        "--lean-spec-module",
        "SolidCore.Spec.Export.Test",
        "tests/snapshots/lean_export.sol",
    ]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let lean = std::fs::read_to_string(&out).unwrap();
    assert_data_eq!(tidy(&lean), file!["snapshots/lean_export.lean"]);
    let _ = std::fs::remove_file(&out);
}

/// An enum member in a spec, such as `Color.Blue`, is exported as its index, the value an enum
/// of that many members reads as from storage and from an argument.
#[test]
fn emit_lean_spec_enum() {
    let out =
        std::env::temp_dir().join(format!("solar-verify-lean-enum-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--emit-lean-spec",
        out.to_str().unwrap(),
        "--lean-spec-module",
        "SolidCore.Spec.Export.Enum",
        "tests/snapshots/lean_export_enum.sol",
    ]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let lean = std::fs::read_to_string(&out).unwrap();
    assert_data_eq!(tidy(&lean), file!["snapshots/lean_export_enum.lean"]);
    let _ = std::fs::remove_file(&out);
}

/// An enum member resolves where its spec is written: the contract's own enums, its bases' and the
/// file's, with a contract's enum shadowing a file-level one of the same name. Enums no spec can
/// see are refused (`lean_unsupported/enum_*.sol`).
#[test]
fn emit_lean_spec_enum_scope() {
    let out = std::env::temp_dir()
        .join(format!("solar-verify-lean-enum-scope-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--emit-lean-spec",
        out.to_str().unwrap(),
        "--lean-spec-module",
        "SolidCore.Spec.Export.EnumScope",
        "tests/snapshots/lean_export_enum_scope.sol",
    ]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let lean = std::fs::read_to_string(&out).unwrap();
    assert_data_eq!(tidy(&lean), file!["snapshots/lean_export_enum_scope.lean"]);
    let _ = std::fs::remove_file(&out);
}

/// A spec resolves its names where it is written, and a contract that inherits it exports it with
/// the same meaning: the file-level enum member, `msg.sender`, the file-level constant and the
/// base's state variable, at the same slot. Where one of those names means something else in a
/// derived contract, the compiler's resolution where the spec is written decides
/// (`lean_hir_scope/inherit_*.sol`), and name mode refuses.
#[test]
fn emit_lean_spec_inherit_scope() {
    let out = std::env::temp_dir()
        .join(format!("solar-verify-lean-inherit-scope-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--emit-lean-spec",
        out.to_str().unwrap(),
        "--lean-spec-module",
        "SolidCore.Spec.Export.InheritScope",
        "tests/snapshots/lean_export_inherit_scope.sol",
    ]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let lean = std::fs::read_to_string(&out).unwrap();
    assert_data_eq!(tidy(&lean), file!["snapshots/lean_export_inherit_scope.lean"]);
    let _ = std::fs::remove_file(&out);
}

/// A base's private variable and the derived contract's of the same name each keep their own slot:
/// the struct invariant reads both stored structs, each at its declaration's slot. A spec that
/// names such a name reads the declaration the compiler resolves where the spec is written
/// (`lean_hir_scope/inherit_private_same_name*.sol`), and name mode refuses it.
#[test]
fn emit_lean_spec_same_name_slots() {
    let out = std::env::temp_dir()
        .join(format!("solar-verify-lean-same-name-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--emit-lean-spec",
        out.to_str().unwrap(),
        "--lean-spec-module",
        "SolidCore.Spec.Export.SameName",
        "tests/snapshots/lean_export_same_name.sol",
    ]);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let lean = std::fs::read_to_string(&out).unwrap();
    assert_data_eq!(tidy(&lean), file!["snapshots/lean_export_same_name.lean"]);
    let _ = std::fs::remove_file(&out);
}

/// A spec's names mean what the compiler resolves where the spec is written (see `hir`): a base's
/// private variable and a derived contract's of the same name, a file-level constant or enum a
/// derived contract shadows, a builtin a derived contract's variable shadows, a parameter a local
/// shadows. Each file of `snapshots/lean_hir_scope` exports as its `.lean` snapshot pins, and in
/// name mode (`SOLAR_VERIFY_NO_HIR`), which resolves names by their spelling, is refused with the
/// message its `// name mode:` line pins, and nothing is written.
#[test]
fn emit_lean_spec_hir_scope() {
    let mut files: Vec<_> = std::fs::read_dir("tests/snapshots/lean_hir_scope")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "sol"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        let expect = src
            .lines()
            .find_map(|l| l.trim().strip_prefix("// name mode: "))
            .unwrap_or_else(|| panic!("{}: no name mode line", f.display()))
            .to_string();
        let stem = f.file_stem().unwrap().to_str().unwrap().to_string();
        let out = std::env::temp_dir()
            .join(format!("solar-verify-lean-hir-scope-{stem}-{}.lean", std::process::id()));
        for hir in [true, false] {
            let _ = std::fs::remove_file(&out);
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
            cmd.args([
                "--emit-lean-spec",
                out.to_str().unwrap(),
                "--lean-spec-module",
                &format!("SolidCore.Spec.Export.{stem}"),
                f.to_str().unwrap(),
            ])
            .env("NO_COLOR", "1");
            if !hir {
                cmd.env("SOLAR_VERIFY_NO_HIR", "1");
            }
            let o = cmd.output().expect("run solar-verify");
            let stderr = String::from_utf8_lossy(&o.stderr);
            if hir {
                assert!(o.status.success(), "{}: {stderr}", f.display());
                let lean = std::fs::read_to_string(&out).unwrap();
                assert_data_eq!(
                    tidy(&lean),
                    snapbox::Data::read_from(&f.with_extension("lean"), None)
                );
            } else {
                assert!(!o.status.success(), "{}: name mode exported", f.display());
                assert!(
                    stderr.contains(&expect),
                    "{}: expected {expect:?} in\n{stderr}",
                    f.display()
                );
                assert!(!out.exists(), "{}: a file was written", f.display());
            }
        }
        let _ = std::fs::remove_file(&out);
    }
}

/// Spec functions whose bodies are straight-line code (value-typed locals, assignments, then a
/// return) export as their return expression with each variable's latest value substituted, in
/// both modes alike (`snapshots/lean_straight_line.sol`); branches, `unchecked` and the rest stay
/// refused (`lean_unsupported/straight_line_*.sol`).
#[test]
fn emit_lean_spec_straight_line() {
    let f = "tests/snapshots/lean_straight_line.sol";
    let out = std::env::temp_dir()
        .join(format!("solar-verify-lean-straight-line-{}.lean", std::process::id()));
    for hir in [true, false] {
        let _ = std::fs::remove_file(&out);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args([
            "--emit-lean-spec",
            out.to_str().unwrap(),
            "--lean-spec-module",
            "SolidCore.Spec.Export.lean_straight_line",
            f,
        ])
        .env("NO_COLOR", "1");
        if !hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let o = cmd.output().expect("run solar-verify");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let lean = std::fs::read_to_string(&out).unwrap();
        assert_data_eq!(tidy(&lean), file!["snapshots/lean_straight_line.lean"]);
    }
    let _ = std::fs::remove_file(&out);
}

/// A helper that a straight-line spec function calls is exported over its own parameters: a
/// caller's local of a parameter's name never stands for it, with or without the compiler's names
/// (`snapshots/lean_straight_line_scope.sol`).
#[test]
fn emit_lean_spec_straight_line_scope() {
    let f = "tests/snapshots/lean_straight_line_scope.sol";
    let out = std::env::temp_dir()
        .join(format!("solar-verify-lean-straight-line-scope-{}.lean", std::process::id()));
    for hir in [true, false] {
        let _ = std::fs::remove_file(&out);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args([
            "--emit-lean-spec",
            out.to_str().unwrap(),
            "--lean-spec-module",
            "SolidCore.Spec.Export.lean_straight_line_scope",
            f,
        ])
        .env("NO_COLOR", "1");
        if !hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let o = cmd.output().expect("run solar-verify");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let lean = std::fs::read_to_string(&out).unwrap();
        // `id` returns its parameter, and `twice` doubles its own.
        assert!(lean.contains("body := .var \"x\","), "hir={hir}\n{lean}");
        assert!(lean.contains("body := .bin .add (.var \"x\") (.var \"x\"),"), "hir={hir}\n{lean}");
        assert_data_eq!(tidy(&lean), file!["snapshots/lean_straight_line_scope.lean"]);
    }
    let _ = std::fs::remove_file(&out);
}

/// Exports that read the same with and without the compiler's names: each file of
/// `snapshots/lean_both_modes` exports, in HIR mode and in name mode (`SOLAR_VERIFY_NO_HIR`), as
/// its `.lean` snapshot pins.
#[test]
fn emit_lean_spec_both_modes() {
    let mut files: Vec<_> = std::fs::read_dir("tests/snapshots/lean_both_modes")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "sol"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for f in files {
        let stem = f.file_stem().unwrap().to_str().unwrap().to_string();
        let out = std::env::temp_dir()
            .join(format!("solar-verify-lean-both-{stem}-{}.lean", std::process::id()));
        for hir in [true, false] {
            let _ = std::fs::remove_file(&out);
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
            cmd.args([
                "--emit-lean-spec",
                out.to_str().unwrap(),
                "--lean-spec-module",
                &format!("SolidCore.Spec.Export.{stem}"),
                f.to_str().unwrap(),
            ])
            .env("NO_COLOR", "1");
            if !hir {
                cmd.env("SOLAR_VERIFY_NO_HIR", "1");
            }
            let o = cmd.output().expect("run solar-verify");
            let stderr = String::from_utf8_lossy(&o.stderr);
            assert!(o.status.success(), "{} (hir={hir}): {stderr}", f.display());
            let lean = std::fs::read_to_string(&out).unwrap();
            assert_data_eq!(tidy(&lean), snapbox::Data::read_from(&f.with_extension("lean"), None));
        }
        let _ = std::fs::remove_file(&out);
    }
}

/// Every construct `--emit-lean-spec` does not translate is an error that names it, and nothing is
/// written: each file of `snapshots/lean_unsupported` pins the message in its `// expect:` line.
#[test]
fn emit_lean_spec_unsupported() {
    let mut files: Vec<_> = std::fs::read_dir("tests/snapshots/lean_unsupported")
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        let expect = src
            .lines()
            .find_map(|l| l.trim().strip_prefix("// expect: "))
            .unwrap_or_else(|| panic!("{}: no expect line", f.display()))
            .to_string();
        let out = std::env::temp_dir()
            .join(format!("solar-verify-lean-unsupported-{}.lean", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .args(["--emit-lean-spec", out.to_str().unwrap(), f.to_str().unwrap()])
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success(), "{}: export succeeded", f.display());
        assert!(stderr.contains(&expect), "{}: expected {expect:?} in\n{stderr}", f.display());
        assert!(!out.exists(), "{}: a file was written", f.display());
    }
}

/// Loops whose facts the abstract interpreter finds (`--infer-absint`), and writes, calls and
/// wraparound that must keep it from claiming them.
#[test]
fn absint() {
    check("tests/cases/absint.sol")
}

/// The invariants the abstract interpreter proposes per loop, before any solver: after a write
/// to an array, a call that replaces it or a wrapping increment, the facts they break are gone.
#[test]
fn absint_candidates() {
    let out = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--dry-run", "--infer-absint", "tests/snapshots/absint_candidates.sol"])
        .env("NO_COLOR", "1")
        .env("SOLAR_VERIFY_DEBUG", "1")
        .output()
        .expect("run solar-verify");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut keep = false;
    let mut lines = vec![];
    for l in stderr.lines() {
        if l.starts_with("absint: ") {
            keep = true;
        }
        if keep {
            lines.push(l);
        }
        if l == "]" {
            keep = false;
        }
    }
    assert_data_eq!(tidy(&lines.join("\n")), file!["snapshots/absint_candidates.stderr"]);
}

/// The manifest names sources relative to the run's directory and leaves the command line to
/// `run.json`: the same example exported from two checkouts gives the same `manifest.json`.
#[test]
fn emit_lean_manifest_checkout_independent() {
    let root = scratch("emit-lean-checkouts");
    let mut manifests = vec![];
    for checkout in ["a", "b/nested"] {
        let dir = root.join(checkout);
        std::fs::create_dir_all(dir.join("examples")).unwrap();
        std::fs::copy("examples/Counter.sol", dir.join("examples/Counter.sol")).unwrap();
        let out = dir.join("out");
        let run = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .args(["--dry-run", "--emit-lean", out.to_str().unwrap(), "examples/Counter.sol"])
            .current_dir(&dir)
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!stderr.contains("--emit-lean"), "{stderr}");
        let manifest = std::fs::read_to_string(out.join("manifest.json")).unwrap();
        let info: LeanRunInfo =
            serde_json::from_str(&std::fs::read_to_string(out.join("run.json")).unwrap()).unwrap();
        assert!(!info.arguments.is_empty());
        assert!(info.cwd.as_deref().is_some_and(|c| c.ends_with(checkout)));
        manifests.push(manifest);
    }
    assert!(manifests[0].contains(r#""path": "examples/Counter.sol""#), "{}", manifests[0]);
    assert!(!manifests[0].contains(r#""arguments""#));
    assert_eq!(manifests[0], manifests[1]);
    let _ = std::fs::remove_dir_all(&root);
}

/// A source outside the run's directory has no checkout-independent name: the export refuses it.
#[test]
fn emit_lean_source_outside_cwd() {
    let root = scratch("emit-lean-outside");
    let run_dir = root.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let src = std::fs::canonicalize("examples/Counter.sol").unwrap();
    let out = run_dir.join("out");
    let run = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--dry-run", "--emit-lean", out.to_str().unwrap(), src.to_str().unwrap()])
        .current_dir(&run_dir)
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(stderr.contains("source outside the run's directory"), "{stderr}");
    let manifest = read_manifest(&out);
    assert!(manifest.sources.is_empty());
    assert!(manifest.errors.iter().any(|e| e.contains("source outside the run's directory")));
    let _ = std::fs::remove_dir_all(&root);
}

/// With a solver, the invariants and the measure inference finds for ArrayMax's loop are exported
/// as obligations like any other: initiation, preservation and decrease.
#[test]
fn emit_lean_inferred_loop() {
    if z3_missing() {
        return;
    }
    let dir = scratch("emit-lean-inferred");
    let out = dir.to_str().unwrap();
    let run = run_verifier(&[
        "--timeout",
        TIMEOUT,
        "--only",
        "ArrayMax.max",
        "--emit-lean",
        out,
        "examples/ArrayMax.sol",
    ]);
    assert_eq!(run.code, Some(0), "{}\n{}", run.stdout, run.stderr);
    let manifest = read_manifest(&dir);
    let kinds: Vec<&str> = manifest
        .unit("ArrayMax.max")
        .obligations
        .iter()
        .filter(|o| o.role == "obligation")
        .filter_map(|o| o.kind.as_deref())
        .collect();
    for prefix in [
        "inferred loop invariant not satisfied on entry: ",
        "inferred loop invariant not preserved by the loop body: ",
        "inferred termination measure not decreased: ",
    ] {
        assert!(kinds.iter().any(|k| k.starts_with(prefix)), "no {prefix:?} in {kinds:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn memalias_calls() {
    check("tests/cases/memalias_calls.sol");
}

#[test]
fn memalias() {
    check("tests/cases/memalias.sol")
}

#[test]
fn fixedbytes() {
    check("tests/cases/fixedbytes.sol")
}

#[test]
fn hashing() {
    check("tests/cases/hashing.sol")
}

#[test]
fn rawstorage() {
    check("tests/cases/rawstorage.sol")
}

#[test]
fn storageptr() {
    check("tests/cases/storageptr.sol")
}

#[test]
fn infer_newton() {
    check("tests/cases/infer_newton.sol");
}

/// The loop-head manifest (`--emit-loop-heads`), a closed schema, read and written back by the
/// test as the verifier writes it (fields in its sorted key order).
#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsManifest {
    compiler: String,
    format: String,
    functions: Vec<HeadsFn>,
    options: HeadsOptions,
    source: HeadsSource,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsOptions {
    dry_run: bool,
    infer: bool,
    infer_absint: bool,
    infer_bound_measures: bool,
    only: Option<String>,
    strict: bool,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsSource {
    path: String,
    sha256: String,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsFn {
    function: String,
    loops: Vec<HeadsLoop>,
    status: String,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsLoop {
    column: usize,
    line: usize,
    occurrence: usize,
    vars: Vec<HeadsVar>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct HeadsVar {
    entry: HeadsTerm,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_length: Option<HeadsTerm>,
    havocked: bool,
    head: HeadsTerm,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head_length: Option<HeadsTerm>,
    kind: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slot: Option<String>,
    sort: String,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    ty: Option<String>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
enum HeadsTerm {
    #[serde(rename = "ssa")]
    Ssa(String),
    #[serde(rename = "term")]
    Term(String),
}

/// The loop-head manifest of Counter (`--emit-loop-heads`), exact, and its check: the manifest
/// itself matches, and one of another source (its sha256) or with another slot is rejected.
#[test]
fn loop_heads() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases/loop_heads");
    let out = std::env::temp_dir().join(format!("solar-verify-loop-heads-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .args(["--dry-run", "--no-infer"])
            .args(args)
            .arg("Counter.sol")
            .current_dir(&dir)
            .env("NO_COLOR", "1")
            .env("SOLAR_TEST_VERSION", "1")
            .output()
            .expect("run solar-verify");
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let emitted = out.join("Counter.loop-heads.json");
    // The exit code is the verification's (a dry run verifies nothing); the manifest is written.
    let (_, _, err) = run(&["--emit-loop-heads", emitted.to_str().unwrap()]);
    assert!(!err.contains("loop-head manifest"), "{err}");
    let text = std::fs::read_to_string(&emitted).unwrap();
    assert_data_eq!(text.clone(), file!["cases/loop_heads/Counter.loop-heads.json"]);

    let check_json = |json: String| {
        let p = out.join("given.json");
        std::fs::write(&p, json).unwrap();
        run(&["--check-loop-heads", p.to_str().unwrap()])
    };
    let check = |m: &HeadsManifest| check_json(serde_json::to_string_pretty(m).unwrap());
    let good: HeadsManifest = serde_json::from_str(&text).unwrap();
    // The typed manifest writes back the very bytes it was read from.
    assert_eq!(serde_json::to_string_pretty(&good).unwrap() + "\n", text);
    let (code, stdout, err) = check(&good);
    assert_eq!(code, Some(0), "{err}");
    assert!(stdout.contains("loop-head manifest matches"), "{stdout}");

    let mut stale = good.clone();
    stale.source.sha256 = "0".repeat(64);
    let (code, _, err) = check(&stale);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("error: stale loop-head manifest: source.sha256 is"), "{err}");

    let mut wrong = good.clone();
    let vars =
        wrong.functions.iter_mut().flat_map(|f| f.loops.iter_mut()).flat_map(|l| l.vars.iter_mut());
    let mut moved = false;
    for v in vars {
        if v.name == "count" {
            v.slot = Some("1".into());
            moved = true;
        }
    }
    assert!(moved, "Counter.bump's loop binds count");
    let (code, _, err) = check(&wrong);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("].slot is \"1\" in the manifest, \"0\""), "{err}");

    // The manifest's own JSON form only: a struct written as the array of its fields' values (the
    // source, the whole manifest, or every struct in it) is no manifest, though it would
    // deserialize to the same values.
    #[derive(serde::Serialize)]
    struct PositionalSource<'m> {
        compiler: &'m str,
        format: &'m str,
        functions: &'m [HeadsFn],
        options: &'m HeadsOptions,
        source: (&'m str, &'m str),
    }
    fn positional(v: serde_json::Value, depth: usize) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) if depth > 0 => serde_json::Value::Array(
                m.into_iter().map(|(_, v)| positional(v, depth - 1)).collect(),
            ),
            serde_json::Value::Array(a) => {
                serde_json::Value::Array(a.into_iter().map(|v| positional(v, depth)).collect())
            }
            v => v,
        }
    }
    let source_array = serde_json::to_string(&PositionalSource {
        compiler: &good.compiler,
        format: &good.format,
        functions: &good.functions,
        options: &good.options,
        source: (&good.source.path, &good.source.sha256),
    })
    .unwrap();
    let typed = serde_json::to_value(&good).unwrap();
    // Nor one that writes `null` for a field its form omits: a loop's file, or the closure.
    let mut file_null = typed.clone();
    let (f, with_loop) = file_null["functions"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
        .find(|(_, f)| !f["loops"].as_array().unwrap().is_empty())
        .expect("a function with a loop");
    with_loop["loops"][0]["file"] = serde_json::Value::Null;
    let mut closure_null = typed.clone();
    closure_null["closure"] = serde_json::Value::Null;
    for (json, why) in [
        (file_null, format!("in its schema's form: functions[{f}].loops[0].file is null")),
        (closure_null, "in its schema's form: closure is null".into()),
    ] {
        let (code, _, err) = check_json(json.to_string());
        assert_eq!(code, Some(2), "{err}");
        assert!(err.contains("error: --check-loop-heads") && err.contains(&why), "{err}");
    }
    for (json, why) in [
        (source_array, "not a loop-head manifest in its schema's form: source is"),
        (positional(typed.clone(), 1).to_string(), "not a loop-head manifest in its schema's form"),
        (positional(typed, usize::MAX).to_string(), "invalid type: sequence"),
    ] {
        let (code, _, err) = check_json(json);
        assert_eq!(code, Some(2), "{err}");
        assert!(err.contains("error: --check-loop-heads") && err.contains(why), "{err}");
    }
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn struct_names_scoped() {
    check("tests/cases/struct_names_scoped.sol")
}

#[test]
fn mem_alias_fresh() {
    check("tests/cases/mem_alias_fresh.sol")
}

#[test]
fn mem_param_cycle() {
    check("tests/cases/mem_param_cycle.sol")
}

/// A base constructor that reaches a name a struct and an enum share: with the compiler's names
/// both constructors are verified; in name mode the derived constructor that runs it is refused.
#[test]
fn struct_names_base_ctor() {
    let file = "tests/cases/struct_names_base_ctor.sol";
    check(file);
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, file]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    for (f, want) in [
        ("Base.constructor", "verified"),
        ("Derived.constructor", "verified"),
        ("DerivedWrong.constructor", "failed"),
    ] {
        assert_eq!(got.get(f), Some(&want), "{f}\n{}\n{}", run.stdout, run.stderr);
    }
    // Name mode keys types by name: whatever reaches `Item` is refused.
    name_mode_refuses(
        file,
        &["Base.constructor", "Derived.constructor", "DerivedWrong.constructor", "Derived.ok_item"],
        "several types share the name `Item`",
    );
}

#[test]
fn mem_names_shadow() {
    check("tests/cases/mem_names_shadow.sol")
}

#[test]
fn encode_modifier_args() {
    check("tests/cases/encode_modifier_args.sol")
}

#[test]
fn encode_ptr_scope() {
    let file = "tests/cases/encode_ptr_scope.sol";
    check(file);
    if z3_missing() {
        return;
    }
    // `Leaf`'s constructor runs the pointer `_write` before encoding: no stale hash proof.
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, file]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    let f = "Leaf.constructor";
    assert!(
        matches!(got.get(f), Some(&"unknown" | &"failed")),
        "{f}\n{}\n{}",
        run.stdout,
        run.stderr
    );
}

#[test]
fn encode_modifier_alias() {
    check("tests/cases/encode_modifier_alias.sol")
}

#[test]
fn encode_library_modifier() {
    check("tests/cases/encode_library_modifier.sol")
}

#[test]
fn encode_modifier_fresh() {
    check("tests/cases/encode_modifier_fresh.sol")
}

#[test]
fn modifier_rebind() {
    check("tests/cases/modifier_rebind.sol")
}

#[test]
fn struct_names_alike() {
    if z3_missing() {
        return;
    }
    // `A.Item` and `B.Item` are distinct types, so the call picks `pick(A.Item)`.
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, "tests/cases/struct_names_alike.sol"]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    let f = "Child.bad_alike_overload";
    assert_eq!(got.get(f), Some(&"failed"), "{f}\n{}", run.stdout);
}

#[test]
fn encode_using_overload() {
    check("tests/cases/encode_using_overload.sol")
}

#[test]
fn encode_overload_key() {
    check("tests/cases/encode_overload_key.sol")
}

#[test]
fn storage_pointer_scope() {
    check("tests/cases/storage_pointer_scope.sol")
}

#[test]
fn for_init_shadow() {
    check("tests/cases/for_init_shadow.sol")
}

#[test]
fn for_init_pointer() {
    check("tests/cases/for_init_pointer.sol")
}

#[test]
fn callee_local_scope() {
    check("tests/cases/callee_local_scope.sol")
}

#[test]
fn spec_view_scope() {
    check("tests/cases/spec_view_scope.sol")
}

/// What the Lean export reads by the compiler's names (`emit_lean_spec_hir_scope`) is what the
/// verifier proves: a parameter a local shadows, a spec function's state.
#[test]
fn spec_export_scope() {
    check("tests/cases/spec_export_scope.sol")
}

#[test]
fn env_decl_keys() {
    check("tests/cases/env_decl_keys.sol")
}

#[test]
fn base_call() {
    check("tests/cases/base_call.sol")
}

#[test]
fn modifier_pointer_scope() {
    check("tests/cases/modifier_pointer_scope.sol")
}

#[test]
fn modifier_storage_return() {
    check("tests/cases/modifier_storage_return.sol")
}

#[test]
fn modifier_return_name() {
    check("tests/cases/modifier_return_name.sol")
}

#[test]
fn nested_modifier_return() {
    check("tests/cases/nested_modifier_return.sol")
}

#[test]
fn encode_library_push() {
    check("tests/cases/encode_library_push.sol")
}

#[test]
fn struct_names_other_kind() {
    // With the compiler's names the struct's layout is its own (and the clobber is found).
    let file = "tests/cases/struct_names_other_kind.sol";
    check(file);
    if z3_missing() {
        return;
    }
    // In name mode the storage that reaches it is refused before any query.
    let (got, stderr) = name_mode(file);
    let want = "share the name `Item`";
    assert!(stderr.contains(want), "missing `{want}`\n{stderr}");
    assert!(!got.values().any(|s| s == "verified"), "{got:?}\n{stderr}");
}

#[test]
fn encode_library_scope() {
    check("tests/cases/encode_library_scope.sol")
}

#[test]
fn encode_struct_field() {
    check("tests/cases/encode_struct_field.sol")
}

#[test]
fn struct_array_len() {
    check("tests/cases/struct_array_len.sol")
}

#[test]
fn memory_models_meet() {
    check("tests/cases/memory_models_meet.sol")
}

#[test]
fn sound_scopes() {
    check("tests/cases/sound_scopes.sol")
}

#[test]
fn sound_mod_param_shadow() {
    check("tests/cases/sound_mod_param_shadow.sol")
}

#[test]
fn sound_mod_loop_placeholder() {
    check("tests/cases/sound_mod_loop_placeholder.sol")
}

#[test]
fn sound_ctor_param_shadow() {
    check("tests/cases/sound_ctor_param_shadow.sol")
}

#[test]
fn sound_ctor_base_modifiers() {
    check("tests/cases/sound_ctor_base_modifiers.sol")
}

#[test]
fn sound_ensures_param() {
    check("tests/cases/sound_ensures_param.sol")
}

#[test]
fn sound_calldata_local() {
    check("tests/cases/sound_calldata_local.sol")
}

#[test]
fn sound_calldata_modifier() {
    check("tests/cases/sound_calldata_modifier.sol")
}

#[test]
fn sound_loop_guard_write() {
    check("tests/cases/sound_loop_guard_write.sol")
}

#[test]
fn sound_mem_field_holds_arg() {
    check("tests/cases/sound_mem_field_holds_arg.sol")
}

#[test]
fn sound_mem_shadow_state() {
    check("tests/cases/sound_mem_shadow_state.sol")
}

#[test]
fn sound_ptr_shadow_alias() {
    check("tests/cases/sound_ptr_shadow_alias.sol")
}

#[test]
fn sound_ptr_self_index() {
    check("tests/cases/sound_ptr_self_index.sol")
}

#[test]
fn sound_ptr_branch_rebind() {
    check("tests/cases/sound_ptr_branch_rebind.sol")
}

#[test]
fn sound_ptr_recursion() {
    check("tests/cases/sound_ptr_recursion.sol")
}

#[test]
fn sound_delegate_lock() {
    check("tests/cases/sound_delegate_lock.sol")
}

#[test]
fn sound_transfer_named() {
    check("tests/cases/sound_transfer_named.sol")
}

#[test]
fn sound_transfer_transient() {
    check("tests/cases/sound_transfer_transient.sol")
}

#[test]
fn lib_summary_writes() {
    check("tests/cases/lib_summary_writes.sol")
}

#[test]
fn lib_transient() {
    check("tests/cases/lib_transient.sol")
}

#[test]
fn sound_try_decode() {
    check("tests/cases/sound_try_decode.sol")
}

#[test]
fn sound_names_enum_contract() {
    check("tests/cases/sound_names_enum_contract.sol")
}

#[test]
fn sound_names_enum_enum() {
    let file = "tests/cases/sound_names_enum_enum.sol";
    check(file);
    if z3_missing() {
        return;
    }
    name_mode_refuses(file, &["C.ok_enum"], "share the name");
}

#[test]
fn sound_names_enum_udvt() {
    let file = "tests/cases/sound_names_enum_udvt.sol";
    check(file);
    if z3_missing() {
        return;
    }
    name_mode_refuses(file, &["C.ok_enum_udvt"], "share the name");
}

#[test]
fn sound_names_udvt_shadow() {
    let file = "tests/cases/sound_names_udvt_shadow.sol";
    check(file);
    if z3_missing() {
        return;
    }
    name_mode_refuses(file, &["C.ok_udvt_shadow"], "share the name");
}

#[test]
fn sound_lin_diamond() {
    check("tests/cases/sound_lin_diamond.sol")
}

#[test]
fn sound_overload_erasure() {
    check("tests/cases/sound_overload_erasure.sol")
}

/// A base's private state variable and a derived contract's of the same name are two variables,
/// each use the one the compiler resolves; by name the derived contract is refused.
#[test]
fn sound_state_shared_name() {
    let file = "tests/cases/sound_state_shared_name.sol";
    check(file);
    if z3_missing() {
        return;
    }
    let fns = [
        "Derived.setBase",
        "Derived.bad_set",
        "Derived.ok_keep",
        "Derived.ok_loop_base",
        "Derived.ok_inv_derived",
        "Derived.ok_slots",
        "PlainDerived.bad_set_plain",
        "PlainDerived.ok_keep_plain",
        "GuardDerived.ok_guarded",
    ];
    name_mode_refuses(file, &fns, "several state variables of `Derived` share the name `x`");
    name_mode_refuses(file, &fns, "of `PlainDerived` share the name `y`");
    name_mode_refuses(file, &fns, "of `GuardDerived` share the name `locked`");
    let (got, _) = name_mode(file);
    assert_eq!(got.get("Base.setBase").map(String::as_str), Some("verified"));
    assert_eq!(got.get("Plain.setPlain").map(String::as_str), Some("verified"));
}

#[test]
fn sound_using_udvt_overload() {
    check("tests/cases/sound_using_udvt_overload.sol")
}

#[test]
fn member_call_overloads() {
    check("tests/cases/member_call_overloads.sol")
}

#[test]
fn sound_using_unattached() {
    check("tests/cases/sound_using_unattached.sol")
}

#[test]
fn sound_lit_negative() {
    check("tests/cases/sound_lit_negative.sol")
}

#[test]
fn sound_lit_rational() {
    check("tests/cases/sound_lit_rational.sol")
}

#[test]
fn sound_hash_bytes_args() {
    check("tests/cases/sound_hash_bytes_args.sol")
}

#[test]
fn sound_hash_bytes_flip() {
    check("tests/cases/sound_hash_bytes_flip.sol")
}

#[test]
fn sound_bytes_elem_flip() {
    check("tests/cases/sound_bytes_elem_flip.sol")
}

#[test]
fn sound_hash_first_arg() {
    check("tests/cases/sound_hash_first_arg.sol")
}

#[test]
fn sound_asm_memory() {
    check("tests/cases/sound_asm_memory.sol")
}

#[test]
fn gap_ghost_struct() {
    check("tests/cases/gap_ghost_struct.sol")
}

#[test]
fn gap_import_alias() {
    check("tests/cases/gap_import_alias.sol")
}

#[test]
fn gap_qualified_structs() {
    let file = "tests/cases/gap_qualified_structs.sol";
    check(file);
    if z3_missing() {
        return;
    }
    name_mode_refuses(
        file,
        &["Shadows.ok_shadowed", "Shadows.bad_shadowed"],
        "several structs share the name `Top`",
    );
}

/// Structs, enums and user-defined value types that share a name, each keyed by its
/// declaration; in name mode the file is refused.
#[test]
fn types_by_decl() {
    let file = "tests/cases/types_by_decl.sol";
    check(file);
    if z3_missing() {
        return;
    }
    let (got, stderr) = name_mode(file);
    assert!(stderr.contains("so this file is not verified"), "{stderr}");
    assert!(!got.values().any(|s| s == "verified"), "{got:?}\n{stderr}");
}

#[test]
fn gap_keccak_literal() {
    check("tests/cases/gap_keccak_literal.sol")
}

#[test]
fn gap_keccak_quantified() {
    check("tests/cases/gap_keccak_quantified.sol")
}

#[test]
fn gap_old_return() {
    check("tests/cases/gap_old_return.sol")
}

#[test]
fn gap_lowlevel_helper() {
    check("tests/cases/gap_lowlevel_helper.sol")
}

#[test]
fn gap_rlp_alias() {
    check("tests/cases/gap_rlp_alias.sol")
}

#[test]
fn memory_must_alias() {
    check("tests/cases/memory_must_alias.sol")
}

#[test]
fn memory_havoc_call() {
    check("tests/cases/memory_havoc_call.sol")
}

#[test]
fn gap_asm_scratch() {
    check("tests/cases/gap_asm_scratch.sol")
}

#[test]
fn gap_spec_uninterpreted() {
    check("tests/cases/gap_spec_uninterpreted.sol")
}

#[test]
fn gap_qualified_files() {
    check("tests/cases/gap_qualified_files.sol")
}

#[test]
fn gap_bytes_contents() {
    check("tests/cases/gap_bytes_contents.sol")
}

#[test]
fn gap_packed_hash() {
    check("tests/cases/gap_packed_hash.sol")
}

#[test]
fn gap_returndata() {
    check("tests/cases/gap_returndata.sol")
}

#[test]
fn gap_mcopy() {
    check("tests/cases/gap_mcopy.sol")
}

#[test]
fn modifier_loops() {
    check("tests/cases/modifier_loops.sol")
}

#[test]
fn do_while() {
    check("tests/cases/do_while.sol")
}

#[test]
fn base_qualified_call() {
    check("tests/cases/base_qualified_call.sol")
}

#[test]
fn this_call_specs() {
    check("tests/cases/this_call_specs.sol")
}

#[test]
fn selfdestruct() {
    check("tests/cases/selfdestruct.sol")
}

#[test]
fn storage_arg_reach() {
    check("tests/cases/storage_arg_reach.sol")
}

/// Calls through `this` run this contract's own function; from the constructor, where this
/// address holds no code yet, the call keeps the model of any external call.
#[test]
fn self_calls() {
    let file = "tests/cases/self_calls.sol";
    check(file);
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, file]);
    let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
    let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
    let got: BTreeMap<&str, &str> =
        rows.iter().map(|r| (r.func.as_str(), r.status.as_str())).collect();
    let f = "SelfCallCtor.constructor";
    assert_eq!(got.get(f), Some(&"failed"), "{f}\n{}\n{}", run.stdout, run.stderr);
}

#[test]
fn ctor_fixed() {
    check("tests/cases/ctor_fixed.sol")
}

#[test]
fn widen() {
    check("tests/cases/widen.sol")
}

#[test]
fn reveal_range() {
    check("tests/cases/reveal_range.sol")
}

#[test]
fn opaque_recursion() {
    check("tests/cases/opaque_recursion.sol")
}

#[test]
fn reveal_alias() {
    check("tests/cases/reveal_alias.sol")
}

#[test]
fn reveal_mutual() {
    check("tests/cases/reveal_mutual.sol")
}

#[test]
fn reveal_view() {
    check("tests/cases/reveal_view.sol")
}

#[test]
fn use_range() {
    check("tests/cases/use_range.sol")
}

#[test]
fn entry_call_invs() {
    check("tests/cases/entry_call_invs.sol")
}

#[test]
fn entry_call_invs_derived() {
    check("tests/cases/entry_call_invs_derived.sol")
}

#[test]
fn member_vs_library() {
    check("tests/cases/member_vs_library.sol")
}

#[test]
fn lib_code_epoch() {
    check("tests/cases/lib_code_epoch.sol")
}

#[test]
fn view_from_lib() {
    check("tests/cases/view_from_lib.sol")
}

/// The Lean module of a spec export, rendered the way `--emit-lean-spec` renders it.
#[path = "../src/spec_print.rs"]
#[allow(dead_code)]
mod spec_print;

/// Where the Lean module shows what a `spec_export` document does not hold (see
/// `crates/verify/README.md`), so the document alone renders it otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gap {
    /// A struct invariant's field reads, which the module writes in one more pair of
    /// parentheses.
    Fields,
}

/// The cases whose module the document alone does not render byte for byte, with why.
const GAPS: &[(&str, Gap)] =
    &[("lean_export", Gap::Fields), ("lean_export_same_name", Gap::Fields)];

/// `s` without the parentheses that only wrap another parenthesized group: `((x))` is `(x)`.
fn undouble(s: &str) -> String {
    let b = s.as_bytes();
    let mut close = vec![usize::MAX; b.len()];
    let mut open = vec![];
    for (i, c) in b.iter().enumerate() {
        match c {
            b'(' => open.push(i),
            b')' => {
                if let Some(o) = open.pop() {
                    close[o] = i;
                }
            }
            _ => {}
        }
    }
    let mut drop = vec![false; b.len()];
    for i in 0..b.len() {
        let j = close[i];
        if j != usize::MAX && i + 1 < j && b[i + 1] == b'(' && close[i + 1] == j - 1 {
            drop[i] = true;
            drop[j] = true;
        }
    }
    s.char_indices().filter(|(i, _)| !drop[*i]).map(|(_, c)| c).collect()
}

/// The spec export `json` reads back as a `spec_export` document, and renders as the module
/// `lean` (`--emit-lean-spec`'s output in the same run) that `module` names. Where the module
/// shows what the document does not hold (`GAPS`), what the document does hold renders the same.
fn spec_json_agrees(case: &str, module: &str, json: &str, lean: &str) {
    use solar_certify_schema::{Body, spec::SpecExport};
    let doc = SpecExport::read(json).unwrap_or_else(|e| panic!("{case}: {e}"));
    for c in &doc.contracts {
        assert_eq!(c.facts.len(), c.bundle.spec.specs.len(), "{case}: facts of {}", c.name);
    }
    let rendered = spec_print::module(&doc, module, &[]);
    match GAPS.iter().find(|g| g.0 == case).map(|g| g.1) {
        None => assert_eq!(rendered, lean, "{case}: the document renders another module"),
        Some(Gap::Fields) => {
            assert_ne!(rendered, lean, "{case}: no longer a gap");
            assert_eq!(undouble(&rendered), undouble(lean), "{case}");
        }
    }
}

/// Runs `--emit-lean-spec` and `--emit-spec-json` in one run on `file` (with `SOLAR_VERIFY_NO_HIR`
/// when `!hir`), and returns the module and the document.
fn emit_both(file: &Path, module: &str, hir: bool) -> (String, String) {
    static NEXT_DIR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let stem = file.file_stem().unwrap().to_str().unwrap();
    let seq = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir()
        .join(format!("solar-verify-spec-json-{stem}-{hir}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (lean, json) = (dir.join("out.lean"), dir.join("out.json"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
    cmd.args(["--emit-lean-spec", lean.to_str().unwrap()])
        .args(["--emit-spec-json", json.to_str().unwrap()])
        .args(["--lean-spec-module", module])
        .arg(file)
        .env("NO_COLOR", "1");
    if !hir {
        cmd.env("SOLAR_VERIFY_NO_HIR", "1");
    }
    let o = cmd.output().expect("run solar-verify");
    assert!(o.status.success(), "{}: {}", file.display(), String::from_utf8_lossy(&o.stderr));
    let out = (std::fs::read_to_string(&lean).unwrap(), std::fs::read_to_string(&json).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// The top-level Lean export cases of `snapshots/`, with their modules' last name.
const LEAN_CASES: &[(&str, &str)] = &[
    ("lean_export", "Test"),
    ("lean_export_enum", "Enum"),
    ("lean_export_enum_scope", "EnumScope"),
    ("lean_export_inherit_scope", "InheritScope"),
    ("lean_export_same_name", "SameName"),
    ("lean_straight_line", "lean_straight_line"),
    ("lean_straight_line_scope", "lean_straight_line_scope"),
    ("lean_export_struct_mapping", "StructMapping"),
];

/// `--emit-spec-json` writes each top-level Lean export case's specs as a `spec_export` document
/// (`snapshots/<case>.json`), which reads back and renders as the module `--emit-lean-spec`
/// writes in the same run.
#[test]
fn emit_spec_json() {
    for &(case, module) in LEAN_CASES {
        let f = Path::new("tests/snapshots").join(format!("{case}.sol"));
        let module = format!("SolidCore.Spec.Export.{module}");
        let (lean, json) = emit_both(&f, &module, true);
        assert_data_eq!(tidy(&lean), snapbox::Data::read_from(&f.with_extension("lean"), None));
        assert_data_eq!(json.clone(), snapbox::Data::read_from(&f.with_extension("json"), None));
        spec_json_agrees(case, &module, &json, &lean);
    }
}

/// Each file of `snapshots/lean_both_modes` exports, in both modes, the `spec_export` document
/// its `.json` snapshot pins, which reads back and renders as the module of the same run.
#[test]
fn emit_spec_json_both_modes() {
    let mut files: Vec<_> = std::fs::read_dir("tests/snapshots/lean_both_modes")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "sol"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for f in files {
        let stem = f.file_stem().unwrap().to_str().unwrap().to_string();
        let module = format!("SolidCore.Spec.Export.{stem}");
        for hir in [true, false] {
            let (lean, json) = emit_both(&f, &module, hir);
            assert_data_eq!(tidy(&lean), snapbox::Data::read_from(&f.with_extension("lean"), None));
            assert_data_eq!(
                json.clone(),
                snapbox::Data::read_from(&f.with_extension("json"), None)
            );
            spec_json_agrees(&stem, &module, &json, &lean);
        }
    }
}

/// A spec that reads a mapping inside a struct (`snapshots/lean_export_struct_mapping.sol`) names
/// the read in its facts' `unclassified`, in both modes, and lists the slots of the mappings it
/// reads at a literal slot as before, so a consumer that needs every slot can refuse it.
#[test]
fn spec_json_names_unclassified_mapping_reads() {
    use solar_certify_schema::{
        Body, Int,
        spec::{MappingSlots, SpecExport},
    };
    let f = Path::new("tests/snapshots/lean_export_struct_mapping.sol");
    for hir in [true, false] {
        let (_, json) = emit_both(f, "SolidCore.Spec.Export.StructMapping", hir);
        let doc = SpecExport::read(&json).unwrap();
        let facts = &doc.contracts[0].facts;
        let owe = facts.iter().find(|f| f.name == "Ledger.owe").unwrap();
        assert_eq!(
            owe.unclassified,
            ["mapping read through `.offset (.slot 2) (.lit 1)`, whose base is neither a literal \
              slot nor a mapping of one"],
            "hir={hir}"
        );
        assert_eq!(
            owe.slots,
            MappingSlots { flat: vec![Int::from(0)], nested: vec![Int::from(1)] },
            "hir={hir}"
        );
        let pay = facts.iter().find(|f| f.name == "Ledger.pay").unwrap();
        assert!(pay.unclassified.is_empty(), "hir={hir}");
        assert_eq!(pay.slots, MappingSlots { flat: vec![Int::from(0)], nested: vec![] });
        // A consumer that needs every mapping slot keeps `pay` and refuses `owe`.
        let complete: Vec<&str> =
            facts.iter().filter(|f| f.unclassified.is_empty()).map(|f| f.name.as_str()).collect();
        assert_eq!(complete, ["Ledger.pay"], "hir={hir}");
    }
}

/// `--jobs 2` with `--emit-spec-json` and `--emit-lean-spec`, together or alone, writes the same
/// files as `--jobs 1`: the exports never run in `--jobs` children, which would exit 0 without
/// writing them.
#[test]
fn spec_exports_with_jobs() {
    let f = "tests/snapshots/lean_both_modes/ghost_sets.sol";
    let dir = scratch("spec-exports-jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let emit = |jobs: &str, json: bool, lean: bool| {
        let (j, l) = (
            dir.join(format!("{jobs}-{json}-{lean}.json")),
            dir.join(format!("{jobs}-{json}-{lean}.lean")),
        );
        let mut args = vec!["--jobs", jobs];
        let (js, ls) = (j.to_str().unwrap().to_string(), l.to_str().unwrap().to_string());
        if json {
            args.extend(["--emit-spec-json", &js]);
        }
        if lean {
            args.extend(["--emit-lean-spec", &ls]);
        }
        args.push(f);
        let run = run_verifier(&args);
        assert_eq!(run.code, Some(0), "--jobs {jobs}: {}{}", run.stdout, run.stderr);
        let read = |p: &Path, wanted: bool| {
            assert_eq!(p.exists(), wanted, "--jobs {jobs}: {}", p.display());
            wanted.then(|| std::fs::read_to_string(p).unwrap())
        };
        (read(&j, json), read(&l, lean))
    };
    for (json, lean) in [(true, false), (false, true), (true, true)] {
        assert_eq!(emit("2", json, lean), emit("1", json, lean), "json={json} lean={lean}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The declarations of a Lean module by name (`C`, `C_ghostSets`, `C_wf`...), each the
/// paragraph that declares it, with its doc comment.
fn decls(module: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for block in module.split("\n\n") {
        let Some(name) = block
            .lines()
            .find_map(|l| l.strip_prefix("def ").or_else(|| l.strip_prefix("theorem ")))
            .and_then(|l| l.split_whitespace().next())
        else {
            continue;
        };
        assert!(out.insert(name.to_string(), block.to_string()).is_none(), "{name} twice");
    }
    out
}

/// What the module states of each contract beside its bundle `C`: `C` followed by these.
const SIDE_CONSTANTS: &[&str] =
    &["_ghostSets", "_ctor", "_ctorGhostSets", "_ghostRefused", "_ctorRefused"];

/// Whether the `spec_export` document `json` holds each contract's bundle exactly as the module
/// `lean` (`module`) states `def C : Bundle`, and renders every constant beside it
/// (`SIDE_CONSTANTS`) from the document alone as the module states it, with no declaration more
/// or less. Where the module shows what the document does not hold (`GAPS`), the bundle agrees up
/// to those parentheses.
fn bundles_agree(case: &str, module: &str, json: &str, lean: &str) -> Result<(), String> {
    use solar_certify_schema::{Body, spec::SpecExport};
    let doc = SpecExport::read(json).map_err(|e| format!("{case}: {e}"))?;
    let rendered = decls(&spec_print::module(&doc, module, &[]));
    let lean = decls(lean);
    let gap = GAPS.iter().any(|g| g.0 == case);
    for c in &doc.contracts {
        let n = &c.name;
        let (Some(r), Some(l)) = (rendered.get(n), lean.get(n)) else {
            return Err(format!("{case}: no bundle {n}"));
        };
        if if gap { undouble(r) != undouble(l) } else { r != l } {
            return Err(format!(
                "{case}: the document's bundle {n} is not the module's:\n{r}\n{l}"
            ));
        }
        for side in SIDE_CONSTANTS {
            let k = format!("{n}{side}");
            if rendered.get(&k) != lean.get(&k) {
                return Err(format!("{case}: {k} renders otherwise from the document"));
            }
        }
    }
    if !rendered.keys().eq(lean.keys()) {
        return Err(format!("{case}: declarations {:?}, not {:?}", rendered.keys(), lean.keys()));
    }
    Ok(())
}

/// Every Lean spec export case (`LEAN_CASES`, `snapshots/lean_both_modes` and
/// `snapshots/lean_hir_scope`): the bundle its `spec_export` document holds renders as the
/// `def C : Bundle` of the module of the same run, which is the case's `.lean` snapshot, and
/// every constant beside it (`C_ghostSets`, `C_ctor`, `C_ctorGhostSets`, `C_ghostRefused`,
/// `C_ctorRefused`) renders from the document alone as the module states it.
#[test]
fn spec_json_bundle_is_the_lean_bundle() {
    let snapshots = Path::new("tests/snapshots");
    let mut cases: Vec<(std::path::PathBuf, String)> = LEAN_CASES
        .iter()
        .map(|(case, module)| (snapshots.join(format!("{case}.sol")), module.to_string()))
        .collect();
    for dir in ["lean_both_modes", "lean_hir_scope"] {
        let mut files: Vec<_> = std::fs::read_dir(snapshots.join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "sol"))
            .collect();
        files.sort();
        assert!(!files.is_empty());
        cases.extend(files.into_iter().map(|f| {
            let stem = f.file_stem().unwrap().to_str().unwrap().to_string();
            (f, stem)
        }));
    }
    let mut constants = BTreeMap::<&str, usize>::new();
    for (f, module) in cases {
        let case = f.file_stem().unwrap().to_str().unwrap();
        let module = format!("SolidCore.Spec.Export.{module}");
        let (lean, json) = emit_both(&f, &module, true);
        assert_data_eq!(tidy(&lean), snapbox::Data::read_from(&f.with_extension("lean"), None));
        bundles_agree(case, &module, &json, &lean).unwrap();
        for name in decls(&lean).keys() {
            if let Some(side) = SIDE_CONSTANTS.iter().find(|s| name.ends_with(*s)) {
                *constants.entry(side).or_default() += 1;
            }
        }
    }
    // Every kind of constant beside the bundle is covered.
    for side in SIDE_CONSTANTS {
        assert!(
            constants.get(side).is_some_and(|n| *n > 0),
            "no case states C{side}: {constants:?}"
        );
    }
}

/// A document whose bundle holds what the module states beside it (a function's ghost sets, the
/// constructor's spec) is not the module's bundle: `bundles_agree` refuses it.
#[test]
fn spec_json_bundle_refuses_side_constants_inside() {
    for (case, edit) in [("ghost_sets", "ghost sets"), ("ctor_spec", "constructor")] {
        let f = Path::new("tests/snapshots/lean_both_modes").join(format!("{case}.sol"));
        let module = format!("SolidCore.Spec.Export.{case}");
        let (lean, json) = emit_both(&f, &module, true);
        bundles_agree(case, &module, &json, &lean).unwrap();
        use solar_certify_schema::{
            Body,
            spec::{CtorSpec, SpecExport},
        };
        let mut doc = SpecExport::read(&json).unwrap();
        let c = &mut doc.contracts[0];
        if edit == "ghost sets" {
            // The first function's ghost transition, inside its `FnSpec` as well.
            let (name, (_, sets)) = c.ghost_sets[0].clone();
            assert!(!sets.is_empty(), "{case}: no ghost sets");
            let spec = c.bundle.spec.specs.iter_mut().find(|s| s.name == name).unwrap();
            spec.ghost_sets = sets;
        } else {
            let e = c.ctor_export.clone().unwrap_or_else(|| panic!("{case}: no constructor spec"));
            c.bundle.spec.ctor =
                Some(CtorSpec { params: e.params, requires: e.requires, ensures: e.ensures });
        }
        let edited = doc.write();
        let e = bundles_agree(case, &module, &edited, &lean).unwrap_err();
        assert!(e.contains("is not the module's"), "{case}: {e}");
    }
}

/// `--emit-loop-heads-doc` writes Counter's loop heads as a `loop_heads` document
/// (`cases/loop_heads/Counter.loop-heads.doc.json`, its exporter digest left out): the same
/// loops, terms and slots as `--emit-loop-heads`, with each loop's span and each function's
/// failures.
#[test]
fn loop_heads_doc() {
    use solar_certify_schema::{Body, loops::LoopHeads};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases/loop_heads");
    let out =
        std::env::temp_dir().join(format!("solar-verify-loop-heads-doc-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let emitted = out.join("Counter.loop-heads.doc.json");
    let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--dry-run", "--no-infer", "--emit-loop-heads-doc", emitted.to_str().unwrap()])
        .arg("Counter.sol")
        .current_dir(&dir)
        .env("NO_COLOR", "1")
        .env("SOLAR_TEST_VERSION", "1")
        .output()
        .expect("run solar-verify");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!err.contains("loop-heads document"), "{err}");
    let mut doc = LoopHeads::read(&std::fs::read_to_string(&emitted).unwrap()).unwrap();
    assert!(doc.exporter_sha256.take().is_some(), "the exporter's digest is recorded");
    let span = &doc.functions.iter().find(|f| f.function == "Counter.bump").unwrap().loops[0].span;
    let src = std::fs::read_to_string(dir.join("Counter.sol")).unwrap();
    assert!(src[span.start as usize..span.end as usize].starts_with("for ("), "{span:?}");
    assert_data_eq!(doc.write(), file!["cases/loop_heads/Counter.loop-heads.doc.json"]);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn read_requires() {
    check("tests/cases/read_requires.sol")
}

/// A read hook on a public variable refuses the file: its getter reads every key.
#[test]
fn read_requires_public() {
    let run = run_verifier(&["--dry-run", "tests/cases/read_requires_public.sol"]);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains("@custom:read-requires on a public state variable"),
        "{}",
        run.stderr
    );
    assert!(!run.stdout.contains("PublicHook.create"), "{}", run.stdout);
}

/// A read hook's condition runs at every read: one that writes state, real or ghost, is no
/// erasable ghost code, and nothing in the file is verified.
#[test]
fn read_requires_effect() {
    let run = run_verifier(&["--dry-run", "tests/cases/read_requires_effect.sol"]);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains("ghost code writes real `allowed`"), "{}", run.stderr);
    assert!(
        run.stderr.contains("a @custom:read-requires condition writes `seen`"),
        "{}",
        run.stderr
    );
    assert!(!run.stdout.contains("HookEffect.readMutatesProof"), "{}", run.stdout);
    assert!(!run.stdout.contains("HookEffectGhost.readMutatesGhost"), "{}", run.stdout);
}

#[test]
fn read_requires_writes() {
    check("tests/cases/read_requires_writes.sol")
}

/// In name mode (`SOLAR_VERIFY_NO_HIR`), every `ok_*` function of `file` verifies and no other
/// function `check` tests (`bad_*`, or one with `// expect:` lines) does.
fn check_name_mode(file: &str) {
    if z3_missing() {
        return;
    }
    let src = std::fs::read_to_string(file).unwrap();
    let (got, stderr) = name_mode(file);
    let lines: Vec<&str> = src.lines().collect();
    for (ln, line) in lines.iter().enumerate() {
        let Some(pos) = line.find("function ") else { continue };
        let name: String =
            line[pos + 9..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let expects = lines[..ln]
            .iter()
            .rev()
            .take_while(|l| l.trim_start().starts_with("//"))
            .any(|l| l.trim_start().starts_with("// expect:"));
        let st: Vec<&str> = got
            .iter()
            .filter(|(k, _)| k.rsplit('.').next() == Some(name.as_str()))
            .map(|(_, v)| v.as_str())
            .collect();
        if name.starts_with("ok_") {
            assert!(
                !st.is_empty() && st.iter().all(|s| *s == "verified"),
                "{name}: {st:?}\n{stderr}"
            );
        } else if name.starts_with("bad_") || expects {
            assert!(!st.contains(&"verified"), "{name}: {st:?}\n{stderr}");
        }
    }
}

/// A read hook's condition is evaluated in the state alone and adds nothing to the proof of the
/// code around the read, in both modes.
#[test]
fn read_requires_isolated() {
    let file = "tests/cases/read_requires_isolated.sol";
    check(file);
    check_name_mode(file);
}

/// Names starting with `__` are the spec parser's own: a read hook naming one refuses the file.
#[test]
fn read_requires_reserved() {
    let run = run_verifier(&["--dry-run", "tests/cases/read_requires_reserved.sol"]);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains("may not name anything starting with `__`"), "{}", run.stderr);
    assert!(!run.stdout.contains("Reserved.read"), "{}", run.stdout);
}

#[test]
fn real_ghost() {
    check("tests/cases/real_ghost.sol")
}

/// Code that reads a real ghost is no erasable ghost code: nothing in the file is verified.
#[test]
fn real_ghost_code() {
    let run = run_verifier(&["--dry-run", "tests/cases/real_ghost_code.sol"]);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains("ghost code is not erasable"), "{}", run.stderr);
    assert!(!run.stdout.contains("RealInCode.leak"), "{}", run.stdout);
}

/// `real` is the mathematical reals: a quantifier over it ranges over irrational numbers.
#[test]
fn real_domain() {
    check("tests/cases/real_domain.sol")
}

/// A rational value reaches no integer place, and a rational place takes no value of another sort,
/// in both modes.
#[test]
fn real_sinks_write() {
    let file = "tests/cases/real_sinks_write.sol";
    check(file);
    check_name_mode(file);
}

/// Where the code declares something named `real`, `real(x)` is its call and no rational is read
/// into the proof by that name, in both modes.
#[test]
fn real_declared() {
    let file = "tests/cases/real_declared.sol";
    check(file);
    check_name_mode(file);
}

/// `real` in a `@custom:check`: the function that assumes the check is refused, in both modes, and
/// `--instrument` fails rather than write a `require` of it.
#[test]
fn real_check() {
    let file = "tests/cases/real_check.sol";
    check(file);
    check_name_mode(file);
    let run = instrument_refused(file, "real-check");
    assert!(
        run.stderr.contains("real() is proof-only, and the check becomes a require"),
        "{}",
        run.stderr
    );
}

/// `sum(m)` is the sum of a mapping's values: each write moves it by the change at its key, and
/// an entry is at most the sum, so a total kept beside a mapping is proved equal to it, in both
/// modes; a write it does not follow, a call that writes the mapping without saying how, or a
/// call that may reenter leaves it unknown. The constructor establishes the invariant from the
/// empty mapping, and one that writes the mapping alone does not.
#[test]
fn mapping_sum() {
    for file in [
        "tests/cases/mapping_sum.sol",
        "tests/cases/mapping_sum_frame.sol",
        "tests/cases/mapping_sum_quantified.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
    if z3_missing() {
        return;
    }
    let run = run_verifier(&["--json", "--timeout", TIMEOUT, "tests/cases/mapping_sum.sol"]);
    let got = statuses(&run.stdout);
    assert_eq!(got["constructor"], ["verified", "failed"], "{}", run.stderr);
}

/// `sum` takes only a state variable that is a mapping from a value type to an unsigned integer,
/// in both modes; where the code declares something named `sum`, a spec's `sum(..)` calls it.
#[test]
fn mapping_sum_refused() {
    for file in ["tests/cases/mapping_sum_refused.sol", "tests/cases/mapping_sum_declared.sol"] {
        check(file);
        check_name_mode(file);
    }
}

/// `sum` in a `@custom:check`: the function that assumes the check is refused, and
/// `--instrument` fails rather than write a `require` of it.
#[test]
fn mapping_sum_check() {
    let file = "tests/cases/mapping_sum_check.sol";
    check(file);
    let out =
        std::env::temp_dir().join(format!("solar-verify-sum-check-{}.sol", std::process::id()));
    let run = run_verifier(&["--instrument", out.to_str().unwrap(), file]);
    let _ = std::fs::remove_file(&out);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains("sum() is proof-only, and the check becomes a require"),
        "{}",
        run.stderr
    );
}

/// Each `--json` row names its function by signature, so overloads differ, and each obligation
/// has an id that its function, kind and spec alone set: reordering and moving specs and
/// functions, or respacing a spec, keeps every id, and editing a spec changes only its own, in
/// both modes.
#[test]
fn obligation_ids_stable() {
    let before = obligation_ids("tests/cases/obligation_ids.sol");
    let after = obligation_ids("tests/cases/obligation_ids_moved.sol");
    let sigs: Vec<&str> = before.keys().map(String::as_str).collect();
    assert_eq!(
        sigs,
        ["Ids.add(uint256)", "Ids.constructor()", "Ids.pick(address)", "Ids.pick(uint256)"]
    );
    for (sig, obligations) in &before {
        if sig == "Ids.pick(address)" {
            assert_ne!(after[sig], *obligations, "{sig}: its spec was edited");
            assert_eq!(after[sig].len(), obligations.len(), "{sig}");
        } else {
            assert_eq!(after[sig], *obligations, "{sig}");
        }
    }
    let add = &before["Ids.add(uint256)"];
    assert!(
        add.iter().any(|(_, kind, spec)| kind == "postcondition not satisfied"
            && spec.as_deref() == Some("result == total")),
        "{add:?}"
    );
    // Overloads with one spec each have different ids.
    assert_ne!(before["Ids.pick(address)"], before["Ids.pick(uint256)"]);
    let out = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args(["--dry-run", "--json", "tests/cases/obligation_ids.sol"])
        .env("SOLAR_VERIFY_NO_HIR", "1")
        .output()
        .expect("run solar-verify");
    let name_mode: Vec<String> =
        rows(&String::from_utf8_lossy(&out.stdout)).into_iter().map(|r| r.sig).collect();
    assert!(name_mode.iter().any(|s| s == "Ids.pick(address)"), "{name_mode:?}");
    assert!(name_mode.iter().any(|s| s == "Ids.pick(uint256)"), "{name_mode:?}");
}

/// Calling a function pointer that a hooked variable holds, or taking its selector, is a read of
/// the variable, in both modes.
#[test]
fn read_requires_pointer() {
    let file = "tests/cases/read_requires_pointer.sol";
    check(file);
    check_name_mode(file);
}

/// A base's hook names the base's private variable where a derived contract declares another of
/// its name. Name mode refuses names two variables share.
#[test]
fn read_requires_private() {
    check("tests/cases/read_requires_private.sol")
}

/// A call through a function pointer a hooked variable holds, assigned in the function, reads the
/// variable, in both modes.
#[test]
fn read_requires_pointer_set() {
    let file = "tests/cases/read_requires_pointer_set.sol";
    check(file);
    check_name_mode(file);
}

/// The selector of a function a hooked struct's field holds reads the struct, in both modes.
#[test]
fn read_requires_selector_field() {
    let file = "tests/cases/read_requires_selector_field.sol";
    check(file);
    check_name_mode(file);
}

/// The selector of a function a field holds reads its holder through a storage pointer too, even
/// one named like a contract, while `this.f.selector` keeps its constant, in both modes.
#[test]
fn read_requires_selector_alias() {
    let file = "tests/cases/read_requires_selector_alias.sol";
    check(file);
    check_name_mode(file);
}

/// A real binds to a helper's parameter or result of another type only by converting an integer,
/// in both modes.
#[test]
fn real_bind() {
    let file = "tests/cases/real_bind.sol";
    check(file);
    check_name_mode(file);
}

/// A @custom:check that calls `real` is found from the parsed check, in both modes, and
/// `--instrument` fails rather than write a `require` of it.
#[test]
fn real_check_parsed() {
    for (i, file) in ["tests/cases/real_check_parsed.sol", "tests/cases/real_check_options.sol"]
        .iter()
        .enumerate()
    {
        check(file);
        check_name_mode(file);
        let run = instrument_refused(file, &format!("real-check-parsed-{i}"));
        assert!(
            run.stderr.contains("real() is proof-only, and the check becomes a require"),
            "{file}: {}",
            run.stderr
        );
    }
}

/// A @custom:check whose text spells `real(` in a string literal calls no `real`: it verifies in
/// both modes, and `--instrument` writes it.
#[test]
fn real_check_string() {
    let file = "tests/cases/real_check_string.sol";
    check(file);
    check_name_mode(file);
    let out = std::env::temp_dir()
        .join(format!("solar-verify-real-check-string-{}.sol", std::process::id()));
    let run = run_verifier(&["--instrument", out.to_str().unwrap(), file]);
    let written = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(written.contains("require("), "{written}");
}

/// A @custom:check where the code declares `require`: the check would call that declaration, not
/// the builtin the proof assumes, so the function is refused in both modes, and `--instrument`
/// fails rather than write it.
#[test]
fn check_require_declared() {
    let file = "tests/cases/check_require_declared.sol";
    check(file);
    check_name_mode(file);
    let run = instrument_refused(file, "check-require-declared");
    assert!(run.stderr.contains("the code declares `require`"), "{}", run.stderr);
}

/// Runs `--instrument` on `file`, whose specs have errors, and asserts that it fails and writes
/// nothing: neither the file nor its insertions where there were none, and outputs already there
/// are left byte for byte. Returns the first run.
fn instrument_refused(file: &str, tag: &str) -> Run {
    let out =
        std::env::temp_dir().join(format!("solar-verify-refused-{tag}-{}.sol", std::process::id()));
    let sidecar = std::path::PathBuf::from(format!("{}.insertions.json", out.display()));
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&sidecar);
    let run = run_verifier(&["--instrument", out.to_str().unwrap(), file]);
    let wrote = (out.exists(), sidecar.exists());
    // earlier outputs at both paths
    let (old_out, old_sidecar) = (b"// an earlier output\n".to_vec(), b"[[0,\"x\"]]".to_vec());
    std::fs::write(&out, &old_out).unwrap();
    std::fs::write(&sidecar, &old_sidecar).unwrap();
    let again = run_verifier(&["--instrument", out.to_str().unwrap(), file]);
    let kept = (std::fs::read(&out).unwrap(), std::fs::read(&sidecar).unwrap());
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&sidecar);
    assert_eq!(wrote, (false, false), "{file}: {}", run.stderr);
    assert_eq!(kept, (old_out, old_sidecar), "{file}: an earlier output changed");
    for r in [&run, &again] {
        assert_eq!(r.code, Some(1), "{file}: {}", r.stderr);
        assert!(
            r.stderr.lines().any(|l| l
                == "error: nothing instrumented: the file's specs have errors, so no `@custom:check` is written"),
            "{file}: {}",
            r.stderr
        );
    }
    run
}

/// The arguments and returns of an interface call bind as its types take them, in both modes.
#[test]
fn real_bind_interface() {
    let file = "tests/cases/real_bind_interface.sol";
    check(file);
    check_name_mode(file);
}

#[test]
fn succeeds_to_here() {
    check("tests/cases/succeeds_to_here.sol")
}

/// `--emit-lean-spec` and `--emit-spec-json` refuse a function whose succeeds-if holds only up to
/// its `@custom:succeeds-to-here` statement: an exported `succeedsIf` says that the call returns.
#[test]
fn emit_lean_spec_succeeds_to_here() {
    for (flag, ext) in [("--emit-lean-spec", "lean"), ("--emit-spec-json", "json")] {
        let out = std::env::temp_dir()
            .join(format!("solar-verify-lean-partial-{}.{ext}", std::process::id()));
        let run =
            run_verifier(&[flag, out.to_str().unwrap(), "tests/cases/succeeds_to_here_lean.sol"]);
        let written = out.exists();
        let _ = std::fs::remove_file(&out);
        assert_ne!(run.code, Some(0), "{flag}: {}", run.stderr);
        assert!(
            run.stderr.contains("the succeeds-if holds only up to this statement"),
            "{flag}: {}",
            run.stderr
        );
        assert!(!written, "{flag}: {}", run.stderr);
    }
}

#[test]
fn memalias_writes() {
    check("tests/cases/memalias_writes.sol")
}

#[test]
fn clz() {
    check("tests/cases/clz.sol")
}

#[test]
fn arraylit() {
    check("tests/cases/arraylit.sol")
}

/// In name mode (`SOLAR_VERIFY_NO_HIR`) too, every `bad_*` function of `file` fails or is
/// refused.
fn name_mode_bad(file: &str) {
    if z3_missing() {
        return;
    }
    let (got, stderr) = name_mode(file);
    let bad: Vec<_> = got
        .iter()
        .filter(|(f, _)| f.rsplit('.').next().is_some_and(|n| n.starts_with("bad_")))
        .collect();
    assert!(!bad.is_empty(), "no bad_* function\n{stderr}");
    for (f, s) in bad {
        assert!(s == "failed" || s == "unsupported", "{f}: {s}\n{stderr}");
    }
}

#[test]
fn arraylit_name_mode() {
    name_mode_bad("tests/cases/arraylit.sol");
}

#[test]
fn recursion() {
    check("tests/cases/recursion.sol")
}

/// A global's name that the code shadows (`keccak256`, `require`, `abi`, `msg`, ..) never gets the
/// global's meaning, in both modes: the call runs the code it names, or the use is not supported.
#[test]
fn builtin_shadow() {
    let file = "tests/cases/builtin_shadow.sol";
    check(file);
    check_name_mode(file);
}

/// A global's name that only an out-of-scope declaration takes (a base's private function) means
/// the global where it is called, and a library named `abi` gives no fresh memory, in both modes.
#[test]
fn builtin_shadow_scope() {
    for file in ["tests/cases/builtin_shadow_private.sol", "tests/cases/abi_fresh_shadow.sol"] {
        check(file);
        check_name_mode(file);
    }
}

/// A spec's call of a declared global's name, and a struct constructor of such a name, get no
/// builtin meaning, in both modes.
#[test]
fn builtin_shadow_unresolved() {
    for file in ["tests/cases/builtin_shadow_spec.sol", "tests/cases/builtin_shadow_struct.sol"] {
        check(file);
        check_name_mode(file);
    }
}

#[test]
fn create_quiet() {
    check("tests/cases/create_quiet.sol")
}

#[test]
fn create_quiet_writes() {
    check("tests/cases/create_quiet_writes.sol")
}

#[test]
fn create_quiet_name_mode() {
    name_mode_bad("tests/cases/create_quiet.sol");
}

#[test]
fn shl_spec() {
    check("tests/cases/shl_spec.sol")
}

#[test]
fn shr_spec() {
    check("tests/cases/shr_spec.sol")
}

#[test]
fn struct_len() {
    check("tests/cases/struct_len.sol")
}

/// A parameter named `abi` gives no quiet initcode, in both modes.
#[test]
fn create_quiet_shadow() {
    let file = "tests/cases/create_quiet_shadow.sol";
    check(file);
    check_name_mode(file);
}

/// A creation's initcode prefix is read in the creating contract: its state variable named like a
/// library is that variable, so the prefix is no quiet constant, in both modes.
#[test]
fn create_quiet_owner() {
    let file = "tests/cases/create_quiet_owner.sol";
    check(file);
    check_name_mode(file);
}

/// A creation's initcode prefix is the creating contract's own constant, not a file-level one of
/// its name, in both modes.
#[test]
fn create_quiet_own_constant() {
    let file = "tests/cases/create_quiet_own_constant.sol";
    check(file);
    check_name_mode(file);
}

#[test]
fn pure_link() {
    check("tests/cases/pure_link.sol")
}

#[test]
fn pure_link_keys() {
    check("tests/cases/pure_link_keys.sol")
}

#[test]
fn pure_link_keys_name_mode() {
    name_mode_bad("tests/cases/pure_link_keys.sol");
}

/// Calls of a pure function whose assembly reads a reference's address are not linked as equal,
/// in both modes.
#[test]
fn pure_link_pointer() {
    let file = "tests/cases/pure_link_pointer.sol";
    check(file);
    check_name_mode(file);
}

/// Calls of a pure function whose assembly assigns a reference are not linked as equal, in both
/// modes.
#[test]
fn pure_link_assign() {
    let file = "tests/cases/pure_link_assign.sol";
    check(file);
    check_name_mode(file);
}

#[test]
fn memalias_new() {
    check("tests/cases/memalias_new.sol")
}

#[test]
fn hash_const() {
    check("tests/cases/hash_const.sol")
}

#[test]
fn hash_const_name_mode() {
    name_mode_bad("tests/cases/hash_const.sol");
}

#[test]
fn host_state_spec() {
    check("tests/cases/host_state_spec.sol")
}

/// A shadowed keccak256 or abi gives the hash no constant, in both modes.
#[test]
fn hash_shadow() {
    for file in ["tests/cases/hash_shadow_keccak.sol", "tests/cases/hash_shadow_abi.sol"] {
        check(file);
        check_name_mode(file);
    }
}

#[test]
fn frame_ghost() {
    check("tests/cases/frame_ghost.sol")
}

#[test]
fn fn_decreases() {
    check("tests/cases/fn_decreases.sol")
}

/// Recursion that ghost code reaches is refused, measured or not: nothing in the file is verified,
/// in both modes.
#[test]
fn ghost_recursion_measured() {
    let file = "tests/cases/ghost_recursion_measured.sol";
    for name_mode in [false, true] {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--json", file]).env("NO_COLOR", "1");
        if name_mode {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let (stdout, stderr) =
            (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_ne!(out.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("ghost function `count` is recursive"), "{stderr}");
        let rows: Vec<Row> = stdout
            .lines()
            .find_map(|l| l.strip_prefix("JSON "))
            .map(|j| serde_json::from_str(j).expect("bad JSON line"))
            .unwrap_or_default();
        assert!(rows.iter().all(|r| r.status != "verified"), "{stdout}");
    }
}

/// A call of another overload is no recursion for a termination measure, in both modes.
#[test]
fn measure_overload() {
    let file = "tests/cases/measure_overload.sol";
    check(file);
    check_name_mode(file);
}

#[test]
fn pure_link_error() {
    check("tests/cases/pure_link_error.sol")
}

/// Overloads that call each other are no recursion of one function, in either name-resolution
/// mode.
#[test]
fn measure_overload_mutual() {
    check("tests/cases/measure_overload_mutual.sol");
    if z3_missing() {
        return;
    }
    let (got, stderr) = name_mode("tests/cases/measure_overload_mutual.sol");
    let st = got.get("R.bad_f").map(String::as_str);
    assert!(
        matches!(st, Some("failed" | "unsupported")),
        "{st:?}
{stderr}"
    );
}

#[test]
fn spec_import() {
    check("tests/cases/spec_import.sol")
}

/// Code may not name what only a `@custom:spec-import` loads: nothing in the file is verified,
/// in either name-resolution mode.
#[test]
fn spec_import_code() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "tests/cases/spec_import_code.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("declared only in a file `@custom:spec-import` loads"), "{stderr}");
        assert!(!stdout.contains("bad_code_call"), "{stdout}");
    }
}

/// Code may not name a struct nested in a library of a spec-only file either: nothing in the file
/// is verified, in either name-resolution mode.
#[test]
fn spec_import_nested() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "tests/cases/spec_import_nested.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("declared only in a file `@custom:spec-import` loads"), "{stderr}");
        assert!(!stdout.contains("bad_nested_struct"), "{stdout}");
    }
}

/// A name a spec-only file's import binds is spec-only too, and a root that does not parse is a
/// load error, not a panic, in either name-resolution mode.
#[test]
fn spec_import_alias_and_malformed() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "tests/cases/spec_import_alias.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("declared only in a file `@custom:spec-import` loads"), "{stderr}");
        assert!(!stdout.contains("bad_alias_abi"), "{stdout}");

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--json", "tests/cases/spec_import_malformed.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
    }
}

/// A spec-only file's using directive refuses the file, in either name-resolution mode.
#[test]
fn spec_import_using() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "tests/cases/spec_import_using.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{stderr}");
        assert!(stderr.contains("may not have a `using` directive"), "{stderr}");
        assert!(!stdout.contains("bad_pop"), "{stdout}");
    }
}

#[test]
fn houdini_quantified() {
    check("tests/cases/houdini_quantified.sol")
}

#[test]
fn neg_wrap() {
    check("tests/cases/neg_wrap.sol")
}

#[test]
fn pure_contract() {
    check("tests/cases/pure_contract.sol")
}

#[test]
fn call_stable() {
    check("tests/cases/call_stable.sol")
}

#[test]
fn ground() {
    check("tests/cases/ground.sol")
}

/// In name mode (`SOLAR_VERIFY_NO_HIR`) too, none of `fns` (`Contract.fn`) of `file` verifies.
fn name_mode_rejects(file: &str, fns: &[&str]) {
    if z3_missing() {
        return;
    }
    let (got, stderr) = name_mode(file);
    for f in fns {
        let st = got.get(*f).map(String::as_str);
        assert!(matches!(st, Some("failed" | "unsupported")), "{f}: {st:?}\n{stderr}");
    }
}

#[test]
fn pure_contract_cycle() {
    check("tests/cases/pure_contract_cycle.sol");
    name_mode_rejects(
        "tests/cases/pure_contract_cycle.sol",
        &["Circle.bad_f", "Circle.bad_g", "Chain.bad_inner", "PureContractCycle.bad_partial"],
    );
}

/// Grounding a quantifier with more instances than a machine word counts gives up on it rather
/// than overflowing, in either name-resolution mode.
#[test]
fn ground_overflow() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "--no-infer", "--only", "C.ok_read"])
            .arg("tests/cases/ground_overflow.sol")
            .env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("panicked"), "{stderr}");
        assert!(matches!(out.status.code(), Some(0 | 1)), "{:?}\n{stderr}", out.status.code());
    }
}

/// A delegatecall in a library summary keeps no call-stable relation, in both modes.
#[test]
fn call_stable_library_delegate() {
    let file = "tests/cases/call_stable_library_delegate.sol";
    check(file);
    check_name_mode(file);
}

#[test]
fn opaque_unbounded() {
    check("tests/cases/opaque_unbounded.sol")
}

/// Code may not call an unbounded spec function however the call resolves: each call is a
/// global error, and its function is refused, in either name-resolution mode.
#[test]
fn opaque_unbounded_code() {
    let file = "tests/cases/opaque_unbounded_code.sol";
    check(file);
    name_mode_rejects(
        file,
        &["UsingLibrary.bad_using", "UsingList.bad_using_list", "Derived.bad_inherited"],
    );
    let run = run_verifier(&["--dry-run", file]);
    assert_ne!(run.code, Some(0), "{}", run.stderr);
    let global = "error: a @custom:unbounded spec function is for specs only";
    assert_eq!(run.stderr.matches(global).count(), 3, "{}", run.stderr);
}

#[test]
fn infer_cap() {
    check("tests/cases/infer_cap.sol")
}

#[test]
fn loop_error_ctor() {
    check("tests/cases/loop_error_ctor.sol")
}

/// Proof cycles through modifier arguments, call-stable relations that read beyond the contract's
/// own state, calls of a name an error also takes, and external calls of unbounded spec functions,
/// in both modes.
#[test]
fn cycles_and_stability() {
    for file in [
        "tests/cases/proof_cycle_modifier_arg.sol",
        "tests/cases/call_stable_balance.sol",
        "tests/cases/error_name_call.sol",
        "tests/cases/unbounded_external.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

/// A local function pointer named like an error is a pointer, and call-stable relations hold
/// neither over the synthetic world state nor across a delegatecall, in both modes.
#[test]
fn pointer_and_stability() {
    for file in [
        "tests/cases/error_name_pointer.sol",
        "tests/cases/call_stable_world.sol",
        "tests/cases/call_stable_delegate.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

#[test]
fn refute() {
    check("tests/cases/refute.sol")
}

#[test]
fn hash_array() {
    check("tests/cases/hash_array.sol")
}

#[test]
fn det_pointer() {
    check("tests/cases/det_pointer.sol");
    name_mode_rejects(
        "tests/cases/det_pointer.sol",
        &["DetPointer.bad_struct_pointer", "DetPointer.bad_nested_words"],
    );
}

#[test]
fn call_counters_absent() {
    check("tests/cases/call_counters_absent.sol");
    name_mode_rejects(
        "tests/cases/call_counters_absent.sol",
        &[
            "CallCountersAbsent.bad_summary",
            "CallCountersAbsent.bad_loop",
            "CallCountersAbsent.bad_self",
            "CallCountersAbsent.bad_no_value",
        ],
    );
}

/// Determinism keys by declaration, and the refuter reports only counterexamples to the goal it
/// was asked, in both modes.
#[test]
fn det_and_refute() {
    for file in [
        "tests/cases/det_override.sol",
        "tests/cases/refute_antecedent.sol",
        "tests/cases/refute_or_valid.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

/// The refuter reports a counterexample only where skolemizing the goal kept its meaning, in both
/// modes.
#[test]
fn refute_skolem_exact() {
    for file in
        ["tests/cases/refute_exists_antecedent.sol", "tests/cases/refute_not_forall_antecedent.sol"]
    {
        check(file);
        check_name_mode(file);
    }
}

#[test]
fn refute_frame() {
    check("tests/cases/refute_frame.sol")
}

#[test]
fn refute_multicall() {
    check("tests/cases/refute_multicall.sol")
}

#[test]
fn narrow_cast() {
    check("tests/cases/narrow_cast.sol")
}

/// The encoding narrow_cast.sol relies on: a narrowing conversion the interval analysis cannot
/// settle is named, with its in-range equation.
#[test]
fn narrow_cast_encoding() {
    let dump = |f: &str| {
        let out = std::env::temp_dir()
            .join(format!("solar-verify-narrow-{f}-{}.smt2", std::process::id()));
        run_verifier(&[
            "--dry-run",
            "--only",
            &format!("NarrowCast.{f}"),
            "--dump-smt",
            out.to_str().unwrap(),
            "tests/cases/narrow_cast.sol",
        ]);
        let smt = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        smt
    };
    let smt = dump("ok_toUint128");
    assert!(
        smt.lines().any(|l| l.starts_with("(assert (=> (and (<= 0 ")
            && l.contains("340282366920938463463374607431768211455)) (= |cast@")),
        "{smt}"
    );
}

/// A spec naming the spec parser's own names is an error of the file, as any spec that does not
/// parse is, not a panic, in both modes.
#[test]
fn spec_parser_names() {
    for no_hir in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--dry-run", "tests/cases/spec_parser_names.sol"]).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
        for name in ["__q0", "__implies"] {
            let want = format!("`{name}` is a name of the spec parser's own");
            assert!(stderr.contains(&want), "{stderr}");
        }
    }
}

/// A pure function named delegatecall leaves an address's delegatecall a call that may write
/// anything: directly, in a library summary and in a loop, in both modes.
#[test]
fn delegatecall_name() {
    for file in [
        "tests/cases/delegatecall_name_direct.sol",
        "tests/cases/delegatecall_name_library.sol",
        "tests/cases/delegatecall_name_loop.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

/// A library's pure function named delegatecall leaves an address's delegatecall a call that may
/// write anything: directly, in a library summary and in a loop, in both modes.
#[test]
fn delegatecall_libname() {
    for file in [
        "tests/cases/delegatecall_libname_direct.sol",
        "tests/cases/delegatecall_libname_library.sol",
        "tests/cases/delegatecall_libname_loop.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

/// An address variable named like a library keeps its delegatecall a call that may write anything,
/// with call options too: directly, in a library summary and in a loop, in both modes.
#[test]
fn delegatecall_varname() {
    for file in [
        "tests/cases/delegatecall_varname_direct.sol",
        "tests/cases/delegatecall_varname_library.sol",
        "tests/cases/delegatecall_varname_loop.sol",
    ] {
        check(file);
        check_name_mode(file);
    }
}

/// A file with a spec that does not parse, or holds a token the lexer rejects, verifies nothing:
/// every --json row is unsupported and names the error, and the file fails, in both modes.
#[test]
fn spec_unparsed_rows() {
    for file in [
        "tests/cases/spec_unparsed.sol",
        "tests/snapshots/spec_errors.sol",
        "tests/cases/spec_lex_token.sol",
        "tests/cases/spec_lex_nonascii.sol",
    ] {
        for no_hir in [false, true] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
            cmd.args(["--json", "--dry-run", file]).env("NO_COLOR", "1");
            if no_hir {
                cmd.env("SOLAR_VERIFY_NO_HIR", "1");
            }
            let out = cmd.output().expect("run solar-verify");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert_eq!(out.status.code(), Some(1), "{file}: {stdout}");
            let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
            let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
            assert!(!rows.is_empty(), "{file}: {stdout}");
            for r in &rows {
                assert_eq!(r.status, "unsupported", "{file}: {}", r.func);
                assert!(!r.msgs.is_empty(), "{file}: {}", r.func);
            }
        }
    }
}

/// A run that gives no verdict proves nothing, so it fails: an input with no function to verify,
/// an `--only` that matches none or only a function that is only inlined, in both modes and with
/// `--jobs`.
#[test]
fn nothing_selected_fails() {
    let cases: [&[&str]; 5] = [
        &["tests/cases/no_functions.sol"],
        &["--jobs", "2", "tests/cases/no_functions.sol"],
        &["--only", "C.noSuchFunction", "tests/cases/arith.sol"],
        &["--only", "NoSuchContract", "tests/cases/arith.sol"],
        &["--only", "CalleeLocalScope.helper", "tests/cases/callee_local_scope.sol"],
    ];
    for args in cases {
        for no_hir in [false, true] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
            cmd.args(["--json", "--dry-run"]).args(args).env("NO_COLOR", "1");
            if no_hir {
                cmd.env("SOLAR_VERIFY_NO_HIR", "1");
            }
            let out = cmd.output().expect("run solar-verify");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{args:?}: {stdout}{stderr}");
            assert!(stderr.contains("error: no function was verified"), "{args:?}: {stderr}");
            let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
            let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
            assert!(rows.is_empty(), "{args:?}: {stdout}");
        }
    }
}

/// A relative `--base-path` is relative to the current directory, as for the compiler, with and
/// without `--jobs`; one that is missing or not a directory is an error.
#[test]
fn relative_base_path() {
    let base = "tests/cases/auxiliary/imports";
    for args in [
        &["--base-path", base][..],
        &["--jobs", "2", "--base-path", base],
        &["--base-path", ".", "-I", base],
    ] {
        let mut all = vec!["--dry-run", "--json"];
        all.extend(args);
        all.push("tests/cases/imports.sol");
        let run = run_verifier(&all);
        let json = run.stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
        let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
        assert!(!rows.is_empty(), "{args:?}: {}{}", run.stdout, run.stderr);
        assert!(rows.iter().all(|r| r.func.starts_with("Imports.")), "{args:?}: {}", run.stdout);
    }
    for (base, why) in [
        ("tests/cases/no_such_dir", "does not exist"),
        ("tests/cases/imports.sol", "is not a directory"),
    ] {
        let run = run_verifier(&["--dry-run", "--base-path", base, "tests/cases/imports.sol"]);
        assert_eq!(run.code, Some(2), "{base}: {}", run.stderr);
        assert_eq!(run.stderr.trim(), format!("error: base path `{base}` {why}"), "{base}");
    }
}

/// A base path with `..` names source units as the compiler does, so a remapping in the context
/// of the verified file still applies, in both modes and with `--jobs`.
#[test]
fn base_path_parent_segment() {
    if z3_missing() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solar-verify-base-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["sub", "good", "dep"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let lib = |v: u32| {
        format!(
            "library Lib {{\n    function value() internal pure returns (uint256) {{\n        return {v};\n    }}\n}}\n"
        )
    };
    std::fs::write(dir.join("good/Lib.sol"), lib(7)).unwrap();
    std::fs::write(dir.join("dep/Lib.sol"), lib(8)).unwrap();
    std::fs::write(
        dir.join("Main.sol"),
        "import \"dep/Lib.sol\";\n\ncontract Main {\n    /// @custom:ensures result == 8\n    function f() external pure returns (uint256 result) {\n        result = Lib.value();\n    }\n}\n",
    )
    .unwrap();
    let status = |args: &[&str], no_hir: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        cmd.args(["--json", "--timeout", TIMEOUT]).args(args).arg("Main.sol");
        cmd.current_dir(&dir).env("NO_COLOR", "1");
        if no_hir {
            cmd.env("SOLAR_VERIFY_NO_HIR", "1");
        }
        let out = cmd.output().expect("run solar-verify");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let json = stdout.lines().find_map(|l| l.strip_prefix("JSON ")).expect("no JSON line");
        let rows: Vec<Row> = serde_json::from_str(json).expect("bad JSON line");
        let row = rows.iter().find(|r| r.func == "Main.f").expect("no row for Main.f");
        (row.status.clone(), out.status.code())
    };
    for no_hir in [false, true] {
        for jobs in [&[][..], &["--jobs", "2"]] {
            for base in [".", "sub/.."] {
                let mut args = jobs.to_vec();
                args.extend(["--base-path", base, "Main.sol:dep/=good/"]);
                let got = status(&args, no_hir);
                assert_eq!(got, ("failed".into(), Some(1)), "{args:?} no_hir={no_hir}");
            }
            // Without the remapping, the file imports dep/Lib.sol and verifies.
            let mut args = jobs.to_vec();
            args.extend(["--base-path", "sub/.."]);
            assert_eq!(status(&args, no_hir), ("verified".into(), Some(0)), "{args:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `type(I).interfaceId` is the id the compiler computes for `I`.
#[test]
fn interface_id() {
    check("tests/cases/interface_id.sol")
}

/// An interface id exports to Lean as its value, so no condition that reads one is left raw.
#[test]
fn interface_id_dump_lean() {
    let out =
        std::env::temp_dir().join(format!("solar-verify-interface-id-{}.lean", std::process::id()));
    let run = run_verifier(&[
        "--dry-run",
        "--dump-lean",
        out.to_str().unwrap(),
        "--lean-namespace",
        "InterfaceId",
        "tests/cases/interface_id.sol",
    ]);
    let lean = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    assert!(lean.trim_end().ends_with("end InterfaceId"), "{}", run.stderr);
    let raw: Vec<&str> = lean.lines().filter(|l| l.contains("outside the Lean fragment")).collect();
    assert!(raw.is_empty(), "{raw:#?}");
    assert!(lean.contains("(.num 33540519)"), "{lean}");
}

/// The spec export of a file that imports others names the closure it was read from: every file by
/// the path solar names it with and the SHA-256 of its bytes, the remappings in order, and their
/// `closure_sha256`, as the stage manifest of the same compile names it. Editing an imported file
/// changes the closure; an import the remappings do not resolve writes no export; a file that
/// imports none names no closure.
#[test]
fn spec_export_closure() {
    use sha2::Digest;
    use solar_certify_schema::{
        Body, Sha256,
        manifest::{Remapping, SourceFile, closure_sha256},
        spec::SpecExport,
    };
    let export = |root: &Path, args: &[&str]| {
        let out = std::env::temp_dir().join(format!(
            "solar-verify-spec-closure-{}-{}.json",
            std::process::id(),
            args.len()
        ));
        let _ = std::fs::remove_file(&out);
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(root)
            .args(["--emit-spec-json", out.to_str().unwrap()])
            .args(args)
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        let doc = std::fs::read_to_string(&out).ok().map(|json| SpecExport::read(&json).unwrap());
        let _ = std::fs::remove_file(&out);
        (o.status.code(), doc)
    };
    let dir = "tests/snapshots/imports/spec_closure";
    let remap = format!("bounds/={dir}/bounds/");
    let entry = format!("{dir}/Entry.sol");
    let here = Path::new(".");
    let (code, doc) = export(here, &[&remap, &entry]);
    assert_eq!(code, Some(0));
    let closure = doc.unwrap().closure.expect("an export with imports names its closure");
    let file = |p: &str| SourceFile {
        path: p.to_string(),
        sha256: Sha256(sha2::Sha256::digest(std::fs::read(p).unwrap()).into()),
    };
    let sources = vec![
        file(&format!("{dir}/lib/Base.sol")),
        file(&format!("{dir}/bounds/Clamp.sol")),
        file(&entry),
    ];
    let remappings = vec![Remapping {
        context: String::new(),
        prefix: "bounds/".into(),
        path: format!("{dir}/bounds/"),
    }];
    assert_eq!(closure.sources, sources);
    assert_eq!(closure.remappings, remappings);
    assert_eq!(closure.source_closure_sha256, closure_sha256(&sources, &remappings).unwrap());

    // An edited import is another closure.
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-closure-{}", std::process::id()));
    let copy = tmp.join(dir);
    std::fs::create_dir_all(copy.join("lib")).unwrap();
    std::fs::create_dir_all(copy.join("bounds")).unwrap();
    for f in ["Entry.sol", "lib/Base.sol", "bounds/Clamp.sol"] {
        std::fs::copy(Path::new(dir).join(f), copy.join(f)).unwrap();
    }
    let base = copy.join("lib/Base.sol");
    let text = std::fs::read_to_string(&base).unwrap();
    std::fs::write(&base, text.replace("x + 1", "x + 1 + 0")).unwrap();
    let (code, edited) = export(&tmp, &[&remap, &entry]);
    assert_eq!(code, Some(0));
    let edited = edited.unwrap().closure.unwrap();
    assert_ne!(edited.sources[0].sha256, closure.sources[0].sha256);
    assert_ne!(edited.source_closure_sha256, closure.source_closure_sha256);
    // Without the remapping the library does not resolve, and nothing is written.
    let (code, missing) = export(&tmp, &[&entry]);
    assert_ne!(code, Some(0));
    assert!(missing.is_none());
    let _ = std::fs::remove_dir_all(&tmp);

    // A file that imports none names no closure.
    let (code, one) = export(Path::new("../.."), &["tools/certify/examples/counter.sol"]);
    assert_eq!(code, Some(0));
    assert_eq!(one.unwrap().closure, None);
}

/// The Lean module of an export read from a closure states the closure as its document does; a
/// one-file module states none.
#[test]
fn spec_lean_closure() {
    let dir = "tests/snapshots/imports/spec_closure";
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-lean-closure-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (lean, json) = (tmp.join("out.lean"), tmp.join("out.json"));
    let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .args([
            "--emit-lean-spec",
            lean.to_str().unwrap(),
            "--emit-spec-json",
            json.to_str().unwrap(),
        ])
        .arg(format!("bounds/={dir}/bounds/"))
        .arg(format!("{dir}/Entry.sol"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let lean = std::fs::read_to_string(&lean).unwrap();
    let doc: solar_certify_schema::spec::SpecExport =
        solar_certify_schema::Body::read(&std::fs::read_to_string(&json).unwrap()).unwrap();
    let closure = doc.closure.unwrap();
    assert!(
        lean.contains(&format!(
            "def closureSha256 : String := \"{}\"",
            closure.source_closure_sha256
        )),
        "{lean}"
    );
    for s in &closure.sources {
        assert!(lean.contains(&format!("(\"{}\", \"{}\")", s.path, s.sha256)), "{lean}");
    }
    assert!(lean.contains(&format!("(\"\", \"bounds/\", \"{dir}/bounds/\")")), "{lean}");
    let _ = std::fs::remove_dir_all(&tmp);
    let (one, _) =
        emit_both(Path::new("tests/snapshots/lean_export.sol"), "SolidCore.Spec.Export.Test", true);
    assert!(!one.contains("closureSha256"), "{one}");
}

/// A closure path with characters Rust's debug quoting escapes (a combining accent, which Lean
/// does not read as \u{..}) is written into the Lean module as the characters themselves.
#[test]
fn spec_lean_closure_unicode_path() {
    let src = Path::new("tests/snapshots/imports/spec_closure");
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-lean-unicode-{}", std::process::id()));
    let bounds = "bounds\u{301}";
    std::fs::create_dir_all(tmp.join("lib")).unwrap();
    std::fs::create_dir_all(tmp.join(bounds)).unwrap();
    std::fs::copy(src.join("Entry.sol"), tmp.join("Entry.sol")).unwrap();
    std::fs::copy(src.join("lib/Base.sol"), tmp.join("lib/Base.sol")).unwrap();
    std::fs::copy(src.join("bounds/Clamp.sol"), tmp.join(bounds).join("Clamp.sol")).unwrap();
    let lean = tmp.join("out.lean");
    let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
        .current_dir(&tmp)
        .args(["--emit-lean-spec", lean.to_str().unwrap()])
        .arg(format!("bounds/={bounds}/"))
        .arg("Entry.sol")
        .env("NO_COLOR", "1")
        .output()
        .expect("run solar-verify");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let lean = std::fs::read_to_string(&lean).unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(lean.contains(&format!("(\"\", \"bounds/\", \"{bounds}/\")")), "{lean}");
    assert!(lean.contains(&format!("(\"{bounds}/Clamp.sol\", ")), "{lean}");
    assert!(!lean.contains("\\u{"), "{lean}");
}

/// An entry file named with characters Rust's debug quoting escapes (a combining accent) is
/// written into the Lean module's manifest as the characters themselves, for a closure and for a
/// file that imports nothing, in the namespace `--lean-spec-module` names. With a solidity-lean
/// checkout in `SOLIDITY_LEAN`, both modules elaborate.
#[test]
fn spec_lean_unicode_entry() {
    let src = Path::new("tests/snapshots/imports/spec_closure");
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-lean-entry-{}", std::process::id()));
    let entry = "Entr\u{301}y.sol";
    let single = "Clamp\u{301}.sol";
    std::fs::create_dir_all(tmp.join("lib")).unwrap();
    std::fs::create_dir_all(tmp.join("bounds")).unwrap();
    std::fs::copy(src.join("Entry.sol"), tmp.join(entry)).unwrap();
    std::fs::copy(src.join("lib/Base.sol"), tmp.join("lib/Base.sol")).unwrap();
    std::fs::copy(src.join("bounds/Clamp.sol"), tmp.join("bounds/Clamp.sol")).unwrap();
    std::fs::copy(src.join("bounds/Clamp.sol"), tmp.join(single)).unwrap();
    let run = |file: &str, module: &str, out: &str| {
        let lean = tmp.join(out);
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(&tmp)
            .args(["--emit-lean-spec", lean.to_str().unwrap(), "--lean-spec-module", module])
            .args(["bounds/=bounds/", file])
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        assert!(o.status.success(), "{file}: {}", String::from_utf8_lossy(&o.stderr));
        std::fs::read_to_string(&lean).unwrap()
    };
    let closure = run(entry, "SolidCore.Spec.Export.Entry", "closure.lean");
    let one = run(single, "SolidCore.Spec.Export.Clamp", "one.lean");
    for (lean, file) in [(&closure, entry), (&one, single)] {
        assert!(lean.contains(&format!("source := \"{file}\"")), "{lean}");
        assert!(!lean.contains("\\u{"), "{lean}");
    }
    assert!(closure.contains("namespace SolidCore.Spec.Export.Entry\n"), "{closure}");
    assert!(closure.ends_with("end SolidCore.Spec.Export.Entry\n"), "{closure}");
    assert!(closure.contains(&format!("(\"{entry}\", ")), "{closure}");
    assert!(!one.contains("closureSources"), "{one}");
    if let Some(root) = solidity_lean() {
        let build = Command::new("lake")
            .args(["build", "Verify.Spec.Contract"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stdout));
        for out in ["closure.lean", "one.lean"] {
            let lean = Command::new("lake")
                .args(["env", "lean"])
                .arg(tmp.join(out))
                .env("LEAN_NUM_THREADS", "1")
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(
                lean.status.success(),
                "{out}:\n{}{}",
                String::from_utf8_lossy(&lean.stdout),
                String::from_utf8_lossy(&lean.stderr)
            );
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The Lean module opens and closes its namespace by name, so a namespace Lean does not read as a
/// name writes nothing: the default `SolidCore.Spec.Export.<stem>` of a file named with a
/// combining accent, and a `--lean-spec-module` that is not at least two dot-separated ASCII
/// identifiers. `--emit-spec-json` alone names no namespace and still writes the document.
#[test]
fn spec_lean_namespace_refused() {
    let src = Path::new("tests/snapshots/imports/spec_closure");
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-lean-ns-{}", std::process::id()));
    let entry = "Entr\u{301}y.sol";
    std::fs::create_dir_all(tmp.join("lib")).unwrap();
    std::fs::create_dir_all(tmp.join("bounds")).unwrap();
    std::fs::copy(src.join("Entry.sol"), tmp.join(entry)).unwrap();
    std::fs::copy(src.join("lib/Base.sol"), tmp.join("lib/Base.sol")).unwrap();
    std::fs::copy(src.join("bounds/Clamp.sol"), tmp.join("bounds/Clamp.sol")).unwrap();
    let (lean, json) = (tmp.join("out.lean"), tmp.join("out.json"));
    let run = |args: &[&str]| {
        let _ = std::fs::remove_file(&lean);
        let _ = std::fs::remove_file(&json);
        Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(&tmp)
            .args(args)
            .args(["bounds/=bounds/", entry])
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify")
    };
    let (l, j) = (lean.to_str().unwrap(), json.to_str().unwrap());
    let both = ["--emit-lean-spec", l, "--emit-spec-json", j];
    for args in [&both[..2], &both[..]] {
        let o = run(args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {err}");
        assert!(
            err.contains(
                "the file name `Entr\u{301}y` does not make the default namespace \
                 `SolidCore.Spec.Export.Entr\u{301}y` a Lean namespace"
            ) && err.contains("give one with --lean-spec-module"),
            "{args:?}: {err}"
        );
        assert!(!lean.exists() && !json.exists(), "{args:?} wrote an output");
    }
    for module in
        ["SolidCore.Spec.Export.Entr\u{301}y", "Entry", "SolidCore..Entry", "SolidCore.1x"]
    {
        let o = run(&["--emit-lean-spec", l, "--emit-spec-json", j, "--lean-spec-module", module]);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{module}: {err}");
        assert!(
            err.contains(&format!("--lean-spec-module `{module}` is not a Lean namespace")),
            "{module}: {err}"
        );
        assert!(!lean.exists() && !json.exists(), "{module} wrote an output");
    }
    let o = run(&["--emit-spec-json", j]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(json.exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The loop-head manifest of a file that imports others: `HeadsManifest` with the closure the
/// run read, and the file of each loop outside the source.
#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct ClosureHeadsManifest {
    compiler: String,
    format: String,
    functions: Vec<ClosureHeadsFn>,
    options: HeadsOptions,
    source: HeadsSource,
    closure: solar_certify_schema::spec::SpecClosure,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct ClosureHeadsFn {
    function: String,
    loops: Vec<ClosureHeadsLoop>,
    status: String,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct ClosureHeadsLoop {
    column: usize,
    line: usize,
    occurrence: usize,
    vars: Vec<HeadsVar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
}

/// The loop heads of a file that imports a base with state (by a relative path) and a library
/// (through a remapping) name the closure the spec export names, and the base's state has the
/// slots the compiler lays out for the derived contract, not none. The loop of the inherited
/// function names the base's file. The manifest checks against itself and is stale for an edited
/// base; a one-file document names no closure; a closure whose imports resolve only through
/// `--include-path` does not replay from what it records, and is refused with the reason before
/// anything is written.
#[test]
fn loop_heads_closure() {
    use sha2::Digest;
    use solar_certify_schema::{
        Body, Sha256,
        loops::LoopHeads,
        manifest::{Remapping, SourceFile, closure_sha256},
        spec::SpecExport,
    };
    let dir = "tests/snapshots/imports/loop_closure";
    let remap = format!("bounds/={dir}/bounds/");
    let entry = format!("{dir}/Entry.sol");
    let tmp = std::env::temp_dir()
        .join(format!("solar-verify-loop-heads-closure-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (manifest, doc, spec) =
        (tmp.join("heads.json"), tmp.join("heads.doc.json"), tmp.join("spec.json"));
    let run = |root: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(root)
            .args(["--dry-run", "--no-infer"])
            .args(args)
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify")
    };
    let here = Path::new(".");
    let o = run(
        here,
        &[
            "--emit-loop-heads",
            manifest.to_str().unwrap(),
            "--emit-loop-heads-doc",
            doc.to_str().unwrap(),
            &remap,
            &entry,
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(here, &["--emit-spec-json", spec.to_str().unwrap(), &remap, &entry]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let heads = LoopHeads::read(&std::fs::read_to_string(&doc).unwrap()).unwrap();
    let spec = SpecExport::read(&std::fs::read_to_string(&spec).unwrap()).unwrap();
    let text = std::fs::read_to_string(&manifest).unwrap();
    let read: ClosureHeadsManifest = serde_json::from_str(&text).unwrap();

    // The closure is the spec export's, and the one its files and remappings state.
    let file = |p: &str| SourceFile {
        path: p.to_string(),
        sha256: Sha256(sha2::Sha256::digest(std::fs::read(p).unwrap()).into()),
    };
    let base_path = format!("{dir}/lib/Base.sol");
    let sources = vec![file(&base_path), file(&format!("{dir}/bounds/Clamp.sol")), file(&entry)];
    let remappings = vec![Remapping {
        context: String::new(),
        prefix: "bounds/".into(),
        path: format!("{dir}/bounds/"),
    }];
    let closure = heads.closure.clone().expect("loop heads with imports name their closure");
    assert_eq!(Some(&closure), spec.closure.as_ref());
    assert_eq!(closure.sources, sources);
    assert_eq!(closure.remappings, remappings);
    assert_eq!(closure.source_closure_sha256, closure_sha256(&sources, &remappings).unwrap());
    assert_eq!(read.closure, closure);
    assert_eq!(heads.source, file(&entry));

    // The base's state keeps its slots in the derived layout: `count` and `limit` share slot 0,
    // the derived `total` is slot 1.
    let slot = |f: &str, var: &str| {
        let f = heads.functions.iter().find(|x| x.function == f).unwrap();
        let v = f.loops[0].vars.iter().find(|v| v.name == var).unwrap();
        (v.slot.as_ref().map(|s| s.to_string()), v.offset, v.ty.clone())
    };
    let uint = |n: &str| Some(format!("t_uint{n}"));
    assert_eq!(slot("Entry.sum", "count"), (Some("0".into()), Some(0), uint("128")));
    assert_eq!(slot("Entry.sum", "total"), (Some("1".into()), Some(0), uint("256")));
    assert_eq!(slot("Entry.tick", "count"), (Some("0".into()), Some(0), uint("128")));
    let mfn = |f: &str| read.functions.iter().find(|x| x.function == f).unwrap().loops[0].clone();
    let total = mfn("Entry.sum").vars.into_iter().find(|v| v.name == "total").unwrap();
    assert_eq!((total.slot.as_deref(), total.offset), (Some("1"), Some(0)));

    // The inherited loop is in the base's file, where its span says.
    let span = &heads.functions.iter().find(|f| f.function == "Entry.tick").unwrap().loops[0].span;
    assert_eq!(span.file, base_path);
    let base = std::fs::read_to_string(&base_path).unwrap();
    assert!(base[span.start as usize..span.end as usize].starts_with("for ("), "{span:?}");
    assert_eq!(mfn("Entry.tick").file.as_deref(), Some(base_path.as_str()));
    let span = &heads.functions.iter().find(|f| f.function == "Entry.sum").unwrap().loops[0].span;
    assert_eq!(span.file, entry);
    assert_eq!(mfn("Entry.sum").file, None);

    // The manifest checks against its run; without its closure it is stale.
    let check = |root: &Path, m: &Path| {
        run(root, &["--check-loop-heads", m.to_str().unwrap(), &remap, &entry])
    };
    let o = check(here, &manifest);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // The same manifest without its closure (and without its functions, which are checked after).
    let value = {
        let ClosureHeadsManifest { compiler, format, options, source, .. } = read.clone();
        HeadsManifest { compiler, format, functions: vec![], options, source }
    };
    let unbound = tmp.join("unbound.json");
    std::fs::write(&unbound, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    let o = check(here, &unbound);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("stale loop-head manifest: closure is null in the manifest"), "{err}");

    // An edited base is another closure, and moves the derived contract's slots.
    let copy = tmp.join("copy");
    for f in ["Entry.sol", "lib/Base.sol", "bounds/Clamp.sol"] {
        let to = copy.join(dir).join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(Path::new(dir).join(f), to).unwrap();
    }
    std::fs::write(
        copy.join(&base_path),
        base.replace(
            "uint128 internal count;",
            "uint256 internal pad;\n    uint128 internal count;",
        ),
    )
    .unwrap();
    let o = check(&copy, &manifest);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("stale loop-head manifest: closure.source_closure_sha256"), "{err}");
    let edited = copy.join("edited.doc.json");
    let o = run(&copy, &["--emit-loop-heads-doc", edited.to_str().unwrap(), &remap, &entry]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let edited = LoopHeads::read(&std::fs::read_to_string(&edited).unwrap()).unwrap();
    let sum = edited.functions.iter().find(|f| f.function == "Entry.sum").unwrap();
    let total = sum.loops[0].vars.iter().find(|v| v.name == "total").unwrap();
    assert_eq!(total.slot.as_ref().map(|s| s.to_string()).as_deref(), Some("2"));

    // An import found through an include path does not replay from the closure: refused, not
    // written.
    let refused = tmp.join("refused.doc.json");
    let o = run(
        here,
        &["--emit-loop-heads-doc", refused.to_str().unwrap(), "--include-path", dir, &entry],
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(
        err.contains(
            "loop-head manifest: the closure does not replay: the import `bounds/Clamp.sol`"
        ) && err.contains(&format!("this run found it through `--include-path {dir}`")),
        "{err}"
    );
    assert!(!refused.exists());

    // One file names no closure (its dry run leaves some specs unknown, which the heads record).
    let one = tmp.join("one.doc.json");
    let o = run(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases/loop_heads"),
        &["--emit-loop-heads-doc", one.to_str().unwrap(), "Counter.sol"],
    );
    assert!(!String::from_utf8_lossy(&o.stderr).contains("loop-heads document"));
    let one = LoopHeads::read(&std::fs::read_to_string(&one).unwrap()).unwrap();
    assert_eq!(one.closure, None);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A closure run whose remapping maps to an absolute path is refused by the loop-head outputs
/// with that reason: the run names the files it read relative to the base path, so the compiler
/// finds no file by the absolute path. Nothing is written.
#[test]
fn loop_heads_closure_absolute_remapping() {
    let dir = std::fs::canonicalize("tests/snapshots/imports/loop_closure").unwrap();
    let remapping = format!("bounds/={}/bounds/", dir.to_str().unwrap());
    let tmp = std::env::temp_dir().join(format!("solar-verify-lh-abs-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    for flag in ["--emit-loop-heads-doc", "--emit-loop-heads"] {
        let out = tmp.join("out.json");
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(&dir)
            .args(["--dry-run", flag, out.to_str().unwrap(), &remapping, "Entry.sol"])
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{flag}: {err}");
        assert!(
            err.contains("the run names each file relative to the base path")
                && err.contains(&format!("the remappings `{remapping}` map to absolute paths"))
                && err.contains("give each target relative to the base path"),
            "{flag}: {err}"
        );
        assert!(!err.contains("give it as a remapping"), "{flag}: {err}");
        assert!(!out.exists(), "{flag} wrote an output");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A spec export with a closure is replayed from the files and remappings it records, so one whose
/// remapping maps to an absolute path, which names no file the closure lists, is refused by
/// `--emit-spec-json` and `--emit-lean-spec`, alone or together, with that reason. Nothing is
/// written.
#[test]
fn spec_export_closure_absolute_remapping() {
    let dir = std::fs::canonicalize("tests/snapshots/imports/spec_closure").unwrap();
    let remapping = format!("bounds/={}/bounds/", dir.to_str().unwrap());
    let tmp = std::env::temp_dir().join(format!("solar-verify-spec-abs-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (lean, json) = (tmp.join("out.lean"), tmp.join("out.json"));
    let (l, j) = (lean.to_str().unwrap(), json.to_str().unwrap());
    let both = ["--emit-lean-spec", l, "--emit-spec-json", j];
    for args in [&both[..2], &both[2..], &both[..]] {
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(&dir)
            .args(args)
            .args([remapping.as_str(), "Entry.sol"])
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {err}");
        assert!(
            err.contains(
                "cannot export to Lean: the run names each file relative to the base path"
            ) && err.contains(&format!("the remappings `{remapping}` map to absolute paths"))
                && err.contains("give each target relative to the base path"),
            "{args:?}: {err}"
        );
        assert!(!lean.exists() && !json.exists(), "{args:?} wrote an output");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A spec export with a relative remapping replays from its closure alone: the files the closure
/// lists, copied by the paths it names them with into an empty directory (and nothing else),
/// have the recorded SHA-256s, and exporting there with the recorded remappings writes the same
/// document and Lean module.
#[test]
fn spec_export_closure_replays() {
    use sha2::Digest;
    use solar_certify_schema::{Body, spec::SpecExport};
    let src = std::fs::canonicalize("tests/snapshots/imports/spec_closure").unwrap();
    let tmp = std::env::temp_dir().join(format!("solar-verify-spec-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let replay = tmp.join("replay");
    std::fs::create_dir_all(&replay).unwrap();
    let export = |root: &Path, remappings: &[String], entry: &str, tag: &str| {
        let (lean, json) = (tmp.join(format!("{tag}.lean")), tmp.join(format!("{tag}.json")));
        let o = Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(root)
            .args(["--emit-lean-spec", lean.to_str().unwrap()])
            .args(["--emit-spec-json", json.to_str().unwrap()])
            .args(remappings)
            .arg(entry)
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify");
        assert!(o.status.success(), "{tag}: {}", String::from_utf8_lossy(&o.stderr));
        (std::fs::read_to_string(lean).unwrap(), std::fs::read_to_string(json).unwrap())
    };
    let (lean, json) = export(&src, &["bounds/=bounds/".into()], "Entry.sol", "first");
    let closure = SpecExport::read(&json).unwrap().closure.expect("the export names its closure");
    for file in &closure.sources {
        let to = replay.join(&file.path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(src.join(&file.path), &to).unwrap();
        let sum: [u8; 32] = sha2::Sha256::digest(std::fs::read(&to).unwrap()).into();
        assert_eq!(sum, file.sha256.0, "{}", file.path);
    }
    let remappings: Vec<String> = closure
        .remappings
        .iter()
        .map(|r| {
            if r.context.is_empty() {
                format!("{}={}", r.prefix, r.path)
            } else {
                format!("{}:{}={}", r.context, r.prefix, r.path)
            }
        })
        .collect();
    assert_eq!(remappings, ["bounds/=bounds/"]);
    let entry = &closure.sources.last().unwrap().path;
    let (lean2, json2) = export(&replay, &remappings, entry, "replay");
    let again = SpecExport::read(&json2).unwrap().closure.unwrap();
    assert_eq!(again.source_closure_sha256, closure.source_closure_sha256);
    assert_eq!(json2, json);
    assert_eq!(lean2, lean);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A closure whose import resolves only through `--include-path` does not replay from the files and
/// remappings it records: the spec export refuses it before writing either output, naming the
/// import and the include path. An include path that binds no import changes nothing: the export
/// with it is the export without it, and replays from its closure alone byte for byte.
#[test]
fn spec_export_closure_include_path() {
    use solar_certify_schema::{Body, spec::SpecExport};
    let src = std::fs::canonicalize("tests/snapshots/imports/spec_closure").unwrap();
    let tmp =
        std::env::temp_dir().join(format!("solar-verify-spec-include-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let project = tmp.join("project");
    for f in ["Entry.sol", "lib/Base.sol", "bounds/Clamp.sol"] {
        let to = project.join("src").join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(src.join(f), to).unwrap();
    }
    let (lean, json) = (tmp.join("out.lean"), tmp.join("out.json"));
    let run = |root: &Path, outs: &[&str], args: &[&str]| {
        let _ = std::fs::remove_file(&lean);
        let _ = std::fs::remove_file(&json);
        let mut c = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        c.current_dir(root).env("NO_COLOR", "1");
        if outs.contains(&"lean") {
            c.args(["--emit-lean-spec", lean.to_str().unwrap()]);
            c.args(["--lean-spec-module", "SolidCore.Spec.Export.Entry"]);
        }
        if outs.contains(&"json") {
            c.args(["--emit-spec-json", json.to_str().unwrap()]);
        }
        c.args(args).output().expect("run solar-verify")
    };
    for outs in [&["lean"][..], &["json"], &["lean", "json"]] {
        let o = run(&project, outs, &["-I", "src", "src/Entry.sol"]);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{outs:?}: {err}");
        assert!(
            err.contains(
                "cannot export to Lean: the closure does not replay: the import `bounds/Clamp.sol` \
                 in src/Entry.sol binds src/bounds/Clamp.sol in this run, but from the closure's \
                 files and remappings alone it names bounds/Clamp.sol, which is no file of the \
                 closure: this run found it through `--include-path src`"
            ),
            "{outs:?}: {err}"
        );
        assert!(!lean.exists() && !json.exists(), "{outs:?} wrote an output");
    }
    let both = ["lean", "json"];
    let read =
        || (std::fs::read_to_string(&lean).unwrap(), std::fs::read_to_string(&json).unwrap());
    let o = run(&project, &both, &["bounds/=src/bounds/", "src/Entry.sol"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let first = read();
    let o = run(&project, &both, &["-I", "src", "bounds/=src/bounds/", "src/Entry.sol"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(), first, "an include path that binds nothing changed the export");
    let closure =
        SpecExport::read(&first.1).unwrap().closure.expect("the export names its closure");
    let replay = tmp.join("replay");
    for file in &closure.sources {
        let to = replay.join(&file.path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(project.join(&file.path), to).unwrap();
    }
    let remappings: Vec<String> =
        closure.remappings.iter().map(|r| format!("{}={}", r.prefix, r.path)).collect();
    assert_eq!(remappings, ["bounds/=src/bounds/"]);
    let mut args: Vec<&str> = remappings.iter().map(String::as_str).collect();
    args.push(&closure.sources.last().unwrap().path);
    let o = run(&replay, &both, &args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(), first, "the closure did not replay byte for byte");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A closure that reads a file by an absolute import path does not replay from its files in a fresh
/// directory: the spec export refuses it, whatever the path, here one that ends in the directory
/// name an earlier replay check used under `TMPDIR`. The replay depends on no real location.
#[test]
fn spec_export_closure_absolute_import() {
    let src = std::fs::canonicalize("tests/snapshots/imports/spec_closure").unwrap();
    let tmp = std::env::temp_dir().join(format!("solar-verify-spec-abs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let tmpdir = tmp.join("tmpdir");
    let project = tmpdir.join("solar-verify-closure-replay");
    for f in ["Entry.sol", "lib/Base.sol", "bounds/Clamp.sol"] {
        let to = project.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(src.join(f), to).unwrap();
    }
    let clamp = project.join("bounds/Clamp.sol");
    let clamp = clamp.to_str().unwrap();
    let entry = project.join("Entry.sol");
    let text = std::fs::read_to_string(&entry).unwrap();
    let edited = text.replace("\"bounds/Clamp.sol\"", &format!("\"{clamp}\""));
    assert_ne!(edited, text);
    std::fs::write(&entry, edited).unwrap();
    let (lean, json) = (tmp.join("out.lean"), tmp.join("out.json"));
    for outs in [&["lean"][..], &["json"], &["lean", "json"]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        c.current_dir(&project).env("NO_COLOR", "1").env("TMPDIR", &tmpdir);
        if outs.contains(&"lean") {
            c.args(["--emit-lean-spec", lean.to_str().unwrap()]);
            c.args(["--lean-spec-module", "SolidCore.Spec.Export.Entry"]);
        }
        if outs.contains(&"json") {
            c.args(["--emit-spec-json", json.to_str().unwrap()]);
        }
        let o = c.arg("Entry.sol").output().expect("run solar-verify");
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{outs:?}: {err}");
        assert!(
            err.contains(&format!(
                "cannot export to Lean: the closure does not replay: the import `{clamp}` in \
                 Entry.sol binds bounds/Clamp.sol in this run, but from the closure's files and \
                 remappings alone it names {clamp}, which is no file of the closure: this run read \
                 it from an absolute path, which the closure does not record"
            )),
            "{outs:?}: {err}"
        );
        assert!(!lean.exists() && !json.exists(), "{outs:?} wrote an output");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The closure replay check reads no `TMPDIR`: with a relative one, a closure that replays exports
/// as without it, and one that does not is refused with the reason, never a panic.
#[test]
fn spec_export_closure_relative_tmpdir() {
    let src = std::fs::canonicalize("tests/snapshots/imports/spec_closure").unwrap();
    let tmp = std::env::temp_dir().join(format!("solar-verify-spec-tmpdir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let project = tmp.join("project");
    for f in ["Entry.sol", "lib/Base.sol", "bounds/Clamp.sol"] {
        let to = project.join("src").join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(src.join(f), to).unwrap();
    }
    let json = tmp.join("out.json");
    let run = |tmpdir: Option<&str>, args: &[&str]| {
        let _ = std::fs::remove_file(&json);
        let mut c = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
        c.current_dir(&project).env("NO_COLOR", "1");
        if let Some(tmpdir) = tmpdir {
            c.env("TMPDIR", tmpdir);
        }
        let o = c.args(["--emit-spec-json", json.to_str().unwrap()]).args(args).output().unwrap();
        let out = std::fs::read_to_string(&json).ok();
        (o, out)
    };
    let remapped = ["bounds/=src/bounds/", "src/Entry.sol"];
    let (o, plain) = run(None, &remapped);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (o, relative) = run(Some("relative/tmp"), &remapped);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(relative, plain);
    let (o, out) = run(Some("relative/tmp"), &["-I", "src", "src/Entry.sol"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("the closure does not replay") && !err.contains("panicked"), "{err}");
    assert_eq!(out, None);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A closure run names its file only by the path its closure lists: an entry given by any other
/// spelling (absolute, or `./`) is refused by the spec export and the loop-head outputs, and a
/// manifest with a closure that names a file outside it is refused by `--check-loop-heads`.
#[test]
fn loop_heads_closure_names_listed_files() {
    let dir = std::fs::canonicalize("tests/snapshots/imports/loop_closure").unwrap();
    let base = dir.to_str().unwrap().to_string();
    let tmp = std::env::temp_dir().join(format!("solar-verify-lh-names-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_solar-verify"))
            .current_dir(&dir)
            .args(["--dry-run", "--base-path", &base, "bounds/=bounds/"])
            .args(args)
            .env("NO_COLOR", "1")
            .output()
            .expect("run solar-verify")
    };
    let absolute = format!("{base}/Entry.sol");
    for entry in [absolute.as_str(), "./Entry.sol"] {
        for flag in ["--emit-loop-heads-doc", "--emit-loop-heads", "--emit-spec-json"] {
            let out = tmp.join("out.json");
            let _ = std::fs::remove_file(&out);
            let o = run(&[flag, out.to_str().unwrap(), entry]);
            let stderr = String::from_utf8_lossy(&o.stderr);
            assert!(!out.exists(), "{flag} {entry} wrote an output: {stderr}");
            assert!(
                stderr.contains("but its closure names it Entry.sol"),
                "{flag} {entry}: {stderr}"
            );
        }
    }
    // A manifest built for the listed name, then edited to name a file outside its closure.
    let manifest = tmp.join("heads.json");
    let o = run(&["--emit-loop-heads", manifest.to_str().unwrap(), "Entry.sol"]);
    assert!(manifest.exists(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = std::fs::read_to_string(&manifest).unwrap();
    // Only the loops' file fields: the closure itself still lists lib/Base.sol.
    let edited = text.replace("\"file\": \"lib/Base.sol\"", "\"file\": \"lib/Other.sol\"");
    assert_ne!(edited, text);
    std::fs::write(&manifest, edited).unwrap();
    let o = run(&["--check-loop-heads", manifest.to_str().unwrap(), "Entry.sol"]);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "an edited manifest passed: {stderr}");
    assert!(stderr.contains("not a file of the manifest's closure"), "{stderr}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn memalias_flow() {
    check("tests/cases/memalias_flow.sol")
}

#[test]
fn memalias_flow_name_mode() {
    check_name_mode("tests/cases/memalias_flow.sol")
}

/// apply_specs.py (the spec files of crates/verify/uniswap-v2 and midnight): bare tags, the
/// n-th matching statement, macro parameters bound at once. Skipped without python3.
#[test]
fn apply_specs_features() {
    let out = std::env::temp_dir().join(format!("solar-verify-apply-specs-{}", std::process::id()));
    let Ok(run) = Command::new("python3")
        .args(["uniswap-v2/apply_specs.py", "--src", "tests/apply_specs/src", "--out"])
        .arg(&out)
        .args(["--spec", "tests/apply_specs/features.spec"])
        .output()
    else {
        eprintln!("skipped: python3 not found");
        return;
    };
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let got = std::fs::read_to_string(out.join("A.sol")).unwrap();
    let _ = std::fs::remove_dir_all(&out);
    assert_data_eq!(got, file!["apply_specs/A.expected.sol"]);
}
