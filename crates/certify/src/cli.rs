//! The command line of `solar-certify`.
//!
//! `solar-certify run FILE.sol [--contract C] [--name NAME] [--loops N] [--tier T] [-- OPTIONS]`
//! runs the steps of `scripts/certify` that come before Lean, in its order and with its messages:
//! the environment and argument checks, the pinned solidity-lean checkout, the solar binary and its
//! provenance, the compile and the export, and the `certify_request` Lean reads. Every refusal
//! prints `certify: error: MESSAGE` and exits with the refusal's status.

use crate::{
    Error, Result, pins,
    run::{self, Layout, Solar},
    util,
};
use clap::{Parser, Subcommand, ValueEnum};
use solar_certify_schema::request::Tier;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

/// The environment variables that change what the driver does; a run records them as set.
pub const ENV_VARS: &[&str] = &[
    "CI",
    "GITHUB_ACTIONS",
    "SOLIDITY_LEAN_DIR",
    "SOLAR",
    "CERTIFY_SKIP_BUILD",
    "CERTIFY_EXAMPLES",
    "CERTIFY_ALLOW_UNPINNED",
    "CERTIFY_ALLOW_FOREIGN_SOLAR",
    "CERTIFY_PIN_BASE",
    "CERTIFY_SOLAR_SHA256",
    "CERTIFY_CLEAN_BUILD",
    "CERTIFY_WRAP",
    "CERTIFY_LAKE_JOBS",
    "CERTIFY_REPLAY_SHARDS",
    "CERTIFY_REPLAY_MEMORY",
    "CERTIFY_RECEIPTS_DIR",
    "LEAN_MEMORY",
    "LEAN_NUM_THREADS",
    "CARGO_BUILD_JOBS",
    "CARGO_TARGET_DIR",
    "CERTIFY_CGROUP_ROOT",
    "CERTIFY_PROC_ROOT",
    "CERTIFY_TEST_CGROUP_ROOT",
    "CERTIFY_TEST_PROC_ROOT",
];

/// The fixture cgroup and /proc roots of the admission's tests (`tools/certify/admit_test.sh`): the
/// driver reads only the system's cgroups, and refuses a run with any of them set before anything
/// else, as `scripts/certify` and `admit.sh` did.
pub const FIXTURE_ROOT_VARS: &[&str] = &[
    "CERTIFY_CGROUP_ROOT",
    "CERTIFY_PROC_ROOT",
    "CERTIFY_TEST_CGROUP_ROOT",
    "CERTIFY_TEST_PROC_ROOT",
];

/// The variables of [`ENV_VARS`] whose value the driver only tests for presence or compares with a
/// word (`CI=true`, `GITHUB_ACTIONS` set, `CERTIFY_ALLOW_UNPINNED=1`...): one that is not UTF-8
/// counts as set and equals no word, as the shell reads it. The driver parses the value of every
/// other one, which must be UTF-8 ([`check_encoding`]).
pub const PRESENCE_VARS: &[&str] = &[
    "CI",
    "GITHUB_ACTIONS",
    "CERTIFY_ALLOW_UNPINNED",
    "CERTIFY_ALLOW_FOREIGN_SOLAR",
    "CERTIFY_SKIP_BUILD",
    "CERTIFY_CLEAN_BUILD",
    "CERTIFY_CGROUP_ROOT",
    "CERTIFY_PROC_ROOT",
    "CERTIFY_TEST_CGROUP_ROOT",
    "CERTIFY_TEST_PROC_ROOT",
];

/// Refuses a variable of [`ENV_VARS`] that `get` finds set to a value that is not UTF-8, unless it
/// is one of [`PRESENCE_VARS`].
pub fn check_encoding(get: impl Fn(&str) -> Option<OsString>) -> Result<()> {
    for var in ENV_VARS.iter().filter(|v| !PRESENCE_VARS.contains(v)) {
        if get(var).is_some_and(|v| v.to_str().is_none()) {
            return Err(Error::refused(format!("{var} is not UTF-8")));
        }
    }
    Ok(())
}

/// The environment a run sees: the variables of [`ENV_VARS`] that are set. Taken once, so that
/// every check reads the same values and tests pass their own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env(pub BTreeMap<String, String>);

impl Env {
    /// The process's environment, restricted to [`ENV_VARS`]. A value that is not UTF-8 is kept,
    /// lossily, so that it counts as set ([`check_encoding`] refuses one the driver parses).
    pub fn from_process() -> Self {
        Self(
            ENV_VARS
                .iter()
                .filter_map(|k| {
                    std::env::var_os(k).map(|v| (k.to_string(), v.to_string_lossy().into_owned()))
                })
                .collect(),
        )
    }

    /// A variable's value, when set; an empty value counts as unset, as the shell driver's
    /// default expansions read it.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    /// Whether the run is in CI (`CI=true` or `GITHUB_ACTIONS` set).
    pub fn in_ci(&self) -> bool {
        self.get("CI") == Some("true") || self.get("GITHUB_ACTIONS").is_some()
    }
}

/// The tier a run asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum TierArg {
    /// Equivalence with a gas bound, termination and resources, without a specification.
    Compiled,
    /// Equivalence, termination and the specification.
    Functional,
    /// Equivalence and termination of a contract that calls out.
    OpenFunctional,
    /// The strongest tier.
    Certified,
    /// The creation and the runtime.
    Lifecycle,
}

impl From<TierArg> for Tier {
    fn from(t: TierArg) -> Self {
        match t {
            TierArg::Compiled => Self::Compiled,
            TierArg::Functional => Self::Functional,
            TierArg::OpenFunctional => Self::OpenFunctional,
            TierArg::Certified => Self::Certified,
            TierArg::Lifecycle => Self::Lifecycle,
        }
    }
}

/// solar's certification driver.
#[derive(Debug, Parser)]
#[command(name = "solar-certify", version, about)]
pub struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub command: Cmd,
}

/// The driver's commands.
#[derive(Debug, Subcommand)]
pub enum Cmd {
    /// Prepares a run: checks, checkout, compile, export and the request Lean reads.
    Run(RunArgs),
}

/// The arguments of `run`.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// The source file.
    pub file: PathBuf,
    /// The contract; default: the one contract of FILE with runtime code.
    #[arg(long)]
    pub contract: Option<String>,
    /// The run's name; default: FILE's base name in lowercase letters, digits and _.
    #[arg(long)]
    pub name: Option<String>,
    /// Claims that the run's loops make at most N iterations in all (0 removes the claim).
    #[arg(long, value_name = "N")]
    pub loops: Option<String>,
    /// The tier to ask for.
    #[arg(long, value_enum, default_value = "certified")]
    pub tier: TierArg,
    /// solar's options; default: the run's options file, else -Ogas --evm-version osaka.
    #[arg(last = true, allow_hyphen_values = true)]
    pub options: Vec<String>,
}

/// Runs the binary with the process's arguments and environment.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    let env = Env::from_process();
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    if let Err(e) = check_encoding(|k| std::env::var_os(k)) {
        let _ = writeln!(stderr, "certify: error: {e}");
        return ExitCode::from(u8::try_from(e.exit()).unwrap_or(1));
    }
    let root = workspace_root();
    let result = match cli.command {
        Cmd::Run(args) => run_prepare(&root, &env, &args, &mut stdout, &mut stderr),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The checkout's refusals are the driver's error lines already, as checkout.sh's were.
            let msg = e.to_string();
            if msg.starts_with("certify: error: ") {
                let _ = writeln!(stderr, "{msg}");
            } else {
                let _ = writeln!(stderr, "certify: error: {msg}");
            }
            ExitCode::from(u8::try_from(e.exit()).unwrap_or(1))
        }
    }
}

/// The solar checkout the driver belongs to: two directories above this crate's manifest when
/// it is there, else the current directory.
pub fn workspace_root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if here.join("tools/certify").is_dir() {
        here.canonicalize().unwrap_or(here)
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
}

/// A positive integer from the environment, or its default.
fn positive(env: &Env, key: &str, default: u64) -> Result<u64> {
    let refused = || Error::refused(format!("{key} must be a positive integer"));
    match env.get(key) {
        None => Ok(default),
        Some(v) if !v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()) => {
            v.parse().map_err(|_| refused())
        }
        Some(_) => Err(refused()),
    }
}

/// The checks of the environment that come before anything else (`scripts/certify`'s prologue);
/// returns the caveats they add.
pub fn check_env(env: &Env) -> Result<Vec<String>> {
    if let Some(var) = FIXTURE_ROOT_VARS.iter().find(|v| env.get(v).is_some()) {
        return Err(Error::refused(format!(
            "{var} is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh"
        )));
    }
    positive(env, "CERTIFY_LAKE_JOBS", 1)?;
    let memory = positive(env, "LEAN_MEMORY", 3000)?;
    positive(env, "CERTIFY_REPLAY_MEMORY", memory)?;
    if env.in_ci() {
        for var in ["CERTIFY_ALLOW_UNPINNED", "CERTIFY_ALLOW_FOREIGN_SOLAR"] {
            if env.get(var).is_some() {
                return Err(Error::refused(format!("{var} is refused in CI")));
            }
        }
    }
    let mut caveats = Vec::new();
    if let Some(wrap) = env.get("CERTIFY_WRAP") {
        caveats.push(format!("provenance: the builds ran through CERTIFY_WRAP={wrap}"));
    }
    Ok(caveats)
}

fn git(dir: &Path, args: &[&str]) -> Result<(bool, String)> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| Error::io("running git", e))?;
    Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

/// Step 2: the solar binary (`SOLAR`, else this checkout's `target/debug/solar`, built unless
/// `CERTIFY_SKIP_BUILD`), an ELF executable whose commit's compiler sources are this checkout's
/// committed ones unless `CERTIFY_ALLOW_FOREIGN_SOLAR=1`. Returns the binary, its commit and the
/// caveats.
pub fn solar_binary(root: &Path, env: &Env) -> Result<(PathBuf, String, Vec<String>)> {
    let path = match env.get("SOLAR") {
        Some(s) => PathBuf::from(s),
        None => {
            if env.get("CERTIFY_SKIP_BUILD").is_none() {
                let jobs = env.get("CARGO_BUILD_JOBS").unwrap_or("2");
                let status = Command::new("cargo")
                    .current_dir(root)
                    .args(["build", "--locked", "-j", jobs, "--bin", "solar"])
                    .status()
                    .map_err(|e| Error::io("running cargo", e))?;
                if !status.success() {
                    return Err(Error::refused("cargo cannot build solar"));
                }
            }
            env.get("CARGO_TARGET_DIR")
                .map_or_else(|| root.join("target"), PathBuf::from)
                .join("debug/solar")
        }
    };
    let path = path.canonicalize().unwrap_or(path);
    if !path.is_file() {
        return Err(Error::refused(format!("no solar binary at {}", path.display())));
    }
    let head = std::fs::File::open(&path).and_then(|mut f| {
        let mut b = [0u8; 4];
        std::io::Read::read_exact(&mut f, &mut b).map(|()| b)
    });
    if head.ok() != Some(*b"\x7fELF") {
        return Err(Error::refused(format!("{} is not an ELF executable", path.display())));
    }
    let out = Command::new(&path)
        .arg("--version")
        .output()
        .map_err(|e| Error::io(format!("running {} --version", path.display()), e))?;
    if !out.status.success() {
        return Err(Error::refused(format!("{} --version fails", path.display())));
    }
    let version_out = String::from_utf8_lossy(&out.stdout);
    let commit = solar_commit(&version_out).ok_or_else(|| {
        Error::refused(format!("cannot read the compiler commit from {} --version", path.display()))
    })?;
    let mut caveats = Vec::new();
    let sources = ["crates", "Cargo.toml", "Cargo.lock"];
    let quiet = |args: &[&str]| -> Result<bool> { Ok(git(root, args)?.0) };
    let ours = quiet(&[&["diff", "--quiet", "HEAD", "--"][..], &sources].concat())?
        && quiet(&["cat-file", "-e", &format!("{commit}^{{commit}}")])?
        && quiet(&[&["diff", "--quiet", &commit, "HEAD", "--"][..], &sources].concat())?;
    if !ours {
        if env.get("CERTIFY_ALLOW_FOREIGN_SOLAR") != Some("1") {
            return Err(Error::refused(format!(
                "{} reports commit {commit}, whose compiler sources are not this checkout's committed ones (touch crates/config/build.rs and rebuild, or CERTIFY_ALLOW_FOREIGN_SOLAR=1)",
                path.display()
            )));
        }
        caveats.push(format!("solar {commit}, not built from this checkout's compiler sources"));
    }
    Ok((path, commit, caveats))
}

/// The commit `solar --version` names: its `Commit SHA: `line, else the first `+commit.XXXXXXXX`.
pub fn solar_commit(version_out: &str) -> Option<String> {
    let is_hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if let Some(sha) = version_out.lines().find_map(|l| l.strip_prefix("Commit SHA: "))
        && sha.len() == 40
        && is_hex(sha)
    {
        return Some(sha.to_string());
    }
    version_out.lines().find_map(|l| {
        let rest = &l[l.find("+commit.")? + "+commit.".len()..];
        let short = rest.get(..8)?;
        is_hex(short).then(|| short.to_string())
    })
}

/// `run` up to the request: every step before Lean. Prints the steps' lines to `out` and the
/// request's path last.
pub fn run_prepare(
    root: &Path,
    env: &Env,
    args: &RunArgs,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<()> {
    let mut caveats = check_env(env)?;
    if !args.file.is_file() {
        return Err(Error::refused(format!("no such file {}", args.file.display())));
    }
    let file = args.file.canonicalize().map_err(|e| Error::io("reading the source", e))?;
    let name = args.name.clone().unwrap_or_else(|| run::default_name(&file));
    run::check_name(&name)?;
    if let Some(c) = &args.contract {
        run::check_contract(c)?;
    }
    if let Some(l) = &args.loops
        && run::check_number("--loops", l).is_err()
    {
        return Err(Error::refused(format!("--loops {l} is not a number")));
    }
    let examples = env.get("CERTIFY_EXAMPLES").unwrap_or("Certified");

    let _ = writeln!(out, "== 1. the pinned solidity-lean checkout");
    let run_rel = format!("{examples}/{name}");
    let co = pins::checkout(root, Some(&run_rel), &pins::Env::new(env.0.clone()))?;
    for note in &co.notes {
        let _ = writeln!(err, "{note}");
    }
    if let Some(line) = co.provenance_line(&run_rel) {
        let _ = writeln!(out, "{line}");
    }
    caveats.extend(co.caveat());
    let lean_dir = co.dir.clone();
    let _ = writeln!(out, "solidity-lean {} at {}", co.head, lean_dir.display());
    let dir = lean_dir.join(&run_rel);
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(format!("creating {run_rel}"), e))?;
    let source_rel = format!("{run_rel}/{name}.sol");
    let source = lean_dir.join(&source_rel);
    if source.canonicalize().ok().as_deref() != Some(file.as_path()) {
        std::fs::copy(&file, &source).map_err(|e| Error::io(format!("copying {source_rel}"), e))?;
    }
    let options_file = dir.join("options");
    let mut options = args.options.clone();
    if options.is_empty() {
        if options_file.is_file() {
            let text = util::read_to_string(&options_file)?;
            options = text.split('\n').map(str::to_string).collect();
            // The file's last newline ends its last line, as the shell driver's mapfile reads it.
            if text.ends_with('\n') || text.is_empty() {
                options.pop();
            }
            run::check_options(&format!("{run_rel}/options"), &options)?;
        } else {
            options = run::DEFAULT_OPTIONS.iter().map(|s| s.to_string()).collect();
        }
    }
    run::check_options("the solar options", &options)?;
    util::write(&options_file, options.iter().map(|o| format!("{o}\n")).collect::<String>())?;
    let loops_file = dir.join("loops");
    match args.loops.as_deref() {
        Some("0") => {
            let _ = std::fs::remove_file(&loops_file);
        }
        Some(l) => util::write(&loops_file, format!("{l}\n"))?,
        None => {}
    }
    if loops_file.exists() {
        let l = util::read_to_string(&loops_file)?;
        run::check_number(&format!("{run_rel}/loops"), l.strip_suffix('\n').unwrap_or(&l))?;
    }
    let heartbeats = match std::fs::read_to_string(dir.join("heartbeats")) {
        Ok(h) => run::check_number(&format!("{run_rel}/heartbeats"), h.trim_end())?,
        Err(_) => run::DEFAULT_HEARTBEATS,
    };
    // An empty recdepth raises nothing, as the shell driver's `[[ -z $recdepth ]]` read it; an
    // empty heartbeats is refused, as it was there.
    let max_rec_depth = match std::fs::read_to_string(dir.join("recdepth")) {
        Ok(d) if d.trim().is_empty() => None,
        Ok(d) => Some(run::check_number(&format!("{run_rel}/recdepth"), d.trim_end())?),
        Err(_) => None,
    };

    let _ = writeln!(out, "== 2. solar");
    let (solar, commit, solar_caveats) = solar_binary(root, env)?;
    caveats.extend(solar_caveats);
    let _ = writeln!(out, "solar {commit}");

    let _ =
        writeln!(out, "== 3. compile {source_rel} and export its stages ({})", options.join(" "));
    let layout = Layout::default();
    let export = run::compile_and_export(
        &Solar { path: solar },
        &lean_dir,
        &run_rel,
        &source_rel,
        args.contract.as_deref(),
        &options,
        &layout,
        err,
    )?;
    let _ = write!(out, "{}", run::export_summary(&export.manifest));
    let source_bytes = util::read(&source)?;
    let source_in_run = format!("{name}.sol");
    // The pins travel with the request, so Lean checks the same inputs the driver did.
    let pins_path = root.join(pins::PINS_PATH);
    let pins_text = util::read_to_string(&pins_path)?;
    pins::check_agrees(&pins::read_pins(&pins_path)?, root)?;
    util::write(&dir.join("pins.json"), &pins_text)?;
    let pins_sha = util::sha256(pins_text.as_bytes());
    let request = run::request(
        &export,
        &run::RequestInputs {
            name: &name,
            module: format!("{examples}.{name}"),
            tier: args.tier.into(),
            source: &source_in_run,
            pins: Some(("pins.json", pins_sha)),
            heartbeats,
            max_rec_depth,
        },
        &source_bytes,
        &layout,
    );
    let (path, _) = run::write_request(&dir, &layout, &request)?;
    for c in &caveats {
        let _ = writeln!(out, "caveat: {c}");
    }
    let _ = writeln!(out, "request: {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn environment() {
        assert!(check_env(&env(&[])).unwrap().is_empty());
        let refusals: Vec<String> = [
            env(&[("CERTIFY_LAKE_JOBS", "0")]),
            env(&[("CERTIFY_REPLAY_MEMORY", "6g")]),
            env(&[("CI", "true"), ("CERTIFY_ALLOW_UNPINNED", "1")]),
            env(&[("GITHUB_ACTIONS", "true"), ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")]),
            env(&[("CERTIFY_CGROUP_ROOT", "/nonexistent-fixture")]),
            env(&[("CERTIFY_PROC_ROOT", "/nonexistent-fixture")]),
            env(&[("CERTIFY_TEST_CGROUP_ROOT", "/nonexistent-fixture")]),
            env(&[("CERTIFY_TEST_PROC_ROOT", "/nonexistent-fixture")]),
            env(&[("CERTIFY_LAKE_JOBS", "0"), ("CERTIFY_PROC_ROOT", "x")]),
        ]
        .iter()
        .map(|e| check_env(e).unwrap_err().to_string())
        .collect();
        snapbox::assert_data_eq!(
            refusals.join("\n"),
            snapbox::str![[r#"
CERTIFY_LAKE_JOBS must be a positive integer
CERTIFY_REPLAY_MEMORY must be a positive integer
CERTIFY_ALLOW_UNPINNED is refused in CI
CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI
CERTIFY_CGROUP_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh
CERTIFY_PROC_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh
CERTIFY_TEST_CGROUP_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh
CERTIFY_TEST_PROC_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh
CERTIFY_PROC_ROOT is set: the driver reads only the system's cgroups, and fixture roots are for tools/certify/admit_test.sh
"#]]
        );
        // An empty root counts as unset, as the shell's `${VAR:-}` reads it.
        assert!(check_env(&env(&[("CERTIFY_CGROUP_ROOT", "")])).unwrap().is_empty());
        assert_eq!(
            check_env(&env(&[("CERTIFY_WRAP", "slot 4")])).unwrap(),
            ["provenance: the builds ran through CERTIFY_WRAP=slot 4"]
        );
    }

    fn g(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=certify", "-c", "user.email=certify@localhost"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Step 1 of a run of `file` in the solar checkout `root` with `env`: what it printed before
    /// step 2 refused the missing solar binary, or the refusal before that.
    fn step_one(
        root: &Path,
        file: &Path,
        env: &[(&str, &str)],
    ) -> std::result::Result<String, String> {
        let mut vars = vec![("SOLAR", "/nonexistent-solar")];
        vars.extend_from_slice(env);
        let cli =
            Cli::parse_from(["solar-certify", "run", file.to_str().unwrap(), "--name", "foo"]);
        let Cmd::Run(args) = cli.command;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let e = run_prepare(root, &self::env(&vars), &args, &mut out, &mut err).unwrap_err();
        let printed = format!("{}{}", String::from_utf8_lossy(&err), String::from_utf8_lossy(&out));
        match e.to_string().as_str() {
            "no solar binary at /nonexistent-solar" => Ok(printed),
            e => Err(e.to_string()),
        }
    }

    #[test]
    fn the_checkout_comes_from_pins() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_path = tmp.path().canonicalize().unwrap();
        let (root, upstream) = (tmp_path.join("root"), tmp_path.join("upstream"));
        std::fs::create_dir_all(&upstream).unwrap();
        g(&upstream, &["init", "-q"]);
        std::fs::write(upstream.join("lakefile.lean"), "base\n").unwrap();
        g(&upstream, &["add", "-A"]);
        g(&upstream, &["commit", "-q", "-m", "base"]);
        let pin = g(&upstream, &["rev-parse", "HEAD"]);
        std::fs::create_dir_all(root.join("tools/certify")).unwrap();
        std::fs::write(root.join(pins::REV_PATH), format!("{pin}\n")).unwrap();
        let file = tmp_path.join("foo.sol");
        std::fs::write(&file, "contract Foo {}\n").unwrap();
        let redact =
            |s: String| s.replace(&pin, "<pin>").replace(tmp_path.to_str().unwrap(), "<tmp>");

        // Without SOLIDITY_LEAN_DIR, the driver's own checkout of the pin (here already holding
        // it, so nothing is fetched).
        let owned = root.join(pins::OWNED_CHECKOUT);
        std::fs::create_dir_all(owned.parent().unwrap()).unwrap();
        g(&tmp_path, &["clone", "-q", upstream.to_str().unwrap(), owned.to_str().unwrap()]);
        let mut lines = vec![redact(step_one(&root, &file, &[]).unwrap())];

        // CERTIFY_PIN_BASE: one clean inputs commit on the pin, under Certified/foo only.
        std::fs::create_dir_all(upstream.join("Certified/foo")).unwrap();
        std::fs::write(upstream.join("Certified/foo/foo.sol"), "contract Foo {}\n").unwrap();
        g(&upstream, &["add", "-A"]);
        g(&upstream, &["commit", "-q", "-m", "inputs"]);
        let head = g(&upstream, &["rev-parse", "HEAD"]);
        let tree = g(&upstream, &["rev-parse", "HEAD^{tree}"]);
        let dir = upstream.to_str().unwrap();
        let printed =
            step_one(&root, &file, &[("SOLIDITY_LEAN_DIR", dir), ("CERTIFY_PIN_BASE", &pin)]);
        lines.push(redact(printed.unwrap()).replace(&head, "<head>").replace(&tree, "<tree>"));
        for env in [
            &[("SOLIDITY_LEAN_DIR", dir), ("CERTIFY_PIN_BASE", "1")][..],
            &[("CERTIFY_PIN_BASE", &pin)],
            &[("SOLIDITY_LEAN_DIR", dir)],
        ] {
            lines.push(redact(step_one(&root, &file, env).unwrap_err()).replace(&head, "<head>"));
        }
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
== 1. the pinned solidity-lean checkout
solidity-lean <pin> at <tmp>/root/target/certify/solidity-lean
== 2. solar

certify: solidity-lean <pin> + inputs <head> (tree <tree>, Certified/foo only)
== 1. the pinned solidity-lean checkout
provenance: solidity-lean <pin> + inputs <head> (tree <tree>, Certified/foo only)
solidity-lean <head> at <tmp>/upstream
== 2. solar

certify: error: CERTIFY_PIN_BASE 1 is not the pin <pin> of tools/certify/solidity-lean.rev
certify: error: CERTIFY_PIN_BASE needs SOLIDITY_LEAN_DIR
certify: error: <tmp>/upstream is at <head>, not the pinned <pin> (CERTIFY_ALLOW_UNPINNED=1 accepts it)
"#]]
        );
    }

    #[test]
    fn encoding() {
        use std::os::unix::ffi::OsStringExt;
        let bad = || Some(OsString::from_vec(b"\xff".to_vec()));
        for var in PRESENCE_VARS {
            check_encoding(|k| if k == *var { bad() } else { None }).unwrap();
        }
        let refused: Vec<String> = ["SOLIDITY_LEAN_DIR", "LEAN_MEMORY", "CERTIFY_EXAMPLES"]
            .map(|var| {
                check_encoding(|k| if k == var { bad() } else { None }).unwrap_err().to_string()
            })
            .into();
        snapbox::assert_data_eq!(
            refused.join("\n"),
            snapbox::str![[r#"
SOLIDITY_LEAN_DIR is not UTF-8
LEAN_MEMORY is not UTF-8
CERTIFY_EXAMPLES is not UTF-8
"#]]
        );
    }

    #[test]
    fn commit() {
        let full = "solar 0.3.1\nCommit SHA: 43f3cbb9da114a05fba1ce93bf913514a50d644a\n";
        assert_eq!(solar_commit(full).unwrap(), "43f3cbb9da114a05fba1ce93bf913514a50d644a");
        assert_eq!(solar_commit("0.8.39+commit.43f3cbb9.solar\n").unwrap(), "43f3cbb9");
        assert_eq!(solar_commit("solar 0.3.1\n"), None);
    }
}
