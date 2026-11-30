//! The command line of `solar-certify`.
//!
//! `solar-certify run FILE.sol [--contract C] [--name NAME] [--loops N] [--tier T] [-- OPTIONS]`
//! runs the steps of `scripts/certify` that come before Lean, in its order and with its messages:
//! the environment and argument checks, the pinned solidity-lean checkout, the solar binary and its
//! provenance, the compile and the export, and the `certify_request` Lean reads. Every refusal
//! prints `certify: error: MESSAGE` and exits with the refusal's status.

use crate::{
    Error, Result, bind, generic, guard, inputs,
    lake::{LakeLean, LakeSettings},
    pins, provenance,
    run::{self, Layout, Solar},
    solc,
    step::{self, Step},
    util,
    verdict::{self, Outcome},
};
use clap::{Parser, Subcommand, ValueEnum};
use solar_certify_schema::{
    Body,
    interface::Interface,
    lean::{LeanReport, TheoremStatus},
    request::Tier,
    run::{Code, Status},
    source::SourceFacts,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

/// Where a run keeps the `admission` object of the kernel replay's result (each shard's cgroup,
/// memory peak and OOM kills, and the shard cgroups it left), relative to its directory.
pub const REPLAY_ADMISSION: &str = "replay_admission.json";

/// The environment variables that change what the driver does; a run records them as set.
pub const ENV_VARS: &[&str] = &[
    "CI",
    "GITHUB_ACTIONS",
    "SOLIDITY_LEAN_DIR",
    "SOLAR",
    "SOLAR_VERIFY",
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
    "CERTIFY_CGROUP_PARENT",
    "SOLC",
    "CERTIFY_SPEC_VERIFY_BINARY",
    "CERTIFY_SPEC_VERIFY_TREE",
    "ELAN_HOME",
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
        Self::from_vars(ENV_VARS.iter().filter_map(|k| {
            std::env::var_os(k).map(|v| (k.to_string(), v.to_string_lossy().into_owned()))
        }))
    }

    /// The variables of `vars` that [`ENV_VARS`] names.
    pub fn from_vars(vars: impl IntoIterator<Item = (String, String)>) -> Self {
        Self(vars.into_iter().filter(|(k, _)| ENV_VARS.contains(&k.as_str())).collect())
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

/// The tier a run asks for, spelled as the schema's [`Tier`] (`open_functional`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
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
    /// Checks `tools/certify/pins.json` against the files it is generated from, or regenerates
    /// it from a solidity-lean checkout at the pin.
    /// Runs one step of a run in its own cgroup and sandbox (the driver's own wrapper).
    #[command(hide = true)]
    Step(StepArgs),
    /// Runs the toolchain's lean in a further sandbox (the lean of a build's sysroot).
    #[command(hide = true)]
    LeanIso {
        /// lean's arguments.
        #[arg(last = true)]
        args: Vec<OsString>,
    },
    /// Waits for an admitted step's admission, then runs it (the step wrapper's own).
    #[command(hide = true)]
    Hold {
        /// The command.
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    Pins {
        /// Regenerate the file from this solidity-lean checkout instead of checking it.
        #[arg(long, value_name = "DIR")]
        write: Option<PathBuf>,
    },
    /// Checks a binding inventory: compiles every job, checks each export and every pair's Lean
    /// binding, runs the refusing controls and writes the binding report. Exits 0 only when the
    /// report is ok.
    Bind(Box<BindArgs>),
}

/// The arguments of `bind`.
#[derive(Debug, clap::Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct BindArgs {
    /// Writes an inventory instead of checking one.
    #[command(subcommand)]
    pub action: Option<BindAction>,
    /// The `binding_inventory` document.
    #[arg(required = true)]
    pub inventory: Option<PathBuf>,
    /// Where the `binding_report` goes.
    #[arg(long, value_name = "PATH", required = true)]
    pub report: Option<PathBuf>,
    /// The Lean package with the `wpgate` executable; without it every pair fails.
    #[arg(long, value_name = "DIR")]
    pub wp_dir: Option<PathBuf>,
    /// The solar binary; default: this checkout's, built with its provenance.
    #[arg(long, value_name = "PATH")]
    pub solar: Option<PathBuf>,
    /// The run's directory, which must not exist; default: REPORT with the extension `d`.
    #[arg(long, value_name = "DIR")]
    pub work: Option<PathBuf>,
    /// The lake program.
    #[arg(long, default_value = "lake")]
    pub lake: PathBuf,
    /// Runs the compiles and Lean without the read-only-home sandbox.
    #[arg(long)]
    pub no_sandbox: bool,
    /// The solar checkout whose HEAD the bases check; default: this one.
    #[arg(long, value_name = "DIR", hide = true)]
    pub checkout: Option<PathBuf>,
    /// Compiles every job this many times (at least twice) into new directories; every run must
    /// export the same files and bytes.
    #[arg(long, value_name = "N", default_value_t = 2, value_parser = clap::value_parser!(u32).range(2..))]
    pub runs: u32,
    /// The SHA-256 the inventory's bytes must have.
    #[arg(long, value_name = "SHA256", required = true)]
    pub inventory_sha256: Option<String>,
    /// Runs this many compiles or Lean checks at a time.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
    pub jobs: u64,
    /// Runs this one refusing control as the gate's run, instead of the inventory and every
    /// control; the report fails, and the command exits 1, when the gate refuses it.
    #[arg(long, value_name = "NAME", value_parser = bind::Control::ALL.map(bind::Control::name))]
    pub control: Option<String>,
}

/// What `bind` does instead of checking an inventory.
#[derive(Debug, clap::Subcommand)]
pub enum BindAction {
    /// Compiles every job of a jobs file once and writes the `binding_inventory` the exports
    /// imply: each job's observed outcome and every dce pair of each contract that compiled.
    Discover(DiscoverArgs),
}

/// The arguments of `bind discover`.
#[derive(Debug, clap::Args)]
pub struct DiscoverArgs {
    /// The jobs file: `{"jobs": [{"id", "source", "options"}]}`, sources relative to --base.
    #[arg(long, value_name = "PATH")]
    pub jobs: PathBuf,
    /// The solar binary.
    #[arg(long, value_name = "PATH")]
    pub solar: PathBuf,
    /// The directory the sources are relative to, which holds the inventory.
    #[arg(long, value_name = "DIR")]
    pub base: PathBuf,
    /// The run's directory, which must not exist.
    #[arg(long, value_name = "DIR")]
    pub work: PathBuf,
    /// Where the `binding_inventory` goes, in --base.
    #[arg(long, value_name = "PATH")]
    pub out: PathBuf,
    /// The base commit the checkout's other commits are patches over.
    #[arg(long, value_name = "COMMIT")]
    pub base_commit: String,
    /// The base commit's repository.
    #[arg(long, value_name = "OWNER/NAME", default_value = "paradigmxyz/solar")]
    pub base_repository: String,
    /// The checkout whose commits over the base are the allowed patches; default: --base.
    #[arg(long, value_name = "DIR")]
    pub checkout: Option<PathBuf>,
    /// Runs this many compiles at a time.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
    pub parallel: u64,
    /// Runs the compiles without the read-only-home sandbox.
    #[arg(long)]
    pub no_sandbox: bool,
    /// The Lean package with the `wpgate` executable, which a probe run on the first pair pins.
    #[arg(long, value_name = "DIR")]
    pub wp_dir: PathBuf,
    /// The checker package's commit.
    #[arg(long, value_name = "COMMIT")]
    pub checker_commit: String,
    /// The checker package's repository.
    #[arg(long, value_name = "NAME")]
    pub checker_repository: String,
    /// The lake program.
    #[arg(long, default_value = "lake")]
    pub lake: PathBuf,
}

/// The arguments of `run`.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// The source file.
    pub file: PathBuf,
    /// The contract; default: the one contract of FILE with runtime code.
    #[arg(long)]
    pub contract: Option<String>,
    /// The run's name, `[a-z][a-z0-9_]*_` and 8 hex digits; default: FILE's stem in lowercase
    /// letters, digits and _, then _ and the first 8 hex digits of its SHA-256.
    #[arg(long)]
    pub name: Option<String>,
    /// Claims that the run's loops make at most N iterations in all (0 removes the claim).
    #[arg(long, value_name = "N")]
    pub loops: Option<String>,
    /// The tier to ask for.
    #[arg(long, value_enum, default_value = "certified")]
    pub tier: TierArg,
    /// Stops after the request: prints the PREPARED line, runs no proof.
    #[arg(long)]
    pub prepare_only: bool,
    /// Skips the negative controls, a caveat that keeps the run below CERTIFIED.
    #[arg(long)]
    pub no_negatives: bool,
    /// The lake program.
    #[arg(long, default_value = "lake")]
    pub lake: PathBuf,
    /// solar's options; default: the run's options file, else -Ogas --evm-version osaka.
    #[arg(last = true, allow_hyphen_values = true)]
    pub options: Vec<String>,
}

/// Runs the binary with the process's arguments and environment.
pub fn main() -> ExitCode {
    let command: Vec<String> = std::env::args().collect();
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
        Cmd::Run(args) => run_prepare(&root, &env, &args, &command, &mut stdout, &mut stderr),
        Cmd::Step(s) => step_command(&s),
        Cmd::LeanIso { args } => crate::sandbox::lean_iso(&args),
        Cmd::Hold { argv } => step::hold(&argv),
        Cmd::Pins { write } => pins_command(&root, write.as_deref(), &mut stdout),
        Cmd::Bind(args) => bind_command(&root, &env, &args, &mut stderr),
    };
    match result {
        Ok(exit) => ExitCode::from(u8::try_from(exit).unwrap_or(1)),
        Err(e) => {
            // The admission and isolation checks name themselves, as their scripts did, and the
            // checkout's refusals are the driver's error lines already, as checkout.sh's were.
            let msg = e.to_string();
            // A refusal that is a verdict line (BLOCKED, REJECTED) is printed as it is.
            let named = [
                "certify: error: ",
                "box_admit: ",
                "lean_iso: ",
                "guard_build: ",
                "BLOCKED: ",
                "REJECTED: ",
            ];
            if named.iter().any(|p| msg.starts_with(p)) {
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

/// The escape hatches ([`pins::HATCHES`]) a run sets. A run that writes a record, a verdict or a
/// receipt manifest refuses them, in CI or not: only `--prepare-only` accepts them (outside CI,
/// [`check_env`]), as a scratch run that writes none of those. Returns whether the run is one.
pub fn check_hatches(env: &Env, prepare_only: bool) -> Result<bool> {
    let set: Vec<&str> = pins::HATCHES.iter().copied().filter(|v| env.get(v).is_some()).collect();
    if let Some(var) = set.first()
        && !prepare_only
    {
        return Err(Error::refused(format!(
            "{var} is refused for a run that writes a record: only --prepare-only, which writes none, accepts it"
        )));
    }
    Ok(!set.is_empty())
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
                build_solar(root, env)?;
            }
            built_solar(root, env)
        }
    };
    let path = path.canonicalize().unwrap_or(path);
    provenance::check_solar_binary(&path)?;
    let commit = provenance::solar_commit(&path, None)?;
    let caveats =
        provenance::check_foreign_solar(root, &path, &commit, &pins::Env::new(env.0.clone()))?
            .into_iter()
            .collect();
    Ok((path, commit, caveats))
}

/// Whether `path` (relative to the solidity-lean checkout) is a file this driver writes in a
/// run's `Certified/NAME/` besides those `scripts/certify` wrote there
/// ([`provenance::is_generated_output`]): the run's copy of its source `NAME.sol`, the bytecode
/// pin `bytecode.hex`, the facts, solc's AST, the request and its mutants, the pins, Lean's
/// documents, the verdict, the receipt manifest and the admissions.
pub fn is_run_output(path: &str) -> bool {
    let Some((name, file)) = path.strip_prefix("Certified/").and_then(|r| r.split_once('/')) else {
        return false;
    };
    let mut n = name.bytes();
    if !matches!(n.next(), Some(b'a'..=b'z'))
        || !n.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return false;
    }
    let layout = Layout::default();
    let mutant = file
        .strip_prefix("certify_request.")
        .and_then(|r| r.strip_suffix(".json"))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    mutant
        || file.strip_suffix(".sol") == Some(name)
        || file == "bytecode.hex"
        || [
            &layout.request,
            &layout.report,
            &layout.replay,
            &layout.verdict,
            &layout.manifest,
            &layout.receipts,
        ]
        .iter()
        .any(|f| file == f.as_str())
        || ["pins.json", "check_final.json", "solc_ast.json"].contains(&file)
        || [layout.facts_dir.as_str(), "admission"]
            .iter()
            .any(|d| file.strip_prefix(*d).is_some_and(|r| r.starts_with('/') && r.len() > 1))
}

/// Whether `path` (relative to the solidity-lean checkout) is an output either driver writes
/// under `Certified/NAME/` ([`provenance::is_generated_output`], [`is_run_output`]), which the
/// checkout's provenance does not count.
pub fn is_driver_output(path: &str) -> bool {
    provenance::is_generated_output(path) || is_run_output(path)
}

/// Step 2's provenance, `scripts/certify`'s: a caveat that starts with `provenance:` for a
/// solidity-lean checkout `lean_dir` that is not its commit outside the outputs the drivers
/// write ([`is_driver_output`]), for driver or compiler
/// sources of the solar checkout `root` that are not its commit, and for the solar binary's
/// digest `solar_sha`: one this run did not build (`SOLAR` or `CERTIFY_SKIP_BUILD`) whatever it
/// is, one it built when `CERTIFY_SOLAR_SHA256` records another. Each keeps the run below
/// `CERTIFIED`.
pub fn provenance_caveats(
    root: &Path,
    lean_dir: &Path,
    env: &Env,
    solar_sha: &str,
) -> Result<Vec<String>> {
    let tree = |what: &str, e: Error| Error::refused(format!("clean_tree on {what} fails: {e}"));
    let allow: &dyn Fn(&str) -> bool = &is_driver_output;
    let opts = provenance::CleanTree { allow: Some(allow), ..Default::default() };
    let dirty = provenance::clean_tree(lean_dir, &opts)
        .map_err(|e| tree("the solidity-lean checkout", e))?;
    let mut caveats = Vec::new();
    if !dirty.is_empty() {
        caveats.push(provenance::Caveats::solidity_lean_dirty(&dirty));
    }
    caveats.extend(
        provenance::solar_checkout_caveat(root).map_err(|e| tree("the solar checkout", e))?,
    );
    let built = env.get("SOLAR").is_none() && env.get("CERTIFY_SKIP_BUILD").is_none();
    caveats.extend(provenance::Caveats::solar_digest(
        built,
        solar_sha,
        env.get("CERTIFY_SOLAR_SHA256"),
    ));
    Ok(caveats)
}

/// Builds this checkout's solar with its provenance (`SOLAR_BUILD_PROVENANCE=1`), without which
/// the stage manifest never claims a clean tree.
pub fn build_solar(root: &Path, env: &Env) -> Result<()> {
    let jobs = env.get("CARGO_BUILD_JOBS").unwrap_or("2");
    // Through CERTIFY_WRAP, as `scripts/certify`'s `run cargo build`.
    let mut argv = crate::lake::split_wrap(env.get("CERTIFY_WRAP").unwrap_or(""));
    argv.extend(["cargo", "build", "--locked", "-j", jobs, "--bin", "solar"].map(String::from));
    let status = Command::new(&argv[0])
        .current_dir(root)
        .env("SOLAR_BUILD_PROVENANCE", "1")
        .args(&argv[1..])
        .status()
        .map_err(|e| Error::io(format!("running {}", argv[0]), e))?;
    if !status.success() {
        return Err(Error::refused("cargo cannot build solar"));
    }
    Ok(())
}

/// Where [`build_solar`] puts solar.
pub fn built_solar(root: &Path, env: &Env) -> PathBuf {
    env.get("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("target"), PathBuf::from)
        .join("debug/solar")
}

/// The spec exporter: `SOLAR_VERIFY`, else this checkout's `target/debug/solar-verify`, built
/// unless `CERTIFY_SKIP_BUILD` as solar is ([`build_solar_verify`]), and checked as solar is
/// ([`provenance::check_spec_exporter`]). Returns the binary, its commit and the caveats. The
/// pinned solar-verify (`tools/certify/solar-verify.pin`) is the loop routes' exporter, not
/// this one.
pub fn solar_verify_binary(root: &Path, env: &Env) -> Result<(PathBuf, String, Vec<String>)> {
    let path = match env.get("SOLAR_VERIFY") {
        Some(s) => PathBuf::from(s),
        None => {
            if env.get("CERTIFY_SKIP_BUILD").is_none() {
                build_solar_verify(root, env)?;
            }
            built_solar_verify(root, env)
        }
    };
    let path = path.canonicalize().unwrap_or(path);
    let (commit, caveat) =
        provenance::check_spec_exporter(root, &path, &pins::Env::new(env.0.clone()))?;
    Ok((path, commit, caveat.into_iter().collect()))
}

/// Builds this checkout's solar-verify with its provenance (`SOLAR_BUILD_PROVENANCE=1`), as
/// [`build_solar`] builds solar, so its `--version` can claim a clean tree.
pub fn build_solar_verify(root: &Path, env: &Env) -> Result<()> {
    let jobs = env.get("CARGO_BUILD_JOBS").unwrap_or("2");
    let status = Command::new("cargo")
        .current_dir(root)
        .env("SOLAR_BUILD_PROVENANCE", "1")
        .args(["build", "--locked", "-j", jobs, "-p", "solar-verify", "--bin", "solar-verify"])
        .status()
        .map_err(|e| Error::io("running cargo", e))?;
    if !status.success() {
        return Err(Error::refused("cargo cannot build solar-verify"));
    }
    Ok(())
}

/// Where [`build_solar_verify`] puts solar-verify.
pub fn built_solar_verify(root: &Path, env: &Env) -> PathBuf {
    built_solar(root, env).with_file_name("solar-verify")
}

/// `bind`: the binding gate. Prints every reason it fails to `err`; returns the report's exit
/// status.
pub fn bind_command(
    root: &Path,
    env: &Env,
    args: &BindArgs,
    err: &mut dyn std::io::Write,
) -> Result<i32> {
    if let Some(BindAction::Discover(d)) = &args.action {
        return discover_command(env, d, err);
    }
    let (Some(inventory), Some(report)) = (&args.inventory, &args.report) else {
        return Err(Error::refused("bind: an inventory and --report are required"));
    };
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    let cgroup_parent = env.get("CERTIFY_CGROUP_PARENT").map(str::to_string);
    let unadmitted = bind_unadmitted(env, &settings);
    let work = args.work.clone().unwrap_or_else(|| report.with_extension("d"));
    let runner = bind::StepRunner {
        cgroup_parent,
        memory_mb: settings.memory_mb.saturating_mul(settings.jobs),
        admission_dir: work.join("admission"),
        sandbox: !args.no_sandbox,
        roots: crate::resources::Roots::system(),
    };
    let solar = match &args.solar {
        Some(s) => s.clone(),
        None => {
            build_solar(root, env)?;
            built_solar(root, env)
        }
    };
    // NOTE: the run executes only a read-only copy of solar, in a new directory beside the run's,
    // so the binary it hashed and checks against the pin is the binary every compile runs.
    let mut snapshot = work.clone().into_os_string();
    snapshot.push(".solar");
    let compile = bind::Solar::snapshot(&solar, Path::new(&snapshot), runner.clone())?;
    let wpgate = args.wp_dir.clone().map(|wp_dir| bind::Wpgate {
        lake: args.lake.clone(),
        wp_dir,
        runner: runner.clone(),
    });
    let opts = bind::Options {
        inventory: inventory.clone(),
        report: report.clone(),
        checkout: args.checkout.clone().unwrap_or_else(|| root.to_path_buf()),
        work,
        runs: args.runs,
        jobs: usize::try_from(args.jobs).unwrap_or(usize::MAX),
        control: args.control.as_deref().and_then(bind::Control::from_name),
        inventory_sha256: args
            .inventory_sha256
            .as_deref()
            .unwrap_or_default()
            .parse()
            .map_err(|e| Error::refused(format!("bind: --inventory-sha256: {e}")))?,
        unadmitted,
    };
    let admissions = || {
        if runner.cgroup_parent.is_some() { runner.admissions() } else { Ok(Vec::new()) }
    };
    let bound = bind::bind(
        &opts,
        &compile,
        wpgate.as_ref().map(|w| w as &dyn bind::PairLean),
        &admissions,
    )?;
    for why in &bound.why {
        let _ = writeln!(err, "bind: {why}");
    }
    let _ = writeln!(
        err,
        "bind: {} ({} jobs, {} pairs, {} controls)",
        if bound.report.ok { "ok" } else { "FAILED" },
        bound.report.jobs.len(),
        bound.report.pairs.len(),
        bound.report.controls.len()
    );
    Ok(bound.report.exit)
}

/// `bind discover`: writes the inventory a set of compiles implies; prints what it found.
pub fn discover_command(
    env: &Env,
    args: &DiscoverArgs,
    err: &mut dyn std::io::Write,
) -> Result<i32> {
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    if let Some(why) = bind_unadmitted(env, &settings) {
        return Err(Error::refused(format!("bind discover: admission: {why}")));
    }
    let runner = bind::StepRunner {
        cgroup_parent: env.get("CERTIFY_CGROUP_PARENT").map(str::to_string),
        memory_mb: settings.memory_mb,
        admission_dir: args.work.join("admission"),
        sandbox: !args.no_sandbox,
        roots: crate::resources::Roots::system(),
    };
    let compile = bind::Solar::new(args.solar.clone(), runner.clone())?;
    let wpgate = bind::Wpgate { lake: args.lake.clone(), wp_dir: args.wp_dir.clone(), runner };
    let opts = bind::discover::Options {
        jobs: args.jobs.clone(),
        base: args.base.clone(),
        work: args.work.join("compiles"),
        out: args.out.clone(),
        checkout: args.checkout.clone().unwrap_or_else(|| args.base.clone()),
        bases: vec![solar_certify_schema::binding::Base {
            repository: args.base_repository.clone(),
            commit: args.base_commit.clone(),
        }],
        parallel: usize::try_from(args.parallel).unwrap_or(usize::MAX),
        checker_repository: args.checker_repository.clone(),
        checker_commit: args.checker_commit.clone(),
    };
    if args.work.exists() {
        return Err(Error::refused(format!("{} already exists", args.work.display())));
    }
    util::create_dir(&args.work)?;
    let found = bind::discover::discover(&opts, &compile, &wpgate)?;
    let inv = &found.inventory;
    let fails =
        inv.jobs.iter().filter(|j| j.expect == solar_certify_schema::binding::Expect::Fails);
    for id in &found.no_contract {
        let _ = writeln!(err, "bind discover: {id} compiled without exporting a contract");
    }
    let _ = writeln!(
        err,
        "bind discover: {} jobs ({} fail), {} pairs, {} allowed patches, {} sources without a contract",
        inv.jobs.len(),
        fails.count(),
        inv.pairs.len(),
        inv.allowed_patches.len(),
        found.no_contract.len()
    );
    Ok(0)
}

/// Why the binding gate's compiles and Lean checks cannot be admitted, as a run's Lean steps are,
/// or none when they can: each runs in a child cgroup of `CERTIFY_CGROUP_PARENT` capped without
/// swap and admitted before it runs, and the gate itself passes the admission a run passes before
/// Lean (`admit.sh JOBS MB`, [`Roots::admit_jobs`](crate::resources::Roots::admit_jobs)).
fn bind_unadmitted(env: &Env, settings: &LakeSettings) -> Option<String> {
    if env.get("CERTIFY_CGROUP_PARENT").is_none() {
        return Some(
            "CERTIFY_CGROUP_PARENT is not set: every compile and Lean check runs only in a capped child cgroup of a delegated cgroup, admitted before it runs".into(),
        );
    }
    crate::resources::Roots::system()
        .admit_jobs(&settings.jobs.to_string(), &settings.memory_mb.to_string())
        .err()
        .map(|e| e.to_string())
}

/// `run`: every step before Lean, then (unless `--prepare-only`) Lean through lake, and the
/// record, verdict and receipt manifest. Prints the steps' lines to `out` and the verdict's line
/// last; returns the exit status.
pub fn run_prepare(
    root: &Path,
    env: &Env,
    args: &RunArgs,
    command: &[String],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<i32> {
    let mut caveats = check_env(env)?;
    // A scratch run writes no verdict: its checkout or its solar is not the pinned one.
    let scratch = check_hatches(env, args.prepare_only)?;
    if scratch {
        let _ = writeln!(
            err,
            "certify: a scratch run (an escape hatch is set): it writes no verdict, record or manifest"
        );
    }
    if !args.file.is_file() {
        return Err(Error::refused(format!("no such file {}", args.file.display())));
    }
    let file = args.file.canonicalize().map_err(|e| Error::io("reading the source", e))?;
    let name = match &args.name {
        Some(name) => name.clone(),
        None => run::default_name(&file)?,
    };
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
    let inputs_rel = format!("{examples}/{name}");
    let co = pins::checkout(root, Some(&inputs_rel), &pins::Env::new(env.0.clone()))?;
    for note in &co.notes {
        let _ = writeln!(err, "{note}");
    }
    if let Some(line) = co.provenance_line(&inputs_rel) {
        let _ = writeln!(out, "{line}");
    }
    caveats.extend(co.caveat());
    let lean_dir = co.dir.clone();
    let _ = writeln!(out, "solidity-lean {} at {}", co.head, lean_dir.display());
    // The run's inputs (the source, its options, the bytecode pin) live in the checkout's
    // `CERTIFY_EXAMPLES/NAME`, where an inputs commit puts them; everything the run writes goes to
    // its own directory outside the checkout's source tree (`run::run_dir`).
    let inputs = lean_dir.join(&inputs_rel);
    std::fs::create_dir_all(&inputs).map_err(|e| Error::io(format!("creating {inputs_rel}"), e))?;
    let source_rel = format!("{inputs_rel}/{name}.sol");
    let source = lean_dir.join(&source_rel);
    if source.canonicalize().ok().as_deref() != Some(file.as_path()) {
        std::fs::copy(&file, &source).map_err(|e| Error::io(format!("copying {source_rel}"), e))?;
    }
    let options_file = inputs.join("options");
    let mut options = args.options.clone();
    if options.is_empty() {
        if options_file.is_file() {
            let text = util::read_to_string(&options_file)?;
            options = text.split('\n').map(str::to_string).collect();
            // The file's last newline ends its last line, as the shell driver's mapfile reads it.
            if text.ends_with('\n') || text.is_empty() {
                options.pop();
            }
            run::check_options(&format!("{inputs_rel}/options"), &options)?;
        } else {
            options = run::DEFAULT_OPTIONS.iter().map(|s| s.to_string()).collect();
        }
    }
    run::check_options("the solar options", &options)?;
    util::write(&options_file, options.iter().map(|o| format!("{o}\n")).collect::<String>())?;
    let loops_file = inputs.join("loops");
    match args.loops.as_deref() {
        Some("0") => {
            let _ = std::fs::remove_file(&loops_file);
        }
        Some(l) => util::write(&loops_file, format!("{l}\n"))?,
        None => {}
    }
    if loops_file.exists() {
        let l = util::read_to_string(&loops_file)?;
        run::check_number(&format!("{inputs_rel}/loops"), l.strip_suffix('\n').unwrap_or(&l))?;
    }
    let heartbeats = match std::fs::read_to_string(inputs.join("heartbeats")) {
        Ok(h) => run::check_number(&format!("{inputs_rel}/heartbeats"), h.trim_end())?,
        Err(_) => run::DEFAULT_HEARTBEATS,
    };
    // An empty recdepth raises nothing, as the shell driver's `[[ -z $recdepth ]]` read it; an
    // empty heartbeats is refused, as it was there.
    let max_rec_depth = match std::fs::read_to_string(inputs.join("recdepth")) {
        Ok(d) if d.trim().is_empty() => None,
        Ok(d) => Some(run::check_number(&format!("{inputs_rel}/recdepth"), d.trim_end())?),
        Err(_) => None,
    };

    let _ = writeln!(out, "== 2. solar");
    let (solar_path, commit, solar_caveats) = solar_binary(root, env)?;
    caveats.extend(solar_caveats);
    let _ = writeln!(out, "solar {commit}");
    // Hashed once, before solar compiles anything: the digest the provenance caveats and the
    // stage manifest's check read.
    let solar_sha = util::sha256_file(&solar_path)?;
    caveats.extend(provenance_caveats(root, &lean_dir, env, &solar_sha.to_string())?);
    let _ = writeln!(out, "solar sha256 {solar_sha}");
    let compiler = run::RunCompiler {
        commit: commit.clone(),
        binary_sha256: solar_sha,
        allow_unclean: pins::Env::new(env.0.clone()).is_one("CERTIFY_ALLOW_FOREIGN_SOLAR"),
    };

    let _ =
        writeln!(out, "== 3. compile {source_rel} and export its stages ({})", options.join(" "));
    let layout = Layout::default();
    // A fresh run directory: nothing an earlier run left (a report, a mutant) is read as this
    // one's.
    let run_rel = run::run_dir(&name);
    let dir = lean_dir.join(&run_rel);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| Error::io(format!("removing {run_rel}"), e))?;
    }
    util::create_dir(&dir)?;
    let export = run::compile_and_export(
        &Solar { path: solar_path },
        &lean_dir,
        &inputs_rel,
        &run_rel,
        &name,
        &source_rel,
        args.contract.as_deref(),
        &options,
        &layout,
        &compiler,
        err,
    )?;
    let _ = write!(out, "{}", run::export_summary(&export.manifest));
    let source_bytes = util::read(&source)?;
    let source_in_run = format!("{name}.sol");
    // The request names the source beside it, as every other document.
    util::write(&dir.join(&source_in_run), &source_bytes)?;
    // The generic route's envelope, before any build: a source outside the subset, or a runtime
    // bytecode with opcodes outside the fragment, ends the run BLOCKED (exit 3).
    let facts: SourceFacts = read_doc(&dir.join(layout.source_facts(&export.contract)))?;
    let iface: Interface = read_doc(&dir.join(layout.interface(&export.contract)))?;
    let tier_req: Tier = args.tier.into();
    let generic_opts = generic::Options {
        natspec: matches!(tier_req, Tier::Functional | Tier::Certified),
        lifecycle: tier_req == Tier::Lifecycle,
        invariants: false,
    };
    inputs::check_facts(&facts, &export.contract, &layout.source_facts(&export.contract))?;
    let envelope = generic::envelope(&facts, &iface, &generic_opts);
    let mut blocked = match envelope.blocked() {
        Some(b) => Some(b),
        None => generic::bytecode_blocked(&export.bytecode).map_err(Error::refused)?,
    };
    // The loop checker's certificate, with the gas bound the statement states: a final EVM IR
    // outside its fragment or without a stack bound is BLOCKED too (generic.loop_checker_gas).
    let mut asm_doc = None;
    let mut ctx_doc = None;
    if blocked.is_none() {
        let stages_dir = dir.join(layout.stage_manifest(&export.contract));
        let stages_dir = stages_dir.parent().expect("a file has a parent");
        match inputs::asm_cert(&dir, stages_dir)? {
            inputs::Asm::Blocked(b) => blocked = Some(b),
            inputs::Asm::Cert(doc, why) => {
                if let Some(why) = why {
                    let _ = writeln!(out, "asm_cert: no gas bound: {why}");
                }
                asm_doc = Some(doc);
                // The checker with contexts and gas, for the statement about every caller: Lean
                // decides the caller route, and without this document refuses that statement.
                match inputs::asm_cert_contexts(&dir, stages_dir)? {
                    inputs::Contexts::Cert(doc) => ctx_doc = Some(doc),
                    inputs::Contexts::Refused(why) => {
                        let _ = writeln!(out, "asm_cert_contexts: none: {why}");
                        caveats.push(format!(
                            "caller route: no asm_cert of the checker with contexts ({why}), so Lean refuses the statement about every caller"
                        ));
                    }
                }
            }
        }
    }
    if let Some(blocked) = blocked {
        let outcome = Outcome::Blocked(blocked);
        let names = verdict::Names { name, contract: Some(export.contract), ..Default::default() };
        let verdict = verdict::verdict(&outcome, &names);
        if !scratch {
            util::write(&dir.join(&layout.verdict), verdict.clone().write())?;
        }
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }
    // The pins travel with the request, so Lean checks the same inputs the driver did.
    let pins_path = root.join(pins::PINS_PATH);
    let pins_text = util::read_to_string(&pins_path)?;
    let pins_doc = pins::read_pins(&pins_path)?;
    pins::check_agrees(&pins_doc, root)?;
    util::write(&dir.join("pins.json"), &pins_text)?;
    let pins_sha = util::sha256(pins_text.as_bytes());
    let mut request = run::request(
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
    // The routes and constructor widths, as the generic route decides them from the facts.
    request.routes = generic::routes(&facts, &iface, &envelope);
    request.constructor_widths = generic::constructor_widths(&envelope);
    request.documents.extend(asm_doc);
    request.documents.extend(ctx_doc);
    // A tier with a specification states solar-verify's export of the source's NatSpec, from the
    // pinned solar-verify, with the succeeds witness generic.py chooses before its probe.
    let mut spec_exporter = None;
    if generic_opts.natspec {
        match solc::spec_witness(&inputs::candidates(&iface))? {
            solc::SpecWitness::Function(_) => {}
            solc::SpecWitness::Synthesized => caveats.push(
                "succeeds witness: no function has @custom:succeeds-if, and the zero-call witness needs SolidCore's probe runs, which the driver does not have before Lean".into(),
            ),
        }
        // This checkout's solar-verify: the pinned one predates --emit-spec-json.
        let (verify, verify_commit, verify_caveats) = solar_verify_binary(root, env)?;
        caveats.extend(verify_caveats);
        let _ = writeln!(out, "solar-verify {verify_commit}");
        spec_exporter = Some(inputs::spec_exporter(&dir, &verify, &verify_commit)?);
        request.documents.push(inputs::spec_export(
            &verify,
            &dir,
            &source_in_run,
            &export.manifest.compiler.version,
            &export.manifest.bytecode.sha256,
            err,
        )?);
    }
    // solc's compact AST of the source, from the pinned solc, for Lean's source front end.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let solc_path = env.get("SOLC").map(PathBuf::from);
    match solc::find_solc(
        solc_path.as_deref(),
        Some(&lean_dir),
        home.as_deref(),
        &pins_doc.solc.version,
    ) {
        Ok(solc_bin) => {
            let out_path = dir.join("solc_ast.json");
            solc::solc_ast(&solc_bin, &pins_doc.solc, &source, &source_in_run, &out_path)?;
            request.documents.push(solar_certify_schema::request::DocumentRef {
                kind: solar_certify_schema::Kind::SolcAst,
                path: "solc_ast.json".into(),
                sha256: util::sha256_file(&out_path)?,
            });
        }
        Err(_) => caveats.push(format!(
            "source: no pinned solc {} (set SOLC), so no solc_ast document",
            pins_doc.solc.version
        )),
    }
    let (request_path, _) = run::write_request(&dir, &layout, &request)?;
    let _ = writeln!(out, "request: {run_rel}/{}", layout.request);
    let (_, head) = git(&lean_dir, &["rev-parse", "HEAD"])?;
    let names = |record: Option<String>| verdict::Names {
        name: name.clone(),
        contract: Some(export.contract.clone()),
        record,
        ..Default::default()
    };
    if args.prepare_only {
        let outcome = Outcome::Prepared { lean_dir: lean_dir.display().to_string(), inputs: head };
        let verdict = verdict::verdict(&outcome, &names(None));
        if !scratch {
            util::write(&dir.join(&layout.verdict), verdict.clone().write())?;
        }
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }
    // NOTE: every run past here writes a record; check_hatches refused the hatches for it.
    debug_assert!(!scratch);

    let _ = writeln!(out, "== 4. Lean");
    caveats.extend(argument_caveats(args));
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    // NOTE: no lake process starts before its builds are admitted: CERTIFY_LAKE_JOBS Lean processes
    // of LEAN_MEMORY MB must fit the run's own capped cgroup without swap, one job included
    // (admit.sh JOBS MB). The refusals before Lean and --prepare-only start none, so they run
    // outside such a cgroup.
    crate::resources::Roots::system()
        .admit_jobs(&settings.jobs.to_string(), &settings.memory_mb.to_string())?;
    let penv = pins::Env::new(env.0.clone());
    if penv.is_one("CERTIFY_CLEAN_BUILD") {
        guard::clean_build(&lean_dir)?;
    }
    caveats.extend(provenance::Caveats::clean_build(&penv));
    let log = lean_dir.join(format!(".lake/certify-{name}.log"));
    // Each module builds through the step wrapper: the read-only home but the package's build
    // and the run's directory, in a child cgroup of CERTIFY_CGROUP_PARENT capped at
    // CERTIFY_LAKE_JOBS x LEAN_MEMORY MB without swap, which admits the build before it runs; the
    // replay runs in a fresh step cgroup of the same parent. Without a delegated cgroup no Lean
    // step runs.
    let Some(cgroup_parent) = env.get("CERTIFY_CGROUP_PARENT").map(str::to_string) else {
        return Err(Error::refused(
            "the Lean steps run only in capped child cgroups of a delegated cgroup: set CERTIFY_CGROUP_PARENT (each build is admitted at CERTIFY_LAKE_JOBS x LEAN_MEMORY MB without swap, and the kernel replay runs in a fresh step cgroup of it)",
        ));
    };
    let exe = std::env::current_exe().map_err(|e| Error::io("finding solar-certify", e))?;
    let build_dir = lean_dir.join(".lake/build");
    let admission_dir = dir.join("admission");
    let _ = std::fs::remove_dir_all(&admission_dir);
    util::create_dir(&admission_dir)?;
    let step_memory = settings.memory_mb.saturating_mul(settings.jobs);
    let prefix = |unit: &str| -> Vec<String> {
        // The parts write their reports beside the request, in the run's directory.
        let step = Step {
            rw: vec![build_dir.clone(), dir.clone()],
            cgroup_parent: Some(cgroup_parent.clone()),
            memory_mb: step_memory,
            unit: unit.to_string(),
            admission: Some(admission_dir.join(format!("{}.json", step::cgroup_name(unit)))),
        };
        step_prefix(&exe, &step)
    };
    let mut lean = run_lake(&args.lake, &lean_dir, &settings, log);
    // The checker: the toolchain tools/certify/toolchain.sha256 records, and the package's certify
    // executable frozen outside its build directory before any module of the run builds.
    let receipts = env
        .get("CERTIFY_RECEIPTS_DIR")
        .map_or_else(|| lean_dir.join(".lake/certify-toolchain"), PathBuf::from);
    // NOTE: the first lake process of the run (lake env, which runs the checkout's lakefiles)
    // starts only once the pinned toolchain and every pinned lake package are checked.
    let elan_home = env
        .get("ELAN_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| Path::new(&h).join(".elan"))
        })
        .ok_or_else(|| {
            Error::refused("neither ELAN_HOME nor HOME is set: no toolchain to check")
        })?;
    let toolchain = provenance::lean_toolchain(
        &args.lake,
        &lean_dir,
        &pins_doc,
        &elan_home,
        &root.join(pins::TOOLCHAIN_SHA256_PATH),
        &receipts,
    )?;
    // Every Lean process a build's lake starts, the checker's build first, runs in a further
    // sandbox where the build directory is read-only but its own outputs (lean_iso.sh's), through
    // the sysroot whose lean it is.
    let iso_bin =
        crate::sandbox::sysroot(&toolchain, &lean_dir.join(".lake/certify-sysroot"), &exe)?;
    lean.iso = Some(crate::lake::IsoLean::new(iso_bin, &toolchain, &build_dir));
    lean.freeze_checker(&toolchain, vec![exe.clone()])?;
    lean.replay_receipt = Some(dir.join(&layout.replay));
    // The replay runs in the step sandbox too, with the home read-only.
    let replay_home =
        std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).ok_or_else(|| {
            Error::refused("HOME is not set, so the replay's sandbox has no home to make read-only")
        })?;
    // check-final's HEX: the runtime bytecode the stage manifest names, for the fresh-byte gate.
    lean.runtime_bytecode = Some(export.manifest.bytecode.hex.clone());
    lean.replay_cgroup = Some(crate::lake::ReplayCgroup {
        roots: crate::resources::Roots::system(),
        parent: cgroup_parent.clone(),
        hold: vec![exe.display().to_string(), "hold".into(), "--".into()],
        admission_dir: admission_dir.clone(),
        result: dir.join(REPLAY_ADMISSION),
        sandbox: Some(crate::lake::replay_sandbox(
            &replay_home,
            &build_dir,
            &dir,
            &crate::lake::certify_executable(&lean_dir),
            &exe,
        )?),
    });
    let tier = tier_name(request.tier);
    let record_rel = format!("{run_rel}/{}", layout.record);
    let lib = build_dir.join("lib/lean");
    let published = run::Published::of_run(&request.name);
    let (mut status, mut outcome, report, replay) =
        match guard::prove_guarded(&mut lean, &request_path, &lib, &prefix, &published) {
            Ok(proved) => {
                let replay = Some(&proved.replay);
                let status =
                    run::decide(request.tier, &proved.check_final, replay, &published, &caveats);
                let outcome =
                    outcome_of(status, &name, &tier, &record_rel, &proved.check_final, &caveats);
                (status, outcome, proved.check_final, Some(proved.replay))
            }
            Err(Error::Refused { message, .. }) => {
                let report = LeanReport {
                    module: request.module.clone(),
                    tool: "solar-certify".into(),
                    theorems: Vec::new(),
                    probes: BTreeMap::new(),
                };
                (Status::Rejected, Outcome::Rejected(message), report, None)
            }
            Err(e) => return Err(e),
        };

    // The negative controls, against the expected classes the pinned checkout holds.
    let mut negatives = Vec::new();
    if status != Status::Rejected {
        let _ = writeln!(out, "== 5. negative controls");
        let table_path = lean_dir.join(guard::NEGATIVES_TABLE);
        if args.no_negatives {
            // The caveat is the run's already (argument_caveats).
            let _ = writeln!(out, "skipped (--no-negatives)");
            negatives.push(guard::NEGATIVES_SKIPPED.to_string());
        } else if table_path.is_file() {
            let table = crate::negatives::Table::load(&table_path)?;
            let stages_dir = dir.join(layout.stage_manifest(&export.contract));
            let stages_dir = stages_dir.parent().expect("a file has a parent");
            let mutants = guard::write_mutants(&dir, stages_dir, &export, &request, &table)?;
            let controls = guard::run_controls(&mut lean, &mutants, &prefix);
            for c in &controls {
                let _ = writeln!(out, "{}", c.line());
                negatives.push(c.line());
            }
            if let Some(failed) = controls.iter().find(|c| !c.passed()) {
                status = Status::Rejected;
                outcome = Outcome::Rejected(format!("negative control: {}", failed.line()));
            }
        } else {
            let caveat = guard::no_table_caveat();
            let _ = writeln!(out, "{caveat}");
            negatives.push(caveat.clone());
            caveats.push(caveat);
            if status == Status::Certified {
                status = Status::Checked;
                outcome = outcome_of(status, &name, &tier, &record_rel, &report, &caveats);
            }
        }
    }
    let mut record =
        run::record(&request, status, &report, replay, export.manifest_sha256, caveats);
    record.rest.extend(generic::generic_record_fields(&generic::RunInputs {
        name: name.clone(),
        tier: request.tier,
        source: source_in_run.clone(),
        source_sha256: util::sha256_hex(&source_bytes),
        natspec: generic_opts.natspec,
        invariants: None,
        solc: (
            pins_doc.solc.version.clone(),
            String::new(),
            Some(pins_doc.solc.sha256.to_string()),
        ),
    }));
    // The spec exporter that ran, beside the pinned solc, as `spec_exporter.json` records it.
    if let Some(v) = &spec_exporter {
        record.rest.insert("solar_verify".into(), v.clone());
    }
    let verdict = verdict::verdict(&outcome, &names(Some(record_rel)));
    let mut receipts = vec![layout.request.clone()];
    if spec_exporter.is_some() {
        receipts.extend([inputs::SPEC_EXPORT.to_string(), inputs::SPEC_EXPORTER.to_string()]);
    }
    if dir.join(&layout.replay).is_file() {
        receipts.push(layout.replay.clone());
    }
    if dir.join(REPLAY_ADMISSION).is_file() {
        receipts.push(REPLAY_ADMISSION.into());
    }
    let (clean, _) = git(root, &["diff", "--quiet", "HEAD", "--"])?;
    let finish = run::Finish {
        code: Code {
            commit: commit.clone(),
            clean,
            solidity_lean: head,
            about: format!("{name}: {} by solar-certify", export.contract),
        },
        command: command.to_vec(),
        env: env.0.clone(),
        options,
        source: source_in_run,
        compiler: export.manifest.compiler.version.clone(),
        solar_sha256: compiler.binary_sha256,
        negatives,
        admission: step::admissions(&admission_dir)?,
        receipts,
    };
    run::finish(&dir, &layout, &export, record, verdict.clone(), finish)?;
    let _ = writeln!(out, "{}", verdict.line);
    Ok(verdict.exit)
}

/// The caveats a run's arguments add before Lean decides its status: `--no-negatives` is
/// `scripts/certify`'s "negative tests skipped", so such a run never reaches `CERTIFIED`.
pub fn argument_caveats(args: &RunArgs) -> Vec<String> {
    let mut caveats = Vec::new();
    if args.no_negatives {
        caveats.push(guard::NEGATIVES_SKIPPED.to_string());
    }
    caveats
}

/// The lake of a run's Lean steps in the checkout `lean_dir`: every lake process that builds
/// (the modules step and each build) runs through `CERTIFY_WRAP`, as `scripts/certify`'s
/// `run` ran them; the kernel replay and the final check never do.
pub fn run_lake(lake: &Path, lean_dir: &Path, settings: &LakeSettings, log: PathBuf) -> LakeLean {
    LakeLean::new(lake.to_path_buf(), lean_dir.to_path_buf(), settings.clone(), log)
}

/// The command prefix of a build that runs as `step` (the driver `exe`'s step wrapper), after
/// the `CERTIFY_WRAP` the build itself puts first ([`LakeLean::build_invocation`]).
pub fn step_prefix(exe: &Path, step: &Step) -> Vec<String> {
    let mut argv = vec![exe.display().to_string()];
    argv.extend(step.args());
    argv
}

/// The arguments of the hidden `step` command ([`Step`]).
#[derive(Debug, clap::Args)]
pub struct StepArgs {
    /// A writable directory of the read-only home (repeatable).
    #[arg(long)]
    pub rw: Vec<PathBuf>,
    /// The delegated cgroup to make the step's cgroup in.
    #[arg(long, requires = "memory_mb")]
    pub cgroup_parent: Option<String>,
    /// The step cgroup's memory cap, in MB.
    #[arg(long, default_value_t = 0)]
    pub memory_mb: u64,
    /// What the step is.
    #[arg(long, default_value = "step")]
    pub unit: String,
    /// Where the step's admission goes.
    #[arg(long)]
    pub admission: Option<PathBuf>,
    /// The command.
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// `step`: runs the command as [`step::run`] does and exits with its status.
pub fn step_command(args: &StepArgs) -> Result<i32> {
    let step = Step {
        rw: args.rw.clone(),
        cgroup_parent: args.cgroup_parent.clone(),
        memory_mb: args.memory_mb,
        unit: args.unit.clone(),
        admission: args.admission.clone(),
    };
    step::run(&step, &crate::resources::Roots::system(), &args.command)
}

/// `pins`: checks the committed pins, or writes them from a solidity-lean checkout.
pub fn pins_command(
    root: &Path,
    write: Option<&Path>,
    out: &mut dyn std::io::Write,
) -> Result<i32> {
    let path = root.join(pins::PINS_PATH);
    if let Some(solidity_lean) = write {
        let generated = pins::generate_from_checkout(root, solidity_lean)?;
        util::write(&path, pins::write_pins(&generated))?;
        let _ = writeln!(out, "wrote {}", pins::PINS_PATH);
        return Ok(0);
    }
    let committed = pins::read_pins(&path)?;
    pins::validate(&committed)?;
    pins::check_agrees(&committed, root)?;
    let _ = writeln!(out, "{} agrees with its sources", pins::PINS_PATH);
    Ok(0)
}

/// Reads a schema document of its kind.
fn read_doc<T: Body>(path: &Path) -> Result<T> {
    T::read(&util::read_to_string(path)?)
        .map_err(|e| Error::refused(format!("{}: {e}", path.display())))
}

/// The tier's name as the verdict line writes it (lowercase).
pub fn tier_name(tier: Tier) -> String {
    match tier {
        Tier::Compiled => "compiled",
        Tier::Functional => "functional",
        Tier::OpenFunctional => "open_functional",
        Tier::Certified => "certified",
        Tier::Lifecycle => "lifecycle",
    }
    .into()
}

/// The outcome of a run whose Lean steps all answered, by the status [`run::decide`] gave.
pub fn outcome_of(
    status: Status,
    name: &str,
    tier: &str,
    record: &str,
    report: &LeanReport,
    caveats: &[String],
) -> Outcome {
    match status {
        Status::Certified | Status::Tier => {
            Outcome::Tier { tier: tier.into(), name: name.into(), record: record.into() }
        }
        Status::Rejected => {
            let why = report
                .theorems
                .iter()
                .find(|t| matches!(t.status, TheoremStatus::Failed | TheoremStatus::Refuted))
                .map(|t| {
                    format!(
                        "{}: {}",
                        t.name,
                        t.why.clone().unwrap_or_else(|| "does not check".into())
                    )
                })
                .unwrap_or_default();
            Outcome::Rejected(why)
        }
        _ => {
            let mut missing: Vec<String> = report
                .theorems
                .iter()
                .filter(|t| t.status != TheoremStatus::Checked)
                .map(|t| t.name.clone())
                .collect();
            if caveats.iter().any(|c| c.starts_with("provenance:")) {
                missing.push("provenance".into());
            }
            if caveats.iter().any(|c| c == guard::NEGATIVES_SKIPPED) {
                missing.push("negatives".into());
            }
            Outcome::BelowTier {
                name: name.into(),
                reached: "none".into(),
                tier: tier.into(),
                missing,
            }
        }
    }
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
        // Outside CI too, a hatch is refused for a run that writes a record, and accepted only
        // by --prepare-only, which writes none.
        let hatches: Vec<String> = [
            (env(&[("CERTIFY_ALLOW_UNPINNED", "1")]), false),
            (env(&[("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")]), false),
            (env(&[("CERTIFY_ALLOW_FOREIGN_SOLAR", "0")]), false),
            (env(&[("CERTIFY_ALLOW_UNPINNED", "1")]), true),
            (env(&[("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")]), true),
            (env(&[("CERTIFY_ALLOW_UNPINNED", "")]), false),
            (env(&[]), false),
        ]
        .iter()
        .map(|(e, prepare_only)| match check_hatches(e, *prepare_only) {
            Ok(scratch) => format!("scratch: {scratch}"),
            Err(e) => e.to_string(),
        })
        .collect();
        snapbox::assert_data_eq!(
            hatches.join("\n"),
            snapbox::str![[r#"
CERTIFY_ALLOW_UNPINNED is refused for a run that writes a record: only --prepare-only, which writes none, accepts it
CERTIFY_ALLOW_FOREIGN_SOLAR is refused for a run that writes a record: only --prepare-only, which writes none, accepts it
CERTIFY_ALLOW_FOREIGN_SOLAR is refused for a run that writes a record: only --prepare-only, which writes none, accepts it
scratch: true
scratch: true
scratch: false
scratch: false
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
        let cli = Cli::parse_from([
            "solar-certify",
            "run",
            file.to_str().unwrap(),
            "--name",
            "foo_0000abcd",
        ]);
        let Cmd::Run(args) = cli.command else { unreachable!("a run") };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let e = run_prepare(root, &self::env(&vars), &args, &[], &mut out, &mut err).unwrap_err();
        let printed = format!("{}{}", String::from_utf8_lossy(&err), String::from_utf8_lossy(&out));
        // NOTE: the refusal names itself since the solar checks moved to the provenance module.
        let e = e.to_string();
        if e.ends_with("no solar binary at /nonexistent-solar") { Ok(printed) } else { Err(e) }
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

        // CERTIFY_PIN_BASE: one clean inputs commit on the pin, under Certified/foo_0000abcd only.
        std::fs::create_dir_all(upstream.join("Certified/foo_0000abcd")).unwrap();
        std::fs::write(
            upstream.join("Certified/foo_0000abcd/foo_0000abcd.sol"),
            "contract Foo {}\n",
        )
        .unwrap();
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

certify: solidity-lean <pin> + inputs <head> (tree <tree>, Certified/foo_0000abcd only)
== 1. the pinned solidity-lean checkout
provenance: solidity-lean <pin> + inputs <head> (tree <tree>, Certified/foo_0000abcd only)
solidity-lean <head> at <tmp>/upstream
== 2. solar

certify: error: CERTIFY_PIN_BASE 1 is not the pin <pin> of tools/certify/solidity-lean.rev
certify: error: CERTIFY_PIN_BASE needs SOLIDITY_LEAN_DIR
certify: error: <tmp>/upstream is at <head>, not the pinned <pin> (CERTIFY_ALLOW_UNPINNED=1 accepts it)
"#]]
        );
    }

    /// A `CERTIFY_WRAP` that logs its arguments to `log` and exits 42.
    fn logging_wrap(dir: &Path, log: &Path) -> String {
        use std::os::unix::fs::PermissionsExt;
        let wrap = dir.join("wrap");
        std::fs::write(&wrap, format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 42\n", log.display()))
            .unwrap();
        std::fs::set_permissions(&wrap, std::fs::Permissions::from_mode(0o755)).unwrap();
        wrap.display().to_string()
    }

    #[test]
    fn cargo_runs_through_the_wrap() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("wrap.log");
        let wrap = logging_wrap(tmp.path(), &log);
        let e = solar_binary(tmp.path(), &env(&[("CERTIFY_WRAP", &wrap)])).unwrap_err();
        assert_eq!(e.to_string(), "cargo cannot build solar");
        assert_eq!(util::read_to_string(&log).unwrap(), "cargo build --locked -j 2 --bin solar\n");
    }

    #[test]
    fn lean_steps_run_through_the_wrap() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("wrap.log");
        let wrap = logging_wrap(tmp.path(), &log);
        let settings =
            LakeSettings::from_env(|k| (k == "CERTIFY_WRAP").then(|| wrap.clone())).unwrap();
        let lean_dir = tmp.path().join("lean");
        std::fs::create_dir(&lean_dir).unwrap();
        let mut lean =
            run_lake(Path::new("lake"), &lean_dir, &settings, tmp.path().join("lake.log"));
        let step = Step { unit: "build-X".into(), ..Default::default() };
        lean.build_prefix = step_prefix(Path::new("/bin/solar-certify"), &step);
        lean.checker = Some(crate::lake::Checker {
            certify: "/frozen/certify".into(),
            toolchain: "/toolchain".into(),
            watched: Vec::new(),
            fingerprint: String::new(),
        });
        lean.iso = Some(crate::lake::IsoLean { bin: "/sysroot/bin".into(), env: Vec::new() });
        let request = tmp.path().join("run/certify_request.json");
        util::write(&request, include_str!("../tests/fixtures/lake/request.json")).unwrap();
        // Every lake process that builds, the modules step among them, runs through the wrap,
        // once.
        let modules = crate::lake::Lean::modules(&mut lean, &request).unwrap_err().to_string();
        assert!(modules.contains("exit status 42"), "{modules}");
        let build = crate::lake::Lean::build(&mut lean, &["X".into()]).unwrap_err().to_string();
        assert!(build.contains("exit status 42"), "{build}");
        let words = lean.build_invocation("X").argv;
        assert_eq!(words.iter().filter(|w| **w == wrap).count(), 1);
        let logged =
            util::read_to_string(&log).unwrap().replace(tmp.path().to_str().unwrap(), "<tmp>");
        snapbox::assert_data_eq!(
            logged,
            snapbox::str![[r#"
lake env /frozen/certify modules <tmp>/run/certify_request.json
/bin/solar-certify step --unit build-X -- env LEAN_NUM_THREADS=1 /sysroot/bin/lake -KleanMemory=3000 build X

"#]]
        );
    }

    #[test]
    fn skipped_negatives_keep_a_run_below_certified() {
        let lake =
            |f: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lake").join(f);
        let report =
            LeanReport::read(&util::read_to_string(&lake("check_final.json")).unwrap()).unwrap();
        let replay = solar_certify_schema::lean::ReplayReceipt::read(
            &util::read_to_string(&lake("replay_receipt.json")).unwrap(),
        )
        .unwrap();
        let published = run::Published::of_run("r");
        let mut lines = Vec::new();
        for flags in [&[][..], &["--no-negatives"]] {
            let cli = Cli::parse_from([&["solar-certify", "run", "r.sol"][..], flags].concat());
            let Cmd::Run(args) = cli.command else { unreachable!("a run") };
            let caveats = argument_caveats(&args);
            let status = run::decide(Tier::Certified, &report, Some(&replay), &published, &caveats);
            let outcome = outcome_of(status, "r", "certified", "rec", &report, &caveats);
            lines.push(format!(
                "{flags:?}: {caveats:?} {status:?}: {}",
                verdict::verdict(&outcome, &verdict::Names::default()).line
            ));
        }
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
[]: [] Certified: CERTIFIED: r: the requested tier holds (record rec)
["--no-negatives"]: ["negative tests skipped"] Checked: REJECTED: strict tier: r reached none, below the requested tier certified (false: negatives)
"#]]
        );
    }

    #[test]
    fn run_outputs() {
        for p in [
            "Certified/foo/certify_request.json",
            "Certified/foo/certify_request.evm-add-sub.json",
            "Certified/foo/pins.json",
            "Certified/foo/lean_report.json",
            "Certified/foo/replay_receipt.json",
            "Certified/foo/check_final.json",
            "Certified/foo/verdict.json",
            "Certified/foo/MANIFEST.json",
            "Certified/foo/receipts.sha256",
            "Certified/foo/facts/C/interface.json",
            "Certified/foo/admission/certify-1-build-x.json",
            "Certified/foo/foo.sol",
            "Certified/foo/bytecode.hex",
            "Certified/foo/solc_ast.json",
        ] {
            assert!(is_run_output(p), "{p}");
        }
        for p in [
            "Certified/foo/bar.sol",
            "Certified/foo/.sol",
            "Certified/foo/foo.sol.orig",
            "Certified/foo/sub/foo.sol",
            "Certified/foo/sub/bytecode.hex",
            "Certified/foo/certify_request..json",
            "Certified/foo/facts",
            "Certified/Foo/pins.json",
            "Other/foo/pins.json",
            "Certified/foo/sub/pins.json",
        ] {
            assert!(!is_run_output(p), "{p}");
        }
    }

    #[test]
    fn provenance_keeps_a_run_below_certified() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_path = tmp.path().canonicalize().unwrap();
        let (root, lean) = (tmp_path.join("solar"), tmp_path.join("lean"));
        for (dir, files) in [
            (&root, &["tools/certify/pins.json", "crates/a.rs", "README.md"][..]),
            (&lean, &["lakefile.lean", "Certified/foo/foo.sol"]),
        ] {
            std::fs::create_dir_all(dir).unwrap();
            g(dir, &["init", "-q"]);
            for f in files {
                util::write(&dir.join(f), format!("{f}\n")).unwrap();
            }
            g(dir, &["add", "-A"]);
            g(dir, &["commit", "-q", "-m", "c"]);
        }
        let sha = util::sha256_hex(b"solar");
        // What the run writes under Certified/foo is no difference.
        for f in ["options", "certify_request.json", "gen/C/stages.json", "facts/C/x.json"] {
            util::write(&lean.join("Certified/foo").join(f), "out\n").unwrap();
        }
        let lake =
            |f: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lake").join(f);
        let report =
            LeanReport::read(&util::read_to_string(&lake("check_final.json")).unwrap()).unwrap();
        let replay = solar_certify_schema::lean::ReplayReceipt::read(
            &util::read_to_string(&lake("replay_receipt.json")).unwrap(),
        )
        .unwrap();
        let published = run::Published::of_run("r");
        let mut lines = Vec::new();
        let mut case = |what: &str, vars: &[(&str, &str)]| {
            let caveats = provenance_caveats(&root, &lean, &env(vars), &sha).unwrap();
            let status = run::decide(Tier::Certified, &report, Some(&replay), &published, &caveats);
            lines.push(format!("{what}: {status:?} {caveats:?}"));
        };
        case("built by the run", &[]);
        case("built, as recorded", &[("CERTIFY_SOLAR_SHA256", &sha)]);
        case("built, not as recorded", &[("CERTIFY_SOLAR_SHA256", &"0".repeat(64))]);
        case("an external solar", &[("SOLAR", "/opt/solar")]);
        case("an external solar, as recorded", &[("SOLAR", "x"), ("CERTIFY_SOLAR_SHA256", &sha)]);
        case("a kept solar", &[("CERTIFY_SKIP_BUILD", "1")]);
        util::write(&lean.join("Certified/foo/Extra.lean"), "theorem x : True := trivial\n")
            .unwrap();
        case("an untracked Lean file", &[]);
        std::fs::remove_file(lean.join("Certified/foo/Extra.lean")).unwrap();
        util::write(&root.join("crates/a.rs"), "changed\n").unwrap();
        case("a changed compiler source", &[]);
        let head = g(&root, &["rev-parse", "HEAD"]);
        let shown = lines.join("\n").replace(&sha, "<sha>").replace(&head, "<head>");
        snapbox::assert_data_eq!(
            shown,
            snapbox::str![[r#"
built by the run: Certified []
built, as recorded: Certified []
built, not as recorded: Checked ["provenance: the solar this run built has digest <sha>, not the recorded CERTIFY_SOLAR_SHA256"]
an external solar: Checked ["provenance: solar was not built by this run and its digest <sha> is not the recorded CERTIFY_SOLAR_SHA256"]
an external solar, as recorded: Checked ["provenance: solar was not built by this run (its digest <sha> is the runner's recorded CERTIFY_SOLAR_SHA256)"]
a kept solar: Checked ["provenance: solar was not built by this run and its digest <sha> is not the recorded CERTIFY_SOLAR_SHA256"]
an untracked Lean file: Checked ["provenance: the solidity-lean checkout is not its commit: untracked or ignored: Certified/foo/Extra.lean;"]
a changed compiler source: Checked ["provenance: the solar checkout (driver or compiler sources) is not its commit <head>: changed: crates/a.rs;"]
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

    /// The files a run writes under `Certified/NAME/`, its copy of the source and the bytecode pin
    /// among them, leave the solidity-lean checkout its commit; any other file there does not.
    #[test]
    fn a_run_s_own_outputs_keep_the_checkout_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp_path = tmp.path().canonicalize().unwrap();
        let (root, lean) = (tmp_path.join("solar"), tmp_path.join("lean"));
        for (dir, files) in
            [(&root, &["tools/certify/pins.json", "crates/a.rs"][..]), (&lean, &["lakefile.lean"])]
        {
            std::fs::create_dir_all(dir).unwrap();
            g(dir, &["init", "-q"]);
            for f in files {
                util::write(&dir.join(f), format!("{f}\n")).unwrap();
            }
            g(dir, &["add", "-A"]);
            g(dir, &["commit", "-q", "-m", "c"]);
        }
        for f in [
            "foo.sol",
            "bytecode.hex",
            "options",
            "loops",
            "pins.json",
            "solc_ast.json",
            "certify_request.json",
            "certify_request.evm-add-sub.json",
            "lean_report.json",
            "replay_receipt.json",
            "check_final.json",
            "record.json",
            "verdict.json",
            "MANIFEST.json",
            "receipts.sha256",
            ".compile.log",
            "gen/C/stages.json",
            "facts/C/interface.json",
            "admission/certify-1-build-x.json",
        ] {
            util::write(&lean.join("Certified/foo").join(f), "out\n").unwrap();
        }
        let sha = util::sha256_hex(b"solar");
        let caveats = || provenance_caveats(&root, &lean, &env(&[]), &sha).unwrap();
        let mut lines = vec![format!("the run's outputs: {:?}", caveats())];
        for extra in ["Certified/foo/bar.sol", "Certified/foo/sub/bytecode.hex"] {
            util::write(&lean.join(extra), "x\n").unwrap();
            lines.push(format!("{extra}: {:?}", caveats()));
            std::fs::remove_file(lean.join(extra)).unwrap();
        }
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
the run's outputs: []
Certified/foo/bar.sol: ["provenance: the solidity-lean checkout is not its commit: untracked or ignored: Certified/foo/bar.sol;"]
Certified/foo/sub/bytecode.hex: ["provenance: the solidity-lean checkout is not its commit: untracked or ignored: Certified/foo/sub/bytecode.hex;"]
"#]]
        );
    }

    #[test]
    fn spec_verify_paths_reach_the_run() {
        let vars = [
            ("CERTIFY_SPEC_VERIFY_BINARY", "/ro/solar-verify"),
            ("CERTIFY_SPEC_VERIFY_TREE", "/ro/tree"),
            ("UNRELATED", "x"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let env = Env::from_vars(vars);
        snapbox::assert_data_eq!(
            format!("{:?}", env.0),
            snapbox::str![[
                r#"{"CERTIFY_SPEC_VERIFY_BINARY": "/ro/solar-verify", "CERTIFY_SPEC_VERIFY_TREE": "/ro/tree"}"#
            ]]
        );
    }

    #[test]
    fn tiers_as_the_schema_spells_them() {
        for t in TierArg::value_variants() {
            let name = t.to_possible_value().unwrap().get_name().to_string();
            let schema = serde_json::to_value(Tier::from(*t)).unwrap();
            assert_eq!(name, schema.as_str().unwrap());
            assert_eq!(name, tier_name(Tier::from(*t)));
        }
        let parse =
            |tier: &str| Cli::try_parse_from(["solar-certify", "run", "a.sol", "--tier", tier]);
        let Cmd::Run(args) = parse("open_functional").unwrap().command else { unreachable!() };
        assert_eq!(args.tier, TierArg::OpenFunctional);
        let refused = parse("open-functional").unwrap_err().to_string();
        snapbox::assert_data_eq!(
            refused.lines().next().unwrap(),
            snapbox::str!["error: invalid value 'open-functional' for '--tier <TIER>'"]
        );
    }
}
