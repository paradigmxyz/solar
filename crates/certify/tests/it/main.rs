//! The driver's refusals before any Lean runs, ported from `tools/certify/test.sh`: each case runs
//! `solar-certify run` with its environment and must exit non-zero with its error, and never
//! print a `CERTIFIED` line. They use the workspace's solar (`SOLAR`, else `target/debug/solar`
//! next to this test's binary); without one they are skipped outside CI.

#![allow(clippy::disallowed_methods)]

use snapbox::{assert_data_eq, str};
use solar_certify_schema::{Body, Kind, manifest::StageManifest, request::CertifyRequest};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

mod bind;
mod provenance;

const DRIVER: &str = env!("CARGO_BIN_EXE_solar-certify");

mod prepared;
mod replay;
mod step;

fn solar() -> Option<PathBuf> {
    if let Some(s) = std::env::var_os("SOLAR") {
        return Some(PathBuf::from(s));
    }
    let candidate = Path::new(DRIVER).with_file_name("solar");
    candidate.is_file().then_some(candidate)
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=certify", "-c", "user.email=certify@localhost"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

struct Scratch {
    tmp: tempfile::TempDir,
    solar: PathBuf,
    pin: String,
}

impl Scratch {
    fn new(solar: PathBuf) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let lean = tmp.path().join("lean");
        std::fs::create_dir_all(lean.join("Examples")).unwrap();
        git(&lean, &["init", "-q"]);
        std::fs::write(lean.join("lakefile.toml"), "name = \"scratch\"\n").unwrap();
        git(&lean, &["add", "-A"]);
        git(&lean, &["commit", "-q", "-m", "scratch"]);
        let write = |name: &str, text: &str| std::fs::write(tmp.path().join(name), text).unwrap();
        write(
            "counter.sol",
            "contract Counter {\n    uint256 x;\n    function inc(uint256 d) external { x += d; }\n    function get() external view returns (uint256) { return x; }\n}\n",
        );
        write(
            "two.sol",
            "contract A { function f() external pure returns (uint256) { return 1; } }\ncontract B { function g() external pure returns (uint256) { return 2; } }\n",
        );
        write("broken.sol", "contract C { function f( }\n");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pin = std::fs::read_to_string(root.join("tools/certify/solidity-lean.rev"))
            .unwrap()
            .trim()
            .to_string();
        Self { tmp, solar, pin }
    }

    fn path(&self, p: &str) -> String {
        self.tmp.path().join(p).display().to_string()
    }

    /// The escape hatches a scratch checkout needs.
    fn allow(&self) -> Vec<(&'static str, String)> {
        vec![
            ("SOLIDITY_LEAN_DIR", self.path("lean")),
            ("CERTIFY_ALLOW_UNPINNED", "1".into()),
            ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into()),
            ("CERTIFY_EXAMPLES", "Examples".into()),
        ]
    }

    /// A copy of the workspace's solar that reports a commit no checkout has, so that its
    /// compiler sources are never this checkout's committed ones, whatever commit the workspace's
    /// solar was built at.
    fn foreign_solar(&self) -> String {
        let out = Command::new(&self.solar).arg("--version").output().unwrap();
        let version = String::from_utf8_lossy(&out.stdout);
        let commit = version
            .lines()
            .find_map(|l| l.strip_prefix("Commit SHA: "))
            .filter(|c| c.len() == 40)
            .expect("solar --version reports no full commit");
        let mut bytes = std::fs::read(&self.solar).unwrap();
        let foreign = b"0123456789abcdef0123456789abcdef01234567";
        let mut i = 0;
        while let Some(at) = bytes[i..].windows(40).position(|w| w == commit.as_bytes()) {
            bytes[i + at..i + at + 40].copy_from_slice(foreign);
            i += at + 40;
        }
        let path = self.tmp.path().join("foreign-solar");
        std::fs::copy(&self.solar, &path).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path.display().to_string()
    }

    /// The inputs directory of `counter.sol`'s run under its default name.
    fn counter_dir(&self) -> PathBuf {
        let name = solar_certify::run::default_name(&self.tmp.path().join("counter.sol")).unwrap();
        self.tmp.path().join("lean/Examples").join(name)
    }

    /// Runs the driver with `envs` and `args`; returns `case: LAST ERROR LINE (exit N)` with the
    /// temporary directory, the pin and other commits redacted.
    fn expect(&self, case: &str, envs: &[(&str, String)], args: &[&str]) -> String {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("SOLAR", &self.solar).arg("run").args(args);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{case} succeeded:\n{stdout}\n{stderr}");
        assert!(!stdout.lines().any(|l| l.starts_with("CERTIFIED")), "{case}: {stdout}");
        let last = stderr.lines().rfind(|l| l.starts_with("certify: error: ")).unwrap_or("");
        let tmp = self.tmp.path().canonicalize().unwrap().display().to_string();
        let mut line = last.replace(&tmp, "[TMP]").replace(&self.pin, "[PIN]");
        line = line.replace(&self.solar.canonicalize().unwrap().display().to_string(), "[SOLAR]");
        line = redact_commits(&line);
        // NOTE: snapbox's filters turn a backslash into a slash, which would hide the quoting of a
        // malformed option, so backslashes are spelled out.
        line = line.replace('\\', "[BACKSLASH]");
        format!("{case}: {line} (exit {})", out.status.code().unwrap_or(-1))
    }
}

impl Scratch {
    /// Runs `run --prepare-only` on `file` with the escape hatches a scratch checkout needs and
    /// `args`; returns the run's directory, its standard output and its standard error.
    fn prepare(&self, file: &str, args: &[&str]) -> (PathBuf, String, String) {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("SOLAR", &self.solar)
            .env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .env("CERTIFY_EXAMPLES", "Examples")
            .args(["run", &self.path(file), "--prepare-only"])
            .args(args);
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let name = solar_certify::run::default_name(&self.tmp.path().join(file)).unwrap();
        let dir = self.tmp.path().join("lean").join(solar_certify::run::run_dir(&name));
        (dir, stdout, stderr)
    }
}

/// Every word of 8 or more lowercase hex digits (a commit, a bytecode) as `[HEX]`.
fn redact_commits(s: &str) -> String {
    let mut out = String::new();
    for (i, word) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let hex = word.trim_end_matches(',');
        if hex.len() >= 8 && hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            out.push_str(&word.replace(hex, "[HEX]"));
        } else {
            out.push_str(word);
        }
    }
    out
}

#[test]
fn refusals_before_lean() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let lean = ("SOLIDITY_LEAN_DIR", s.path("lean"));
    let counter = s.path("counter.sol");
    let allow = [
        lean.clone(),
        ("CERTIFY_ALLOW_UNPINNED", "1".to_string()),
        ("CERTIFY_EXAMPLES", "Examples".to_string()),
    ];
    let mut lines = vec![
        s.expect("unpinned-checkout", std::slice::from_ref(&lean), &[&counter]),
        s.expect(
            "ci-unpinned",
            &[("CI", "true".into()), lean.clone(), ("CERTIFY_ALLOW_UNPINNED", "1".into())],
            &[&counter],
        ),
        s.expect(
            "ci-foreign-solar",
            &[("GITHUB_ACTIONS", "true".into()), ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into())],
            &[&counter],
        ),
        s.expect(
            "ci-unpinned-prepare-only",
            &[("CI", "true".into()), lean.clone(), ("CERTIFY_ALLOW_UNPINNED", "1".into())],
            &["--prepare-only", &counter],
        ),
        s.expect(
            "ci-foreign-solar-prepare-only",
            &[("GITHUB_ACTIONS", "true".into()), ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into())],
            &["--prepare-only", &counter],
        ),
        s.expect(
            "unpinned-records",
            &[lean.clone(), ("CERTIFY_ALLOW_UNPINNED", "1".into())],
            &[&counter],
        ),
        s.expect(
            "foreign-solar-records",
            &[lean.clone(), ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into())],
            &[&counter],
        ),
        s.expect("both-records", &s.allow(), &[&counter, "--tier", "compiled"]),
        s.expect(
            "pin-base-not-pin",
            &[lean.clone(), ("CERTIFY_PIN_BASE", "0".repeat(40))],
            &[&counter],
        ),
        s.expect("pin-base-without-dir", &[("CERTIFY_PIN_BASE", s.pin.clone())], &[&counter]),
        s.expect(
            "pin-base-unpinned",
            &[
                lean.clone(),
                ("CERTIFY_PIN_BASE", s.pin.clone()),
                ("CERTIFY_ALLOW_UNPINNED", "1".into()),
            ],
            &["--prepare-only", &counter],
        ),
        s.expect("bad-name", std::slice::from_ref(&lean), &[&counter, "--name", "Bad-Name"]),
        s.expect("no-source", &[], &[&s.path("missing.sol")]),
        s.expect("replay-memory", &[("CERTIFY_REPLAY_MEMORY", "6g".into())], &[&counter]),
        s.expect(
            "foreign-solar",
            &[allow.as_slice(), &[("SOLAR", s.foreign_solar())]].concat(),
            &["--prepare-only", &counter],
        ),
    ];
    let mut allow = allow.to_vec();
    allow.push(("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into()));
    lines.push(s.expect("two-contracts", &allow, &["--prepare-only", &s.path("two.sol")]));
    lines.push(s.expect(
        "no-such-contract",
        &allow,
        &["--prepare-only", &counter, "--contract", "Nope"],
    ));
    std::fs::create_dir_all(s.counter_dir()).unwrap();
    std::fs::write(s.counter_dir().join("bytecode.hex"), "6080\n").unwrap();
    lines.push(s.expect("bytecode-pin", &allow, &["--prepare-only", &counter]));
    std::fs::remove_file(s.counter_dir().join("bytecode.hex")).unwrap();
    lines.push(s.expect("not-compiling", &allow, &["--prepare-only", &s.path("broken.sol")]));

    let opts = s.counter_dir().join("options");
    let options_cases: [(&str, &str); 4] = [
        ("options-empty-line", "-Ogas\n\n--evm-version\nosaka\n"),
        ("options-trailing-space", "-Ogas\n--evm-version\nosaka \n"),
        ("options-crlf", "-Ogas\r\n--evm-version\r\nosaka\r\n"),
        ("options-empty-file", ""),
    ];
    for (case, text) in options_cases {
        std::fs::write(&opts, text).unwrap();
        lines.push(s.expect(case, &allow, &["--prepare-only", &counter]));
    }
    std::fs::remove_file(&opts).unwrap();
    lines.push(s.expect(
        "options-driver-flag",
        &allow,
        &["--prepare-only", &counter, "--", "--emit=asm"],
    ));
    lines.push(s.expect(
        "options-second-source",
        &allow,
        &["--prepare-only", &counter, "--", "-Ogas", "extra.sol"],
    ));
    lines.push(s.expect(
        "options-stray-value",
        &allow,
        &["--prepare-only", &counter, "--", "osaka"],
    ));
    lines.push(s.expect(
        "options-empty-word",
        &allow,
        &["--prepare-only", &counter, "--", "-Ogas", ""],
    ));
    std::fs::write(s.counter_dir().join("loops"), "many\n").unwrap();
    lines.push(s.expect("loops-malformed", &allow, &["--prepare-only", &counter]));
    std::fs::remove_file(s.counter_dir().join("loops")).unwrap();
    std::fs::write(s.counter_dir().join("bytecode.hex"), "").unwrap();
    lines.push(s.expect("bytecode-pin-empty", &allow, &["--prepare-only", &counter]));
    std::fs::remove_file(s.counter_dir().join("bytecode.hex")).unwrap();
    for var in solar_certify::cli::FIXTURE_ROOT_VARS {
        let mut fixture = allow.clone();
        fixture.push((var, "/nonexistent-fixture".into()));
        lines.push(s.expect(&var.to_lowercase(), &fixture, &[&counter]));
    }

    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
unpinned-checkout: certify: error: [TMP]/lean is at [HEX], not the pinned [PIN] (CERTIFY_ALLOW_UNPINNED=1 accepts it) (exit 1)
ci-unpinned: certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI (exit 1)
ci-foreign-solar: certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI (exit 1)
ci-unpinned-prepare-only: certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI (exit 1)
ci-foreign-solar-prepare-only: certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI (exit 1)
unpinned-records: certify: error: CERTIFY_ALLOW_UNPINNED is refused for a run that writes a record: only --prepare-only, which writes none, accepts it (exit 1)
foreign-solar-records: certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused for a run that writes a record: only --prepare-only, which writes none, accepts it (exit 1)
both-records: certify: error: CERTIFY_ALLOW_UNPINNED is refused for a run that writes a record: only --prepare-only, which writes none, accepts it (exit 1)
pin-base-not-pin: certify: error: CERTIFY_PIN_BASE [HEX] is not the pin [PIN] of tools/certify/solidity-lean.rev (exit 1)
pin-base-without-dir: certify: error: CERTIFY_PIN_BASE needs SOLIDITY_LEAN_DIR (exit 1)
pin-base-unpinned: certify: error: CERTIFY_ALLOW_UNPINNED is refused with CERTIFY_PIN_BASE (exit 1)
bad-name: certify: error: 'Bad-Name' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex) (exit 1)
no-source: certify: error: no such file [TMP]/missing.sol (exit 1)
replay-memory: certify: error: CERTIFY_REPLAY_MEMORY must be a positive integer (exit 1)
foreign-solar: certify: error: [TMP]/foreign-solar reports commit [HEX], whose compiler sources are not this checkout's committed ones (touch crates/config/build.rs and rebuild, or CERTIFY_ALLOW_FOREIGN_SOLAR=1) (exit 1)
two-contracts: certify: error: Examples/two_fbbb47ad/two_fbbb47ad.sol has no single contract with runtime code; name one with --contract (exit 1)
no-such-contract: certify: error: Examples/counter_1eb0f445/counter_1eb0f445.sol has no contract Nope with runtime bytecode (above) (exit 1)
bytecode-pin: certify: error: the bytecode is not the pinned Examples/counter_1eb0f445/bytecode.hex: [HEX] (exit 1)
not-compiling: certify: error: solar does not compile Examples/broken_9c05d8a0/broken_9c05d8a0.sol (exit 1) (exit 1)
options-empty-line: certify: error: Examples/counter_1eb0f445/options: '''' is not one word of visible characters (exit 1)
options-trailing-space: certify: error: Examples/counter_1eb0f445/options: 'osaka[BACKSLASH] ' is not one word of visible characters (exit 1)
options-crlf: certify: error: Examples/counter_1eb0f445/options: '$'-Ogas[BACKSLASH]r'' is not one word of visible characters (exit 1)
options-empty-file: certify: error: Examples/counter_1eb0f445/options: no solar options (the defaults are -Ogas --evm-version osaka) (exit 1)
options-driver-flag: certify: error: the solar options: --emit=asm is set by the driver, not an option of the run (exit 1)
options-second-source: certify: error: the solar options: extra.sol names a file, not an option value (exit 1)
options-stray-value: certify: error: the solar options: osaka is neither a flag nor the value of one (exit 1)
options-empty-word: certify: error: the solar options: '''' is not one word of visible characters (exit 1)
loops-malformed: certify: error: Examples/counter_1eb0f445/loops is not a number: 'many' (exit 1)
bytecode-pin-empty: certify: error: the pinned Examples/counter_1eb0f445/bytecode.hex is empty (exit 1)
certify_cgroup_root: certify: error: CERTIFY_CGROUP_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh (exit 1)
certify_proc_root: certify: error: CERTIFY_PROC_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh (exit 1)
certify_test_cgroup_root: certify: error: CERTIFY_TEST_CGROUP_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh (exit 1)
certify_test_proc_root: certify: error: CERTIFY_TEST_PROC_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh (exit 1)
"#]]
    );
}

#[test]
fn the_request_carries_the_pins() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let (dir, stdout, stderr) = s.prepare("counter.sol", &["--tier", "compiled"]);
    assert!(stdout.lines().any(|l| l.starts_with("request: ")), "{stdout}\n{stderr}");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pins = std::fs::read(root.join("tools/certify/pins.json")).unwrap();
    assert_eq!(std::fs::read(dir.join("pins.json")).unwrap(), pins);
    let request =
        CertifyRequest::read(&std::fs::read_to_string(dir.join("certify_request.json")).unwrap())
            .unwrap();
    let pinned: Vec<_> = request.documents.iter().filter(|d| d.kind == Kind::Pins).collect();
    assert_eq!(pinned.len(), 1);
    assert_eq!(
        (pinned[0].path.as_str(), pinned[0].sha256),
        ("pins.json", solar_certify::util::sha256(&pins))
    );
}

/// A run whose `shape.json` names its export's namespace is exported under it, and one whose
/// namespace is not its contract's is refused, as `scripts/certify`'s step 3 did.
#[test]
fn the_export_takes_the_shape_s_namespace() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    std::fs::create_dir_all(s.counter_dir()).unwrap();
    let shape = s.counter_dir().join("shape.json");
    let mut lines = Vec::new();
    for ns in ["SolarTV.Export.RunA.Counter", "SolarTV.Export.RunA.«Counter»", "Counter"] {
        std::fs::write(&shape, serde_json::json!({ "export_ns": ns }).to_string()).unwrap();
        let (dir, stdout, stderr) = s.prepare("counter.sol", &["--tier", "compiled"]);
        assert!(stdout.lines().any(|l| l.starts_with("request: ")), "{stdout}\n{stderr}");
        let manifest = StageManifest::read(
            &std::fs::read_to_string(dir.join("gen/Counter/stages.json")).unwrap(),
        )
        .unwrap();
        lines.push(format!("{ns}: {}", manifest.namespace));
    }
    for (case, text) in [
        ("export-ns-wrong", r#"{"export_ns": "SolarTV.Export.RunA.Wrong"}"#),
        ("export-ns-not-a-string", r#"{"export_ns": 5}"#),
        ("export-ns-malformed", "{"),
        ("export-ns-not-an-object", "[]"),
    ] {
        std::fs::write(&shape, text).unwrap();
        lines.push(s.expect(case, &s.allow(), &["--prepare-only", &s.path("counter.sol")]));
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
SolarTV.Export.RunA.Counter: SolarTV.Export.RunA.Counter
SolarTV.Export.RunA.«Counter»: SolarTV.Export.RunA.Counter
Counter: Counter.Counter
export-ns-wrong: certify: error: shape.json: export_ns SolarTV.Export.RunA.Wrong is not a namespace of Counter (exit 1)
export-ns-not-a-string: certify: error: shape.json: export_ns 5 is not a namespace of Counter (exit 1)
export-ns-malformed: certify: error: cannot read Examples/counter_1eb0f445/shape.json (exit 1)
export-ns-not-an-object: certify: error: cannot read Examples/counter_1eb0f445/shape.json (exit 1)
"#]]
    );
}

/// A variable whose value is not UTF-8 counts as set where the driver tests its presence, as the
/// shell's did, and is refused where the driver parses it.
#[test]
fn values_that_are_not_utf8() {
    use std::os::unix::ffi::OsStringExt;
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let ff = || std::ffi::OsString::from_vec(b"\xff".to_vec());
    let cases = [
        ("github-actions", vec![("GITHUB_ACTIONS", ff()), ("CERTIFY_ALLOW_UNPINNED", "1".into())]),
        ("ci-foreign", vec![("GITHUB_ACTIONS", ff()), ("CERTIFY_ALLOW_FOREIGN_SOLAR", ff())]),
        ("lean-dir", vec![("SOLIDITY_LEAN_DIR", ff())]),
        ("lake-jobs", vec![("CERTIFY_LAKE_JOBS", ff())]),
        ("examples", vec![("CERTIFY_EXAMPLES", ff())]),
    ];
    let mut lines = Vec::new();
    for (case, envs) in cases {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("SOLAR", &s.solar).envs(envs).args(["run", &s.path("counter.sol")]);
        let out = cmd.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{case} succeeded: {stderr}");
        let last = stderr.lines().rfind(|l| l.starts_with("certify: error: ")).unwrap_or("");
        lines.push(format!("{case}: {last} (exit {})", out.status.code().unwrap_or(-1)));
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
github-actions: certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI (exit 1)
ci-foreign: certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI (exit 1)
lean-dir: certify: error: SOLIDITY_LEAN_DIR is not UTF-8 (exit 1)
lake-jobs: certify: error: CERTIFY_LAKE_JOBS is not UTF-8 (exit 1)
examples: certify: error: CERTIFY_EXAMPLES is not UTF-8 (exit 1)
"#]]
    );
}

/// The run's `recdepth` and `heartbeats` files, as the shell driver read them: an empty or blank
/// `recdepth` raises nothing, an empty `heartbeats` is refused.
#[test]
fn recdepth_and_heartbeats() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    std::fs::create_dir_all(s.counter_dir()).unwrap();
    let mut lines = Vec::new();
    for (file, text) in [
        ("recdepth", ""),
        ("recdepth", "\n"),
        ("recdepth", "  \n"),
        ("recdepth", "4096\n"),
        ("heartbeats", "4000000\n"),
    ] {
        std::fs::write(s.counter_dir().join(file), text).unwrap();
        let (dir, stdout, stderr) = s.prepare("counter.sol", &["--tier", "compiled"]);
        assert!(stdout.lines().any(|l| l.starts_with("request: ")), "{stdout}\n{stderr}");
        let request = CertifyRequest::read(
            &std::fs::read_to_string(dir.join("certify_request.json")).unwrap(),
        )
        .unwrap();
        let lean = &request.lean;
        // NOTE: snapbox turns a backslash into a slash, so newlines are spelled out.
        let shown = text.replace('\n', "<LF>");
        lines.push(format!("{file} '{shown}': {} {:?}", lean.heartbeats, lean.max_rec_depth));
    }
    for (case, file, text) in [
        ("recdepth-malformed", "recdepth", "deep\n"),
        ("heartbeats-empty", "heartbeats", ""),
        ("heartbeats-blank", "heartbeats", " \n"),
    ] {
        std::fs::write(s.counter_dir().join(file), text).unwrap();
        lines.push(s.expect(case, &s.allow(), &["--prepare-only", &s.path("counter.sol")]));
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
recdepth '': 2000000 None
recdepth '<LF>': 2000000 None
recdepth '  <LF>': 2000000 None
recdepth '4096<LF>': 2000000 Some(4096)
heartbeats '4000000<LF>': 4000000 Some(4096)
recdepth-malformed: certify: error: Examples/counter_1eb0f445/recdepth is not a number: 'deep' (exit 1)
heartbeats-empty: certify: error: Examples/counter_1eb0f445/heartbeats is not a number: '''' (exit 1)
heartbeats-blank: certify: error: Examples/counter_1eb0f445/heartbeats is not a number: '''' (exit 1)
"#]]
    );
}

/// A prepared run exports into its own directory outside the checkout's source tree, under its
/// own namespace, and its request names every document there by its path and digest; the
/// checkout's `Examples/NAME` keeps only the run's inputs.
#[test]
fn prepares_outside_the_lean_tree() {
    use solar_certify_schema::{Body, manifest::StageManifest, request::CertifyRequest};
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let (dir, stdout, stderr) = s.prepare("counter.sol", &["--tier", "compiled"]);
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    // The escape hatches a scratch checkout needs make it a scratch run, which writes no
    // verdict, record or receipt manifest.
    assert!(stderr.lines().any(|l| l.starts_with("certify: a scratch run")), "{stderr}");
    for file in ["verdict.json", "record.json", "MANIFEST.json", "receipts.sha256"] {
        assert!(!dir.join(file).exists(), "{file}");
    }
    let name = s.counter_dir().file_name().unwrap().to_string_lossy().into_owned();
    let request =
        CertifyRequest::read(&std::fs::read_to_string(dir.join("certify_request.json")).unwrap())
            .unwrap();
    for doc in &request.documents {
        let bytes = std::fs::read(dir.join(&doc.path)).unwrap();
        assert_eq!(solar_certify::util::sha256(&bytes), doc.sha256, "{}", doc.path);
    }
    assert!(dir.join(&request.source.path).is_file());
    let manifest =
        StageManifest::read(&std::fs::read_to_string(dir.join("gen/Counter/stages.json")).unwrap())
            .unwrap();
    assert_eq!(manifest.namespace, format!("SolarTV.Export.{name}.Counter"));
    let mut inputs: Vec<String> = std::fs::read_dir(s.counter_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    inputs.sort();
    assert_eq!(inputs, ["bytecode.hex", format!("{name}.sol").as_str(), "options"]);
    let kinds: Vec<String> =
        request.documents.iter().map(|d| format!("{} {}", d.kind, d.path)).collect();
    assert_data_eq!(
        kinds.join("\n"),
        str![[r#"
stage_manifest gen/Counter/stages.json
interface facts/Counter/interface.json
source_facts facts/Counter/source_facts.json
pins pins.json
asm_cert asm_cert.json
asm_cert asm_cert_contexts.json
"#]]
    );
}

/// The request carries the certificate of the checker with contexts and gas with the bound the
/// Python driver's `ctx_route` takes for the statement about every caller: for SimpleStorage
/// (tools/certify/testdata/any_caller_emit, a run generic.py routed to every caller, whose final
/// EVM IR this source compiles to again), no block skipped and 2121603 gas at its fixed fuel of 4
/// blocks (`gen_ctxgas.gas_bound` on that export and its Stages.lean).
#[test]
fn asm_cert_contexts_takes_the_python_drivers_bound() {
    use solar_certify_schema::{Body, cert::AsmCert};
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    std::fs::write(
        s.tmp.path().join("simple_storage.sol"),
        "// SPDX-License-Identifier: MIT\npragma solidity ^0.8.0;\n\ncontract SimpleStorage {\n    uint256 public num;\n\n    function set(uint256 _num) public {\n        num = _num;\n    }\n\n    function get() public view returns (uint256) {\n        return num;\n    }\n}\n",
    )
    .unwrap();
    let (dir, stdout, stderr) = s.prepare("simple_storage.sol", &["--tier", "compiled"]);
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    let read = |p: &str| AsmCert::read(&std::fs::read_to_string(dir.join(p)).unwrap()).unwrap();
    let (cert, ctx) = (read("asm_cert.json"), read("asm_cert_contexts.json"));
    assert_data_eq!(
        format!(
            "{:?} {} {}\n{:?} {} {:?} {}",
            cert.route,
            cert.stage,
            cert.gas_bound.unwrap(),
            ctx.route,
            ctx.stage,
            ctx.skipped,
            ctx.gas_bound.unwrap()
        ),
        str![[r#"
Loop Evm6.json 1944803
Contexts Evm6.json [] 2121603
"#]]
    );
}

/// The request carries the loop checker's certificate with the gas bound the Python driver's
/// statement states: for `encode_library_push`, whose copy loop runs twice, `checkK` at the
/// cut-point route's fixed fuel of 12 blocks, 6099621 gas (not the loop-free 2033221).
#[test]
fn asm_cert_takes_the_python_drivers_bound() {
    use solar_certify_schema::{Body, cert::AsmCert};
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let case =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../verify/tests/cases/encode_library_push.sol");
    std::fs::copy(case, s.tmp.path().join("encode_library_push.sol")).unwrap();
    let (dir, stdout, stderr) = s.prepare(
        "encode_library_push.sol",
        &["--tier", "compiled", "--contract", "EncodeLibraryPush"],
    );
    assert!(stdout.lines().any(|l| l.starts_with("PREPARED: ")), "{stdout}\n{stderr}");
    let cert = AsmCert::read(&std::fs::read_to_string(dir.join("asm_cert.json")).unwrap()).unwrap();
    assert_data_eq!(format!("{:?} {}", cert.route, cert.gas_bound.unwrap()), str!["Known 6099621"]);
}
