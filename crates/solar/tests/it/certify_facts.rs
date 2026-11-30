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
    ("crates/solar/tests/it/certify_facts/legacy_pragma.sol", "legacy_pragma"),
    ("crates/solar/tests/it/certify_facts/abicoder_v1.sol", "abicoder_v1"),
    ("crates/solar/tests/it/certify_facts/no_common_version.sol", "no_common_version"),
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
