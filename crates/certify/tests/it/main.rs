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

const DRIVER: &str = env!("CARGO_BIN_EXE_solar-certify");

mod prepared;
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
    /// The pinned solc ([`pinned_solc`]), when there is one.
    solc: Option<PathBuf>,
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
        Self { tmp, solar, pin, solc: pinned_solc() }
    }

    /// The driver, without any variable it reads but `SOLAR` (the workspace's solar) and `SOLC`:
    /// the pinned solc, or a path that does not exist, so that no run finds another solc where
    /// it looks without `SOLC` (a cache in the home).
    fn driver(&self) -> Command {
        let mut cmd = Command::new(DRIVER);
        for var in solar_certify::cli::ENV_VARS {
            cmd.env_remove(var);
        }
        let solc = self.solc.clone().unwrap_or_else(|| self.tmp.path().join("no-pinned-solc"));
        cmd.env("SOLAR", &self.solar).env("SOLC", solc);
        cmd
    }

    /// Whether the run can reach its request, which needs the pinned solc: without it a test that
    /// prepares a run is skipped, but fails in CI on Linux, where CI installs it (the pin is a
    /// Linux build).
    fn can_prepare(&self) -> bool {
        if self.solc.is_some() {
            return true;
        }
        assert!(
            !cfg!(target_os = "linux") || std::env::var_os("CI").is_none(),
            "no pinned solc: set SOLC (tools/certify/pins.json)"
        );
        eprintln!("skipped: no pinned solc (set SOLC to the solc tools/certify/pins.json pins)");
        false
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
        write_executable(&path, bytes);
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
        let mut cmd = self.driver();
        cmd.arg("run").args(args);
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
    /// Runs `run --prepare-only` on `counter.sol` with the escape hatches a scratch checkout needs
    /// and `args`; returns the run's directory, its standard output and its standard error.
    fn prepare(&self, args: &[&str]) -> (PathBuf, String, String) {
        let mut cmd = self.driver();
        cmd.env("SOLIDITY_LEAN_DIR", self.path("lean"))
            .env("CERTIFY_ALLOW_UNPINNED", "1")
            .env("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")
            .env("CERTIFY_EXAMPLES", "Examples")
            .args(["run", &self.path("counter.sol"), "--prepare-only"])
            .args(args);
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        (self.request_dir(&stdout), stdout, stderr)
    }

    /// The directory of the request a run's `request:` line names; the run's directory when it
    /// names none.
    fn request_dir(&self, stdout: &str) -> PathBuf {
        let Some(request) = stdout.lines().find_map(|l| l.strip_prefix("request: ")) else {
            return self.counter_dir();
        };
        Path::new(request).parent().unwrap().to_path_buf()
    }

    /// Whether a run named `name` has a request, in its private directory or the checkout's.
    fn any_request(&self, name: &str) -> bool {
        let runs = solar_certify::cli::workspace_root().join(solar_certify::run::RUNS_DIR);
        let staged = std::fs::read_dir(runs).into_iter().flatten().flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with(&format!("{name}."))
                && e.path().join("certify_request.json").exists()
        });
        let lean = self.tmp.path().join("lean");
        staged
            || ["Certified", "Examples"]
                .iter()
                .any(|d| lean.join(d).join(name).join("certify_request.json").exists())
    }
}

/// The pinned solc of `tools/certify/pins.json` a run needs before its request: `SOLC`, else
/// `~/solc-dl/solc-<version>`, when its SHA-256 is the pinned one. Never a solc a run would find
/// on its own (a cache in the checkout or the home).
fn pinned_solc() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pins = solar_certify::pins::read_pins(&root.join(solar_certify::pins::PINS_PATH)).unwrap();
    let solc = match std::env::var_os("SOLC") {
        Some(s) => PathBuf::from(s),
        None => PathBuf::from(std::env::var_os("HOME")?)
            .join("solc-dl")
            .join(format!("solc-{}", pins.solc.version)),
    };
    let sha256 = solar_certify::util::sha256_file(&solc).ok()?;
    (sha256 == pins.solc.sha256).then_some(solc)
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
            &[&counter],
        ),
        s.expect("bad-name", std::slice::from_ref(&lean), &[&counter, "--name", "Bad-Name"]),
        s.expect("no-source", &[], &[&s.path("missing.sol")]),
        s.expect("replay-memory", &[("CERTIFY_REPLAY_MEMORY", "6g".into())], &[&counter]),
        s.expect(
            "foreign-solar",
            &[allow.as_slice(), &[("SOLAR", s.foreign_solar())]].concat(),
            &[&counter],
        ),
    ];
    let mut allow = allow.to_vec();
    allow.push(("CERTIFY_ALLOW_FOREIGN_SOLAR", "1".into()));
    lines.push(s.expect("two-contracts", &allow, &[&s.path("two.sol")]));
    lines.push(s.expect("no-such-contract", &allow, &[&counter, "--contract", "Nope"]));
    std::fs::create_dir_all(s.counter_dir()).unwrap();
    std::fs::write(s.counter_dir().join("bytecode.hex"), "6080\n").unwrap();
    lines.push(s.expect("bytecode-pin", &allow, &[&counter]));
    std::fs::remove_file(s.counter_dir().join("bytecode.hex")).unwrap();
    lines.push(s.expect("not-compiling", &allow, &[&s.path("broken.sol")]));

    let opts = s.counter_dir().join("options");
    let options_cases: [(&str, &str); 4] = [
        ("options-empty-line", "-Ogas\n\n--evm-version\nosaka\n"),
        ("options-trailing-space", "-Ogas\n--evm-version\nosaka \n"),
        ("options-crlf", "-Ogas\r\n--evm-version\r\nosaka\r\n"),
        ("options-empty-file", ""),
    ];
    for (case, text) in options_cases {
        std::fs::write(&opts, text).unwrap();
        lines.push(s.expect(case, &allow, &[&counter]));
    }
    std::fs::remove_file(&opts).unwrap();
    lines.push(s.expect("options-driver-flag", &allow, &[&counter, "--", "--emit=asm"]));
    lines.push(s.expect("options-second-source", &allow, &[&counter, "--", "-Ogas", "extra.sol"]));
    lines.push(s.expect("options-stray-value", &allow, &[&counter, "--", "osaka"]));
    lines.push(s.expect("options-empty-word", &allow, &[&counter, "--", "-Ogas", ""]));
    std::fs::write(s.counter_dir().join("loops"), "many\n").unwrap();
    lines.push(s.expect("loops-malformed", &allow, &[&counter]));
    std::fs::remove_file(s.counter_dir().join("loops")).unwrap();
    std::fs::write(s.counter_dir().join("bytecode.hex"), "").unwrap();
    lines.push(s.expect("bytecode-pin-empty", &allow, &[&counter]));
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
    if !s.can_prepare() {
        return;
    }
    let (dir, stdout, stderr) = s.prepare(&[]);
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
    if !s.can_prepare() {
        return;
    }
    std::fs::create_dir_all(s.counter_dir()).unwrap();
    let shape = s.counter_dir().join("shape.json");
    let mut lines = Vec::new();
    for ns in ["SolarTV.Export.RunA.Counter", "SolarTV.Export.RunA.«Counter»", "Counter"] {
        std::fs::write(&shape, serde_json::json!({ "export_ns": ns }).to_string()).unwrap();
        let (dir, stdout, stderr) = s.prepare(&[]);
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
        lines.push(s.expect(case, &s.allow(), &[&s.path("counter.sol")]));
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
    if !s.can_prepare() {
        return;
    }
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
        let (dir, stdout, stderr) = s.prepare(&[]);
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
        lines.push(s.expect(case, &s.allow(), &[&s.path("counter.sol")]));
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

/// A Lean budget a part may not run with, zero (no limit, to Lean) or above its cap, is refused
/// before anything is compiled, as the request's reader refuses it, and writes no request.
#[test]
fn out_of_cap_budgets_are_refused_before_the_compiler() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let mut lines = Vec::new();
    for (case, file, text) in [
        ("heartbeats-zero", "heartbeats", "0\n"),
        ("heartbeats-over", "heartbeats", "50000001\n"),
        ("recdepth-zero", "recdepth", "0\n"),
        ("recdepth-over", "recdepth", "100001\n"),
    ] {
        std::fs::create_dir_all(s.counter_dir()).unwrap();
        for f in ["heartbeats", "recdepth"] {
            let _ = std::fs::remove_file(s.counter_dir().join(f));
        }
        std::fs::write(s.counter_dir().join(file), text).unwrap();
        let mut cmd = s.driver();
        cmd.arg("run").arg(s.path("counter.sol"));
        for (k, v) in s.allow() {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stdout.contains("== 2. solar"), "{case} reached the compiler:\n{stdout}");
        assert!(!stdout.lines().any(|l| l.starts_with("request: ")), "{case}: {stdout}");
        let last = stderr.lines().rfind(|l| l.starts_with("certify: error: ")).unwrap_or(&stderr);
        lines.push(format!("{case}: {last} (exit {})", out.status.code().unwrap_or(-1)));
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
heartbeats-zero: certify: error: Examples/counter_1eb0f445/heartbeats or recdepth: lean.heartbeats is 0, which Lean reads as no limit (exit 1)
heartbeats-over: certify: error: Examples/counter_1eb0f445/heartbeats or recdepth: lean.heartbeats 50000001 is above the cap 50000000 (exit 1)
recdepth-zero: certify: error: Examples/counter_1eb0f445/heartbeats or recdepth: lean.max_rec_depth is 0, which Lean reads as no limit (exit 1)
recdepth-over: certify: error: Examples/counter_1eb0f445/heartbeats or recdepth: lean.max_rec_depth 100001 is above the cap 100000 (exit 1)
"#]]
    );
}

/// The pinned solc is needed before the request: without it (SOLC unset and none in the caches, or
/// SOLC naming no file), or with another binary in its place, a run is refused, and writes no
/// request.
#[test]
fn no_run_reaches_the_request_without_the_pinned_solc() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    let other = s.tmp.path().join("other-solc");
    write_executable(&other, "#!/bin/sh\nexit 0\n");
    let mut lines = Vec::new();
    // With SOLC empty the driver looks in the checkout's and the home's caches, both empty here.
    std::fs::create_dir_all(s.tmp.path().join("home")).unwrap();
    let cases = [
        ("unset", String::new()),
        ("missing", s.path("no-solc")),
        ("bare", "sh".to_string()),
        ("another", other.display().to_string()),
    ];
    // A name of this test's own, whose runs no other test makes.
    let name = format!("no_solc_{:08x}", std::process::id());
    for (case, solc) in cases {
        let mut envs = s.allow();
        envs.extend([("SOLC", solc), ("HOME", s.path("home"))]);
        // The compiled tier, as `prepare` uses: counter.sol has no spec, which a spec tier
        // refuses before it looks for solc.
        let args = [
            s.path("counter.sol"),
            "--prepare-only".into(),
            "--tier".into(),
            "compiled".into(),
            "--name".into(),
            name.clone(),
        ];
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        lines.push(s.expect(case, &envs, &args));
        assert!(!s.any_request(&name), "{case}: a request");
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
unset: certify: error: no solc 0.8.35 (set SOLC) (exit 1)
missing: certify: error: no solc 0.8.35 at [TMP]/no-solc (set SOLC to an existing file) (exit 1)
bare: certify: error: no solc 0.8.35 at sh (set SOLC to an existing file) (exit 1)
another: certify: error: [TMP]/other-solc is not the pinned solc 0.8.35 (exit 1)
"#]]
    );
}

/// A run of a source closure (`run --closure DIR`) compiles the closure's entry with its imports
/// and stages the whole closure beside its request: the request names `closure/<entry>` as its
/// source and binds the closure's digest, and the solc AST names the closure's files.
#[test]
fn a_closure_run_stages_the_closure() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let input = s.tmp.path().join("frozen");
    let closure = write_closure(&input);
    let name = format!("closure_{:08x}", std::process::id());
    let mut cmd = s.driver();
    cmd.envs(s.allow()).args(["run", "--closure"]).arg(&input).args([
        "--contract",
        "E",
        "--tier",
        "compiled",
        "--prepare-only",
        "--name",
        &name,
    ]);
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    let dir = s.request_dir(&stdout);
    let request =
        CertifyRequest::read(&std::fs::read_to_string(dir.join("certify_request.json")).unwrap())
            .unwrap();
    assert_eq!(request.source_closure_sha256, Some(closure.source_closure_sha256));
    assert_eq!(
        (request.source.path.as_str(), request.source.sha256),
        ("closure/Entry.sol", closure.sources[0].sha256)
    );
    let (staged, _) = solar_certify::closure::check(&dir).unwrap();
    assert_eq!(staged, closure);
    let ast = request.documents.iter().find(|d| d.kind == Kind::SolcAst).expect("a solc_ast");
    let ast = solar_certify_schema::source::SolcAst::read(
        &std::fs::read_to_string(dir.join(&ast.path)).unwrap(),
    )
    .unwrap();
    let solc_closure = ast.closure.expect("the solc_ast's closure");
    assert_eq!((solc_closure.root.as_str(), &solc_closure.listing), ("closure", &closure));
    let manifest = request.documents.iter().find(|d| d.kind == Kind::StageManifest).unwrap();
    let manifest =
        StageManifest::read(&std::fs::read_to_string(dir.join(&manifest.path)).unwrap()).unwrap();
    assert_eq!(manifest.source_closure_sha256, Some(closure.source_closure_sha256));
    let mut read: Vec<_> = manifest.sources.iter().map(|s| s.path.as_str()).collect();
    read.sort();
    assert_eq!(read, ["Entry.sol", "lib/Lib.sol"]);
}

/// A rerun of a closure run whose `--closure` is that run's own directory, under the same
/// (default) name, compiles its copy in place and leaves the listing and the files as they were;
/// a closure inside the run's directory is refused without removing the run's copy.
#[test]
fn a_closure_rerun_in_place_keeps_the_closure() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let closure = write_closure(&s.tmp.path().join("frozen"));
    let name =
        solar_certify::run::default_closure_name(&closure.entry, &closure.source_closure_sha256);
    let run_dir = s.tmp.path().join("lean/Examples").join(&name);
    let snapshot = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        let mut files =
            vec![("closure.json".to_string(), std::fs::read(dir.join("closure.json")).unwrap())];
        for source in &closure.sources {
            let path = format!("closure/{}", source.path);
            files.push((path.clone(), std::fs::read(dir.join(&path)).unwrap()));
        }
        files
    };
    let prepare = |from: &Path| {
        let mut cmd = s.driver();
        cmd.envs(s.allow()).args(["run", "--closure"]).arg(from).args([
            "--contract",
            "E",
            "--tier",
            "compiled",
            "--prepare-only",
        ]);
        cmd.output().unwrap()
    };
    let out = prepare(&s.tmp.path().join("frozen"));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let before = snapshot(&run_dir);
    let out = prepare(&run_dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(solar_certify::closure::check(&run_dir).unwrap().0, closure);
    assert_eq!(snapshot(&run_dir), before);
    let (staged, _) = solar_certify::closure::check(&s.request_dir(&stdout)).unwrap();
    assert_eq!(staged, closure);

    let nested = run_dir.join("nested");
    write_closure(&nested);
    let line = s.expect(
        "a closure inside the run's directory",
        &s.allow(),
        &[
            "--closure",
            &nested.display().to_string(),
            "--contract",
            "E",
            "--tier",
            "compiled",
            "--prepare-only",
            "--name",
            &name,
        ],
    );
    assert!(line.contains("overlaps the run's directory"), "{line}");
    assert_eq!(snapshot(&run_dir), before);
}

/// A closure run certifies only a contract its entry declares, as the pinned checker does: one
/// only an imported file declares is refused before any request is staged.
#[test]
fn a_closure_run_refuses_a_contract_the_entry_imports() {
    let Some(solar) = solar() else {
        assert!(std::env::var_os("CI").is_none(), "no solar binary: cargo build --bin solar");
        eprintln!("skipped: no solar binary (cargo build --bin solar, or SOLAR=...)");
        return;
    };
    let s = Scratch::new(solar);
    if !s.can_prepare() {
        return;
    }
    let input = s.tmp.path().join("frozen");
    write_closure(&input);
    let name = format!("closure_lib_{:08x}", std::process::id());
    let line = s.expect(
        "an imported contract",
        &s.allow(),
        &[
            "--closure",
            &input.display().to_string(),
            "--contract",
            "L",
            "--tier",
            "compiled",
            "--prepare-only",
            "--name",
            &name,
        ],
    );
    assert_data_eq!(
        line,
        str![
            "an imported contract: certify: error: --closure: L is not a contract the entry Entry.sol declares (lib/Lib.sol declares it) (exit 1)"
        ]
    );
    assert!(!s.any_request(&name));
}

/// Writes a frozen closure into `dir` (`closure.json` and `closure/`): `Entry.sol`, whose
/// contract `E` inherits the contract `L` of the `lib/Lib.sol` it imports.
fn write_closure(dir: &Path) -> solar_certify::closure::Closure {
    let files = [
        (
            "Entry.sol",
            "import \"./lib/Lib.sol\";\ncontract E is L {\n    function f() external pure returns (uint256) { return 1; }\n}\n",
        ),
        (
            "lib/Lib.sol",
            "contract L {\n    function g() external pure returns (uint256) { return 2; }\n}\n",
        ),
    ];
    let sources: Vec<_> = files
        .iter()
        .map(|(p, t)| solar_certify_schema::manifest::SourceFile {
            path: (*p).into(),
            sha256: solar_certify::util::sha256(t.as_bytes()),
        })
        .collect();
    let closure = solar_certify::closure::Closure {
        entry: "Entry.sol".into(),
        source_closure_sha256: solar_certify_schema::manifest::closure_sha256(&sources, &[])
            .unwrap(),
        sources,
        remappings: vec![],
    };
    for (p, t) in files {
        let path = dir.join("closure").join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, t).unwrap();
    }
    std::fs::write(dir.join("closure.json"), closure.write()).unwrap();
    closure
}

/// Writes the executable `path` through another process (`install`), so that no
/// descriptor of this one, which a test forking at the same time would inherit, ever holds it open
/// for writing; one that did would fail its exec with ETXTBSY.
fn write_executable(path: &Path, text: impl AsRef<[u8]>) {
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), text).unwrap();
    let installed =
        Command::new("install").args(["-m", "755"]).arg(source.path()).arg(path).status().unwrap();
    assert!(installed.success(), "install {}", path.display());
}
