//! Gates of `--jobs` and of `--mutant-of`: a worker whose report is broken, and inputs that
//! would share one source, are refused.
#![allow(unused_crate_dependencies)]

use std::process::Command;

fn run(args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_solar-verify"));
    cmd.args(args).env("NO_COLOR", "1");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run solar-verify");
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
        "z3 not found and SOLAR_VERIFY_REQUIRE_Z3 is set"
    );
    eprintln!("skipped: z3 not found; set SOLAR_VERIFY_Z3 to run this test");
    true
}

#[cfg(unix)]
fn shim(name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("solar-verify-gate-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.sh"));
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Workers that crash (here, none can start z3) leave no report: exit 3, not "0 verified".
#[test]
fn crashed_workers_fail() {
    let (code, out, err) = run(
        &["--jobs", "2", "--json", "examples/Counter.sol"],
        &[("SOLAR_VERIFY_Z3", "/nonexistent/z3")],
    );
    assert_eq!(code, Some(3), "{out}\n{err}");
    assert!(err.contains("gave no usable report"), "{err}");
    assert!(!out.contains("verification results::"), "{out}");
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
    let twice = shim("twice", "\"$SOLAR_VERIFY_REAL\" \"$@\"; code=$?; echo 'JSON []'; exit $code");
    let other = shim(
        "other",
        "\"$SOLAR_VERIFY_REAL\" \"$@\" | sed -e 's/\"fn\":\"Counter\\.[a-z]*\"/\"fn\":\"Counter.other\"/'",
    );
    for (name, worker) in [("twice", twice), ("other", other)] {
        let (code, out, err) = run(
            &["--jobs", "2", "--json", "examples/Counter.sol"],
            &[("SOLAR_VERIFY_WORKER", worker.to_str().unwrap()), real],
        );
        assert_eq!(code, Some(3), "{name}\n{out}\n{err}");
        assert!(err.contains("gave no usable report"), "{name}\n{err}");
    }
    let (code, out, err) = run(&["--jobs", "2", "--json", "examples/Counter.sol"], &[]);
    assert_eq!(code, Some(0), "{out}\n{err}");
    assert!(out.contains("\"fn\":\"Counter.increment\""), "{out}");
}

/// Mutants are read as standing at the original's path: two would share one source.
#[test]
fn mutant_of_takes_one_file() {
    let (code, out, err) = run(
        &[
            "--json",
            "--mutant-of",
            "examples/Counter.sol",
            "examples/Counter.sol",
            "examples/Token.sol",
        ],
        &[],
    );
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("takes exactly one file"), "{err}");
}

/// An error in a file's source fails the spec check (exit 2), though the parser recovers past
/// it, before any verdict.
#[test]
fn source_errors_fail_the_spec_check() {
    if z3_missing() {
        return;
    }
    let (code, out, err) = run(
        &[
            "--spec-check",
            "--spec-check-runs",
            "16",
            "tests/spec_check_gate/source_lex_trusted.sol",
        ],
        &[],
    );
    assert_eq!(code, Some(2), "{out}\n{err}");
    assert!(err.contains("has parse errors"), "{err}");
    assert!(!out.contains('\u{2714}') && !out.contains('\u{2718}'), "{out}");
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
    run(&["--jobs", "2", "--json", "examples/Counter.sol"], env)
}

fn spec_check_mutant(original: &str, mutant: &str) -> (Option<i32>, String, String) {
    run(&["--spec-check", "--spec-check-runs", "16", "--mutant-of", original, mutant], &[])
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
    run(args, env)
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
