//! The command line of `solar-certify`.
//!
//! `solar-certify run FILE.sol [--contract C] [--name NAME] [--loops N] [--tier T] [-- OPTIONS]`
//! runs the steps of `scripts/certify` that come before Lean, in its order and with its messages:
//! the environment and argument checks, the pinned solidity-lean checkout, the solar binary and its
//! provenance, the compile and the export, and the `certify_request` Lean reads. Every refusal
//! prints `certify: error: MESSAGE` and exits with the refusal's status.

use crate::{
    Error, Result,
    lake::{self, LakeLean, LakeSettings},
    run::{self, Layout, Solar},
    util,
    verdict::{self, Outcome},
};
use clap::{Parser, Subcommand, ValueEnum};
use solar_certify_schema::{
    Body,
    lean::{LeanReport, TheoremStatus},
    request::Tier,
    run::{Code, Status},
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
    };
    match result {
        Ok(exit) => ExitCode::from(u8::try_from(exit).unwrap_or(1)),
        Err(e) => {
            // The admission and isolation checks name themselves, as their scripts did.
            let msg = e.to_string();
            if ["box_admit: ", "lean_iso: ", "guard_build: "].iter().any(|p| msg.starts_with(p)) {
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

/// The pinned solidity-lean commit, from `tools/certify/solidity-lean.rev`.
pub fn pinned_commit(root: &Path) -> Result<String> {
    let pin: String = util::read_to_string(&root.join("tools/certify/solidity-lean.rev"))?
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if pin.len() != 40 || !pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(Error::refused(
            "tools/certify/solidity-lean.rev does not hold a full commit sha",
        ));
    }
    Ok(pin)
}

/// Step 1 for a `SOLIDITY_LEAN_DIR` checkout: it must be at the pin unless
/// `CERTIFY_ALLOW_UNPINNED=1`; returns the checkout and the caveat of an unpinned one.
pub fn checkout(env: &Env, pin: &str) -> Result<(PathBuf, Option<String>)> {
    let Some(dir) = env.get("SOLIDITY_LEAN_DIR") else {
        return Err(Error::refused(
            "no SOLIDITY_LEAN_DIR: a driver-owned checkout is made by scripts/certify",
        ));
    };
    let dir = PathBuf::from(dir);
    let dir = dir.canonicalize().map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
    let (ok, head) = git(&dir, &["rev-parse", "HEAD"])?;
    if !ok {
        return Err(Error::refused(format!("{} is not a git checkout", dir.display())));
    }
    if head == pin {
        return Ok((dir, None));
    }
    if env.get("CERTIFY_ALLOW_UNPINNED") != Some("1") {
        return Err(Error::refused(format!(
            "{} is at {head}, not the pinned {pin} (CERTIFY_ALLOW_UNPINNED=1 accepts it)",
            dir.display()
        )));
    }
    Ok((dir, Some(format!("solidity-lean at {head}, not the pinned {pin}"))))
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
    let pin = pinned_commit(root)?;
    let (lean_dir, caveat) = checkout(env, &pin)?;
    caveats.extend(caveat);
    let run_rel = format!("{examples}/{name}");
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
    let request = run::request(
        &export,
        &run::RequestInputs {
            name: &name,
            module: format!("{examples}.{name}"),
            tier: args.tier.into(),
            source: &source_in_run,
            pins: None,
            heartbeats,
            max_rec_depth,
        },
        &source_bytes,
        &layout,
    );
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
    let log = lean_dir.join(format!(".lake/certify-{name}.log"));
    let mut lean = LakeLean::new(args.lake.clone(), lean_dir.clone(), settings, log);
    lean.replay_receipt = Some(dir.join(&layout.replay));
    let tier = tier_name(request.tier);
    let record_rel = format!("{run_rel}/{}", layout.record);
    let (status, outcome, report, replay) = match lake::prove(&mut lean, &request_path) {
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
    let record = run::record(&request, status, &report, replay, export.manifest_sha256, caveats);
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
        negatives: Vec::new(),
        admission: Vec::new(),
        receipts,
    };
    run::finish(&dir, &layout, &export, record, verdict.clone(), finish)?;
    let _ = writeln!(out, "{}", verdict.line);
    Ok(verdict.exit)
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

    #[test]
    fn commit() {
        let full = "solar 0.3.1\nCommit SHA: 43f3cbb9da114a05fba1ce93bf913514a50d644a\n";
        assert_eq!(solar_commit(full).unwrap(), "43f3cbb9da114a05fba1ce93bf913514a50d644a");
        assert_eq!(solar_commit("0.8.39+commit.43f3cbb9.solar\n").unwrap(), "43f3cbb9");
        assert_eq!(solar_commit("solar 0.3.1\n"), None);
    }
}
