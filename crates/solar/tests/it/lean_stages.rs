//! The schema documents of `-Zemit-lean-stages`: what they hold, that each reads back, and that
//! they list the same stages as the Lean files beside them.

use snapbox::{assert_data_eq, file, str};
use solar_certify_schema::{
    Body,
    manifest::{Schedule, StageManifest, closure_sha256},
    stage::{
        Program, Stage,
        evm::{Instr, MemoryOp, Op},
        mir::Inst,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SOLAR: &str = env!("CARGO_BIN_EXE_solar");

const SOURCE: &str = "\
contract Adder {
    uint256 total;

    function add(uint256 a) external returns (uint256) {
        total += a;
        return total;
    }
}
";

/// Compiles `source` (absolute) with `flags` in `dir`, exporting the stages to `dir/out`,
/// and returns whether it succeeded.
fn compile(dir: &Path, source: &Path, flags: &[String]) -> bool {
    Command::new(SOLAR)
        .current_dir(dir)
        .arg(source)
        .args(flags)
        .arg("-Zemit-lean-stages=out")
        .env(solar_config::version::TEST_VERSION_ENV, "1")
        .output()
        .unwrap()
        .status
        .success()
}

fn read(path: &Path) -> String {
    #[allow(clippy::disallowed_methods)]
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

fn pretty(value: &serde_json::Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap();
    text.push('\n');
    text
}

fn adder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Adder.sol");
    fs::write(&source, SOURCE).unwrap();
    assert!(compile(dir.path(), Path::new("Adder.sol"), &["--emit=bin-runtime".into()]));
    let out = dir.path().join("out/Adder");
    (dir, out)
}

#[test]
fn stage_documents() {
    let (_dir, out) = adder();
    let mut manifest = json(&read(&out.join("stages.json")));
    // NOTE: what the build of the compiler under test is changes with every build.
    let compiler = &mut manifest["body"]["compiler"];
    compiler["commit"] = "COMMIT".into();
    compiler["tree_clean"] = "TREE_CLEAN".into();
    compiler["binary_sha256"] = "BINARY_SHA256".into();
    compiler["profile"] = "PROFILE".into();
    assert_data_eq!(pretty(&manifest), file!["snapshots/lean_stages/stages.json"]);
    let sched = json(&read(&out.join("Sched.json")));
    assert_data_eq!(pretty(&sched), file!["snapshots/lean_stages/Sched.json"]);
}

#[test]
fn documents_read_back() {
    let (_dir, out) = adder();
    let manifest = StageManifest::read(&read(&out.join("stages.json"))).unwrap();
    Schedule::read(&read(&out.join("stage_schedule.json"))).unwrap();
    assert!(!out.join(".pending").exists(), "the pending stages outlive the manifest");
    assert_eq!(read(&out.join("Schedule.json")).chars().next(), Some('{'));
    let mut files = Vec::new();
    for entry in &manifest.stages {
        let text = read(&out.join(&entry.file));
        let stage = Stage::read(&text).unwrap_or_else(|e| panic!("{}: {e}", entry.file));
        assert_eq!((stage.index, stage.pass.as_str()), (entry.index, entry.pass.as_str()));
        assert_eq!(serde_json::Value::from(stage.program.kind()), serde_json::json!(entry.kind));
        let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()).into();
        assert_eq!(entry.sha256.0, digest, "{}", entry.file);
        if let Some(previous) = &entry.previous {
            assert!(files.contains(previous), "{} before {previous}", entry.file);
        }
        files.push(entry.file.clone());
    }
    assert_eq!(manifest.stages[0].previous, None);
    assert!(manifest.compiler.commit.as_deref().is_none_or(|c| c.len() == 40));
    let runtime = &manifest.bytecode.hex.0;
    let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(runtime).into();
    assert_eq!(manifest.bytecode.sha256.0, digest);
}

/// Each run of a lean-stages UI test: its flags, by revision.
fn ui_runs(text: &str) -> Vec<(String, Vec<String>)> {
    let mut base = Vec::new();
    let mut revisions: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let Some(directive) = line.strip_prefix("//@") else { continue };
        if let Some(names) = directive.trim().strip_prefix("revisions:") {
            revisions = names.split_whitespace().map(|n| (n.to_string(), Vec::new())).collect();
        } else if let Some(flags) = directive.trim().strip_prefix("compile-flags:") {
            base.extend(flags.split_whitespace().map(ToOwned::to_owned));
        } else if let Some((name, rest)) =
            directive.strip_prefix('[').and_then(|rest| rest.split_once(']'))
            && let Some(flags) = rest.trim().strip_prefix("compile-flags:")
            && let Some(revision) = revisions.iter_mut().find(|(n, _)| n == name)
        {
            revision.1.extend(flags.split_whitespace().map(ToOwned::to_owned));
        }
    }
    if revisions.is_empty() {
        revisions.push((String::new(), Vec::new()));
    }
    revisions
        .into_iter()
        .map(|(name, flags)| (name, base.iter().chain(&flags).cloned().collect::<Vec<_>>()))
        .filter(|(_, flags)| flags.iter().any(|f| f.starts_with("-Zemit-lean-stages=")))
        .map(|(name, flags)| {
            (name, flags.into_iter().filter(|f| !f.starts_with("-Zemit-lean-stages=")).collect())
        })
        .collect()
}

/// The stages a manifest lists: each one's file without its extension, kind, index and pass.
fn listed(manifest: &serde_json::Value) -> Vec<(String, String, u64, String)> {
    manifest["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let file = s["file"].as_str().unwrap();
            let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
            (
                stem.to_string(),
                s["kind"].as_str().unwrap().to_string(),
                s["index"].as_u64().unwrap(),
                s["pass"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Every lean-stages UI test lists the same stages in `stages.json` as in the Lean exporter's
/// `manifest.json`, writes no stage document without its Lean file, and every document it
/// writes reads back.
#[test]
fn json_and_lean_stages_agree() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/codegen/lean-stages");
    let mut sources: Vec<PathBuf> = fs::read_dir(&tests)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "sol"))
        .collect();
    sources.sort();
    let mut compared = 0;
    for source in sources {
        for (revision, flags) in ui_runs(&read(&source)) {
            let dir = tempfile::tempdir().unwrap();
            let name = format!("{}[{revision}]", source.display());
            if !compile(dir.path(), &source, &flags) {
                // NOTE: the tests that fail closed export no manifest.
                continue;
            }
            for contract in fs::read_dir(dir.path().join("out")).unwrap() {
                let contract = contract.unwrap().path();
                let mut lean = listed(&json(&read(&contract.join("manifest.json"))));
                // NOTE: the Lean manifest also lists the bytecode, which `stages.json` binds
                // as `bytecode`.
                lean.retain(|(_, kind, ..)| kind != "bytecode");
                let schema = json(&read(&contract.join("stages.json")));
                assert_eq!(lean, listed(&schema["body"]), "{name}: {}", contract.display());
                for (file, ..) in listed(&schema["body"]) {
                    assert!(contract.join(format!("{file}.lean")).exists(), "{name}: {file}");
                    Stage::read(&read(&contract.join(format!("{file}.json"))))
                        .unwrap_or_else(|e| panic!("{name}: {file}: {e}"));
                }
                StageManifest::read(&read(&contract.join("stages.json"))).unwrap();
                Schedule::read(&read(&contract.join("stage_schedule.json"))).unwrap();
                compared += 1;
            }
        }
    }
    assert!(compared >= 20, "compared only {compared} contracts");
}

/// Every file under `dir`, relative to it, in order.
fn listing(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(&next) else { continue };
        for entry in entries {
            let path = entry.unwrap().path();
            files.push(path.strip_prefix(dir).unwrap().display().to_string());
            if path.is_dir() {
                pending.push(path);
            }
        }
    }
    files.sort();
    files
}

/// A compilation that fails exports nothing, whatever its contracts' jobs got to first, so
/// identical reruns leave identical directories without a stage, Lean or JSON.
#[test]
fn failed_compiles_export_nothing() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/codegen/lean-stages");
    let failing: [(&str, &[&str]); 2] = [
        ("unsupported_library.sol", &["--emit=bin-runtime"]),
        ("namespace_invalid.sol", &["--emit=bin-runtime", "-Zlean-stages-namespace=Run.1x"]),
    ];
    for (file, flags) in failing {
        let flags = flags.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let reused = tempfile::tempdir().unwrap();
        let mut listings = Vec::new();
        for _ in 0..4 {
            let fresh = tempfile::tempdir().unwrap();
            for dir in [fresh.path(), reused.path()] {
                assert!(!compile(dir, &tests.join(file), &flags), "{file} compiled");
                // Not even an empty directory: only publishing creates it.
                assert!(!dir.join("out").exists(), "{file} left its directory");
                listings.push(listing(&dir.join("out")));
            }
        }
        assert!(listings.windows(2).all(|pair| pair[0] == pair[1]), "{file}: {listings:?}");
        let documents = listings[0]
            .iter()
            .filter(|f| f.ends_with(".json") || f.ends_with(".lean"))
            .collect::<Vec<_>>();
        assert!(documents.is_empty(), "{file} exported {documents:?}");
    }
}

/// A lowered MIR input's first stage is the input itself, before the backend prepares it, and the
/// preparation is its own stage after it.
#[test]
fn mir_input_stages() {
    const INPUT: &str = "\
@module Input
@phase lowered

fn @entry() [entry] {
  bb0:
    jump bb1
  bb1:
    v0 = phi [bb0: 0], [bb1: v1]
    v1 = add v0, 1
    v2 = lt v1, 10
    jumpi v2, bb1, bb2
  bb2:
    mstore 0, v0
    returndata 0, 32
}
";
    for pipeline in [None, Some("-Zmir-pipeline=none")] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Input.mir"), INPUT).unwrap();
        let mut flags = vec!["--emit=bin-runtime".to_string()];
        flags.extend(pipeline.map(ToOwned::to_owned));
        assert!(compile(dir.path(), Path::new("Input.mir"), &flags));
        let out = dir.path().join("out/Input");
        let manifest = StageManifest::read(&read(&out.join("stages.json"))).unwrap();
        let stages = manifest
            .stages
            .iter()
            .map(|s| (s.file.as_str(), s.pass.as_str(), s.previous.as_deref()))
            .take(2)
            .collect::<Vec<_>>();
        assert_eq!(
            stages,
            [("Stage0.json", "input", None), ("Mir1.json", "backend-prepare", Some("Stage0.json"))]
        );
        let blocks = |file: &str| match Stage::read(&read(&out.join(file))).unwrap().program {
            Program::Mir(module) => module.functions[module.entry as usize].blocks.len(),
            other => panic!("{file} is {}", other.kind()),
        };
        // NOTE: the preparation splits the loop's back edge, which the phi's value outlives.
        assert_eq!((blocks("Stage0.json"), blocks("Mir1.json")), (3, 4));
        let mut lean = listed(&json(&read(&out.join("manifest.json"))));
        lean.retain(|(_, kind, ..)| kind != "bytecode");
        assert_eq!(lean, listed(&json(&read(&out.join("stages.json")))["body"]));
    }
}

/// Runs the compiler in `dir` with `args`, exporting the stages to `dir/out`, with `envs` set.
fn run(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    Command::new(SOLAR)
        .current_dir(dir)
        .args(args)
        .arg("-Zemit-lean-stages=out")
        .env(solar_config::version::TEST_VERSION_ENV, "1")
        .envs(envs.iter().copied())
        .output()
        .unwrap()
}

/// The errors a run printed, one line each.
fn errors(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    stderr
        .lines()
        .filter(|line| line.starts_with("error"))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Asserts that no temporary stage directory is left beside `dir/out`.
fn assert_no_temporary(dir: &Path) {
    let left = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".out.tmp-"))
        .collect::<Vec<_>>();
    assert!(left.is_empty(), "left {left:?}");
}

/// A directory that is not empty is refused before any source is read, whether the source parses
/// or not, and is left as it was.
#[test]
fn reused_directory_is_refused() {
    for (name, source) in [("Broken.sol", "contract {"), ("Adder.sol", SOURCE)] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(name), source).unwrap();
        fs::create_dir(dir.path().join("out")).unwrap();
        fs::write(dir.path().join("out/stale.lean"), "stale").unwrap();
        let output = run(dir.path(), &[name, "--emit=bin-runtime"], &[]);
        assert!(!output.status.success(), "{name}");
        assert_data_eq!(
            errors(&output),
            str![[r#"
error: -Zemit-lean-stages: `out` exists and is not empty; remove it or choose another directory

"#]]
        );
        assert_eq!(listing(&dir.path().join("out")), ["stale.lean"], "{name}");
        assert_eq!(read(&dir.path().join("out/stale.lean")), "stale");
        assert_no_temporary(dir.path());
    }
}

/// An empty directory is used, and a missing one is created with its parents.
#[test]
fn empty_or_missing_directory_is_used() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Adder.sol"), SOURCE).unwrap();
    fs::create_dir(dir.path().join("out")).unwrap();
    assert!(run(dir.path(), &["Adder.sol", "--emit=bin-runtime"], &[]).status.success());
    assert!(dir.path().join("out/Adder/stages.json").exists());
    let nested = dir.path().join("nested/deeper");
    fs::create_dir_all(&nested).unwrap();
    fs::remove_dir(&nested).unwrap();
    let output = Command::new(SOLAR)
        .current_dir(dir.path())
        .args(["Adder.sol", "--emit=bin-runtime", "-Zemit-lean-stages=nested/deeper/out"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(dir.path().join("nested/deeper/out/Adder/stages.json").exists());
    let names = fs::read_dir(&nested).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!(names, ["out"]);
}

/// A compilation whose second contract fails to export publishes no contract, not even the first
/// one, and leaves no temporary directory.
#[test]
fn failed_contract_publishes_nothing() {
    let source = format!(
        "{SOURCE}\n{}",
        read(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/ui/codegen/lean-stages/unsupported_library.sol")
        )
    );
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Both.sol"), source).unwrap();
    let output = run(dir.path(), &["Both.sol", "--emit=bin-runtime"], &[]);
    assert!(!output.status.success());
    assert!(!dir.path().join("out").exists());
    assert_no_temporary(dir.path());
}

/// A publication that fails after every stage was written leaves the directory as it was and no
/// temporary directory.
#[test]
fn failed_publication_leaves_nothing() {
    let fail = ("SOLAR_TEST_LEAN_STAGES_FAIL_PUBLISH", "1");
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Adder.sol"), SOURCE).unwrap();
    let output = run(dir.path(), &["Adder.sol", "--emit=bin-runtime"], &[fail]);
    assert!(!output.status.success());
    assert_data_eq!(
        errors(&output),
        str![[r#"
error: -Zemit-lean-stages: cannot publish `out`: SOLAR_TEST_LEAN_STAGES_FAIL_PUBLISH is set
error: aborting due to 1 previous error; 1 warning emitted

"#]]
    );
    assert!(!dir.path().join("out").exists());
    assert_no_temporary(dir.path());
    fs::create_dir(dir.path().join("out")).unwrap();
    assert!(!run(dir.path(), &["Adder.sol", "--emit=bin-runtime"], &[fail]).status.success());
    assert!(listing(&dir.path().join("out")).is_empty());
    assert_no_temporary(dir.path());
}

/// `stages.json` binds every source the compilation read, an import through a remapping and
/// one relative to its importer included, by the relative paths solar was given and resolved,
/// the remappings and the digest of that closure.
#[test]
fn source_closure() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    let main = "import \"aux/Aux.sol\";\n\ncontract Main {\n    function f() external pure returns (uint256) {\n        return Aux.x() + Other.y();\n    }\n}\n";
    let aux = "import \"./Other.sol\";\n\nlibrary Aux {\n    function x() internal pure returns (uint256) {\n        return 7;\n    }\n}\n";
    let other = "library Other {\n    function y() internal pure returns (uint256) {\n        return 1;\n    }\n}\n";
    fs::write(dir.path().join("src/Main.sol"), main).unwrap();
    fs::write(dir.path().join("lib/Aux.sol"), aux).unwrap();
    fs::write(dir.path().join("lib/Other.sol"), other).unwrap();
    let output = run(dir.path(), &["src/Main.sol", "aux/=lib/", "--emit=bin-runtime"], &[]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = read(&dir.path().join("out/Main/stages.json"));
    let manifest = StageManifest::read(&text).unwrap();
    let digest = |text: &str| -> [u8; 32] { <sha2::Sha256 as sha2::Digest>::digest(text).into() };
    let mut sources =
        manifest.sources.iter().map(|s| (s.path.as_str(), s.sha256.0)).collect::<Vec<_>>();
    sources.sort();
    assert_eq!(
        sources,
        [
            ("lib/Aux.sol", digest(aux)),
            ("lib/Other.sol", digest(other)),
            ("src/Main.sol", digest(main))
        ]
    );
    let body = &json(&text)["body"];
    assert_data_eq!(
        pretty(&serde_json::json!({ "remappings": body["remappings"] })),
        str![[r#"
{
  "remappings": [
    {
      "context": "",
      "path": "lib/",
      "prefix": "aux/"
    }
  ]
}

"#]]
    );
    assert_eq!(
        manifest.source_closure_sha256,
        closure_sha256(&manifest.sources, &manifest.remappings).ok()
    );
}

/// Two runs of the same compilation in fresh directories publish byte-identical files.
#[test]
fn reruns_are_identical() {
    let contents = || {
        let (dir, _) = adder();
        let out = dir.path().join("out");
        listing(&out)
            .into_iter()
            .map(|file| {
                let path = out.join(&file);
                let text = if path.is_dir() { String::new() } else { read(&path) };
                (file, text)
            })
            .collect::<Vec<_>>()
    };
    let first = contents();
    assert!(first.iter().any(|(file, _)| file == "Adder/stages.json"));
    assert!(first == contents(), "the reruns differ");
}

/// Runs Standard JSON on `input` in `dir`, exporting the stages to `dir/out`, with its output
/// written to `stdout`.
fn standard_json(dir: &Path, input: &serde_json::Value, stdout: Stdio) -> std::process::Output {
    fs::write(dir.join("in.json"), input.to_string()).unwrap();
    Command::new(SOLAR)
        .current_dir(dir)
        .args(["--standard-json", "in.json", "-Zemit-lean-stages=out"])
        .env(solar_config::version::TEST_VERSION_ENV, "1")
        .stdout(stdout)
        .output()
        .unwrap()
}

/// A Standard JSON input of one source, `Main.sol`, that asks for the runtime bytecode.
fn standard_json_input(source: &str) -> serde_json::Value {
    serde_json::json!({
        "language": "Solidity",
        "sources": { "Main.sol": { "content": source } },
        "settings": { "outputSelection": { "*": { "*": ["evm.deployedBytecode.object"] } } },
    })
}

/// Standard JSON publishes the stages only once its whole output is written and reports no
/// error: an output that cannot be written, or one that reports a failed compilation, which
/// does not fail the command, leaves no directory and no temporary directory.
#[test]
fn standard_json_publishes_after_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let output = standard_json(dir.path(), &standard_json_input(SOURCE), Stdio::piped());
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(dir.path().join("out/Adder/stages.json").exists());
    assert_no_temporary(dir.path());

    let library = read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/ui/codegen/lean-stages/unsupported_library.sol"),
    );
    let dir = tempfile::tempdir().unwrap();
    let output = standard_json(dir.path(), &standard_json_input(&library), Stdio::piped());
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let reported = json(&String::from_utf8(output.stdout).unwrap());
    let diagnostics = reported["errors"].as_array().unwrap();
    assert!(diagnostics.iter().any(|e| e["severity"] == "error"), "{diagnostics:?}");
    assert!(!dir.path().join("out").exists());
    assert_no_temporary(dir.path());

    // NOTE: every write to `/dev/full` fails.
    if cfg!(target_os = "linux") {
        let dir = tempfile::tempdir().unwrap();
        let full = fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
        let output = standard_json(dir.path(), &standard_json_input(SOURCE), full.into());
        assert!(!output.status.success());
        assert_data_eq!(
            errors(&output),
            str![[r#"
error: failed to write standard JSON output: No space left on device (os error 28)

"#]]
        );
        assert!(!dir.path().join("out").exists());
        assert_no_temporary(dir.path());
    }
}

/// A MIR input whose export cannot be completed, since assembly does not place its program data
/// or immutables, fails the compilation and publishes nothing, not even the stages without a
/// manifest.
#[test]
fn incomplete_mir_inputs_publish_nothing() {
    const DATA: &str = "\
@module Data
@phase lowered
@data
  payload_0: hex\"11223344\"

fn @entry() [entry] {
  bb0:
    datacopy payload_0, 0, 4
    returndata 0, 32
}
";
    const IMMUTABLE: &str = "\
@module Immutable
@phase lowered
@immutables
  value: uint256

fn @entry() [entry] {
  bb0:
    v0 = loadimmutable value
    mstore 0, v0
    returndata 0, 32
}
";
    let mut reported = String::new();
    for (name, input) in [("Data.mir", DATA), ("Immutable.mir", IMMUTABLE)] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(name), input).unwrap();
        let output = run(dir.path(), &[name, "--emit=bin-runtime"], &[]);
        assert!(!output.status.success(), "{name}");
        reported.push_str(&errors(&output));
        assert!(!dir.path().join("out").exists(), "{name}: {:?}", listing(&dir.path().join("out")));
        assert_no_temporary(dir.path());
    }
    assert_data_eq!(
        reported,
        str![[r#"
error: -Zemit-lean-stages: the stages of MIR input `Data` cannot be completed: assembly does not place the program data of a MIR input
error: aborting due to 1 previous error; 1 warning emitted
error: -Zemit-lean-stages: the stages of MIR input `Immutable` cannot be completed: assembly does not place the immutables of a MIR input
error: aborting due to 1 previous error; 1 warning emitted

"#]]
    );
}

/// `CLZ` exports in both lowered MIR and scheduled EVM IR stages under Osaka, with Lean and JSON
/// agreeing.
#[test]
fn clz_stage_export() {
    const CLZ_SOURCE: &str = "contract Clz {
    function count(uint256 x) external pure returns (uint256 r) {
        assembly {
            r := clz(x)
        }
    }
}
";
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Clz.sol"), CLZ_SOURCE).unwrap();
    let flags = vec!["--emit=bin-runtime".into(), "-Ogas".into(), "--evm-version=osaka".into()];
    assert!(compile(dir.path(), Path::new("Clz.sol"), &flags));
    let out = dir.path().join("out/Clz");

    let stage0 = Stage::read(&read(&out.join("Stage0.json"))).unwrap();
    let Program::Mir(mir) = stage0.program else { panic!("Stage0 is not MIR") };
    assert!(
        mir.functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.insts)
            .any(|inst| matches!(inst, Inst::Pure { op: Op::Clz, .. })),
        "Stage0.json missing Op::Clz"
    );

    let sched = Stage::read(&read(&out.join("Sched.json"))).unwrap();
    let Program::Sched(evm) = sched.program else { panic!("Sched is not EVM") };
    assert!(
        evm.blocks
            .iter()
            .flat_map(|b| &b.instrs)
            .any(|instr| matches!(instr, Instr::Op { op: MemoryOp::Stack { op: Op::Clz } })),
        "Sched.json missing Op::Clz"
    );

    let mut lean = listed(&json(&read(&out.join("manifest.json"))));
    lean.retain(|(_, kind, ..)| kind != "bytecode");
    assert_eq!(lean, listed(&json(&read(&out.join("stages.json")))["body"]));
}

/// A deferred allocation whose stores die before `lower-evm-shaped` is removed before `Stage0`, so
/// exporting does not fail with an unplaced allocation.
#[test]
fn dead_deferred_alloc_stage_export() {
    const DEAD_ALLOC_SOURCE: &str = "contract DeadAlloc {
    struct S {
        uint256 x;
    }

    error E(S s);

    function f() external pure {
        revert E(S(42));
    }
}
";
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("DeadAlloc.sol"), DEAD_ALLOC_SOURCE).unwrap();
    let flags = vec!["--emit=bin-runtime".into(), "-Ogas".into(), "--evm-version=osaka".into()];
    assert!(compile(dir.path(), Path::new("DeadAlloc.sol"), &flags));
    let out = dir.path().join("out/DeadAlloc");

    let manifest = StageManifest::read(&read(&out.join("stages.json"))).unwrap();
    for entry in &manifest.stages {
        Stage::read(&read(&out.join(&entry.file))).unwrap();
    }
    Schedule::read(&read(&out.join("stage_schedule.json"))).unwrap();

    let mut lean = listed(&json(&read(&out.join("manifest.json"))));
    lean.retain(|(_, kind, ..)| kind != "bytecode");
    assert_eq!(lean, listed(&json(&read(&out.join("stages.json")))["body"]));
}
