//! The schema documents of `-Zemit-lean-stages`: what they hold, that each reads back, and that
//! they list the same stages as the Lean files beside them.

use snapbox::{assert_data_eq, file};
use solar_certify_schema::{
    Body,
    manifest::{Schedule, StageManifest},
    stage::{Program, Stage},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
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
