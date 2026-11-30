//! The command line of `solar-certify`.
//!
//! `solar-certify run FILE.sol [--contract C] [--name NAME] [--loops N] [--tier T] [-- OPTIONS]`
//! runs the steps of `scripts/certify` that come before Lean, in its order and with its messages:
//! the environment and argument checks, the pinned solidity-lean checkout, the solar binary and its
//! provenance, the compile and the export, and the `certify_request` Lean reads. Every refusal
//! prints `certify: error: MESSAGE` and exits with the refusal's status.

use crate::{
    Error, Result, bind, generic, guard,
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
    "CERTIFY_CGROUP_PARENT",
    "SOLC",
];

/// The environment a run sees: the variables of [`ENV_VARS`] that are set. Taken once, so that
/// every check reads the same values and tests pass their own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env(pub BTreeMap<String, String>);

impl Env {
    /// The process's environment, restricted to [`ENV_VARS`].
    pub fn from_process() -> Self {
        Self(
            ENV_VARS
                .iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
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
    /// Checks `tools/certify/pins.json` against the files it is generated from, or regenerates
    /// it from a solidity-lean checkout at the pin.
    /// Runs one step of a run in its own cgroup and sandbox (the driver's own wrapper).
    #[command(hide = true)]
    Step(StepArgs),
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
    /// Stops after the request: prints the PREPARED line, runs no proof.
    #[arg(long)]
    pub prepare_only: bool,
    /// Skips the negative controls.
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
    let root = workspace_root();
    let result = match cli.command {
        Cmd::Run(args) => run_prepare(&root, &env, &args, &command, &mut stdout, &mut stderr),
        Cmd::Step(s) => step_command(&s),
        Cmd::Hold { argv } => step::hold(&argv),
        Cmd::Pins { write } => pins_command(&root, write.as_deref(), &mut stdout),
        Cmd::Bind(args) => bind_command(&root, &env, &args, &mut stderr),
    };
    match result {
        Ok(exit) => ExitCode::from(u8::try_from(exit).unwrap_or(1)),
        Err(e) => {
            // The admission and isolation checks name themselves, as their scripts did.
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
    let jobs = positive(env, "CERTIFY_LAKE_JOBS", 1)?;
    let memory = positive(env, "LEAN_MEMORY", 3000)?;
    // Several Lean processes at once start only when their caps fit the run's cgroup limit.
    crate::resources::Roots::system().admit_jobs(&jobs.to_string(), &memory.to_string())?;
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

/// Builds this checkout's solar with its provenance (`SOLAR_BUILD_PROVENANCE=1`), without which
/// the stage manifest never claims a clean tree.
pub fn build_solar(root: &Path, env: &Env) -> Result<()> {
    let jobs = env.get("CARGO_BUILD_JOBS").unwrap_or("2");
    let status = Command::new("cargo")
        .current_dir(root)
        .env("SOLAR_BUILD_PROVENANCE", "1")
        .args(["build", "--locked", "-j", jobs, "--bin", "solar"])
        .status()
        .map_err(|e| Error::io("running cargo", e))?;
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
        return discover_command(env, d, err);
    }
    let (Some(inventory), Some(report)) = (&args.inventory, &args.report) else {
        return Err(Error::refused("bind: an inventory and --report are required"));
    };
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    let cgroup_parent = env.get("CERTIFY_CGROUP_PARENT").map(str::to_string);
    if cgroup_parent.is_none() && env.in_ci() {
        return Err(Error::refused(
            "bind: CERTIFY_CGROUP_PARENT must name a delegated cgroup in CI",
        ));
    }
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
    let runner = bind::StepRunner {
        cgroup_parent: env.get("CERTIFY_CGROUP_PARENT").map(str::to_string),
        memory_mb: settings.memory_mb,
        admission_dir: args.work.join("admission"),
        sandbox: !args.no_sandbox,
        roots: crate::resources::Roots::system(),
    };
    let compile = bind::Solar::new(args.solar.clone(), runner)?;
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
    };
    if args.work.exists() {
        return Err(Error::refused(format!("{} already exists", args.work.display())));
    }
    util::create_dir(&args.work)?;
    let found = bind::discover::discover(&opts, &compile)?;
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
    let max_rec_depth = match std::fs::read_to_string(dir.join("recdepth")) {
        Ok(d) => Some(run::check_number(&format!("{run_rel}/recdepth"), d.trim_end())?),
        Err(_) => None,
    };

    let _ = writeln!(out, "== 2. solar");
    let (solar_path, commit, solar_caveats) = solar_binary(root, env)?;
    caveats.extend(solar_caveats);
    let _ = writeln!(out, "solar {commit}");

    let _ =
        writeln!(out, "== 3. compile {source_rel} and export its stages ({})", options.join(" "));
    let layout = Layout::default();
    let export = run::compile_and_export(
        &Solar { path: solar_path.clone() },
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
    let envelope = generic::envelope(&facts, &iface, &generic_opts);
    let blocked = match envelope.blocked() {
        Some(b) => Some(b),
        None => generic::bytecode_blocked(&export.bytecode).map_err(Error::refused)?,
    };
    if let Some(blocked) = blocked {
        let outcome = Outcome::Blocked(blocked);
        let names = verdict::Names { name, contract: Some(export.contract), ..Default::default() };
        let verdict = verdict::verdict(&outcome, &names);
        util::write(&dir.join(&layout.verdict), verdict.clone().write())?;
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }
    // The pins travel with the request, so Lean checks the same inputs the driver did.
    let pins_text = util::read_to_string(&root.join(pins::PINS_PATH))?;
    let pins_doc = pins::read_pins(&root.join(pins::PINS_PATH))?;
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
        util::write(&dir.join(&layout.verdict), verdict.clone().write())?;
        let _ = writeln!(out, "{}", verdict.line);
        return Ok(verdict.exit);
    }

    let _ = writeln!(out, "== 4. Lean");
    let settings = LakeSettings::from_env(|k| env.0.get(k).cloned())?;
    let penv = pins::Env::new(env.0.clone());
    if penv.is_one("CERTIFY_CLEAN_BUILD") {
        guard::clean_build(&lean_dir)?;
    }
    caveats.extend(provenance::Caveats::clean_build(&penv));
    let log = lean_dir.join(format!(".lake/certify-{name}.log"));
    // Each module builds through the step wrapper: the read-only home but the package's build,
    // and a child cgroup of CERTIFY_CGROUP_PARENT when the caller delegates one.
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
        };
        let mut argv = settings.wrap.clone();
        argv.push(exe.display().to_string());
        argv.extend(step.args());
        argv
    };
    let mut settings_unwrapped = settings.clone();
    // NOTE: the step prefix already carries CERTIFY_WRAP, so lake's own wrap is left out of builds.
    settings_unwrapped.wrap.clear();
    let mut lean = LakeLean::new(args.lake.clone(), lean_dir.clone(), settings_unwrapped, log);
    lean.replay_receipt = Some(dir.join(&layout.replay));
    let tier = tier_name(request.tier);
    let record_rel = format!("{run_rel}/{}", layout.record);
    let lib = build_dir.join("lib/lean");
    let (mut status, mut outcome, report, replay) =
        match guard::prove_guarded(&mut lean, &request_path, &lib, &prefix) {
            Ok(proved) => {
                let status =
                    run::decide(request.tier, &proved.check_final, Some(&proved.replay), &caveats);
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
    if !args.no_negatives && status != Status::Rejected {
        let _ = writeln!(out, "== 5. negative controls");
        let table_path = lean_dir.join(guard::NEGATIVES_TABLE);
        if table_path.is_file() {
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
    let verdict = verdict::verdict(&outcome, &names(Some(record_rel)));
    let mut receipts = vec![layout.request.clone()];
    if dir.join(&layout.replay).is_file() {
        receipts.push(layout.replay.clone());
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
        solar_sha256: util::sha256_file(&solar_path)?,
        negatives,
        admission: step::admissions(&admission_dir)?,
        receipts,
    };
    run::finish(&dir, &layout, &export, record, verdict.clone(), finish)?;
    let _ = writeln!(out, "{}", verdict.line);
    Ok(verdict.exit)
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
"#]]
        );
        assert_eq!(
            check_env(&env(&[("CERTIFY_WRAP", "slot 4")])).unwrap(),
            ["provenance: the builds ran through CERTIFY_WRAP=slot 4"]
        );
    }
}
