//! `-Zemit-certify-facts`: the interface and source facts of representative contracts, every
//! document read back through the schema, and bytecode unchanged by the option.

use solar::interface::source_map::{FileLoader, RealFileLoader};
use solar_certify_schema::{Body, interface::Interface, source::SourceFacts};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SOLAR: &str = env!("CARGO_BIN_EXE_solar");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The sources, relative to the repository's root, and the snapshot of each.
const SOURCES: &[(&str, &str)] = &[
    ("crates/solar/tests/it/certify_facts/facts.sol", "facts"),
    ("tools/certify/examples/counter.sol", "counter"),
    ("tools/certify/examples/fixed_fuel/bounded.sol", "bounded"),
    ("tools/certify/examples/fixed_fuel/nested.sol", "nested"),
    ("tools/certify/examples/fixed_fuel/word_limit.sol", "word_limit"),
    ("tools/certify/examples/lifecycle/ArgCtor.sol", "arg_ctor"),
    ("tools/certify/examples/lifecycle/ImmutableCtor.sol", "immutable_ctor"),
    ("tools/certify/examples/lifecycle/LoopBaseCtor.sol", "loop_base_ctor"),
    ("tools/certify/examples/lifecycle/LoopCtorHelper.sol", "loop_ctor_helper"),
    ("tools/certify/examples/lifecycle/LoopCtorModifier.sol", "loop_ctor_modifier"),
    ("tools/certify/examples/lifecycle/LoopInitializer.sol", "loop_initializer"),
    ("tools/certify/testdata/fixplan/SiblingFnsR2.sol", "sibling_fns"),
    ("crates/verify/tests/cases/control.sol", "control"),
    ("crates/verify/tests/cases/do_while.sol", "do_while"),
    ("crates/verify/tests/cases/base_call.sol", "base_call"),
    ("crates/verify/tests/cases/ctor_fixed.sol", "ctor_fixed"),
    ("crates/verify/tests/cases/fnptr.sol", "fnptr"),
    ("crates/solar/tests/it/certify_facts/env.sol", "env"),
    ("crates/solar/tests/it/certify_facts/decreases.sol", "decreases"),
    ("crates/solar/tests/it/certify_facts/base_ctor_call.sol", "base_ctor_call"),
    ("crates/solar/tests/it/certify_facts/inheritdoc.sol", "inheritdoc"),
    ("crates/solar/tests/it/certify_facts/library_struct.sol", "library_struct"),
    ("crates/solar/tests/it/certify_facts/creation.sol", "creation"),
    ("crates/solar/tests/it/certify_facts/legacy_pragma.sol", "legacy_pragma"),
    ("crates/solar/tests/it/certify_facts/abicoder_v1.sol", "abicoder_v1"),
    ("crates/solar/tests/it/certify_facts/no_common_version.sol", "no_common_version"),
    ("crates/solar/tests/it/certify_facts/environment.sol", "environment"),
    ("crates/solar/tests/it/certify_facts/exit_builtins.sol", "exit_builtins"),
    ("crates/solar/tests/it/certify_facts/overload_loops.sol", "overload_loops"),
];

fn solar(source: &str, extra: &[&str]) -> Vec<u8> {
    let output = Command::new(SOLAR)
        .current_dir(ROOT)
        .args(["--allow", "2264", "--threads", "1", "--emit=bin,bin-runtime", source])
        .args(extra)
        .output()
        .expect("run compiler");
    assert!(output.status.success(), "{source}: {}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

/// The standard JSON output for `source`, its ASTs selected when `selection` names `ast`.
fn standard_json(source: &str, selection: &[&str], extra: &[&str]) -> String {
    let content = RealFileLoader.load_file(&Path::new(ROOT).join(source)).unwrap();
    let (ast, contract): (Vec<&str>, Vec<&str>) = selection.iter().partition(|s| **s == "ast");
    let input = serde_json::json!({
        "language": "Solidity",
        "sources": { source: { "content": content } },
        "settings": { "outputSelection": { "*": { "": ast, "*": contract } } },
    });
    let mut child = Command::new(SOLAR)
        .current_dir(ROOT)
        .arg("--standard-json")
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run compiler");
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{source} {selection:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Every contract's documents, read back and written again, in one text.
fn documents(dir: &Path) -> String {
    let mut contracts: Vec<PathBuf> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    contracts.sort();
    let mut out = String::new();
    for contract in contracts {
        let name = contract.file_name().unwrap().to_string_lossy().into_owned();
        let interface = RealFileLoader.load_file(&contract.join("interface.json")).unwrap();
        let facts = RealFileLoader.load_file(&contract.join("source_facts.json")).unwrap();
        let read = Interface::read(&interface).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(read.contract, name);
        assert_eq!(read.write(), interface, "{name}: interface.json is not canonical");
        let read = SourceFacts::read(&facts).unwrap_or_else(|e| panic!("{name}: {e}"));
        let wire: serde_json::Value = serde_json::from_str(&facts).unwrap();
        let off = lean_shape(&wire["body"]);
        assert!(off.is_empty(), "{name}: source_facts.json is not the checker's shape: {off:?}");
        assert_eq!(read.contract, name);
        assert_eq!(read.write(), facts, "{name}: source_facts.json is not canonical");
        out +=
            &format!("== {name}/interface.json\n{interface}== {name}/source_facts.json\n{facts}");
    }
    out
}

#[test]
fn certify_facts() {
    let tmp = tempfile::tempdir().unwrap();
    for &(source, name) in SOURCES {
        let dir = tmp.path().join(name);
        let plain = solar(source, &[]);
        let with = solar(source, &[&format!("-Zemit-certify-facts={}", dir.display())]);
        assert_eq!(
            String::from_utf8_lossy(&with),
            String::from_utf8_lossy(&plain),
            "{source}: -Zemit-certify-facts changes the compilation output"
        );
        let expected = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/it/certify_facts")
            .join(format!("{name}.snap"));
        snapbox::assert_data_eq!(documents(&dir), snapbox::Data::read_from(&expected, None));
    }
}

/// Standard JSON writes the same documents as the command line, whether or not it selects the
/// ASTs, and the option changes none of its output.
#[test]
fn certify_facts_standard_json() {
    let source = "tools/certify/examples/counter.sol";
    let tmp = tempfile::tempdir().unwrap();
    let cli = tmp.path().join("cli");
    solar(source, &[&format!("-Zemit-certify-facts={}", cli.display())]);
    for selection in [&["abi"][..], &["abi", "ast"]] {
        let dir = tmp.path().join(selection.join("-"));
        let plain = standard_json(source, selection, &[]);
        let flag = format!("-Zemit-certify-facts={}", dir.display());
        let with = standard_json(source, selection, &[&flag]);
        assert_eq!(with, plain, "{selection:?}: -Zemit-certify-facts changes the output");
        assert_eq!(documents(&dir), documents(&cli), "{selection:?}");
    }
}

/// The facts of a source with imports (tools/certify/testdata/closure): the library code a contract
/// runs inline is its own wherever the closure declares it; a name two contracts of the closure
/// share has no documents, and an enum name two definitions share binds no ABI word; a source that
/// does not compile has none.
#[test]
fn certify_facts_closure() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |source: &str| {
        let dir = tmp.path().join(source);
        let out = Command::new(SOLAR)
            .current_dir(Path::new(ROOT).join("tools/certify/testdata/closure"))
            .args(["--threads", "1", source])
            .arg(format!("-Zemit-certify-facts={}", dir.display()))
            .output()
            .expect("run compiler");
        (dir, out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let features = |dir: &Path, contract: &str| -> Vec<String> {
        let text = RealFileLoader.load_file(&dir.join(contract).join("source_facts.json")).unwrap();
        let facts = SourceFacts::read(&text).unwrap();
        facts.features.iter().map(|f| format!("{}: {}", f.feature, f.detail)).collect()
    };

    let (dir, ok, stderr) = run("Top.sol");
    assert!(ok, "{stderr}");
    let top = features(&dir, "Top");
    assert!(top.iter().any(|f| f.starts_with("external call: ")), "{top:#?}");
    assert!(top.iter().any(|f| f.starts_with("inline assembly: ")), "{top:#?}");

    let (dir, ok, stderr) = run("Twins.sol");
    assert!(ok, "{stderr}");
    assert!(!dir.join("Twin").exists(), "a shared name has documents");
    assert!(stderr.contains("2 contracts are named `Twin` (a/Twin.sol, b/Twin.sol)"), "{stderr}");
    let twins = features(&dir, "Twins");
    let abi: Vec<_> = twins.iter().filter(|f| f.starts_with("ABI types: ")).collect();
    assert_eq!(abi.len(), 2, "{twins:#?}");
    assert!(abi.iter().all(|f| f.contains("`enum Kind`: outside the ABI model")), "{abi:#?}");

    let (dir, ok, _) = run("Broken.sol");
    assert!(!ok, "Broken.sol compiles");
    assert!(!dir.exists(), "a failed compilation wrote facts");
}

/// The facts are published in one step: a directory that already holds a file is refused and left
/// as it was, and a published export leaves no temporary sibling behind.
#[test]
fn certify_facts_publish_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let source = Path::new(ROOT).join("tools/certify/examples/counter.sol");
    let run = |dir: &Path| {
        Command::new(SOLAR)
            .args(["--threads", "1"])
            .arg(&source)
            .arg(format!("-Zemit-certify-facts={}", dir.display()))
            .output()
            .expect("run compiler")
    };
    let full = tmp.path().join("full");
    fs::create_dir(&full).unwrap();
    fs::write(full.join("keep.txt"), "mine\n").unwrap();
    let out = run(&full);
    assert!(!out.status.success(), "a directory that is not empty was written to");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("exists and is not empty"), "{stderr}");
    let names: Vec<_> = fs::read_dir(&full).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["keep.txt"]);

    let fresh = tmp.path().join("fresh");
    let out = run(&fresh);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(fresh.join("Counter/source_facts.json").is_file());
    let mut left: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["fresh", "full"], "a temporary directory was left behind");
}

/// A compilation that fails after the facts were written (codegen refuses a contract that creates
/// itself) publishes none: no facts directory and no temporary sibling, on the command line and in
/// standard JSON.
#[test]
fn certify_facts_failed_codegen() {
    let source = "tests/ui/codegen/lowering/mir/calls/contract_creation_self_cycle.sol";
    let tmp = tempfile::tempdir().unwrap();
    let left = |what: &str| {
        let names: Vec<_> =
            fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(names.is_empty(), "{what}: left {names:?}");
    };

    let dir = tmp.path().join("cli");
    let out = Command::new(SOLAR)
        .current_dir(ROOT)
        .args(["--allow", "2264", "--threads", "1", "--emit=bin-runtime", source])
        .arg(format!("-Zemit-certify-facts={}", dir.display()))
        .output()
        .expect("run compiler");
    assert!(!out.status.success(), "the source compiles");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("recursive contract creation bytecode dependency"), "{stderr}");
    left("command line");

    let dir = tmp.path().join("json");
    let content = RealFileLoader.load_file(&Path::new(ROOT).join(source)).unwrap();
    let input = serde_json::json!({
        "language": "Solidity",
        "sources": { source: { "content": content } },
        "settings": { "outputSelection": { "*": { "*": ["evm.deployedBytecode.object"] } } },
    });
    let mut child = Command::new(SOLAR)
        .current_dir(ROOT)
        .arg("--standard-json")
        .arg(format!("-Zemit-certify-facts={}", dir.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run compiler");
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("recursive contract creation bytecode dependency"), "{stdout}");
    left("standard JSON");
}

/// The facts' temporary directory is the process's own and no recorded option names it: two runs
/// of the same input, the facts requested at the same path, write the same stage manifests.
#[test]
fn certify_facts_staging_not_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    let source = Path::new(ROOT).join("tools/certify/testdata/closure/Derived.sol");
    let run = || {
        let (stages, facts) = (tmp.path().join("stages"), tmp.path().join("facts"));
        let _ = fs::remove_dir_all(&stages);
        let _ = fs::remove_dir_all(&facts);
        let out = Command::new(SOLAR)
            .current_dir(tmp.path())
            .args(["--allow", "2264", "--threads", "1", "--emit=bin-runtime"])
            .arg(&source)
            .arg(format!("-Zemit-lean-stages={}", stages.display()))
            .arg(format!("-Zemit-certify-facts={}", facts.display()))
            .arg(format!("--out-dir={}", tmp.path().join("out").display()))
            .output()
            .expect("run compiler");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(facts.join("Derived/source_facts.json").is_file());
        let mut docs: Vec<(String, String)> = fs::read_dir(&stages)
            .unwrap()
            .map(|e| e.unwrap().path())
            .flat_map(|d| ["stages.json", "manifest.json"].map(|f| d.join(f)))
            .filter(|p| p.is_file())
            .map(|p| (p.display().to_string(), RealFileLoader.load_file(&p).unwrap()))
            .collect();
        docs.sort();
        docs
    };
    fs::create_dir_all(tmp.path().join("out")).unwrap();
    let first = run();
    let second = run();
    assert!(!first.is_empty(), "no stage manifest was written");
    for (path, text) in &first {
        assert!(!text.contains(".tmp-"), "{path} names a temporary directory");
    }
    assert_eq!(first, second, "two runs of the same input wrote different stage manifests");
}

/// A contract whose linearization holds a name the closure shares is refused by name
/// ("inheritance"), as the driver's envelope refuses it; a shared name outside its linearization is
/// not its code, and its imported base is still read.
#[test]
fn certify_facts_closure_inheritance() {
    let tmp = tempfile::tempdir().unwrap();
    let features = |source: &str, contract: &str| -> Vec<String> {
        let dir = tmp.path().join(source);
        let out = Command::new(SOLAR)
            .current_dir(Path::new(ROOT).join("tools/certify/testdata/closure"))
            .args(["--threads", "1", source])
            .arg(format!("-Zemit-certify-facts={}", dir.display()))
            .output()
            .expect("run compiler");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = RealFileLoader.load_file(&dir.join(contract).join("source_facts.json")).unwrap();
        let facts = SourceFacts::read(&text).unwrap();
        facts.features.iter().map(|f| format!("{}: {}", f.feature, f.detail)).collect()
    };
    let uses = features("UsesTwin.sol", "UsesTwin");
    assert!(
        uses.iter().any(|f| f
            == "inheritance: two contracts share the name Twin, and the Lean frontend finds bases by name"),
        "{uses:#?}"
    );
    let mixed = features("Mixed.sol", "Mixed");
    assert!(!mixed.iter().any(|f| f.starts_with("inheritance: ")), "{mixed:#?}");
    assert!(mixed.iter().any(|f| f.starts_with("external call: ")), "{mixed:#?}");
    assert!(mixed.iter().any(|f| f.starts_with("inline assembly: ")), "{mixed:#?}");
}

/// Where a `source_facts` body leaves the shape the pinned checker's strict reader takes:
/// solidity-lean 46492dc3e, `Certify/Schema/Form.lean` lines 163-164 (`span`) and 254-266
/// (`sourceFacts`), whose objects name every key they allow and refuse any other.
fn lean_shape(body: &serde_json::Value) -> Vec<String> {
    use serde_json::Value;
    fn keys(v: &Value, want: &[&str], at: &str, off: &mut Vec<String>) {
        let Some(o) = v.as_object() else { return off.push(format!("{at}: not an object")) };
        let have: Vec<&str> = o.keys().map(String::as_str).collect();
        let mut want = want.to_vec();
        want.sort_unstable();
        let mut have_sorted = have.clone();
        have_sorted.sort_unstable();
        if have_sorted != want {
            off.push(format!("{at}: keys {have_sorted:?}, the checker's {want:?}"));
        }
    }
    const SPAN: &[&str] = &["column", "end", "file", "line", "start"];
    let mut off = Vec::new();
    keys(body, &["contract", "features", "loops", "recursion"], "body", &mut off);
    for (i, l) in body["loops"].as_array().into_iter().flatten().enumerate() {
        let at = format!("loops[{i}]");
        keys(
            l,
            &[
                "body",
                "counter",
                "creation_only",
                "depth",
                "exits",
                "function",
                "invariants",
                "kind",
                "parent",
                "span",
                "trip_count",
            ],
            &at,
            &mut off,
        );
        keys(&l["span"], SPAN, &format!("{at}.span"), &mut off);
        if !l["counter"].is_null() {
            let counter = ["bits", "checked", "cmp", "init", "limit", "step", "var"];
            keys(&l["counter"], &counter, &format!("{at}.counter"), &mut off);
        }
        for (k, e) in l["exits"].as_array().into_iter().flatten().enumerate() {
            keys(e, &["kind", "span"], &format!("{at}.exits[{k}]"), &mut off);
            keys(&e["span"], SPAN, &format!("{at}.exits[{k}].span"), &mut off);
        }
    }
    for (i, f) in body["features"].as_array().into_iter().flatten().enumerate() {
        keys(
            f,
            &["creation_only", "detail", "feature", "span"],
            &format!("features[{i}]"),
            &mut off,
        );
    }
    for (i, r) in body["recursion"].as_array().into_iter().flatten().enumerate() {
        keys(r, &["decreases", "functions", "span"], &format!("recursion[{i}]"), &mut off);
    }
    off
}
