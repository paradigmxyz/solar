//! `-Zemit-certify-facts`: the interface and source facts of representative contracts, every
//! document read back through the schema, and bytecode unchanged by the option.

use solar::interface::source_map::{FileLoader, RealFileLoader};
use solar_certify_schema::{Body, interface::Interface, source::SourceFacts};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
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
