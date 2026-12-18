//! The command line of `solar-certify`.
//!
//! `solar-certify run FILE.sol [--contract C] [--name NAME] [--loops N] [--tier T] [-- OPTIONS]`
//! runs the steps of `scripts/certify` that come before Lean, in its order and with its messages:
//! the environment and argument checks, the pinned solidity-lean checkout, the solar binary and its
//! provenance, the compile and the export, and the `certify_request` Lean reads. Every refusal
//! prints `certify: error: MESSAGE` and exits with the refusal's status.

use crate::{
    Error, Result, bind, closure, generic, guard, inputs,
    lake::{LakeLean, LakeSettings, Log},
    pins, provenance,
    run::{self, Layout, Solar},
    sandbox::{RUN_OUT, RUN_REPLAY},
    solc,
    step::{self, Step},
    store::Store,
    util,
    verdict::{self, Outcome},
};
use clap::{Parser, Subcommand, ValueEnum};
use solar_certify_schema::{
    Body, Kind,
    interface::Interface,
    lean::{LeanReport, TheoremStatus},
    request::{LeanOptions, Tier},
    run::{Code, Status},
    source::SourceFacts,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::Arc,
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
    "CERTIFY_CGROUP_PARENT",
    "SOLC",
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

/// The refusal of `--tier open_functional`.
pub const OPEN_TIER_REFUSED: &str = "--tier open_functional is not supported yet: the driver has no route for a contract that calls out";

/// The tier a run asks for, spelled as the schema's [`Tier`] (`open_functional`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum TierArg {
    /// Equivalence with a gas bound, termination and resources, without a specification.
    Compiled,
    /// Equivalence, termination and the specification.
    Functional,
    /// Equivalence and termination of a contract that calls out; refused, as the driver has no
    /// route for one yet.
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
        /// Run the executable open at this inherited descriptor, the command's program only its
        /// `argv[0]`.
        #[arg(long, value_name = "FD")]
        exec_fd: Option<i32>,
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
    /// Suggests an invariant for a cut computed by Lean, read from stdin. Never a proof.
    InferLoop {
        /// The local z3 executable. Never taken from the input.
        z3: PathBuf,
    },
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
    /// The solar binary every compile runs a read-only copy of.
    #[arg(long, value_name = "PATH", required = true)]
    pub solar: Option<PathBuf>,
    /// The run's directory, which must not exist; default: REPORT with the extension `d`.
    #[arg(long, value_name = "DIR")]
    pub work: Option<PathBuf>,
    /// The Lean toolchain wpgate runs with, an absolute directory, which must be the toolchain
    /// `tools/certify/toolchain.sha256` records; default: the elan toolchain the package's
    /// `lean-toolchain` names.
    #[arg(long, value_name = "DIR")]
    pub lean_toolchain: Option<PathBuf>,
    /// Runs the compiles without the read-only-home sandbox; refused with --wp-dir, since the
    /// Lean check runs only in the sandbox.
    #[arg(long, conflicts_with = "wp_dir")]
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
    /// Refused: discover's probe runs wpgate, which runs only in the read-only-home sandbox.
    #[arg(long, conflicts_with = "wp_dir")]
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
    /// The Lean toolchain wpgate runs with, an absolute directory, which must be the toolchain
    /// `tools/certify/toolchain.sha256` records; default: the elan toolchain the package's
    /// `lean-toolchain` names.
    #[arg(long, value_name = "DIR")]
    pub lean_toolchain: Option<PathBuf>,
}

/// The arguments of `run`.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// The source file.
    #[arg(required_unless_present = "closure")]
    pub file: Option<PathBuf>,
    /// Compiles the frozen source closure in DIR (`closure.json` and `closure/`) instead of one
    /// file: the closure is checked, copied whole into the run (or, when DIR is the run's own
    /// directory, used in place), compiled from its entry, and its digest bound in the request.
    /// Without SOLIDITY_LEAN_DIR, a closure inside the driver's own checkout, which the run
    /// resets, is refused.
    #[arg(long, value_name = "DIR", conflicts_with = "file")]
    pub closure: Option<PathBuf>,
    /// The contract; default: the one contract of FILE (or of the closure's entry) with runtime
    /// code. A closure's contract must be one its entry declares.
    #[arg(long)]
    pub contract: Option<String>,
    /// The run's name, `[a-z][a-z0-9_]*_` and 8 hex digits; default: FILE's stem in lowercase
    /// letters, digits and _, then _ and the first 8 hex digits of its SHA-256 (for a closure, the
    /// entry's stem and the closure's digest).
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
    /// Prepares inputs for the independent translation checker, not a proof or a release.
    /// Requires --tier compiled. Uses private, fresh inputs unless SOLIDITY_LEAN_DIR
    /// explicitly selects a pinned checkout. Never prepares a release verdict.
    #[arg(long, conflicts_with_all = ["prepare_only", "no_negatives", "loops"])]
    pub prepare_translation: bool,
    /// Also bind creation code and comma-separated unsigned decimal ABI words.
    /// Use --init-args= for a zero-argument constructor. Runs no proof or transaction.
    #[arg(long, value_name = "WORDS", require_equals = true, requires = "prepare_translation")]
    pub init_args: Option<String>,
    /// Skips the negative controls, a caveat that keeps the run below CERTIFIED.
    #[arg(long)]
    pub no_negatives: bool,
    /// The lake program.
    #[arg(long, default_value = "lake")]
    pub lake: PathBuf,
    /// solar's options; default: the run's options file, else -Ogas --evm-version osaka.
    #[arg(last = true, allow_hyphen_values = true)]
    pub options: Vec<String>,
    /// Bind a spec_export for this file or exact import closure. Not a proof.
    #[arg(long, value_name = "JSON", requires = "prepare_translation")]
    pub policy: Option<PathBuf>,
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
        Cmd::Hold { exec_fd, argv } => step::hold(exec_fd, &argv),
        Cmd::Pins { write } => pins_command(&root, write.as_deref(), &mut stdout),
        Cmd::Bind(args) => bind_command(&root, &env, &args, &mut stderr),
        Cmd::InferLoop { z3 } => crate::advice::suggest(&z3, std::io::stdin().lock(), &mut stdout),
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

/// Runs git in `dir` on the repository found there and its local objects alone
/// ([`pins::git`]); returns whether it succeeded and its output, trimmed.
fn git(dir: &Path, args: &[&str]) -> Result<(bool, String)> {
    let out = pins::git(dir, args)?;
    Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

/// Step 2: the solar binary (`SOLAR`, else this checkout's `target/debug/solar`, built unless
/// `CERTIFY_SKIP_BUILD`), an ELF executable whose commit's compiler sources are this checkout's
/// committed ones unless `CERTIFY_ALLOW_FOREIGN_SOLAR=1`. Returns the binary, held open from its
/// check, the commit it reports and the caveats.
pub fn solar_binary(root: &Path, env: &Env) -> Result<(util::HeldExe, String, Vec<String>)> {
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
    let exe = provenance::check_solar_binary(&path)?;
    let commit = provenance::solar_commit(&exe, None)?;
    let caveats =
        provenance::check_foreign_solar(root, &path, &commit, &pins::Env::new(env.0.clone()))?
            .into_iter()
            .collect();
    Ok((exe, commit, caveats))
}

/// The run directory's step log, which the driver opens through its held handle.
const RUN_LOG: &str = "lake.log";

/// Whether `path` (relative to the solidity-lean checkout) is a file this driver writes in a
/// run's `Certified/NAME/` besides those `scripts/certify` wrote there
/// ([`provenance::is_generated_output`]): the run's copy of its source `NAME.sol`, the bytecode
/// pin `bytecode.hex`, a closure run's copy of its closure (`closure.json` and the files under
/// `closure/`), the facts, solc's AST, the request and its mutants, the pins, Lean's documents
/// under `out/`, the pinned replay's `replay/`, the step log, the verdict, the receipt manifest
/// and the admissions.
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
        || ["pins.json", "check_final.json", "solc_ast.json", closure::CLOSURE_JSON, RUN_LOG]
            .contains(&file)
        || [layout.facts_dir.as_str(), "admission", closure::CLOSURE_DIR, RUN_OUT, RUN_REPLAY]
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
    caveats.extend(compiler_caveats(root, env, solar_sha)?);
    Ok(caveats)
}

/// Check the compiler even when no Lean checkout participates in preparation.
fn compiler_caveats(root: &Path, env: &Env, solar_sha: &str) -> Result<Vec<String>> {
    let mut caveats = Vec::new();
    caveats.extend(
        provenance::solar_checkout_caveat(root)
            .map_err(|e| Error::refused(format!("clean_tree on the solar checkout fails: {e}")))?,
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

/// `bind`: the binding gate. Prints every reason it fails to `err`; returns the report's exit
/// status.
pub fn bind_command(
    root: &Path,
    env: &Env,
    args: &BindArgs,
    err: &mut dyn std::io::Write,
) -> Result<i32> {
    if let Some(BindAction::Discover(d)) = &args.action {
        return discover_command(root, env, d, err);
    }
    let (Some(inventory), Some(report), Some(solar)) = (&args.inventory, &args.report, &args.solar)
    else {
        return Err(Error::refused("bind: an inventory, --report and --solar are required"));
    };
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    let cgroup_parent = env.get("CERTIFY_CGROUP_PARENT").map(str::to_string);
    let unadmitted = bind_unadmitted(env, &settings);
    // NOTE: every compile and Lean check runs in a directory of its own, so the paths it is given
    // are absolute: a relative one would name another file there.
    let work = absolute_path(&args.work.clone().unwrap_or_else(|| report.with_extension("d")))?;
    let runner = bind::StepRunner {
        cgroup_parent,
        memory_mb: settings.memory_mb.saturating_mul(settings.jobs),
        admission_dir: work.join("admission"),
        sandbox: !args.no_sandbox,
        roots: crate::resources::Roots::system(),
    };
    // NOTE: the run executes only read-only copies of solar, the toolchain and the package's
    // wpgate, in a store beside the run's directory, so what it hashed and checked is what runs.
    let store = work_store(&work)?;
    let compile = bind::Solar::snapshot(&absolute_path(solar)?, &store, runner.clone())?;
    let wpgate = match &args.wp_dir {
        Some(wp_dir) => Some(bind::Wpgate::new(
            &bind_toolchain(root, args.lean_toolchain.as_deref(), wp_dir, &process_var, &store)?,
            wp_dir,
            runner.clone(),
        )?),
        None => None,
    };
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

/// The Lean toolchain of `bind`'s checks: `flag` (`--lean-toolchain`), else the elan toolchain
/// the package at `wp_dir` names under `var`'s `ELAN_HOME` or `HOME` (the process's own, which
/// [`Env`] leaves out), admitted against the checkout's `tools/certify/toolchain.sha256` before
/// any program runs, as a copy in `store`.
pub fn bind_toolchain(
    root: &Path,
    flag: Option<&Path>,
    wp_dir: &Path,
    var: &dyn Fn(&str) -> Option<String>,
    store: &Store,
) -> Result<bind::Toolchain> {
    let dir = match flag {
        Some(dir) => absolute_path(dir)?,
        None => bind::elan_toolchain(var("ELAN_HOME").as_deref(), var("HOME").as_deref(), wp_dir)?,
    };
    bind::Toolchain::admit(&dir, &root.join(crate::pins::TOOLCHAIN_SHA256_PATH), store)
}

/// The store of the run whose directory is `work`, an absolute path: a new directory beside it
/// named after it ([`Store::new_in`]).
pub fn work_store(work: &Path) -> Result<Store> {
    let (Some(parent), Some(name)) = (work.parent(), work.file_name()) else {
        return Err(Error::refused(format!("{} has no parent directory", work.display())));
    };
    Store::new_in(parent, &format!("{}.store", name.to_string_lossy()))
}

/// The process's variable `key`, when set to UTF-8.
fn process_var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// `path` as an absolute path from the current directory, a bare name included: `--solar solar`
/// names the file `solar` here, never a program `PATH` finds, and `--work work` a directory here
/// whatever directory a step runs in.
pub fn absolute_path(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Error::io(format!("resolving {}", path.display()), e))
}

/// `bind discover`: writes the inventory a set of compiles implies; prints what it found.
pub fn discover_command(
    root: &Path,
    env: &Env,
    args: &DiscoverArgs,
    err: &mut dyn std::io::Write,
) -> Result<i32> {
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    if let Some(why) = bind_unadmitted(env, &settings) {
        return Err(Error::refused(format!("bind discover: admission: {why}")));
    }
    // NOTE: every compile runs in its source's root with the paths it is given, so the run's
    // directory is absolute, as `bind`'s is.
    let work = std::path::absolute(&args.work)
        .map_err(|e| Error::io(format!("resolving {}", args.work.display()), e))?;
    if work.exists() {
        return Err(Error::refused(format!("{} already exists", args.work.display())));
    }
    let runner = bind::StepRunner {
        cgroup_parent: env.get("CERTIFY_CGROUP_PARENT").map(str::to_string),
        memory_mb: settings.memory_mb,
        admission_dir: work.join("admission"),
        sandbox: !args.no_sandbox,
        roots: crate::resources::Roots::system(),
    };
    let store = work_store(&work)?;
    let compile = bind::Solar::snapshot(&absolute_path(&args.solar)?, &store, runner.clone())?;
    let toolchain =
        bind_toolchain(root, args.lean_toolchain.as_deref(), &args.wp_dir, &process_var, &store)?;
    let wpgate = bind::Wpgate::new(&toolchain, &args.wp_dir, runner)?;
    let opts = bind::discover::Options {
        jobs: args.jobs.clone(),
        base: args.base.clone(),
        work: work.join("compiles"),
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
    util::create_dir(&work)?;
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

/// What a run compiles: one source file, or a frozen closure's directory with the closure read
/// from it and checked ([`closure::check`]).
enum RunInput {
    File(PathBuf),
    Closure(PathBuf, closure::Closure),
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
    // NOTE: the open tier states a contract that calls out, and the fragment check below refuses
    // every call, so the driver has no route for it yet: the tier is refused, never run as another.
    if args.tier == TierArg::OpenFunctional {
        return Err(Error::refused(OPEN_TIER_REFUSED));
    }
    if args.prepare_translation && args.tier != TierArg::Compiled {
        return Err(Error::refused("--prepare-translation requires --tier compiled"));
    }
    let init_args = args.init_args.as_deref().map(run::constructor_words).transpose()?;
    // Read the chosen policy once. The translation driver pins these bytes independently.
    let policy = args.policy.as_deref().map(util::read).transpose()?;
    let mut caveats = check_env(env)?;
    // The run's input: one source file, or a frozen closure checked whole before anything else.
    let input = match (&args.file, &args.closure) {
        (_, Some(dir)) => {
            if !dir.is_dir() {
                return Err(Error::refused(format!("no such directory {}", dir.display())));
            }
            let dir = dir.canonicalize().map_err(|e| Error::io("reading the closure", e))?;
            let (closure, _) = closure::check(&dir)?;
            RunInput::Closure(dir, closure)
        }
        (Some(file), None) => {
            if !file.is_file() {
                return Err(Error::refused(format!("no such file {}", file.display())));
            }
            RunInput::File(file.canonicalize().map_err(|e| Error::io("reading the source", e))?)
        }
        (None, None) => return Err(Error::refused("name a source file or --closure DIR")),
    };
    let closure = match &input {
        RunInput::Closure(_, c) => Some(c),
        RunInput::File(_) => None,
    };
    let name = match (&args.name, &input) {
        (Some(name), _) => name.clone(),
        (None, RunInput::File(file)) => run::default_name(file)?,
        (None, RunInput::Closure(_, c)) => {
            run::default_closure_name(&c.entry, &c.source_closure_sha256)
        }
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
    let isolated = args.prepare_translation && env.get("SOLIDITY_LEAN_DIR").is_none();
    if isolated {
        for key in ["CERTIFY_PIN_BASE", "CERTIFY_EXAMPLES"] {
            if env.get(key).is_some() {
                return Err(Error::refused(format!(
                    "{key} needs SOLIDITY_LEAN_DIR for translation"
                )));
            }
        }
    }
    let examples = env.get("CERTIFY_EXAMPLES").unwrap_or("Certified");
    // NOTE: without SOLIDITY_LEAN_DIR, step 1 resets the driver's own checkout (`git checkout
    // --force`, then `git clean -fdx`), which deletes an untracked closure in it, such as one an
    // earlier run left under its `Certified/`, before the run reads it again: a closure that
    // overlaps that checkout is refused before the checkout is touched.
    if let RunInput::Closure(dir, _) = &input
        && !isolated
        && env.get("SOLIDITY_LEAN_DIR").is_none()
    {
        let owned = root.join(pins::OWNED_CHECKOUT);
        let owned = owned.canonicalize().unwrap_or(owned);
        if dir.starts_with(&owned) || owned.starts_with(dir.join(closure::CLOSURE_DIR)) {
            return Err(Error::refused(format!(
                "--closure {} overlaps the driver's own solidity-lean checkout {}, which a run without SOLIDITY_LEAN_DIR resets, deleting what it does not track: copy the closure outside it first, or set SOLIDITY_LEAN_DIR",
                dir.display(),
                owned.display()
            )));
        }
    }

    let run_rel = format!("{examples}/{name}");
    // The independent checker needs a data handoff, not a second checkout. Keep
    // the scratch directory alive through both compiles and the request checks.
    // Even concurrent runs of the same name cannot inherit a bytecode pin,
    // options file or source from each other. An explicit checkout still uses
    // the ordinary pin, provenance and confinement checks.
    let scratch;
    let work;
    let (checkout, work_dir) = if isolated {
        let _ = writeln!(out, "== 1. fresh translation inputs");
        let parent = util::confined_dir(root, Path::new(run::RUNS_DIR))?;
        scratch = Store::new_in(parent.path(), "inputs")?;
        work = util::HeldDir::inherited(scratch.fd())?;
        (None, work.path().to_path_buf())
    } else {
        let _ = writeln!(out, "== 1. the pinned solidity-lean checkout");
        let co = pins::checkout(root, Some(&run_rel), &pins::Env::new(env.0.clone()))?;
        for note in &co.notes {
            let _ = writeln!(err, "{note}");
        }
        if let Some(line) = co.provenance_line(&run_rel) {
            let _ = writeln!(out, "{line}");
        }
        caveats.extend(co.caveat());
        let dir = co.dir.clone();
        let _ = writeln!(out, "solidity-lean {} at {}", co.head, dir.display());
        (Some(co), dir)
    };
    // NOTE: the run directory, which holds the run's inputs, is confined to the checkout before
    // anything is written to it, the source copy first: none of its components may be a symbolic
    // link, and it stays open, so every read and write of the inputs goes through the directory
    // that was checked and none lands outside the checkout when it is moved or linked afterwards.
    let held = util::confined_dir(&work_dir, Path::new(&run_rel))?;
    let inputs = held.path();
    // What solar compiles: the run's copy of its source, relative to the checkout, or a closure's
    // entry, relative to the run's copy of the closure (`inputs/closure`), which replaces any
    // closure an earlier run left there. A closure that is already the run's copy (a rerun of an
    // earlier run's directory under its name) is compiled in place, checked again, and a closure
    // inside the run's directory or holding it is refused before anything is removed: replacing
    // the copy would delete or change the very closure being read.
    let source_rel = match &input {
        RunInput::File(file) => {
            let source = inputs.join(format!("{name}.sol"));
            let in_place = source.symlink_metadata().is_ok_and(|m| m.is_file())
                && source.canonicalize().ok().as_deref() == Some(file.as_path());
            if !in_place {
                util::write(&source, util::read(file)?)?;
            }
            format!("{run_rel}/{name}.sol")
        }
        RunInput::Closure(from, c) => {
            let here =
                inputs.canonicalize().map_err(|e| Error::io("reading the run's directory", e))?;
            let copied = if *from == here {
                closure::check(inputs)?.0
            } else if from.starts_with(&here) || here.starts_with(from) {
                return Err(Error::refused(format!(
                    "--closure {} overlaps the run's directory {run_rel}: name another run, or copy the closure elsewhere",
                    from.display()
                )));
            } else {
                closure::remove(inputs)?;
                closure::copy(from, inputs)?
            };
            if copied != *c {
                return Err(Error::refused(format!(
                    "{} changed after it was checked",
                    closure::CLOSURE_JSON
                )));
            }
            c.entry.clone()
        }
    };
    let shown_source = match closure {
        Some(c) => format!("{run_rel}/{}/{}", closure::CLOSURE_DIR, c.entry),
        None => source_rel.clone(),
    };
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
            run::check_options(&format!("{run_rel}/options"), &options)?;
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
        run::check_number(&format!("{run_rel}/loops"), l.strip_suffix('\n').unwrap_or(&l))?;
    }
    let heartbeats = match std::fs::read_to_string(inputs.join("heartbeats")) {
        Ok(h) => run::check_number(&format!("{run_rel}/heartbeats"), h.trim_end())?,
        Err(_) => run::DEFAULT_HEARTBEATS,
    };
    // An empty recdepth raises nothing, as the shell driver's `[[ -z $recdepth ]]` read it; an
    // empty heartbeats is refused, as it was there.
    let max_rec_depth = match std::fs::read_to_string(inputs.join("recdepth")) {
        Ok(d) if d.trim().is_empty() => None,
        Ok(d) => Some(run::check_number(&format!("{run_rel}/recdepth"), d.trim_end())?),
        Err(_) => None,
    };
    // The request's Lean budget, refused before anything is compiled as its reader refuses it.
    LeanOptions::new(heartbeats, max_rec_depth)
        .validate()
        .map_err(|e| Error::refused(format!("{run_rel}/heartbeats or recdepth: {e}")))?;

    let _ = writeln!(out, "== 2. solar");
    let (exe, commit, solar_caveats) = solar_binary(root, env)?;
    caveats.extend(solar_caveats);
    let _ = writeln!(out, "solar {commit}");
    // NOTE: the binary stays open from its check: its commit, its digest and every compile read or
    // run the file opened, which must be unchanged, not even written and put back, at the end.
    let solar = Solar { exe };
    let solar_identity = solar.exe.identity()?;
    let solar_sha256 = solar.exe.sha256()?;
    let solar_sha = solar_sha256.to_string();
    if checkout.is_some() {
        caveats.extend(provenance_caveats(root, &work_dir, env, &solar_sha)?);
    } else {
        caveats.extend(compiler_caveats(root, env, &solar_sha)?);
    }
    let _ = writeln!(out, "solar sha256 {solar_sha}");
    let _ =
        writeln!(out, "== 3. compile {shown_source} and export its stages ({})", options.join(" "));
    let layout = Layout::default();
    // NOTE: everything the run writes from here, the source it compiled, the request, the
    // documents it names and Lean's reports, goes to a fresh directory private to the driver,
    // held open, under the driver's own target/certify/runs, outside the checkout, where no cache
    // cleanup reaches. Each Lean step sees it at the sandbox's fixed path, mounted from its handle,
    // never by its name; the request must still be the bytes the driver wrote, read again through
    // the handle, before it is reported, before PREPARED and before each Lean step.
    let staging = Arc::new(util::private_run_dir(root, Path::new(run::RUNS_DIR), &name)?);
    let dir = staging.path();
    let staged = staging.shown().display();
    // The only directories a Lean step may write in: the rest of the run's directory, the
    // request and the documents it names, is mounted read-only into every step.
    staging.mkdir(RUN_OUT)?;
    staging.mkdir(RUN_REPLAY)?;
    let export = run::compile_and_export(
        &solar,
        &work_dir,
        &run_rel,
        inputs,
        dir,
        &source_rel,
        args.contract.as_deref(),
        &options,
        &layout,
        closure,
        init_args.as_deref(),
        err,
    )?;
    let _ = write!(out, "{}", run::export_summary(&export.manifest));
    // The bytes the stage manifest was checked against, never read again. A closure run stages
    // the whole closure beside the request, copied from the checked copy it compiled, and names
    // its entry there as the source.
    let source_bytes = export.source.clone();
    let source_in_run = match closure {
        Some(c) => {
            if closure::copy(inputs, dir)? != *c {
                return Err(Error::refused(format!(
                    "{} changed after it was checked",
                    closure::CLOSURE_JSON
                )));
            }
            format!("{}/{}", closure::CLOSURE_DIR, c.entry)
        }
        None => format!("{name}.sol"),
    };
    let closure_json_sha256 = match closure {
        Some(_) => Some(util::sha256_file(&dir.join(closure::CLOSURE_JSON))?),
        None => None,
    };
    let source = dir.join(&source_in_run);
    if closure.is_none() {
        util::write(&source, &source_bytes)?;
    } else if util::read(&source)? != source_bytes {
        return Err(Error::refused(format!(
            "the staged {source_in_run} is not the entry the stage manifest binds"
        )));
    }
    // The generic route's envelope, before any build: a source outside the subset, or a runtime
    // bytecode with opcodes outside the fragment, ends the run BLOCKED (exit 3).
    let facts: SourceFacts = read_doc(&dir.join(layout.source_facts(&export.contract)))?;
    let iface: Interface = read_doc(&dir.join(layout.interface(&export.contract)))?;
    // The facts and the interface are the exported contract's, or nothing joins them.
    for (doc, named) in [("source_facts", &facts.contract), ("interface", &iface.contract)] {
        if *named != export.contract {
            return Err(Error::refused(format!(
                "the {doc} document is {named}'s, not the exported contract {}'s",
                export.contract
            )));
        }
    }
    let tier_req: Tier = args.tier.into();
    let generic_opts = generic::Options {
        natspec: matches!(tier_req, Tier::Functional | Tier::Certified),
        lifecycle: tier_req == Tier::Lifecycle,
        invariants: false,
        closure: closure.is_some(),
    };
    let proposal = match (args.prepare_translation, init_args.is_some()) {
        (true, true) => inputs::Proposal::Creation,
        (true, false) => inputs::Proposal::Runtime,
        (false, _) => inputs::Proposal::Ordinary,
    };
    let envelope = generic::envelope_for(
        &facts,
        &iface,
        &generic_opts,
        proposal == inputs::Proposal::Creation,
    );
    let reasons = if args.prepare_translation {
        envelope.blocked_for_translation()
    } else {
        envelope.blocked()
    };
    let mut blocked = match reasons {
        Some(b) => Some(b),
        None => generic::bytecode_blocked(&export.bytecode).map_err(Error::refused)?,
    };
    // The loop checker's certificate, with the gas bound the statement states: a final EVM IR
    // outside its fragment, without a stack bound or with a negative entry height is BLOCKED too
    // (generic.loop_checker_gas).
    let mut asm_doc = None;
    if blocked.is_none() {
        let stages = dir.join(layout.stage_manifest(&export.contract));
        let stages = stages.parent().expect("a file has a parent");
        match inputs::asm_cert_with(dir, stages, proposal)? {
            inputs::Asm::Blocked(b) => blocked = Some(b),
            inputs::Asm::Cert(doc, why) => {
                if let Some(why) = why {
                    let _ = writeln!(out, "asm_cert: no gas bound: {why}");
                }
                asm_doc = Some(doc);
            }
        }
    }
    if let Some(blocked) = blocked {
        let outcome = Outcome::Blocked(blocked);
        let names = verdict::Names { name, contract: Some(export.contract), ..Default::default() };
        let verdict = verdict::verdict(&outcome, &names);
        util::write(&dir.join(&layout.verdict), verdict.clone().try_write()?)?;
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }
    // The routes, before any build: a loop the route cannot place refuses the run.
    let routes = generic::routes(&facts, &iface, &envelope).map_err(Error::refused)?;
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
            source_closure_sha256: closure.map(|c| c.source_closure_sha256),
        },
        &source_bytes,
        &layout,
    );
    // The routes and constructor widths, as the generic route decides them from the facts.
    request.routes = routes;
    request.constructor_widths = generic::constructor_widths(&envelope);
    request.documents.extend(asm_doc);
    if args.prepare_translation {
        request.documents.push(inputs::schedule(&staging, &layout, &export.contract)?);
        if let Some(words) = init_args {
            request.constructor_args = words;
        }
        if let Some(bytes) = policy {
            request.documents.push(inputs::policy(
                &staging,
                &bytes,
                &export.contract,
                util::sha256(&source_bytes),
                closure,
                export.manifest.bytecode.sha256,
            )?);
        }
    }
    // solc's compact AST of the source, from the pinned solc, for Lean's source front end: a run
    // without the pinned solc stops here, before its request.
    // NOTE: solc and the run's Lean toolchain run as copies in a store of the checkout's `.lake`,
    // kept until the run ends, so what the run checked is what runs.
    let lake_dir = work_dir.join(".lake");
    std::fs::create_dir_all(&lake_dir)
        .map_err(|e| Error::io(format!("making {}", lake_dir.display()), e))?;
    let run_store = Store::new_in(&lake_dir, "certify-store")?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let solc_path = env.get("SOLC").map(PathBuf::from);
    let lean_root = checkout.as_ref().map(|co| co.dir.as_path());
    let solc_bin =
        solc::find_solc(solc_path.as_deref(), lean_root, home.as_deref(), &pins_doc.solc)?;
    let out_path = dir.join("solc_ast.json");
    match closure {
        // A closure run's solc_ast carries the listing and every unit, and binds the request's
        // closure digest.
        Some(c) => {
            let (_, doc) = solc::solc_ast_closure(
                &solc_bin,
                &pins_doc.solc,
                &dir.join(closure::CLOSURE_DIR),
                c,
                &source_in_run,
                &out_path,
                &run_store,
            )?;
            doc.check_request(&request).map_err(Error::refused)?;
        }
        None => {
            solc::solc_ast(
                &solc_bin,
                &pins_doc.solc,
                &source,
                &source_in_run,
                &out_path,
                &run_store,
            )?;
        }
    }
    request.documents.push(solar_certify_schema::request::DocumentRef {
        kind: solar_certify_schema::Kind::SolcAst,
        path: "solc_ast.json".into(),
        sha256: util::sha256_file(&out_path)?,
    });
    let (request_path, request_sha256) = run::write_request(dir, &layout, &request)?;
    staging.check_digest(Path::new(&layout.request), &request_sha256)?;
    staging.check_named()?;
    let _ = writeln!(out, "request: {staged}/{}", layout.request);
    let names = |record: Option<String>| verdict::Names {
        name: name.clone(),
        contract: Some(export.contract.clone()),
        record,
        ..Default::default()
    };
    if args.prepare_only || args.prepare_translation {
        let outcome = if args.prepare_translation {
            Outcome::Staged {
                request: format!("{staged}/{}", layout.request),
                digest: request_sha256.to_string(),
            }
        } else {
            let (_, head) = git(&work_dir, &["rev-parse", "HEAD"])?;
            Outcome::Prepared { lean_dir: work_dir.display().to_string(), inputs: head }
        };
        let verdict = verdict::verdict(&outcome, &names(None));
        // PREPARED only once the final checks pass: the request's inputs pass the very check
        // each step's loader makes (run::request_inputs): the request, its source, every
        // document it names and every stage its stage manifest names are still the bytes
        // recorded for them, read through the handle without following a link, and the
        // directory's name still names it. A refused run leaves no verdict that says otherwise.
        run::request_inputs(&staging, Path::new(&layout.request), &request_sha256)?;
        staging.check_named()?;
        util::write(&dir.join(&layout.verdict), verdict.clone().try_write()?)?;
        if args.prepare_translation {
            let input = run::prepared_input(&staging.shown().join(&layout.request), request_sha256)
                .ok_or_else(|| Error::refused("the staged input path is not UTF-8"))?;
            let _ = writeln!(out, "prepared-input: {input}");
        }
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }

    let _ = writeln!(out, "== 4. Lean");
    let co = checkout.ok_or_else(|| Error::refused("no pinned checkout for the proof"))?;
    let lean_dir = co.dir.clone();
    let (_, head) = git(&lean_dir, &["rev-parse", "HEAD"])?;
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
    // The log of every lake process, in the run's directory, opened through its handle.
    let log = Log::Held { dir: staging.clone(), name: RUN_LOG.into() };
    // Each module builds through the step wrapper: the read-only home but the package's build and
    // the run's directory, mounted from the handle it inherits, and a child cgroup of
    // CERTIFY_CGROUP_PARENT when the caller delegates one.
    let exe = std::env::current_exe().map_err(|e| Error::io("finding solar-certify", e))?;
    let build_dir = lean_dir.join(".lake/build");
    let admission_dir = dir.join("admission");
    let _ = std::fs::remove_dir_all(&admission_dir);
    let cgroup_parent = env.get("CERTIFY_CGROUP_PARENT").map(str::to_string);
    let step_memory = settings.memory_mb.saturating_mul(settings.jobs);
    let prefix = |unit: &str| -> Vec<String> {
        let step = Step {
            rw: Some(build_dir.clone()),
            cgroup_parent: cgroup_parent.clone(),
            memory_mb: step_memory,
            unit: unit.to_string(),
            admission: cgroup_parent
                .as_ref()
                .map(|_| admission_dir.join(format!("{}.json", step::cgroup_name(unit)))),
            // The run's directory, a negative control's own while it runs, each build's request
            // and the output directories its steps hold, which the build puts in front of the
            // wrapper's `--` (LakeLean::build_invocation).
            run_fd: None,
            request: None,
            outputs: Vec::new(),
            ..Default::default()
        };
        step_prefix(&exe, &step)
    };
    let mut lean = run_lake(&args.lake, &lean_dir, &settings, log);
    // The kernel replay's step cgroup is made there, as admit.sh replay makes it.
    lean.cgroup_parent = cgroup_parent.clone();
    // The checker: the toolchain tools/certify/toolchain.sha256 records, and the package's certify
    // executable frozen outside its build directory before any module of the run builds.
    let receipts = env
        .get("CERTIFY_RECEIPTS_DIR")
        .map_or_else(|| lean_dir.join(".lake/certify-toolchain"), PathBuf::from);
    let toolchain = provenance::resolve_toolchain(
        &args.lake,
        &lean_dir,
        &root.join(pins::TOOLCHAIN_SHA256_PATH),
        &receipts,
        &run_store,
    )?;
    // Every Lean process a build's lake starts, the checker's build first, runs in a further
    // sandbox where the build directory is read-only but its own outputs (lean_iso.sh's), through
    // the sysroot whose lean it is.
    let iso_bin =
        crate::sandbox::sysroot(&toolchain, &lean_dir.join(".lake/certify-sysroot"), &exe)?;
    lean.iso = Some(crate::lake::IsoLean::new(iso_bin, &toolchain, &build_dir));
    lean.freeze_checker(&toolchain, vec![exe.clone()])?;
    // The replay writes its receipt in the run's out directory; the driver keeps the bytes it read
    // and checked there as the run's receipt.
    let replay_out = dir.join(RUN_OUT).join(&layout.replay);
    lean.replay_receipt = Some(replay_out.clone());
    lean.staging = Some(staging.clone());
    lean.expect(&request_path, request_sha256);
    let tier = tier_name(request.tier);
    let record_rel = format!("{staged}/{}", layout.record);
    let lib = build_dir.join("lib/lean");
    let published = run::Published::of_run(&request.name);
    // The library modules the run may import, each with its source's SHA-256 at the pin.
    let imports = guard::RunImports::read(&root.join(guard::RUN_IMPORTS_PATH), &co.pin)?;
    let proved =
        guard::prove_guarded(&mut lean, &request_path, &lib, &prefix, &published, &imports);
    let (mut status, mut outcome, report, replay, positive) = match proved {
        Ok((proved, positive)) => {
            let replay = Some(&proved.replay);
            let status =
                run::decide(request.tier, &proved.check_final, replay, &published, &caveats);
            let outcome =
                outcome_of(status, &name, &tier, &record_rel, &proved.check_final, &caveats);
            (status, outcome, proved.check_final, Some(proved.replay), Some(positive))
        }
        Err(Error::Refused { message, .. } | Error::NotChecked(message)) => {
            let report = LeanReport {
                module: request.module.clone(),
                tool: "solar-certify".into(),
                theorems: Vec::new(),
                probes: BTreeMap::new(),
                capabilities: Vec::new(),
            };
            (Status::Rejected, Outcome::Rejected(message), report, None, None)
        }
        Err(e) => return Err(e),
    };

    // The negative controls: each mutant of the run's stages through Lean in its own directory,
    // passed when a report refuses it with the class solidity-lean's table expects
    // (negatives::Table::read_lean, guard::run_controls).
    let mut negatives = Vec::new();
    if status != Status::Rejected {
        let _ = writeln!(out, "== 5. negative controls");
        let failed = if args.no_negatives {
            // The caveat is the run's already (argument_caveats).
            let _ = writeln!(out, "skipped (--no-negatives)");
            negatives.push(guard::NEGATIVES_SKIPPED.to_string());
            None
        } else {
            let table = crate::negatives::Table::read_lean(&lean_dir)?;
            guard::remove_negative_modules(&lean_dir, &request.name)?;
            let manifest_doc = request
                .documents
                .iter()
                .find(|d| d.kind == Kind::StageManifest)
                .ok_or_else(|| Error::Other("the request names no stage manifest".into()))?;
            let manifest_path = dir.join(&manifest_doc.path);
            let stages_dir = manifest_path.parent().unwrap_or(dir);
            // NOTE: a run whose mutants cannot be written (no mutation has a site) ran no
            // control: it stays below CERTIFIED rather than failing. A closure run's mutants each
            // carry the whole closure (negatives::write_mutant).
            match guard::write_mutants(dir, stages_dir, &export.manifest, &request, &table) {
                Ok(mutants) => {
                    for line in mutants.skipped_lines() {
                        let _ = writeln!(out, "{line}");
                        negatives.push(line);
                    }
                    let positive = positive.as_ref().ok_or_else(|| {
                        Error::Other("negative controls run only after a positive run".into())
                    })?;
                    let controls =
                        guard::run_controls(&mut lean, &mutants.written, &lib, &prefix, positive)?;
                    for c in &controls {
                        let _ = writeln!(out, "{}", c.line());
                        negatives.push(c.line());
                    }
                    guard::controls_verdict(&mutants, &controls).err()
                }
                Err(e) => Some(e.to_string()),
            }
        };
        if let Some(why) = failed {
            let caveat = format!("negatives: {why}");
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
        options: options.clone(),
        // The path find_solc checked against the pin, whose checked copy solc_ast ran.
        solc: (
            pins_doc.solc.version.clone(),
            solc_bin.display().to_string(),
            pins_doc.solc.sha256.to_string(),
        ),
    }));
    let verdict = verdict::verdict(&outcome, &names(Some(record_rel)));
    // The request and every document it names, the pins and solc's AST among them.
    let mut receipts = run::request_receipts(&layout.request, request_sha256, &request);
    // A closure run's listing and frozen files, which Lean read beside the request.
    if let (Some(c), Some(json)) = (closure, closure_json_sha256) {
        receipts.push((closure::CLOSURE_JSON.to_string(), json));
        for s in &c.sources {
            receipts.push((format!("{}/{}", closure::CLOSURE_DIR, s.path), s.sha256));
        }
    }
    if record.replay.is_some()
        && let Some(bytes) = lean.output(&replay_out)
    {
        util::write(&dir.join(&layout.replay), bytes)?;
        receipts.push((layout.replay.clone(), util::sha256(bytes)));
    }
    if solar.exe.identity()? != solar_identity {
        return Err(Error::refused(format!(
            "solar binary {} changed during the run",
            solar.exe.path().display()
        )));
    }
    let (clean, _) = git(root, &["diff", "--quiet", "--ignore-submodules=all", "HEAD", "--"])?;
    let clean = clean && pins::submodule_problems(root)?.is_empty();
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
        source_sha256: util::sha256(&source_bytes),
        compiler: export.manifest.compiler.version.clone(),
        solar_sha256,
        negatives,
        admission: step::admissions(&admission_dir)?,
        receipts,
    };
    run::finish(dir, Some(&staging), &layout, &export, record, verdict.clone(), finish)?;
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
pub fn run_lake(lake: &Path, lean_dir: &Path, settings: &LakeSettings, log: Log) -> LakeLean {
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
    /// The one writable directory of the read-only home.
    #[arg(long)]
    pub rw: Option<PathBuf>,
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
    /// The inherited descriptor of the run's directory, whose request's inputs the sandbox copies
    /// to its run path.
    #[arg(long, requires = "rw")]
    pub run_fd: Option<i32>,
    /// The request, below the run's directory.
    #[arg(long, requires_all = ["run_fd", "request_sha256"])]
    pub request: Option<PathBuf>,
    /// The request's SHA-256.
    #[arg(long, requires = "request")]
    pub request_sha256: Option<String>,
    /// A directory of the run's the step writes, as NAME=FD, FD its inherited descriptor.
    #[arg(long, requires = "run_fd")]
    pub output: Vec<String>,
    /// The command.
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// `step`: runs the command as [`step::run`] does and exits with its status; a refusal of the
/// wrapper's own exits with [`step::REFUSED`].
pub fn step_command(args: &StepArgs) -> Result<i32> {
    let refused = |e: Error| Error::Refused { message: e.to_string(), exit: step::REFUSED };
    let request = match (&args.request, &args.request_sha256) {
        (Some(rel), Some(hex)) => {
            let sha256 = hex.parse().map_err(|e| refused(Error::refused(format!("step: {e}"))))?;
            Some((rel.clone(), sha256))
        }
        _ => None,
    };
    let outputs = args
        .output
        .iter()
        .map(|o| match o.split_once('=').map(|(n, fd)| (n, fd.parse())) {
            Some((name, Ok(fd))) => Ok((name.to_string(), fd)),
            _ => Err(refused(Error::refused(format!("step: --output {o} is not NAME=FD")))),
        })
        .collect::<Result<Vec<_>>>()?;
    let step = Step {
        rw: args.rw.clone(),
        cgroup_parent: args.cgroup_parent.clone(),
        memory_mb: args.memory_mb,
        unit: args.unit.clone(),
        admission: args.admission.clone(),
        run_fd: args.run_fd,
        request,
        outputs,
        ..Default::default()
    };
    step::run(&step, &crate::resources::Roots::system(), &args.command).map_err(refused)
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
        util::write(&path, pins::write_pins(&generated)?)?;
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
    fn creation_requires_explicit_translation_preparation() {
        let run = ["solar-certify", "run", "input.sol", "--tier", "compiled"];
        for (flag, expected) in [("--init-args=", ""), ("--init-args=4,12", "4,12")] {
            assert!(Cli::try_parse_from(run.into_iter().chain([flag])).is_err());
            let Cmd::Run(args) =
                Cli::parse_from(run.into_iter().chain(["--prepare-translation", flag])).command
            else {
                unreachable!("a run")
            };
            assert_eq!(args.init_args.as_deref(), Some(expected));
        }
    }

    #[test]
    fn translation_input_does_not_request_a_proof() {
        let tmp = tempfile::tempdir().unwrap();
        let opt = ["solar-certify", "run", "foo.sol", "--prepare-translation"];
        for conflict in [&["--prepare-only"][..], &["--loops", "2"], &["--no-negatives"]] {
            assert!(Cli::try_parse_from(opt.iter().chain(conflict)).is_err());
        }
        let Cmd::Run(args) = Cli::parse_from(opt).command else { unreachable!("a run") };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let e = run_prepare(tmp.path(), &env(&[]), &args, &[], &mut out, &mut err).unwrap_err();
        assert_eq!(e.to_string(), "--prepare-translation requires --tier compiled");
        assert!(out.is_empty() && err.is_empty());
    }

    #[test]
    fn translation_stages_without_resetting_a_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("foo.sol");
        let owned = root.join(pins::OWNED_CHECKOUT);
        let old = owned.join("Certified/foo_0000abcd");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(&file, "contract Foo {}\n").unwrap();
        std::fs::write(old.join("options"), "--invalid\n").unwrap();
        let Cmd::Run(args) = Cli::parse_from([
            "solar-certify",
            "run",
            file.to_str().unwrap(),
            "--name",
            "foo_0000abcd",
            "--tier",
            "compiled",
            "--prepare-translation",
        ])
        .command
        else {
            unreachable!("a run")
        };
        // There is no git checkout or pins file. Reach the compiler check
        // without reading the unrelated options file, even on a second run.
        let failure = |vars: Env| {
            run_prepare(root, &vars, &args, &[], &mut Vec::new(), &mut Vec::new())
                .unwrap_err()
                .to_string()
        };
        for _ in 0..2 {
            let e = failure(env(&[("SOLAR", "/nonexistent-solar")]));
            assert_eq!(e, "certify: error: no solar binary at /nonexistent-solar");
            assert_eq!(std::fs::read_dir(root.join(run::RUNS_DIR)).unwrap().count(), 0);
            assert_eq!(std::fs::read_to_string(old.join("options")).unwrap(), "--invalid\n");
            assert_eq!(std::fs::read_dir(&old).unwrap().count(), 1);
        }
        for key in ["CERTIFY_PIN_BASE", "CERTIFY_EXAMPLES"] {
            let e = failure(env(&[(key, "pinned")]));
            assert_eq!(e, format!("{key} needs SOLIDITY_LEAN_DIR for translation"));
        }
    }

    #[test]
    fn the_open_tier_is_refused_before_any_step() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("foo.sol");
        std::fs::write(&file, "contract Foo {}\n").unwrap();
        let file = file.to_str().unwrap();
        for extra in [&[][..], &["--prepare-only"][..]] {
            let mut argv = vec!["solar-certify", "run", file, "--tier", "open_functional"];
            argv.extend_from_slice(extra);
            let Cmd::Run(args) = Cli::parse_from(argv).command else { unreachable!("a run") };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let e = run_prepare(tmp.path(), &env(&[]), &args, &[], &mut out, &mut err).unwrap_err();
            assert_eq!(e.to_string(), OPEN_TIER_REFUSED);
            assert!(out.is_empty() && err.is_empty(), "printed before the refusal");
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

    /// A run directory, or a directory above it, linked outside the checkout is refused before
    /// anything is written, the source copy first.
    #[test]
    fn a_run_directory_linked_outside_the_checkout_is_refused() {
        for link in ["Certified", "Certified/foo_0000abcd"] {
            let tmp = tempfile::tempdir().unwrap();
            let tmp_path = tmp.path().canonicalize().unwrap();
            let (root, upstream, outside) =
                (tmp_path.join("root"), tmp_path.join("upstream"), tmp_path.join("outside"));
            std::fs::create_dir_all(&outside).unwrap();
            let at = upstream.join(link);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &at).unwrap();
            g(&upstream, &["init", "-q"]);
            std::fs::write(upstream.join("lakefile.lean"), "base\n").unwrap();
            g(&upstream, &["add", "-A"]);
            g(&upstream, &["commit", "-q", "-m", "base"]);
            let pin = g(&upstream, &["rev-parse", "HEAD"]);
            std::fs::create_dir_all(root.join("tools/certify")).unwrap();
            std::fs::write(root.join(pins::REV_PATH), format!("{pin}\n")).unwrap();
            let file = tmp_path.join("foo.sol");
            std::fs::write(&file, "contract Foo {}\n").unwrap();
            let e = step_one(&root, &file, &[("SOLIDITY_LEAN_DIR", upstream.to_str().unwrap())])
                .unwrap_err();
            assert_eq!(
                e.replace(tmp_path.to_str().unwrap(), "<tmp>"),
                format!(
                    "<tmp>/upstream/{link} is a symbolic link or not a directory: a run's directories must be plain directories of the checkout"
                )
            );
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "{link}: wrote outside");
        }
    }

    /// A `CERTIFY_WRAP` that logs its arguments to `log` and exits 42.
    fn logging_wrap(dir: &Path, log: &Path) -> String {
        let wrap = dir.join("wrap");
        let text = dir.join("wrap.txt");
        std::fs::write(&text, format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 42\n", log.display()))
            .unwrap();
        // NOTE: copied by another process, so that no descriptor of this one, which a test
        // forking at the same time would inherit, ever holds the script open for writing; one
        // that did would fail its exec with ETXTBSY.
        let copied = Command::new("install").args(["-m", "755"]).arg(&text).arg(&wrap).status();
        assert!(copied.unwrap().success());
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
            run_lake(Path::new("lake"), &lean_dir, &settings, tmp.path().join("lake.log").into());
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
            "Certified/foo/out/lean_report.json",
            "Certified/foo/out/check_final.json",
            "Certified/foo/replay/.lake/build/x.olean",
            "Certified/foo/lake.log",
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
            "Certified/foo/closure.json",
            "Certified/foo/closure/Entry.sol",
            "Certified/foo/closure/lib/Lib.sol",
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
            "Certified/foo/out",
            "Certified/foo/replay/",
            "Certified/foo/sub/lake.log",
            "Certified/Foo/pins.json",
            "Other/foo/pins.json",
            "Certified/foo/sub/pins.json",
            "Certified/foo/closure",
            "Certified/foo/closure/",
            "Certified/foo/sub/closure.json",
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
            "out/lean_report.json",
            "out/replay_receipt.json",
            "out/check_final.json",
            "replay/.lake/build/x.olean",
            "lake.log",
            "replay_receipt.json",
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

    /// A bind run's programs and directories are absolute, as the steps that run in other
    /// directories need, bare names included.
    #[test]
    fn bind_paths_are_absolute() {
        let cwd = std::env::current_dir().unwrap();
        let shown: Vec<String> =
            ["solar", "work", "../target/debug/solar", "./wpg", "work/run", "/abs/x"]
                .iter()
                .map(|p| {
                    let a = absolute_path(Path::new(p)).unwrap();
                    format!(
                        "{p}: {}",
                        a.display().to_string().replace(cwd.to_str().unwrap(), "<cwd>")
                    )
                })
                .collect();
        snapbox::assert_data_eq!(
            shown.join("\n"),
            snapbox::str![[r#"
solar: <cwd>/solar
work: <cwd>/work
../target/debug/solar: <cwd>/../target/debug/solar
./wpg: <cwd>/wpg
work/run: <cwd>/work/run
/abs/x: /abs/x
"#]]
        );
    }

    /// `--no-sandbox` is refused as the arguments are parsed whenever a Lean check runs: wpgate
    /// runs only in the sandbox, so `bind` with `--wp-dir` and every `bind discover` refuse it,
    /// and only a `bind` without a checker runs its compiles without the sandbox.
    #[test]
    fn no_sandbox_is_refused_with_a_lean_check() {
        let bind = ["solar-certify", "bind", "inv.json", "--report", "r.json", "--solar", "s"];
        let bind = |extra: &[&str]| {
            Cli::try_parse_from(bind.iter().chain(["--inventory-sha256", "0"].iter()).chain(extra))
        };
        let discover = |extra: &[&str]| {
            let argv = [
                "solar-certify",
                "bind",
                "discover",
                "--jobs",
                "j.json",
                "--solar",
                "s",
                "--base",
                "b",
                "--work",
                "w",
                "--out",
                "b/i.json",
                "--base-commit",
                "c",
                "--checker-repository",
                "r",
                "--checker-commit",
                "c",
            ];
            Cli::try_parse_from(argv.iter().chain(extra))
        };
        let first_line = |e: clap::Error| e.to_string().lines().next().unwrap().to_string();
        let Cmd::Bind(args) = bind(&["--no-sandbox"]).unwrap().command else { unreachable!() };
        assert!(args.no_sandbox && args.wp_dir.is_none());
        assert!(bind(&["--wp-dir", "wpg"]).is_ok());
        assert!(discover(&["--wp-dir", "wpg"]).is_ok());
        let refused = [
            first_line(bind(&["--wp-dir", "wpg", "--no-sandbox"]).unwrap_err()),
            first_line(bind(&["--no-sandbox", "--wp-dir", "wpg"]).unwrap_err()),
            first_line(discover(&["--wp-dir", "wpg", "--no-sandbox"]).unwrap_err()),
            first_line(discover(&["--no-sandbox"]).unwrap_err()),
        ];
        snapbox::assert_data_eq!(
            refused.join("\n"),
            snapbox::str![[r#"
error: the argument '--wp-dir <DIR>' cannot be used with '--no-sandbox'
error: the argument '--no-sandbox' cannot be used with '--wp-dir <DIR>'
error: the argument '--wp-dir <DIR>' cannot be used with '--no-sandbox'
error: the following required argument was not provided: wp_dir
"#]]
        );
    }

    /// Without SOLIDITY_LEAN_DIR, a closure an earlier run left in the driver's own checkout is
    /// refused before step 1 resets that checkout, and survives: its listing and files are as they
    /// were, under the run's own name as under another.
    #[test]
    fn a_closure_in_the_owned_checkout_survives() {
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
        let owned = root.join(pins::OWNED_CHECKOUT);
        std::fs::create_dir_all(owned.parent().unwrap()).unwrap();
        g(&tmp_path, &["clone", "-q", upstream.to_str().unwrap(), owned.to_str().unwrap()]);

        let text = "contract E {}\n";
        let sources = vec![solar_certify_schema::manifest::SourceFile {
            path: "Entry.sol".into(),
            sha256: util::sha256(text.as_bytes()),
        }];
        let listing = closure::Closure {
            entry: "Entry.sol".into(),
            source_closure_sha256: solar_certify_schema::manifest::closure_sha256(&sources, &[])
                .unwrap(),
            sources,
            remappings: vec![],
        };
        let name = run::default_closure_name(&listing.entry, &listing.source_closure_sha256);
        let dir = owned.join("Certified").join(&name);
        util::write(&dir.join("closure/Entry.sol"), text).unwrap();
        util::write(&dir.join(closure::CLOSURE_JSON), listing.write()).unwrap();
        let (json, entry) = (
            std::fs::read(dir.join("closure.json")).unwrap(),
            std::fs::read(dir.join("closure/Entry.sol")).unwrap(),
        );

        for named in [None, Some("other_0000abcd")] {
            let mut argv = vec!["solar-certify", "run", "--closure", dir.to_str().unwrap()];
            argv.extend(named.iter().flat_map(|n| ["--name", *n]));
            let Cmd::Run(args) = Cli::parse_from(argv).command else { unreachable!("a run") };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let vars = env(&[("SOLAR", "/nonexistent-solar")]);
            let e = run_prepare(&root, &vars, &args, &[], &mut out, &mut err).unwrap_err();
            assert_eq!(
                e.to_string().replace(tmp_path.to_str().unwrap(), "<tmp>"),
                format!(
                    "--closure <tmp>/root/target/certify/solidity-lean/Certified/{name} overlaps the driver's own solidity-lean checkout <tmp>/root/target/certify/solidity-lean, which a run without SOLIDITY_LEAN_DIR resets, deleting what it does not track: copy the closure outside it first, or set SOLIDITY_LEAN_DIR"
                )
            );
            assert!(out.is_empty() && err.is_empty(), "step 1 began");
            assert_eq!(closure::check(&dir).unwrap().0, listing);
            assert_eq!(std::fs::read(dir.join("closure.json")).unwrap(), json);
            assert_eq!(std::fs::read(dir.join("closure/Entry.sol")).unwrap(), entry);
        }
    }

    #[test]
    fn policy_requires_translation_mode() {
        let run = ["solar-certify", "run", "--policy", "rules.json"];
        assert!(Cli::try_parse_from(run.into_iter().chain(["A.sol"])).is_err());
        assert!(
            Cli::try_parse_from(run.into_iter().chain([
                "--closure",
                "src",
                "--prepare-translation"
            ]))
            .is_ok()
        );
        let Cmd::Run(args) = Cli::parse_from(run.into_iter().chain([
            "A.sol",
            "--prepare-translation",
            "--tier",
            "compiled",
            "--init-args=1",
        ]))
        .command
        else {
            unreachable!("a run")
        };
        assert_eq!(args.policy.as_deref(), Some(Path::new("rules.json")));
        assert_eq!(args.init_args.as_deref(), Some("1"));
    }
}
