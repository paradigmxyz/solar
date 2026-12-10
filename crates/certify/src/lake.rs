//! Lean, run through lake: the module list a request needs, their builds, the kernel replay of
//! the published theorem's closure and the final check.
//!
//! The driver reads Lean's answers only from schema documents ([`LeanReport`],
//! [`ReplayReceipt`]), never from what Lean prints. The Lean side provides, CERTIFY being the
//! frozen copy of solidity-lean's certify executable (`.lake/certify-tool/certify`, by absolute
//! path):
//!
//! - `lake env CERTIFY modules REQUEST`: writes the run's thin modules and a `lean_report` at the
//!   request's `report` path, whose `modules` probe is the ordered list of modules to build;
//! - `lake build LIBRARY`, once per module outside the run that the modules of that list import
//!   ([library_imports]), each listed with its source's SHA-256 at the pin
//!   ([crate::guard::RunImports]), before them and through the step wrapper as they are;
//! - `lake build MODULE`, once per module of that list, one module at a time;
//! - `lake env CERTIFY replay REQUEST --memory MB --shards N --toolchain DIR --document OUT`:
//!   writes a `replay_receipt`;
//! - `lake env CERTIFY check-final REQUEST PROOF_MODULE HEX --report OUT`: writes the final check's
//!   `lean_report` ([FinalArgs]).
//!
//! Each argv is one the pinned checkout's command line parses (`Certify/Cli.lean`,
//! `Certify/Modules.lean`, `Certify/Audit/Replay.lean`, `Certify/Audit/CheckFinal.lean`);
//! the tests check them against the copy of those lines in `tests/fixtures/lake/lean_cli.txt`.
//!
//! The certify executable is never the one in the package's build directory, which a proof's
//! build can write: [`LakeLean::freeze_checker`] builds it from the pinned checkout before any
//! module of the run, keeps a copy outside the build directory and fingerprints it with the
//! digest-checked toolchain and the driver, and the steps run that copy by absolute path under
//! `lake env` (`scripts/certify`'s `build_certify_tool` and `resolve_toolchain`). The replay
//! gets the toolchain by `--toolchain`; after the builds the fingerprint must be unchanged and
//! no package may have a `.lake/build/bin` lake env would put first on `PATH`.
//!
//! [`Lean`] is that interface; [`LakeLean`] runs it, and [`prove`] runs the whole sequence and
//! checks what came back.
//!
//! The environment is read as the shell driver read it ([`LakeSettings::from_env`]):
//! `LEAN_MEMORY` (MB per Lean process, default 3000), `LEAN_NUM_THREADS` (threads per Lean
//! process, default 1), `CERTIFY_LAKE_JOBS` (Lean processes one lake build runs at once, default
//! 1: lake's scheduler runs on Lean's task pool, so each build gets `LEAN_NUM_THREADS` set to it,
//! and the Lean processes it starts get the per-process count back through
//! `CERTIFY_LEAN_THREADS`), `CERTIFY_REPLAY_MEMORY` and `CERTIFY_REPLAY_SHARDS` (the kernel
//! replay's cap per process, default `LEAN_MEMORY`, and its process count, default 1), and
//! `CERTIFY_WRAP`, a command prefix (such as a job slot limiter) for the lake processes that
//! build, split on blanks as the shell's `read -a` splits its first line. The final check and the
//! kernel replay never run through `CERTIFY_WRAP`, and a run with one set says so
//! ([`LakeSettings::wrap_caveat`]).

use crate::{
    Error, Result, negatives,
    resources::{Roots, StepCgroup},
    run::{self, Published},
    sandbox::{self, RUN_MOUNT, RUN_OUTPUTS, SandboxConfig},
    step,
    util::{self, HeldDir},
};
use solar_certify_schema::{
    Body, Kind, Sha256,
    lean::{LeanReport, ReplayReceipt, TheoremStatus},
    manifest::StageManifest,
    request::{CertifyRequest, Tier},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::{File, OpenOptions},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{fs::OpenOptionsExt, process::CommandExt},
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

/// What the driver asks of Lean. Every answer is a schema document Lean wrote, never its output.
pub trait Lean {
    /// Writes the request's thin modules and returns the `lean_report` whose `modules` probe
    /// lists the modules to build, in order.
    fn modules(&mut self, request: &Path) -> Result<LeanReport>;

    /// Builds the modules, one at a time, in order; refused at the first that does not check
    /// ([Error::NotChecked]), or that anything else stops ([Error::Refused]).
    fn build(&mut self, modules: &[String]) -> Result<()>;

    /// Replays the published theorem's whole closure in the kernel and returns the receipt.
    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt>;

    /// Checks the published statement against the compiled environments and returns the
    /// checker's `lean_report`.
    fn check_final(&mut self, request: &Path) -> Result<LeanReport>;
}

/// The Lean resource settings of a run, from the environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LakeSettings {
    /// `LEAN_MEMORY`: the cap of each Lean process, in MB.
    pub memory_mb: u64,
    /// `LEAN_NUM_THREADS`: the threads of each Lean process, as given.
    pub threads: String,
    /// `CERTIFY_LAKE_JOBS`: the Lean processes one lake build runs at once.
    pub jobs: u64,
    /// `CERTIFY_REPLAY_MEMORY`: the cap of each kernel replay process, in MB.
    pub replay_memory_mb: u64,
    /// `CERTIFY_REPLAY_SHARDS`: the kernel replay's processes.
    pub replay_shards: u64,
    /// `CERTIFY_WRAP` as it was set.
    pub wrap_raw: String,
    /// `CERTIFY_WRAP`'s words: the prefix of every lake process that builds.
    pub wrap: Vec<String>,
}

impl Default for LakeSettings {
    fn default() -> Self {
        Self {
            memory_mb: 3000,
            threads: "1".into(),
            jobs: 1,
            replay_memory_mb: 3000,
            replay_shards: 1,
            wrap_raw: String::new(),
            wrap: Vec::new(),
        }
    }
}

/// A positive decimal integer (`^[1-9][0-9]*$`), or none.
fn positive(s: &str) -> Option<u64> {
    if s.is_empty() || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl LakeSettings {
    /// The settings `get` (an environment lookup) gives; an unset or empty variable takes its
    /// default. Refused, with the shell driver's words, when a count is not a positive integer.
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let var = |name: &str, default: &str| {
            get(name).filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
        };
        let threads = var("LEAN_NUM_THREADS", "1");
        let jobs = positive(&var("CERTIFY_LAKE_JOBS", "1"))
            .ok_or_else(|| Error::refused("CERTIFY_LAKE_JOBS must be a positive integer"))?;
        let memory = var("LEAN_MEMORY", "3000");
        let memory_mb = positive(&memory)
            .ok_or_else(|| Error::refused("LEAN_MEMORY must be a positive integer"))?;
        let replay_memory_mb = positive(&var("CERTIFY_REPLAY_MEMORY", &memory))
            .ok_or_else(|| Error::refused("CERTIFY_REPLAY_MEMORY must be a positive integer"))?;
        let shards = var("CERTIFY_REPLAY_SHARDS", "1");
        let replay_shards = positive(&shards).ok_or_else(|| {
            Error::refused(format!("CERTIFY_REPLAY_SHARDS is not a positive number: {shards}"))
        })?;
        let wrap_raw = get("CERTIFY_WRAP").unwrap_or_default();
        let wrap = split_wrap(&wrap_raw);
        Ok(Self { memory_mb, threads, jobs, replay_memory_mb, replay_shards, wrap_raw, wrap })
    }

    /// The settings of this process's environment.
    pub fn from_process_env() -> Result<Self> {
        Self::from_env(|name| std::env::var(name).ok())
    }

    /// The caveat a run whose builds ran through `CERTIFY_WRAP` records.
    pub fn wrap_caveat(&self) -> Option<String> {
        (!self.wrap_raw.is_empty())
            .then(|| format!("provenance: the builds ran through CERTIFY_WRAP={}", self.wrap_raw))
    }

    /// The variables every lake process gets.
    pub fn env(&self) -> Vec<(String, String)> {
        vec![
            ("LEAN_NUM_THREADS".into(), self.threads.clone()),
            ("CERTIFY_LAKE_JOBS".into(), self.jobs.to_string()),
            ("CERTIFY_LEAN_THREADS".into(), self.threads.clone()),
            ("LEAN_MEMORY".into(), self.memory_mb.to_string()),
        ]
    }
}

/// `CERTIFY_WRAP`'s words: its first line split on blanks, backslashes kept, as
/// `read -r -a wrap <<<"$CERTIFY_WRAP"` splits it.
pub fn split_wrap(wrap: &str) -> Vec<String> {
    let first = wrap.split('\n').next().unwrap_or_default();
    first.split([' ', '\t']).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Where every process's output goes, for people; the driver never reads it.
#[derive(Clone, Debug)]
pub enum Log {
    /// A file by path, made with its directory where missing; a symbolic link there is refused.
    Path(PathBuf),
    /// The file `name` in the run's directory, opened through the directory's handle
    /// ([HeldDir::open_append]), never by a name a process outside the driver can redirect.
    Held {
        /// The run's directory.
        dir: Arc<HeldDir>,
        /// The log's name in it.
        name: String,
    },
}

impl Log {
    /// The log, opened for appending.
    pub fn open(&self) -> Result<File> {
        match self {
            Self::Path(log) => {
                if let Some(parent) = log.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
                }
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(log)
                    .map_err(|e| Error::io(format!("opening {}", log.display()), e))
            }
            Self::Held { dir, name } => dir.open_append(name),
        }
    }
}

impl From<PathBuf> for Log {
    fn from(path: PathBuf) -> Self {
        Self::Path(path)
    }
}

impl fmt::Display for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(log) => write!(f, "{}", log.display()),
            Self::Held { dir, name } => write!(f, "{}", dir.shown().join(name).display()),
        }
    }
}

/// A process to run: its program and arguments, the variables it gets beyond the driver's own
/// environment, and its working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// The program and its arguments.
    pub argv: Vec<String>,
    /// Variables set for it.
    pub env: Vec<(String, String)>,
    /// Its working directory.
    pub dir: PathBuf,
    /// The descriptors the process inherits, open across its exec (the run's directory and the
    /// output directories the step wrapper mounts).
    pub keep_fds: Vec<RawFd>,
}

impl Invocation {
    /// The command, its output appended to `log`.
    pub fn command(&self, log: &Log) -> Result<Command> {
        let (program, args) =
            self.argv.split_first().ok_or_else(|| Error::Other("an empty command line".into()))?;
        let stdout = log.open()?;
        let stderr = stdout.try_clone().map_err(|e| Error::io(format!("opening {log}"), e))?;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        if !self.keep_fds.is_empty() {
            let fds = self.keep_fds.clone();
            // SAFETY: fcntl on descriptors, in the child only.
            unsafe {
                cmd.pre_exec(move || {
                    for &fd in &fds {
                        if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
        }
        Ok(cmd)
    }

    /// Runs it to completion, its output appended to `log`; its exit status, or none when a
    /// signal ended it.
    pub fn run(&self, log: &Log) -> Result<Option<i32>> {
        self.run_in(log, None, None)
    }

    /// [Self::run], in the sandbox `cfg` describes when there is one ([sandbox::sandboxed]), and
    /// moved into the cgroup whose `cgroup.procs` is open at `cgroup` when given: once in the
    /// sandbox's namespaces ([sandbox::sandboxed_into]), else before it executes.
    pub fn run_in(
        &self,
        log: &Log,
        cfg: Option<&SandboxConfig>,
        cgroup: Option<RawFd>,
    ) -> Result<Option<i32>> {
        let mut cmd = self.command(log)?;
        match (cfg, cgroup) {
            (Some(cfg), cgroup) => {
                sandbox::check_userns()?;
                sandbox::sandboxed_into(&mut cmd, cfg, cgroup)?;
            }
            (None, Some(fd)) => {
                // SAFETY: the hook only writes to a descriptor and allocates nothing.
                unsafe {
                    cmd.pre_exec(move || sandbox::move_into(fd));
                }
            }
            (None, None) => {}
        }
        let status = cmd.status().map_err(|e| Error::io(format!("running {}", self.argv[0]), e))?;
        Ok(status.code())
    }
}

impl fmt::Display for Invocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "cd {}", self.dir.display())?;
        for (k, v) in &self.env {
            writeln!(f, "{k}={v}")?;
        }
        write!(f, "{}", self.argv.join(" "))
    }
}

/// [`Lean`] through lake, in a Lean project.
#[derive(Clone, Debug)]
pub struct LakeLean {
    /// The lake program.
    pub lake: PathBuf,
    /// The Lean project (the solidity-lean checkout).
    pub project: PathBuf,
    /// The resource settings.
    pub settings: LakeSettings,
    /// The prefix each build runs under after `CERTIFY_WRAP` (such as the sandbox), empty for
    /// none.
    pub build_prefix: Vec<String>,
    /// Where every process's output goes, for people; the driver never reads it.
    pub log: Log,
    /// Where the replay writes its receipt; by default `out/replay_receipt.json` beside the
    /// request.
    pub replay_receipt: Option<PathBuf>,
    /// Where the final check writes its report; by default `out/check_final.json` beside the
    /// request.
    pub check_final_report: Option<PathBuf>,
    /// The frozen checker every certify step runs; none refuses them.
    pub checker: Option<Checker>,
    /// `CERTIFY_CGROUP_PARENT`: the delegated cgroup the kernel replay's step cgroup is made in
    /// (`LakeLean::replay`). None runs the replay in the driver's own cgroup, which a run with
    /// a directory ([Self::staging]) refuses.
    pub cgroup_parent: Option<String>,
    /// The sysroot every build runs lake from, whose lean is the further sandbox; none refuses
    /// the builds.
    pub iso: Option<IsoLean>,
    /// The run's private directory, held open: every request and report of the certify steps is
    /// below it and the driver names it by its handle. With it each certify step runs in a
    /// sandbox where the home is read-only but the package's build directory, and gets its
    /// request at [RUN_MOUNT], in a sealed copy of the request's inputs read through the handle
    /// and checked ([run::request_inputs], [sandbox::Mount::Sealed]), with only the run's
    /// [RUN_OUTPUTS] there writable, mounted from the handles the request's steps hold
    /// ([Self::held_outputs]); each build gets the handles and the request, and its step wrapper
    /// makes the same copy. Before each step the request must still be the one the run wrote
    /// ([Self::expect], [HeldDir::check_digest]), and every answer is read through the held
    /// handles. None runs the steps as given.
    pub staging: Option<Arc<HeldDir>>,
    /// The requests the run wrote below [Self::staging], by path, and their SHA-256.
    pub requests: BTreeMap<PathBuf, Sha256>,
    /// The request the last modules step was asked about, whose modules the builds build.
    pub current: Option<PathBuf>,
    /// The bytes of each answer a step wrote, by path, as the driver read and checked them.
    pub outputs: BTreeMap<PathBuf, Vec<u8>>,
    /// The run's [RUN_OUTPUTS] as the steps of one request hold them, with that request, opened
    /// by its modules step.
    pub held_outputs: Option<(PathBuf, HeldOutputs)>,
    /// The run's own directory and its steps' state while a negative control's steps run in
    /// the mutant's directory ([Self::enter_control]), put back by [Self::leave_controls].
    saved_run: Option<SavedRun>,
    /// The modules built since the last modules step, in order: the final check's proof module
    /// must be one of them ([Self::final_args]).
    built: Vec<String>,
}

/// The run's [RUN_OUTPUTS], in that order, each opened once below the run's directory without
/// following a link and held open.
pub type HeldOutputs = Arc<Vec<(&'static str, HeldDir)>>;

/// What [LakeLean::enter_control] sets aside of the run's own steps.
#[derive(Clone, Debug)]
struct SavedRun {
    staging: Arc<HeldDir>,
    replay_receipt: Option<PathBuf>,
    check_final_report: Option<PathBuf>,
    current: Option<PathBuf>,
    held_outputs: Option<(PathBuf, HeldOutputs)>,
    built: Vec<String>,
}

/// The directory of the Lean project under which the modules step writes each run's library,
/// `Certified/<name>` ([run_library]).
pub const RUN_LIBRARY: &str = "Certified";

/// The library the modules step writes for the run `name`, `<project>/Certified/<name>`
/// ([RUN_LIBRARY]), made where it is missing, each component opened without following a
/// symbolic link ([util::confined_dir]): a name that is not one Lean module component
/// (`[A-Za-z0-9_]`, non-empty), or a link at either directory, is refused.
pub fn run_library(project: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(Error::refused(format!(
            "the run name {name:?} is not one Lean module component ([A-Za-z0-9_])"
        )));
    }
    let dir = util::confined_dir(project, &Path::new(RUN_LIBRARY).join(name))?;
    Ok(dir.shown().to_path_buf())
}

/// Where the builds run lake from: the bin directory of [`crate::sandbox::sysroot`], first on
/// `PATH`, whose lean runs each Lean process lake starts in a further sandbox
/// ([`crate::sandbox::lean_iso`]) that may write only its own outputs, and the variables that
/// sandbox reads (`scripts/certify`'s `iso_setup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoLean {
    /// The sysroot's bin directory.
    pub bin: PathBuf,
    /// The variables every build gets.
    pub env: Vec<(String, String)>,
}

impl IsoLean {
    /// The sysroot `bin` of `toolchain`'s lean, for the package's build directory `build`:
    /// `CERTIFY_REAL_LEAN` the toolchain's lean, `CERTIFY_ISO_DIR` `build/.iso`, `CERTIFY_ISO_RO`
    /// `build`, and `bin` first on `PATH`.
    pub fn new(bin: PathBuf, toolchain: &Path, build: &Path) -> Self {
        let mut path = bin.clone().into_os_string();
        if let Some(rest) = std::env::var_os("PATH").filter(|p| !p.is_empty()) {
            path.push(":");
            path.push(rest);
        }
        let env = vec![
            ("CERTIFY_REAL_LEAN".into(), toolchain.join("bin/lean").display().to_string()),
            ("CERTIFY_ISO_DIR".into(), build.join(".iso").display().to_string()),
            ("CERTIFY_ISO_RO".into(), build.display().to_string()),
            ("PATH".into(), path.to_string_lossy().into_owned()),
        ];
        Self { bin, env }
    }
}

/// The certify executable a run's steps run, frozen before any module of the run is built
/// ([`LakeLean::freeze_checker`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checker {
    /// The copy of the executable, outside the package's build directory.
    pub certify: PathBuf,
    /// The digest-checked toolchain ([`crate::provenance::resolve_toolchain`]).
    pub toolchain: PathBuf,
    /// Further files the fingerprint covers (the driver).
    pub watched: Vec<PathBuf>,
    /// The fingerprint taken when it was frozen ([`fingerprint`]).
    pub fingerprint: String,
}

/// Where the frozen certify executable of a Lean project is kept, relative to the project.
pub const FROZEN_CERTIFY: &str = ".lake/certify-tool/certify";

/// Where the frozen certify executable of the Lean project `project` is kept.
pub fn frozen_certify(project: &Path) -> PathBuf {
    project.join(FROZEN_CERTIFY)
}

/// What a certify step runs, as its messages name it: `lake env .lake/certify-tool/certify VERB`.
fn certify_step(verb: &str) -> String {
    format!("lake env {FROZEN_CERTIFY} {verb}")
}

/// What must not change while a run's modules build: every file of the toolchain and its shape
/// (links and execute bits, [`crate::provenance::toolchain_shape`]), the frozen
/// executable, the `watched` files, the project's lakefile, manifest and toolchain file and lake's
/// compiled configuration, as one SHA-256 of their `sha256sum` lines (a missing optional file
/// is left out, so one that appears changes it too).
pub fn fingerprint(
    project: &Path,
    toolchain: &Path,
    certify: &Path,
    watched: &[PathBuf],
) -> Result<String> {
    let mut text = crate::provenance::toolchain_list(toolchain)?;
    text.extend(crate::provenance::toolchain_shape(toolchain)?);
    let mut files: Vec<PathBuf> = vec![certify.to_path_buf()];
    files.extend(watched.iter().cloned());
    for f in ["lakefile.lean", "lakefile.toml", "lake-manifest.json", "lean-toolchain"] {
        let path = project.join(f);
        if path.exists() {
            files.push(path);
        }
    }
    fn config(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                config(&path, out);
            } else if name.starts_with("lakefile.olean") && !name.ends_with(".lock") {
                out.push(path);
            }
        }
    }
    let mut cfg = Vec::new();
    config(&project.join(".lake/config"), &mut cfg);
    cfg.sort();
    files.extend(cfg);
    for f in &files {
        let hash = crate::provenance::sha256_file_streaming(f)?;
        text.extend(format!("{hash}  {}\n", f.display()).into_bytes());
    }
    Ok(util::sha256_hex(&text))
}

/// Refuses a checkout `project` where a package outside `.lake/packages` has a
/// `.lake/build/bin` (a directory or anything else there), whose executables lake env would run
/// before the toolchain's (`scripts/certify`'s `no_planted_bins`).
pub fn no_planted_bins(project: &Path) -> Result<()> {
    fn walk(dir: &Path, packages: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.ends_with(".lake/build/bin") {
                found.push(path);
            } else if e.file_type().is_ok_and(|t| t.is_dir()) && path != packages {
                walk(&path, packages, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(project, &project.join(".lake/packages"), &mut found);
    if found.is_empty() {
        return Ok(());
    }
    found.sort();
    let named: Vec<String> = found.iter().take(3).map(|p| p.display().to_string()).collect();
    Err(Error::refused(format!(
        "the checkout has executables lake env would run before the toolchain's: {}",
        named.join(" ")
    )))
}

fn remove_tree(path: &Path) -> Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    removed.map_err(|e| Error::io(format!("removing {}", path.display()), e))
}

impl LakeLean {
    /// lake in `project` with `settings`, logging to `log`.
    pub fn new(
        lake: PathBuf,
        project: PathBuf,
        settings: LakeSettings,
        log: impl Into<Log>,
    ) -> Self {
        Self {
            lake,
            project,
            settings,
            build_prefix: Vec::new(),
            log: log.into(),
            replay_receipt: None,
            check_final_report: None,
            checker: None,
            cgroup_parent: None,
            iso: None,
            staging: None,
            requests: BTreeMap::new(),
            current: None,
            outputs: BTreeMap::new(),
            held_outputs: None,
            saved_run: None,
            built: Vec::new(),
        }
    }

    /// The bytes the step that wrote `path` answered with, as the driver read them ([Lean]);
    /// none when no step answered there.
    pub fn output(&self, path: &Path) -> Option<&[u8]> {
        self.outputs.get(path).map(Vec::as_slice)
    }

    /// The report at `path`: with a run directory ([Self::staging]), a file of one of its
    /// [RUN_OUTPUTS] read through the handle the current request's steps hold
    /// ([Self::held_outputs]), the one its builds wrote through, without following a link
    /// ([HeldDir::read]), never through a directory opened again; else by its path.
    pub fn read_report(&self, path: &Path) -> Result<String> {
        let Some((dir, file)) = self.held_report(path)? else {
            return util::read_to_string(path);
        };
        let bytes = dir.read(Path::new(&file))?;
        String::from_utf8(bytes)
            .map_err(|_| Error::refused(format!("{} is not UTF-8", path.display())))
    }

    /// The output directory the current request's steps hold that `path` is a report in, and
    /// its name there; none without a run directory. Refused for any other path.
    fn held_report(&self, path: &Path) -> Result<Option<(&HeldDir, String)>> {
        let Some(staging) = &self.staging else { return Ok(None) };
        let rel = staging.below(path)?;
        match (&self.held_outputs, output_place(&rel)) {
            (Some((request, outputs)), Some((i, file)))
                if self.current.as_ref() == Some(request) =>
            {
                Ok(Some((&outputs[i].1, file)))
            }
            _ => Err(Error::refused(format!(
                "{} is not a report of the run's {} that the current request's steps hold",
                path.display(),
                RUN_OUTPUTS.join(" or ")
            ))),
        }
    }

    /// The run's [RUN_OUTPUTS] for the steps of `request` ([Self::held_outputs]), each opened once
    /// below [Self::staging] without following a link ([HeldDir::open_dir]) and held: the same
    /// handles remove a step's stale answer, are mounted writable in its sandbox, are passed to
    /// each build of the request and read what they wrote ([Self::read_report]). `fresh` opens them
    /// again, as each modules step does for its request; else those held for `request` are kept.
    fn hold_outputs(&mut self, request: &Path, fresh: bool) -> Result<HeldOutputs> {
        let Some(staging) = &self.staging else {
            return Err(Error::Other("no run directory holds the outputs".into()));
        };
        if !fresh
            && let Some((held_for, outputs)) = &self.held_outputs
            && held_for == request
        {
            return Ok(outputs.clone());
        }
        let outputs = RUN_OUTPUTS
            .iter()
            .map(|n| Ok((*n, staging.open_dir(n)?)))
            .collect::<Result<Vec<_>>>()?;
        let outputs = Arc::new(outputs);
        self.held_outputs = Some((request.to_path_buf(), outputs.clone()));
        Ok(outputs)
    }

    /// Records `request`, below [Self::staging], as one the run wrote with the SHA-256 `digest`,
    /// which it must still have before each step that reads it.
    pub fn expect(&mut self, request: &Path, digest: Sha256) {
        self.requests.insert(request.to_path_buf(), digest);
    }

    /// Makes the mutant's request at `request`, `negatives/<id>/certify_request.json` below the
    /// run's directory with the SHA-256 `digest`, the one the next steps are about, in its own
    /// directory: opened below the run's without following a link and held, it is
    /// [Self::staging] until [Self::leave_controls], with its own [RUN_OUTPUTS], so each step
    /// gets the mutant's request at `RUN_MOUNT/certify_request.json` and writes only the
    /// mutant's reports. The run's replay receipt and final report paths are set aside, so the
    /// mutant's go beside its request. Returns the request's path below the held directory,
    /// which the steps take; without a run directory, `request` as it is.
    pub fn enter_control(&mut self, request: &Path, digest: Sha256) -> Result<PathBuf> {
        let Some(staging) = &self.staging else { return Ok(request.to_path_buf()) };
        let run = match &self.saved_run {
            Some(saved) => saved.staging.clone(),
            None => staging.clone(),
        };
        let rel = run.below(request)?;
        let names: Option<Vec<&str>> = rel.iter().map(|c| c.to_str()).collect();
        let id = match names.as_deref() {
            Some(&[dir, id, file])
                if dir == negatives::NEGATIVES_DIR && file == negatives::MUTANT_REQUEST =>
            {
                id.to_string()
            }
            _ => {
                return Err(Error::refused(format!(
                    "{} is not a mutant's request in the run's {}",
                    request.display(),
                    negatives::NEGATIVES_DIR
                )));
            }
        };
        let mutant = run.open_dir(negatives::NEGATIVES_DIR)?.open_dir(&id)?;
        for d in RUN_OUTPUTS {
            mutant.mkdir(d)?;
        }
        mutant.check_digest(Path::new(negatives::MUTANT_REQUEST), &digest)?;
        let path = mutant.path().join(negatives::MUTANT_REQUEST);
        if self.saved_run.is_none() {
            self.saved_run = Some(SavedRun {
                staging: run,
                replay_receipt: self.replay_receipt.take(),
                check_final_report: self.check_final_report.take(),
                current: self.current.take(),
                held_outputs: self.held_outputs.take(),
                built: std::mem::take(&mut self.built),
            });
        }
        self.staging = Some(Arc::new(mutant));
        self.current = None;
        self.held_outputs = None;
        self.built.clear();
        self.requests.insert(path.clone(), digest);
        Ok(path)
    }

    /// Puts back the run's own directory and its steps' state after a negative control
    /// ([Self::enter_control]); nothing when none was entered.
    pub fn leave_controls(&mut self) {
        let Some(saved) = self.saved_run.take() else { return };
        self.staging = Some(saved.staging);
        self.replay_receipt = saved.replay_receipt;
        self.check_final_report = saved.check_final_report;
        self.current = saved.current;
        self.held_outputs = saved.held_outputs;
        self.built = saved.built;
    }

    /// Builds the package's certify executable (`lake build certify`, through `CERTIFY_WRAP`,
    /// lake the sysroot's ([`IsoLean`]) with its variables, as every build's is) from the pinned
    /// checkout, before any module of the run exists, keeps a copy at [`frozen_certify`], outside
    /// the build directory, and removes the package's `.lake/build/bin`; then fingerprints the
    /// copy, the digest-checked `toolchain` and the `watched` files ([`fingerprint`]). Every
    /// certify step runs that copy from then on. Without the sysroot it builds nothing.
    pub fn freeze_checker(&mut self, toolchain: &Path, watched: Vec<PathBuf>) -> Result<()> {
        let Some(iso) = &self.iso else {
            return Err(Error::refused(
                "the certify executable builds only from the sysroot whose lean sandboxes every Lean process lake starts",
            ));
        };
        let bin = self.project.join(".lake/build/bin");
        let certify = frozen_certify(&self.project);
        let tool = certify.parent().expect("a file has a parent");
        remove_tree(tool)?;
        remove_tree(&bin)?;
        let s = &self.settings;
        let mut env = s.env();
        env.extend(iso.env.iter().cloned());
        let mut argv = s.wrap.clone();
        argv.extend([
            iso.bin.join("lake").display().to_string(),
            format!("-KleanMemory={}", s.memory_mb),
            "build".into(),
            "certify".into(),
        ]);
        let inv = Invocation { argv, env, dir: self.project.clone(), keep_fds: Vec::new() };
        let status = inv.run(&self.log)?;
        if status != Some(0) {
            return Err(Error::refused(format!(
                "solidity-lean's certify executable does not build ({}; see {})",
                exit_words(status),
                self.log
            )));
        }
        util::create_dir(tool)?;
        std::fs::copy(bin.join("certify"), &certify)
            .map_err(|e| Error::io("copying the certify executable", e))?;
        remove_tree(&bin)?;
        let fingerprint = fingerprint(&self.project, toolchain, &certify, &watched)?;
        self.checker =
            Some(Checker { certify, toolchain: toolchain.to_path_buf(), watched, fingerprint });
        Ok(())
    }

    /// Refuses unless the checker is frozen, no package has a `.lake/build/bin`
    /// ([`no_planted_bins`]) and the fingerprint is the one taken when it was frozen.
    pub fn check_frozen(&self) -> Result<()> {
        let c = self.frozen()?;
        no_planted_bins(&self.project)?;
        let now = fingerprint(&self.project, &c.toolchain, &c.certify, &c.watched)?;
        if now != c.fingerprint {
            return Err(Error::refused(
                "building the proof changed the toolchain, the frozen checker or the driver",
            ));
        }
        Ok(())
    }

    fn frozen(&self) -> Result<&Checker> {
        self.checker.as_ref().ok_or_else(|| {
            Error::refused(
                "the certify executable is not frozen: the steps never run the one in the package's build directory",
            )
        })
    }

    fn lake(&self) -> String {
        self.lake.display().to_string()
    }

    /// `lake env CERTIFY VERB REQUEST`, CERTIFY the frozen executable by absolute path.
    fn certify(&self, wrapped: bool, verb: &str, request: &Path) -> Vec<String> {
        let mut argv = if wrapped { self.settings.wrap.clone() } else { Vec::new() };
        let certify = self
            .checker
            .as_ref()
            .map_or_else(|| frozen_certify(&self.project), |c| c.certify.clone());
        argv.extend([self.lake(), "env".into(), certify.display().to_string(), verb.into()]);
        argv.push(request.display().to_string());
        argv
    }

    /// `lake env CERTIFY modules REQUEST`, CERTIFY the frozen checker, through `CERTIFY_WRAP` (it
    /// builds).
    pub fn modules_invocation(&self, request: &Path) -> Invocation {
        Invocation {
            argv: self.certify(true, "modules", request),
            env: self.settings.env(),
            dir: self.project.clone(),
            keep_fds: Vec::new(),
        }
    }

    /// The build of one module: `CERTIFY_WRAP`, the build prefix, then
    /// `env LEAN_NUM_THREADS=JOBS lake -KleanMemory=MB build MODULE`, lake the sysroot's
    /// ([`IsoLean`]) with its variables.
    pub fn build_invocation(&self, module: &str) -> Invocation {
        let mut argv = self.settings.wrap.clone();
        let (words, keep_fds) = self.run_words();
        argv.extend(step::with_args(&self.build_prefix, &words));
        let (build, env) = self.lake_build();
        argv.extend(build);
        argv.push(module.into());
        Invocation { argv, env, dir: self.project.clone(), keep_fds }
    }

    /// The words of a build after its prefix, `env LEAN_NUM_THREADS=JOBS lake -KleanMemory=MB
    /// build`, lake the sysroot's ([`IsoLean`]), and the variables it runs with.
    fn lake_build(&self) -> (Vec<String>, Vec<(String, String)>) {
        let s = &self.settings;
        let mut env = s.env();
        let lake = match &self.iso {
            Some(iso) => {
                env.extend(iso.env.iter().cloned());
                iso.bin.join("lake").display().to_string()
            }
            None => self.lake(),
        };
        let argv = vec![
            "env".into(),
            format!("LEAN_NUM_THREADS={}", s.jobs),
            lake,
            format!("-KleanMemory={}", s.memory_mb),
            "build".into(),
        ];
        (argv, env)
    }

    /// With a run directory ([Self::staging]), what a build's step wrapper gets: the words that
    /// name the directory's descriptor (`--run-fd`), the current request, its SHA-256 and the
    /// output directories held for it ([step::run_args]), and the descriptors it inherits, the
    /// directory's and theirs. The directory is the one held now, a negative control's own
    /// while it runs ([Self::enter_control]).
    fn run_words(&self) -> (Vec<String>, Vec<RawFd>) {
        let Some(staging) = &self.staging else { return (Vec::new(), Vec::new()) };
        let mut words = vec!["--run-fd".to_string(), staging.fd().to_string()];
        let mut fds = vec![staging.fd()];
        let Some(current) = &self.current else { return (words, fds) };
        let (Some(sha256), Ok(rel)) = (self.requests.get(current), staging.below(current)) else {
            return (words, fds);
        };
        let outputs: Vec<(String, RawFd)> = match &self.held_outputs {
            Some((request, outputs)) if request == current => {
                outputs.iter().map(|(n, d)| (n.to_string(), d.fd())).collect()
            }
            _ => Vec::new(),
        };
        fds.extend(outputs.iter().map(|(_, fd)| *fd));
        words.extend(step::run_args(Some(&(rel, *sha256)), &outputs));
        (words, fds)
    }

    /// `lake env CERTIFY replay REQUEST --memory MB --shards N --toolchain DIR --document OUT`,
    /// never through `CERTIFY_WRAP`: MB is each shard's cap (`CERTIFY_REPLAY_MEMORY`), N the
    /// shard count (`CERTIFY_REPLAY_SHARDS`), DIR the frozen checker's toolchain, whose
    /// `bin/lean` the replay checks its kernel against, and OUT where it writes its receipt. The
    /// replay reads its settings only from its arguments.
    pub fn replay_invocation(&self, request: &Path, out: &Path) -> Invocation {
        let s = &self.settings;
        let mut argv = self.certify(false, "replay", request);
        argv.extend([
            "--memory".into(),
            s.replay_memory_mb.to_string(),
            "--shards".into(),
            s.replay_shards.to_string(),
        ]);
        if let Some(c) = &self.checker {
            argv.extend(["--toolchain".into(), c.toolchain.display().to_string()]);
        }
        argv.extend(["--document".into(), out.display().to_string()]);
        Invocation { argv, env: s.env(), dir: self.project.clone(), keep_fds: Vec::new() }
    }

    /// `lake env CERTIFY check-final REQUEST PROOF_MODULE HEX --report OUT`, never through
    /// `CERTIFY_WRAP` ([FinalArgs]). REQUEST must end in `.json`, which is how the checker tells
    /// it from a run's name.
    pub fn check_final_invocation(
        &self,
        request: &Path,
        args: &FinalArgs,
        out: &Path,
    ) -> Invocation {
        let mut argv = self.certify(false, "check-final", request);
        argv.extend([args.proof_module.clone(), args.hex.clone()]);
        argv.extend(["--report".into(), out.display().to_string()]);
        Invocation {
            argv,
            env: self.settings.env(),
            dir: self.project.clone(),
            keep_fds: Vec::new(),
        }
    }

    /// Where the modules step writes its report: the request's `report`, relative to it.
    pub fn report_path(request: &Path) -> Result<PathBuf> {
        let req = CertifyRequest::read(&util::read_to_string(request)?)
            .map_err(|e| Error::Other(format!("{}: {e}", request.display())))?;
        Ok(beside(request, &req.report))
    }

    /// The path a certify step gets for `request`: with a run directory ([Self::staging]), the
    /// same file below [RUN_MOUNT], where the step's sandbox mounts the directory; else `request`.
    fn handed(&self, request: &Path) -> Result<PathBuf> {
        match &self.staging {
            Some(staging) => Ok(Path::new(RUN_MOUNT).join(staging.below(request)?)),
            None => Ok(request.to_path_buf()),
        }
    }

    /// With a run directory ([Self::staging]): refuses unless `request` is one the run wrote
    /// ([Self::expect]) and, read again through the directory's handle without following a link,
    /// still has its SHA-256, and the directory still has its name.
    fn check_request(&self, request: &Path) -> Result<()> {
        let Some(staging) = &self.staging else { return Ok(()) };
        let digest = self.requests.get(request).ok_or_else(|| {
            Error::refused(format!("{} is not a request the run wrote", request.display()))
        })?;
        staging.check_digest(&staging.below(request)?, digest)?;
        staging.check_named()
    }

    /// The sandbox of a certify step about `request` with a run directory ([Self::staging]): the
    /// home read-only but the package's build directory (lake's lock), fresh temporary directories,
    /// and at [RUN_MOUNT] a sealed copy of the request's inputs, read through the run's handle and
    /// checked against the digest the run took ([run::request_inputs]), with the run's
    /// [RUN_OUTPUTS], the one other place it may write, each mounted from the handle in `outputs`
    /// ([Self::answer]). The modules step (`modules`) may also write the run's library
    /// ([run_library], named by the request's `name`), bound writable and `nosuid,nodev`; the rest
    /// of the project, its lakefile included, stays read-only, so the library must already be
    /// declared there.
    fn step_sandbox(
        &self,
        request: &Path,
        outputs: &[(&str, HeldDir)],
        modules: bool,
    ) -> Result<Option<SandboxConfig>> {
        let Some(staging) = &self.staging else { return Ok(None) };
        let sha256 = self.requests.get(request).ok_or_else(|| {
            Error::refused(format!("{} is not a request the run wrote", request.display()))
        })?;
        let rel = staging.below(request)?;
        let files = run::request_inputs(staging, &rel, sha256)?;
        let build = self.project.join(".lake/build");
        util::create_dir(&build)?;
        let mut cfg = SandboxConfig::home_from_env(build)?;
        if modules {
            let bytes = files.iter().find(|(p, _)| *p == rel).map(|(_, b)| b);
            let text = bytes.and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default();
            let req = CertifyRequest::read(text)
                .map_err(|e| Error::refused(format!("{}: {e}", request.display())))?;
            let path = run_library(&self.project, &req.name)?;
            cfg.mounts.push(sandbox::Mount::Bind { path, writable: true, hardened: true });
        }
        let writable: Vec<_> = outputs.iter().map(|(n, d)| (*n, d.fd())).collect();
        Ok(Some(cfg.with_run_sealed(staging.fd(), files, &writable)))
    }

    /// The kernel replay's step cgroup, as `admit.sh replay` makes it: `certify-replay-PID` in
    /// [Self::cgroup_parent] ([Roots::create_step]), capped at [replay_cgroup_bytes] without swap.
    /// The replay runs as the first process of its own PID namespace and moves itself there once
    /// the process that waits for it forked off, which stays in the driver's cgroup
    /// ([sandbox::sandboxed_into]); so the step holds only processes the replay can move, and it
    /// delegates in it (solidity-lean's Certify/Audit/Cgroup.lean): every process into
    /// `certify-replay-N-coordinator` and each shard into `certify-replay-N-shard-K`, capped
    /// at `CERTIFY_REPLAY_MEMORY` MB. None without a parent, which a run with a directory
    /// ([Self::staging]) refuses: there the replay's cgroup would be the driver's own, which also
    /// holds the driver and the waiting process, neither of which the replay can move.
    fn replay_cgroup(&self) -> Result<Option<StepCgroup>> {
        let Some(parent) = &self.cgroup_parent else {
            if self.staging.is_some() {
                return Err(Error::refused(
                    "the kernel replay runs only in a step cgroup of the delegated CERTIFY_CGROUP_PARENT, which is not set",
                ));
            }
            return Ok(None);
        };
        let name = format!("certify-replay-{}", std::process::id());
        Roots::system().create_step(parent, &name, replay_cgroup_bytes(&self.settings)).map(Some)
    }

    fn replay_receipt_path(&self, request: &Path) -> PathBuf {
        self.replay_receipt.clone().unwrap_or_else(|| beside(request, "out/replay_receipt.json"))
    }

    fn check_final_path(&self, request: &Path) -> PathBuf {
        self.check_final_report.clone().unwrap_or_else(|| beside(request, "out/check_final.json"))
    }

    /// The bytes of `path`, read through [Self::staging]'s handle without following a link when
    /// there is one, else as it is; refused unless their SHA-256 is `digest`, when given.
    fn read_checked(&self, path: &Path, digest: Option<&Sha256>) -> Result<Vec<u8>> {
        let bytes = match &self.staging {
            Some(staging) => staging.read(&staging.below(path)?)?,
            None => util::read(path)?,
        };
        if let Some(digest) = digest
            && util::sha256(&bytes) != *digest
        {
            return Err(Error::refused(format!(
                "{} is not the file the run wrote: its contents changed",
                path.display()
            )));
        }
        Ok(bytes)
    }

    /// What the final check of `request` is told besides it ([final_args]): the request read
    /// through the run's handle and checked against the digest the run took, and its one stage
    /// manifest checked against the digest the request records. Refused unless the proof module
    /// is one the run built since its modules step.
    fn final_args(&self, request: &Path) -> Result<FinalArgs> {
        let digest = match &self.staging {
            Some(_) => Some(self.requests.get(request).ok_or_else(|| {
                Error::refused(format!("{} is not a request the run wrote", request.display()))
            })?),
            None => None,
        };
        let text = |bytes: Vec<u8>, path: &Path| {
            String::from_utf8(bytes)
                .map_err(|_| Error::refused(format!("{}: not UTF-8", path.display())))
        };
        let req = CertifyRequest::read(&text(self.read_checked(request, digest)?, request)?)
            .map_err(|e| Error::refused(format!("{}: {e}", request.display())))?;
        let docs: Vec<_> = req.documents.iter().filter(|d| d.kind == Kind::StageManifest).collect();
        let [doc] = docs.as_slice() else {
            return Err(Error::refused(format!(
                "{} names {} stage manifests, not one",
                request.display(),
                docs.len()
            )));
        };
        let path = beside(request, &doc.path);
        let manifest =
            StageManifest::read(&text(self.read_checked(&path, Some(&doc.sha256))?, &path)?)
                .map_err(|e| Error::refused(format!("{}: {e}", path.display())))?;
        let args = final_args(&req, &manifest)?;
        if !self.built.contains(&args.proof_module) {
            return Err(Error::refused(format!(
                "the final check's proof module {} is not a module the run built",
                args.proof_module
            )));
        }
        Ok(args)
    }

    /// Runs `inv`, about `request`, after removing a stale `out`, then reads the document it
    /// wrote there. With a run directory ([Self::staging]), `request` must still be the one the run
    /// wrote ([Self::check_request]), and `out` must be a file of one of its [RUN_OUTPUTS], held
    /// for the request's steps ([Self::hold_outputs], opened again when `fresh`) before anything is
    /// removed: that one handle removes the stale report, is the directory the step's sandbox
    /// mounts writable ([Self::step_sandbox]) and reads the new one; the directory must still have
    /// its name once the step ends. The bytes read are kept ([Self::output]). Only the modules
    /// step (`modules`) may write the run's library.
    #[allow(clippy::too_many_arguments)]
    fn answer<T: Body>(
        &mut self,
        request: &Path,
        inv: &Invocation,
        out: &Path,
        what: &str,
        fresh: bool,
        modules: bool,
        cgroup: Option<RawFd>,
    ) -> Result<T> {
        // The output directories, held, and which of them holds out under what name.
        let rel = match &self.staging {
            Some(staging) => Some(staging.below(out)?),
            None => None,
        };
        let held = match rel {
            Some(rel) => {
                let outputs = self.hold_outputs(request, fresh)?;
                let Some((i, file)) = output_place(&rel) else {
                    return Err(Error::refused(format!(
                        "{} is not a file of the run's {}",
                        out.display(),
                        RUN_OUTPUTS.join(" or ")
                    )));
                };
                Some((outputs, i, file))
            }
            None => None,
        };
        self.check_request(request)?;
        let cfg = match &held {
            Some((outputs, ..)) => self.step_sandbox(request, outputs, modules)?,
            None => None,
        };
        match &held {
            Some((outputs, i, file)) => outputs[*i].1.remove(file)?,
            None => remove_stale(out)?,
        }
        let status = inv.run_in(&self.log, cfg.as_ref(), cgroup)?;
        if let Some(staging) = &self.staging {
            staging.check_named()?;
        }
        match status {
            Some(0) => {}
            status => {
                return Err(Error::refused(format!(
                    "{what} failed ({}; see {})",
                    exit_words(status),
                    self.log
                )));
            }
        }
        let wrote = match &held {
            Some((outputs, i, file)) => outputs[*i].1.has_file(file),
            None => out.is_file(),
        };
        if !wrote {
            return Err(Error::refused(format!(
                "{what} wrote no {} at {}",
                T::KIND,
                out.display()
            )));
        }
        let bytes = match &held {
            Some((outputs, i, file)) => outputs[*i].1.read(Path::new(file))?,
            None => util::read(out)?,
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| Error::refused(format!("{what} wrote {}: not UTF-8", out.display())))?;
        let doc = T::read(text)
            .map_err(|e| Error::refused(format!("{what} wrote {}: {e}", out.display())))?;
        self.outputs.insert(out.to_path_buf(), bytes);
        Ok(doc)
    }
}

impl Lean for LakeLean {
    fn modules(&mut self, request: &Path) -> Result<LeanReport> {
        self.frozen()?;
        self.built.clear();
        let out = Self::report_path(request)?;
        let inv = self.modules_invocation(&self.handed(request)?);
        self.current = Some(request.to_path_buf());
        self.answer(request, &inv, &out, &certify_step("modules"), true, true, None)
    }

    fn build(&mut self, modules: &[String]) -> Result<()> {
        if self.iso.is_none() {
            return Err(Error::refused(
                "a build runs only from the sysroot whose lean sandboxes every Lean process lake starts",
            ));
        }
        for module in modules {
            if self.staging.is_some() {
                let current = self.current.clone().ok_or_else(|| {
                    Error::refused("a build runs only after the modules step named its request")
                })?;
                self.check_request(&current)?;
                self.hold_outputs(&current, false)?;
            }
            // Only a build that ran and failed is a module that does not check; the step wrapper
            // refusing to start it is not.
            match self.build_invocation(module).run(&self.log)? {
                Some(0) => self.built.push(module.clone()),
                Some(step::REFUSED) => {
                    return Err(Error::refused(format!(
                        "{module} was not built: its step refused to start it (exit status {}; see {})",
                        step::REFUSED,
                        self.log
                    )));
                }
                status => {
                    return Err(Error::NotChecked(format!(
                        "{module} does not check ({}; see {})",
                        exit_words(status),
                        self.log
                    )));
                }
            }
        }
        Ok(())
    }

    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt> {
        self.frozen()?;
        no_planted_bins(&self.project)?;
        let out = self.replay_receipt_path(request);
        let inv = self.replay_invocation(&self.handed(request)?, &self.handed(&out)?);
        let cgroup = self.replay_cgroup()?;
        let answered = match &cgroup {
            Some(cg) => cg.open_procs().and_then(|procs| {
                let fd = Some(procs.as_raw_fd());
                self.answer(request, &inv, &out, &certify_step("replay"), false, false, fd)
            }),
            None => self.answer(request, &inv, &out, &certify_step("replay"), false, false, None),
        };
        let released = cgroup.map_or(Ok(()), StepCgroup::release);
        let receipt = answered?;
        released?;
        Ok(receipt)
    }

    fn check_final(&mut self, request: &Path) -> Result<LeanReport> {
        self.frozen()?;
        no_planted_bins(&self.project)?;
        let out = self.check_final_path(request);
        let handed = self.handed(request)?;
        if handed.extension().and_then(|e| e.to_str()) != Some("json") {
            return Err(Error::refused(format!(
                "the final check reads {} as a run's name: a request's path must end in .json",
                handed.display()
            )));
        }
        let args = self.final_args(request)?;
        let inv = self.check_final_invocation(&handed, &args, &self.handed(&out)?);
        self.answer(request, &inv, &out, &certify_step("check-final"), false, false, None)
    }
}

/// The room of the kernel replay's coordinator and its launcher (lake) in its step cgroup, beside
/// its shards, in MiB, as `admit.sh replay` gives them.
pub const REPLAY_COORDINATOR_MIB: u64 = 1024;

/// The `memory.max` of the kernel replay's step cgroup (`LakeLean::replay`):
/// `CERTIFY_REPLAY_SHARDS` x `CERTIFY_REPLAY_MEMORY` MiB, which the replay requires of its
/// cgroup, plus [REPLAY_COORDINATOR_MIB].
pub fn replay_cgroup_bytes(settings: &LakeSettings) -> u64 {
    settings
        .replay_shards
        .saturating_mul(settings.replay_memory_mb)
        .saturating_add(REPLAY_COORDINATOR_MIB)
        .saturating_mul(1_048_576)
}

/// Where `rel`, a path below the run's directory, is among its [RUN_OUTPUTS]: the index of its
/// directory and its file's name, when it is a file of one of them.
fn output_place(rel: &Path) -> Option<(usize, String)> {
    let names: Option<Vec<&str>> = rel.iter().map(|c| c.to_str()).collect();
    match names.as_deref() {
        Some(&[dir, file]) => {
            RUN_OUTPUTS.iter().position(|n| *n == dir).map(|i| (i, file.to_string()))
        }
        _ => None,
    }
}

/// `rel` relative to `request`'s directory.
fn beside(request: &Path, rel: &str) -> PathBuf {
    request.parent().unwrap_or_else(|| Path::new("")).join(rel)
}

fn remove_stale(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::io(format!("removing {}", path.display()), e)),
    }
}

fn exit_words(status: Option<i32>) -> String {
    match status {
        Some(code) => format!("exit status {code}"),
        None => "killed by a signal".into(),
    }
}

/// Whether `name` is a module name lake builds as one module: dot-separated non-empty
/// components, no blanks, no facet (`:`) and no target sigil (`+`, `@`, `-`) in front.
pub fn is_module_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['+', '@', '-', '='])
        && !name.contains(':')
        && !name.chars().any(char::is_whitespace)
        && name.split('.').all(|c| !c.is_empty())
}

/// The modules a `modules` report lists, in order: refused unless its `modules` probe is a
/// non-empty list of distinct module names.
pub fn module_list(report: &LeanReport) -> Result<Vec<String>> {
    let refuse = |why: &str| Error::refused(format!("the module list of {} {why}", report.module));
    let list = report
        .probes
        .get("modules")
        .ok_or_else(|| refuse("is missing (no modules probe)"))?
        .as_array()
        .ok_or_else(|| refuse("is not a list"))?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for m in list {
        let m = m.as_str().ok_or_else(|| refuse(&format!("holds {m}, not a module name")))?;
        if !is_module_name(m) {
            return Err(refuse(&format!("holds {}, not a module name", crate::scan::py_repr(m))));
        }
        if !seen.insert(m) {
            return Err(refuse(&format!("lists {m} twice")));
        }
        out.push(m.to_string());
    }
    if out.is_empty() {
        return Err(refuse("is empty: nothing to build"));
    }
    Ok(out)
}

/// Checks a kernel replay's receipt with [`run::check_replay`], the one strict check of a replay:
/// it is of the run's `published` theorem and statement, holds exactly the allowed axioms
/// ([`run::ALLOWED_AXIOMS`]) and accounts for the whole closure.
pub fn check_receipt(receipt: &ReplayReceipt, published: &Published) -> Result<()> {
    run::check_replay(receipt, published).map_err(|why| {
        Error::refused(format!(
            "the kernel replay of the closure of {} is not accounted for: {why}",
            published.theorem
        ))
    })
}

/// Checks the final check's report: at least one theorem, each of them checked.
pub fn check_final_report(report: &LeanReport) -> Result<()> {
    if report.theorems.is_empty() {
        return Err(Error::refused(format!(
            "the checker refuses the published statement of {}: it reports no theorem",
            report.module
        )));
    }
    if let Some(t) = report.theorems.iter().find(|t| t.status != TheoremStatus::Checked) {
        let why = t.why.as_deref().map(|w| format!(": {w}")).unwrap_or_default();
        return Err(Error::refused(format!(
            "the checker refuses the published statement of {}: {} is {:?}{why}",
            report.module, t.name, t.status
        )));
    }
    Ok(())
}

/// The root of a request's module names, as Lean's `CertifyRequest.moduleRoot` gives it: the
/// run's name, or for a negative control `<name>.Negative.<id'>` ([negatives::module_id]).
pub fn module_root(request: &CertifyRequest) -> String {
    match &request.negative {
        None => request.name.clone(),
        Some(n) => format!(
            "{}.{}.{}",
            request.name,
            negatives::NEGATIVE_MODULES_DIR,
            negatives::module_id(&n.id)
        ),
    }
}

/// What `check-final REQUEST PROOF_MODULE HEX` is told besides the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinalArgs {
    /// The module whose proofs the final rests on, as Lean's statement config names it
    /// (`Certify/Statement/Request.lean`, `configOfRequest`): `<root>.CallProof` for
    /// `open_functional`, else `<root>.Shape`, `<root>` the request's [module_root].
    pub proof_module: String,
    /// The runtime bytecode the published statement must be of (the fresh-byte gate), as the
    /// request's stage manifest records it.
    pub hex: String,
}

/// The [FinalArgs] of `request`, whose stage manifest is `manifest`: refused when the manifest
/// has no bytecode or bytes other than its own digest's.
pub fn final_args(request: &CertifyRequest, manifest: &StageManifest) -> Result<FinalArgs> {
    let root = module_root(request);
    let proof_module = match request.tier {
        Tier::OpenFunctional => format!("{root}.CallProof"),
        _ => format!("{root}.Shape"),
    };
    let bytecode = &manifest.bytecode;
    if bytecode.hex.0.is_empty() {
        return Err(Error::refused("the stage manifest has no runtime bytecode"));
    }
    if util::sha256(&bytecode.hex.0) != bytecode.sha256 {
        return Err(Error::refused(
            "the stage manifest's runtime bytecode is not the bytes its digest names",
        ));
    }
    Ok(FinalArgs { proof_module, hex: bytecode.hex.to_string() })
}

/// What Lean answered for a request.
#[derive(Clone, Debug, PartialEq)]
pub struct Proved {
    /// The modules step's report.
    pub modules: LeanReport,
    /// The modules built, in order.
    pub built: Vec<String>,
    /// The kernel replay's receipt, accounted for.
    pub replay: ReplayReceipt,
    /// The final check's report, every theorem checked.
    pub check_final: LeanReport,
}

/// Runs a request through Lean: the module list, their builds in order, the kernel replay of the
/// closure of the run's `published` theorem and the final check, refusing at the first step
/// whose document does not hold up ([`module_list`], [`check_receipt`],
/// [`check_final_report`]).
pub fn prove(lean: &mut dyn Lean, request: &Path, published: &Published) -> Result<Proved> {
    let modules = lean.modules(request)?;
    let built = module_list(&modules)?;
    lean.build(&built)?;
    let replay = lean.replay(request)?;
    check_receipt(&replay, published)?;
    let check_final = lean.check_final(request)?;
    check_final_report(&check_final)?;
    Ok(Proved { modules, built, replay, check_final })
}

/// The modules the header of the Lean source `text` imports, in order: after blanks and comments
/// (`--` to the line's end, `/- -/` nested), an optional `module` and `prelude`, then each
/// `[public] [meta] import [all] NAME`, up to the first other word or a name that is not a
/// module name ([is_module_name]).
pub fn header_imports(text: &str) -> Vec<String> {
    let mut words = HeaderWords(text).peekable();
    let mut out = Vec::new();
    words.next_if_eq(&"module");
    words.next_if_eq(&"prelude");
    loop {
        words.next_if_eq(&"public");
        words.next_if_eq(&"meta");
        if words.next() != Some("import") {
            break;
        }
        words.next_if_eq(&"all");
        match words.next() {
            Some(name) if is_module_name(name) => out.push(name.to_owned()),
            _ => break,
        }
    }
    out
}

/// The words of a Lean source, skipping blanks and comments; a word ends at a blank or a comment
/// outside `«»`.
struct HeaderWords<'a>(&'a str);

impl<'a> Iterator for HeaderWords<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let s = loop {
            let s = self.0.trim_start();
            if let Some(rest) = s.strip_prefix("--") {
                self.0 = rest.split_once('\n').map_or("", |(_, r)| r);
            } else if s.starts_with("/-") {
                self.0 = after_block_comment(s);
            } else {
                break s;
            }
        };
        if s.is_empty() {
            self.0 = s;
            return None;
        }
        let mut quoted = false;
        let end = s
            .char_indices()
            .find(|&(i, c)| {
                match c {
                    '«' => quoted = true,
                    '»' => quoted = false,
                    _ => {}
                }
                !quoted
                    && (c.is_whitespace() || s[i..].starts_with("--") || s[i..].starts_with("/-"))
            })
            .map_or(s.len(), |(i, _)| i);
        let (word, rest) = s.split_at(end);
        self.0 = rest;
        Some(word)
    }
}

/// What follows the block comment `s` starts with (`/-`, nested), empty when it never ends.
fn after_block_comment(s: &str) -> &str {
    let b = s.as_bytes();
    let (mut depth, mut i) = (0usize, 0);
    while i + 1 < b.len() {
        match (b[i], b[i + 1]) {
            (b'/', b'-') => {
                depth += 1;
                i += 2;
            }
            (b'-', b'/') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return &s[i..];
                }
            }
            _ => i += 1,
        }
    }
    ""
}

/// The library modules the run's modules `modules` import, directly or through other modules of
/// the run: every module a header names ([header_imports]) whose first component is none of the
/// run's modules'. A run module's source is `<project>/Certified/PATH.lean` ([RUN_LIBRARY]),
/// `PATH` its name with slashes for dots (a name under `Certified` already, `<project>/PATH.lean`);
/// a missing one is skipped, its build refuses it, and a link or anything but a file is refused.
pub fn library_imports(project: &Path, modules: &[String]) -> Result<BTreeSet<String>> {
    let roots: BTreeSet<&str> = modules.iter().filter_map(|m| m.split('.').next()).collect();
    let mut seen: BTreeSet<String> = modules.iter().cloned().collect();
    let mut todo = modules.to_vec();
    let mut out = BTreeSet::new();
    while let Some(module) = todo.pop() {
        let Some(text) = read_run_source(&run_source(project, &module))? else { continue };
        for import in header_imports(&text) {
            if !roots.contains(import.split('.').next().unwrap_or_default()) {
                out.insert(import);
            } else if seen.insert(import.clone()) {
                todo.push(import);
            }
        }
    }
    Ok(out)
}

/// The directories the library modules of `project` have their sources in: `project` itself and
/// each `srcDir` its `lakefile.lean` sets, relative to it ([library_source]). Without a lakefile
/// there is only `project`; a `srcDir` that is empty, absolute or climbs out with `..` is refused.
pub(crate) fn source_dirs(project: &Path) -> Result<Vec<PathBuf>> {
    let lakefile = project.join("lakefile.lean");
    let mut dirs = vec![project.to_path_buf()];
    let Some(text) = read_run_source(&lakefile)? else { return Ok(dirs) };
    for rest in text.split("srcDir").skip(1) {
        let Some(value) = rest.trim_start().strip_prefix(":=") else { continue };
        let Some(value) = value.trim_start().strip_prefix('"') else { continue };
        let Some((dir, _)) = value.split_once('"') else { continue };
        let mut path = project.to_path_buf();
        for c in Path::new(dir).components() {
            match c {
                Component::Normal(c) => path.push(c),
                Component::CurDir => {}
                _ => {
                    return Err(Error::refused(format!(
                        "{}: the srcDir {dir:?} is not a directory of the package",
                        lakefile.display()
                    )));
                }
            }
        }
        if dir.is_empty() {
            return Err(Error::refused(format!("{}: a srcDir is empty", lakefile.display())));
        }
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    Ok(dirs)
}

/// The source of the library module `module` and its text: `<dir>/PATH.lean` for the one
/// directory `dir` of `dirs` ([source_dirs]) that has it, `PATH` its name with slashes for dots,
/// and none when no directory has it. A module two directories have is refused, as is a source
/// [read_run_source] refuses.
pub(crate) fn library_source(dirs: &[PathBuf], module: &str) -> Result<Option<(PathBuf, String)>> {
    let parts: Vec<&str> =
        module.split('.').map(|c| c.trim_start_matches('«').trim_end_matches('»')).collect();
    let (last, rest) = parts.split_last().expect("split yields one part");
    let mut found: Option<(PathBuf, String)> = None;
    for dir in dirs {
        let mut path = dir.clone();
        path.extend(rest);
        path.push(format!("{last}.lean"));
        let Some(text) = read_run_source(&path)? else { continue };
        if let Some((first, _)) = &found {
            return Err(Error::refused(format!(
                "{module} has sources at both {} and {}",
                first.display(),
                path.display()
            )));
        }
        found = Some((path, text));
    }
    Ok(found)
}

/// The source of the run module `module` ([library_imports]).
fn run_source(project: &Path, module: &str) -> PathBuf {
    let parts: Vec<&str> =
        module.split('.').map(|c| c.trim_start_matches('«').trim_end_matches('»')).collect();
    let mut path = project.to_path_buf();
    if parts.first() != Some(&RUN_LIBRARY) {
        path.push(RUN_LIBRARY);
    }
    let (last, dirs) = parts.split_last().expect("split yields one part");
    path.extend(dirs);
    path.push(format!("{last}.lean"));
    path
}

/// The text of a run module's source at `path`, none when it is missing: opened without
/// following a link or blocking, and refused unless it is a file of UTF-8.
pub(crate) fn read_run_source(path: &Path) -> Result<Option<String>> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path);
    let mut file = match opened {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(Error::refused(format!(
                "{} is a symbolic link: the run's imports are read only from its own modules",
                path.display()
            )));
        }
        Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
    };
    let fail = |e| Error::io(format!("reading {}", path.display()), e);
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(Error::refused(format!("{} is not a file", path.display())));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).map_err(fail)?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Error::refused(format!("{} is not UTF-8", path.display())))
}

/// A [`Lean`] that answers with given documents and records what it was asked, for tests.
#[derive(Clone, Debug, Default)]
pub struct ScriptedLean {
    /// The modules step's answer.
    pub modules: Option<LeanReport>,
    /// The module whose build fails, if any.
    pub failing_module: Option<String>,
    /// The replay's answer.
    pub replay: Option<ReplayReceipt>,
    /// The final check's answer.
    pub check_final: Option<LeanReport>,
    /// Each call, in order: the step and its argument.
    pub calls: Vec<String>,
    /// The Lean project whose sources the builds read, as lake does: with [Self::lib], each build
    /// writes an `.olean` for its module and every module it imports, directly or not, that has
    /// none yet (a module's source is `Certified/PATH.lean` or `PATH.lean` there).
    pub sources: Option<PathBuf>,
    /// The package's library build directory the builds write to.
    pub lib: Option<PathBuf>,
    /// The project whose run modules' imports the guarded proof reads
    /// ([crate::guard::StepLean::project]).
    pub project: Option<PathBuf>,
    /// Files each rewritten (to `rewritten`) once the call before it is recorded, as a step that
    /// writes outside what it may would.
    pub rewrites: Vec<(String, PathBuf)>,
}

impl ScriptedLean {
    fn answer<T: Clone>(v: &Option<T>, step: &str) -> Result<T> {
        v.clone().ok_or_else(|| Error::refused(format!("{step} wrote nothing")))
    }

    /// Records the call `call` and makes the rewrites it triggers ([Self::rewrites]).
    pub fn record(&mut self, call: String) -> Result<()> {
        for (after, path) in &self.rewrites {
            if *after == call {
                util::write(path, "rewritten")?;
            }
        }
        self.calls.push(call);
        Ok(())
    }

    /// Writes the oleans a build of `module` leaves ([Self::sources]).
    fn write_oleans(&self, module: &str) -> Result<()> {
        let (Some(sources), Some(lib)) = (&self.sources, &self.lib) else { return Ok(()) };
        let mut todo = vec![module.to_owned()];
        let mut seen = BTreeSet::new();
        while let Some(m) = todo.pop() {
            let path = m.replace('.', "/");
            let olean = lib.join(format!("{path}.olean"));
            if !seen.insert(m.clone()) || olean.exists() {
                continue;
            }
            let rel = format!("{path}.lean");
            let source = [sources.join(RUN_LIBRARY).join(&rel), sources.join(&rel)]
                .into_iter()
                .find(|p| p.exists());
            if let Some(source) = source {
                todo.extend(header_imports(&util::read_to_string(&source)?));
            }
            util::write(&olean, &m)?;
        }
        Ok(())
    }
}

impl Lean for ScriptedLean {
    fn modules(&mut self, request: &Path) -> Result<LeanReport> {
        self.record(format!("modules {}", request.display()))?;
        Self::answer(&self.modules, "modules")
    }

    fn build(&mut self, modules: &[String]) -> Result<()> {
        for m in modules {
            self.record(format!("build {m}"))?;
            if self.failing_module.as_deref() == Some(m) {
                return Err(Error::NotChecked(format!("{m} does not check")));
            }
            self.write_oleans(m)?;
        }
        Ok(())
    }

    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt> {
        self.record(format!("replay {}", request.display()))?;
        Self::answer(&self.replay, "replay")
    }

    fn check_final(&mut self, request: &Path) -> Result<LeanReport> {
        self.record(format!("check-final {}", request.display()))?;
        Self::answer(&self.check_final, "check-final")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lake").join(name)
    }

    fn report(name: &str) -> LeanReport {
        LeanReport::read(&util::read_to_string(&fixture(name)).unwrap()).unwrap()
    }

    fn receipt() -> ReplayReceipt {
        ReplayReceipt::read(&util::read_to_string(&fixture("replay_receipt.json")).unwrap())
            .unwrap()
    }

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    fn refusal<T: fmt::Debug>(r: Result<T>) -> String {
        match r {
            Err(e) => e.to_string(),
            Ok(v) => panic!("not refused: {v:?}"),
        }
    }

    #[test]
    fn settings() {
        assert_eq!(LakeSettings::from_env(env(&[])).unwrap(), LakeSettings::default());
        let s = LakeSettings::from_env(env(&[
            ("LEAN_MEMORY", "5000"),
            ("LEAN_NUM_THREADS", "4"),
            ("CERTIFY_LAKE_JOBS", "2"),
            ("CERTIFY_REPLAY_SHARDS", "3"),
            ("CERTIFY_WRAP", "  slot -n\t2 a\\b\nignored line"),
        ]))
        .unwrap();
        assert_eq!(s.memory_mb, 5000);
        assert_eq!(s.replay_memory_mb, 5000);
        assert_eq!(s.replay_shards, 3);
        assert_eq!(s.wrap, ["slot", "-n", "2", "a\\b"]);
        assert_eq!(
            s.wrap_caveat().unwrap(),
            "provenance: the builds ran through CERTIFY_WRAP=  slot -n\t2 a\\b\nignored line"
        );
        assert_eq!(LakeSettings::default().wrap_caveat(), None);
        let empty = LakeSettings::from_env(env(&[("LEAN_MEMORY", ""), ("CERTIFY_LAKE_JOBS", "")]));
        assert_eq!(empty.unwrap(), LakeSettings::default());
        for (k, v, want) in [
            ("CERTIFY_LAKE_JOBS", "0", "CERTIFY_LAKE_JOBS must be a positive integer"),
            ("CERTIFY_LAKE_JOBS", "01", "CERTIFY_LAKE_JOBS must be a positive integer"),
            ("LEAN_MEMORY", "3G", "LEAN_MEMORY must be a positive integer"),
            ("CERTIFY_REPLAY_MEMORY", "-1", "CERTIFY_REPLAY_MEMORY must be a positive integer"),
            ("CERTIFY_REPLAY_SHARDS", "x", "CERTIFY_REPLAY_SHARDS is not a positive number: x"),
        ] {
            assert_eq!(refusal(LakeSettings::from_env(env(&[(k, v)]))), want);
        }
    }

    fn lake() -> LakeLean {
        let settings = LakeSettings::from_env(env(&[
            ("LEAN_MEMORY", "4000"),
            ("LEAN_NUM_THREADS", "2"),
            ("CERTIFY_LAKE_JOBS", "3"),
            ("CERTIFY_REPLAY_MEMORY", "8000"),
            ("CERTIFY_WRAP", "slot -n 1"),
        ]))
        .unwrap();
        let mut l = LakeLean::new(
            "/opt/lean/bin/lake".into(),
            "/work/lean".into(),
            settings,
            PathBuf::from("/work/lean/.lake/certify-r.log"),
        );
        l.build_prefix = vec!["sandbox".into(), "/work/lean/.lake/build".into()];
        l.checker = Some(Checker {
            certify: frozen_certify(Path::new("/work/lean")),
            toolchain: "/opt/lean".into(),
            watched: Vec::new(),
            fingerprint: String::new(),
        });
        l
    }

    #[test]
    fn invocations() {
        let l = lake();
        let req = Path::new("/work/run/request.json");
        let all = [
            l.modules_invocation(req),
            l.build_invocation("Certified.r.Final"),
            l.replay_invocation(req, Path::new("/work/run/out/replay_receipt.json")),
            l.check_final_invocation(
                req,
                &final_args_example(),
                Path::new("/work/run/out/check_final.json"),
            ),
        ]
        .map(|i| i.to_string())
        .join("\n\n");
        assert_data_eq!(
            all,
            str![[r#"
cd /work/lean
LEAN_NUM_THREADS=2
CERTIFY_LAKE_JOBS=3
CERTIFY_LEAN_THREADS=2
LEAN_MEMORY=4000
slot -n 1 /opt/lean/bin/lake env /work/lean/.lake/certify-tool/certify modules /work/run/request.json

cd /work/lean
LEAN_NUM_THREADS=2
CERTIFY_LAKE_JOBS=3
CERTIFY_LEAN_THREADS=2
LEAN_MEMORY=4000
slot -n 1 sandbox /work/lean/.lake/build env LEAN_NUM_THREADS=3 /opt/lean/bin/lake -KleanMemory=4000 build Certified.r.Final

cd /work/lean
LEAN_NUM_THREADS=2
CERTIFY_LAKE_JOBS=3
CERTIFY_LEAN_THREADS=2
LEAN_MEMORY=4000
/opt/lean/bin/lake env /work/lean/.lake/certify-tool/certify replay /work/run/request.json --memory 8000 --shards 1 --toolchain /opt/lean --document /work/run/out/replay_receipt.json

cd /work/lean
LEAN_NUM_THREADS=2
CERTIFY_LAKE_JOBS=3
CERTIFY_LEAN_THREADS=2
LEAN_MEMORY=4000
/opt/lean/bin/lake env /work/lean/.lake/certify-tool/certify check-final /work/run/request.json r.Shape 6001 --report /work/run/out/check_final.json
"#]]
        );
    }

    #[test]
    fn header_imports_end_at_the_first_command() {
        let text = "/- a /- nested -/ comment -/\n-- a line\nmodule\nprelude\nimport A.B -- after\n\
            public import C\nmeta import all D.«x»\npublic meta import E/- c -/import F\n\n\
            import G\nnamespace X\nimport H\n";
        assert_eq!(header_imports(text), ["A.B", "C", "D.«x»", "E", "F", "G"]);
        assert_eq!(header_imports("import A\nimport «a b»\nimport B\n"), ["A"]);
        assert_eq!(header_imports("import A\n/- open"), ["A"]);
        assert!(header_imports("theorem t : True := trivial\nimport A\n").is_empty());
    }

    /// The library imports are those of the run's modules and of the run modules they import,
    /// outside the run; a missing module is skipped and a link refused.
    #[test]
    fn library_imports_of_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        for (path, text) in [
            ("Certified/r/Proofs.lean", "import r.Gen\nimport Lib.Extra\n"),
            ("Certified/r/Gen.lean", "import Lib.Base\nimport Certify.Data.Lowering\n"),
            ("Certified/r/Other.lean", "import Lib.Unread\n"),
            ("Lib/Extra.lean", "import Lib.Unread\n"),
        ] {
            util::write(&project.join(path), text).unwrap();
        }
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let imports = library_imports(project, &list(&["r.Proofs", "r.Missing"])).unwrap();
        assert_eq!(
            imports.into_iter().collect::<Vec<_>>(),
            ["Certify.Data.Lowering", "Lib.Base", "Lib.Extra"]
        );
        let imports = library_imports(project, &list(&["Certified.r.Gen"])).unwrap();
        assert_eq!(imports.into_iter().collect::<Vec<_>>(), ["Certify.Data.Lowering", "Lib.Base"]);
        std::os::unix::fs::symlink(
            project.join("Lib/Extra.lean"),
            project.join("Certified/r/Link.lean"),
        )
        .unwrap();
        let shown = refusal(library_imports(project, &list(&["r.Link"])));
        assert_data_eq!(
            shown.replace(project.to_str().unwrap(), "<tmp>"),
            str![
                "<tmp>/Certified/r/Link.lean is a symbolic link: the run's imports are read only from its own modules"
            ]
        );
    }

    /// The source directories are the package's and each `srcDir` of its lakefile, once each; a
    /// module's source is in the one that has it, and one two have, or a `srcDir` outside the
    /// package, is refused.
    #[test]
    fn library_sources_under_src_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        assert_eq!(source_dirs(project).unwrap(), [project]);
        util::write(
            &project.join("lakefile.lean"),
            "lean_lib A where\n  srcDir := \"tv\"\nlean_lib B where\n  srcDir := \"./tv\"\n\
             lean_exe c where\n  srcDir := \"tests/c\"\n",
        )
        .unwrap();
        let dirs = source_dirs(project).unwrap();
        assert_eq!(dirs, [project.to_path_buf(), project.join("tv"), project.join("tests/c")]);
        util::write(&project.join("tv/Tv/Walk.lean"), "-- Walk.\n").unwrap();
        util::write(&project.join("Lib/Base.lean"), "-- Base.\n").unwrap();
        let found = |m: &str| library_source(&dirs, m).unwrap().map(|(p, _)| p);
        assert_eq!(found("Tv.Walk"), Some(project.join("tv/Tv/Walk.lean")));
        assert_eq!(found("Lib.«Base»"), Some(project.join("Lib/Base.lean")));
        assert_eq!(found("Tv.Missing"), None);
        util::write(&project.join("tests/c/Lib/Base.lean"), "-- Again.\n").unwrap();
        let both = refusal(library_source(&dirs, "Lib.Base"));
        util::write(&project.join("lakefile.lean"), "lean_lib A where\n  srcDir := \"../up\"\n")
            .unwrap();
        let out = refusal(source_dirs(project));
        assert_data_eq!(
            format!("{both}\n{out}").replace(project.to_str().unwrap(), "<tmp>"),
            str![[r#"
Lib.Base has sources at both <tmp>/Lib/Base.lean and <tmp>/tests/c/Lib/Base.lean
<tmp>/lakefile.lean: the srcDir "../up" is not a directory of the package
"#]]
        );
    }

    #[test]
    fn module_lists() {
        assert_eq!(
            module_list(&report("modules.json")).unwrap(),
            ["Certified.r.Statement", "Certified.r.Proof", "Certified.r.Final"]
        );
        let mut r = report("modules.json");
        r.probes.insert("modules".into(), serde_json::json!([]));
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r is empty: nothing to build"]
        );
        r.probes.insert("modules".into(), serde_json::json!(["A", "A"]));
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r lists A twice"]
        );
        r.probes.insert("modules".into(), serde_json::json!(["+A"]));
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r holds '+A', not a module name"]
        );
        r.probes.insert("modules".into(), serde_json::json!([1]));
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r holds 1, not a module name"]
        );
        r.probes.insert("modules".into(), serde_json::json!("A"));
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r is not a list"]
        );
        r.probes.clear();
        assert_data_eq!(
            refusal(module_list(&r)),
            str!["the module list of Certified.r is missing (no modules probe)"]
        );
        for bad in ["", "A..B", "A.", "A:olean", "A B", "@pkg", "-x"] {
            assert!(!is_module_name(bad), "{bad}");
        }
        assert!(!is_module_name("Certified.«a b».C"));
        assert!(is_module_name("Certified.«x»"));
    }

    fn scripted() -> ScriptedLean {
        ScriptedLean {
            modules: Some(report("modules.json")),
            failing_module: None,
            replay: Some(receipt()),
            check_final: Some(report("check_final.json")),
            calls: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn proves() {
        let mut lean = scripted();
        let proved =
            prove(&mut lean, Path::new("run/request.json"), &Published::of_run("r")).unwrap();
        assert_eq!(proved.built.len(), 3);
        assert_eq!(proved.replay.closure, 5);
        assert_data_eq!(
            lean.calls.join("\n"),
            str![[r#"
modules run/request.json
build Certified.r.Statement
build Certified.r.Proof
build Certified.r.Final
replay run/request.json
check-final run/request.json
"#]]
        );
    }

    #[test]
    fn refuses() {
        let req = Path::new("request.json");
        let published = Published::of_run("r");
        let mut lean = scripted();
        lean.modules.as_mut().unwrap().probes.insert("modules".into(), serde_json::json!([]));
        assert_data_eq!(
            refusal(prove(&mut lean, req, &published)),
            str!["the module list of Certified.r is empty: nothing to build"]
        );
        assert_eq!(lean.calls, ["modules request.json"]);

        let mut lean = scripted();
        lean.failing_module = Some("Certified.r.Proof".into());
        assert_data_eq!(
            refusal(prove(&mut lean, req, &published)),
            str!["Certified.r.Proof does not check"]
        );
        assert!(!lean.calls.iter().any(|c| c.starts_with("replay")));

        let mut lean = scripted();
        lean.replay = None;
        assert_data_eq!(refusal(prove(&mut lean, req, &published)), str!["replay wrote nothing"]);

        // A receipt the strict check refuses stops the run before the final check.
        let mut lean = scripted();
        lean.replay.as_mut().unwrap().axioms_allowed.push("Lean.ofReduceBool".into());
        assert_data_eq!(
            refusal(prove(&mut lean, req, &published)),
            str![
                "the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay allows the axioms [propext, Classical.choice, Quot.sound, Lean.ofReduceBool], not exactly Classical.choice, Quot.sound, propext"
            ]
        );
        assert!(!lean.calls.iter().any(|c| c.starts_with("check-final")));
        let mut lean = scripted();
        assert_data_eq!(
            refusal(prove(&mut lean, req, &Published::of_run("s"))),
            str![
                "the kernel replay of the closure of Certified.s.Final.final is not accounted for: the replay is of the closure of Certified.r.Final.final, not of the published Certified.s.Final.final"
            ]
        );

        let mut lean = scripted();
        lean.check_final.as_mut().unwrap().theorems[0].status = TheoremStatus::Failed;
        lean.check_final.as_mut().unwrap().theorems[0].why = Some("type mismatch".into());
        assert_data_eq!(
            refusal(prove(&mut lean, req, &published)),
            str![
                "the checker refuses the published statement of Certified.r.Final: Certified.r.Final.final is Failed: type mismatch"
            ]
        );
        let mut lean = scripted();
        lean.check_final.as_mut().unwrap().theorems.clear();
        assert_data_eq!(
            refusal(prove(&mut lean, req, &published)),
            str![
                "the checker refuses the published statement of Certified.r.Final: it reports no theorem"
            ]
        );
    }

    #[test]
    fn receipts() {
        type Edit = fn(&mut ReplayReceipt);
        let published = Published::of_run("r");
        check_receipt(&receipt(), &published).unwrap();
        // The first five passed the check this one replaced, which read neither the published
        // names nor the exact allowlist, the closure's order or its counts.
        let cases: [(&str, Edit); 15] = [
            ("another theorem", |r| r.theorem = "Certified.s.Final.final".into()),
            ("another statement", |r| r.statement = "Certified.r.Final.Other".into()),
            ("two axioms allowed", |r| r.axioms_allowed.retain(|a| a != "Classical.choice")),
            ("an unsorted closure", |r| r.constants.swap(0, 1)),
            ("kinds miscounted", |r| {
                r.kinds.insert("axiom".into(), 2);
            }),
            ("a constant not replayed", |r| r.replayed_count = 4),
            ("a constant trusted", |r| r.trusted_count = 1),
            ("a constant unaccounted for", |r| r.unaccounted = vec!["X".into()]),
            ("sorry", |r| r.sorry_present = true),
            ("another axiom", |r| r.axioms.push("Lean.ofReduceBool".into())),
            ("a shard that failed", |r| r.shards[0].exit = 1),
            ("a shard misnumbered", |r| r.shards[0].of = 2),
            ("proofs miscounted", |r| r.theorem_proofs = 2),
            ("a checker that failed", |r| r.checker.exit = 137),
            ("no shard", |r| r.shards.clear()),
        ];
        let mut out = String::new();
        for (name, edit) in cases {
            let mut r = receipt();
            edit(&mut r);
            out.push_str(&format!("{name}: {}\n", refusal(check_receipt(&r, &published))));
        }
        assert_data_eq!(
            out,
            str![[r#"
another theorem: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay is of the closure of Certified.s.Final.final, not of the published Certified.r.Final.final
another statement: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay's statement is Certified.r.Final.Other, not the published Certified.r.Final.Statement
two axioms allowed: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay allows the axioms [propext, Quot.sound], not exactly Classical.choice, Quot.sound, propext
an unsorted closure: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay's closure is not sorted or names a constant twice: Classical.choice before Certified.r.Final.final
kinds miscounted: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay counts the kinds {"axiom": 2, "inductive": 1, "theorem": 1}, not its closure's {"axiom": 3, "inductive": 1, "theorem": 1}
a constant not replayed: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay checked 4 of 5 constants
a constant trusted: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay trusted 1 constants: []
a constant unaccounted for: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay left 1 constants unaccounted for
sorry: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the closure uses sorryAx
another axiom: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the closure uses the axiom Lean.ofReduceBool, which is not allowed
a shard that failed: the kernel replay of the closure of Certified.r.Final.final is not accounted for: replay shard 0 of 1 exits 1
a shard misnumbered: the kernel replay of the closure of Certified.r.Final.final is not accounted for: replay shard 0 of 2 is listed as shard 0 of 1
proofs miscounted: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay counts 2 theorem proofs, not its closure's 1
a checker that failed: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay checker exits 137
no shard: the kernel replay of the closure of Certified.r.Final.final is not accounted for: the replay ran no shard

"#]]
        );
    }

    /// A sysroot under `dir` whose lake exits with `code`, or has none.
    fn sysroot(dir: &Path, code: Option<i32>) -> IsoLean {
        let bin = dir.join(format!("sysroot-{code:?}/bin"));
        std::fs::create_dir_all(&bin).unwrap();
        if let Some(code) = code {
            util::write_executable(&bin.join("lake"), format!("#!/bin/sh\nexit {code}\n"), 0o755);
        }
        IsoLean { bin, env: Vec::new() }
    }

    #[test]
    fn runs_lake_in_a_pristine_checkout() {
        // The driver's log goes into the package's .lake, which a pristine checkout lacks
        // (build_certify_tool's fix in tools/certify/inputs.sh): it is made before lake starts.
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join(".lake/certify-r.log");
        let mut lean =
            LakeLean::new("true".into(), t.path().into(), LakeSettings::default(), log.clone());
        let e = refusal(lean.build(&["A".into()]));
        assert!(e.starts_with("a build runs only from the sysroot"), "{e}");
        lean.iso = Some(sysroot(t.path(), Some(0)));
        lean.build(&["A".into()]).unwrap();
        assert!(log.is_file());
    }

    #[test]
    fn the_checker_is_frozen_outside_the_build() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let exec = |path: &Path, text: String| util::write_executable(path, text, 0o755);
        let ran = root.join("ran");
        // A stand-in lake: `build certify` makes the package's certify, which writes the replay's
        // receipt; `env PROG ARGS` runs PROG; `exe certify ARGS` the package's certify.
        let certify = format!(
            "#!/bin/sh\necho \"built $*\" >> {ran}\nif [ \"$1\" = replay ]; then\n  for a; do [ \"$p\" = --document ] && o=$a; p=$a; done\n  mkdir -p \"$(dirname \"$o\")\" && cp {receipt} \"$o\"\nfi\nexit 0\n",
            ran = ran.display(),
            receipt = fixture("replay_receipt.json").display()
        );
        let lake = root.join("lake");
        exec(
            &lake,
            format!(
                "#!/bin/sh\ncase $1 in -K*) shift;; esac\ncase $1 in\n build) mkdir -p .lake/build/bin && printf '%s' '{certify}' > .lake/build/bin/certify && chmod +x .lake/build/bin/certify;;\n env) shift; exec \"$@\";;\n exe) shift 2; exec .lake/build/bin/certify \"$@\";;\nesac\n"
            ),
        );
        let project = root.join("lean");
        util::write(&project.join("lakefile.lean"), "import Lake\n").unwrap();
        let request = project.join("run/request.json");
        util::write(&request, util::read_to_string(&fixture("request.json")).unwrap()).unwrap();
        let toolchain =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provenance/toolchain");
        let driver = root.join("driver");
        exec(&driver, "#!/bin/sh\n".into());
        let mut l =
            LakeLean::new(lake, project.clone(), LakeSettings::default(), root.join("lake.log"));
        l.iso = Some(IsoLean { bin: root.into(), env: Vec::new() });
        let not_frozen = refusal(l.replay(&request));
        l.freeze_checker(&toolchain, vec![driver.clone()]).unwrap();
        let frozen = frozen_certify(&project);
        let mut out = vec![
            format!("not frozen: {not_frozen}"),
            format!("frozen: {} {}", frozen.is_file(), project.join(".lake/build/bin").exists()),
        ];
        // A build that plants another certify where lake exe and lake env's PATH find it.
        let planted = project.join(".lake/build/bin/certify");
        exec(&planted, format!("#!/bin/sh\necho \"planted $*\" >> {}\n", ran.display()));
        out.push(format!("planted, check: {}", refusal(l.check_frozen())));
        out.push(format!("planted, replay: {}", refusal(l.replay(&request))));
        out.push(format!("planted, check-final: {}", refusal(l.check_final(&request))));
        std::fs::remove_dir_all(project.join(".lake/build/bin")).unwrap();
        l.check_frozen().unwrap();
        l.replay(&request).unwrap();
        // The frozen copy, the driver or the toolchain changed since the freeze.
        for changed in [&frozen, &driver, &project.join("lakefile.lean")] {
            let before = util::read(changed).unwrap();
            exec(changed, "#!/bin/sh\necho changed\n".into());
            out.push(format!("changed {}: {}", changed.display(), refusal(l.check_frozen())));
            util::write(changed, before).unwrap();
        }
        l.check_frozen().unwrap();
        out.push(util::read_to_string(&ran).unwrap());
        let out = out.join("\n").replace(root.to_str().unwrap(), "<tmp>");
        assert_data_eq!(
            out,
            str![[r#"
not frozen: the certify executable is not frozen: the steps never run the one in the package's build directory
frozen: true false
planted, check: the checkout has executables lake env would run before the toolchain's: <tmp>/lean/.lake/build/bin
planted, replay: the checkout has executables lake env would run before the toolchain's: <tmp>/lean/.lake/build/bin
planted, check-final: the checkout has executables lake env would run before the toolchain's: <tmp>/lean/.lake/build/bin
changed <tmp>/lean/.lake/certify-tool/certify: building the proof changed the toolchain, the frozen checker or the driver
changed <tmp>/driver: building the proof changed the toolchain, the frozen checker or the driver
changed <tmp>/lean/lakefile.lean: building the proof changed the toolchain, the frozen checker or the driver
built replay <tmp>/lean/run/request.json --memory 3000 --shards 1 --toolchain [..]/tests/fixtures/provenance/toolchain --document <tmp>/lean/run/out/replay_receipt.json

"#]]
        );
    }

    #[test]
    fn runs_lake() {
        let t = tempfile::tempdir().unwrap();
        let run = t.path().join("run");
        let request = run.join("request.json");
        let req = util::read_to_string(&fixture("request.json")).unwrap();
        util::write(&request, &req).unwrap();
        // A stale report is removed before lake runs, never read.
        util::write(
            &run.join("out/lean_report.json"),
            util::read(&fixture("modules.json")).unwrap(),
        )
        .unwrap();
        let log = t.path().join("lake.log");
        let mut ok =
            LakeLean::new("true".into(), t.path().into(), LakeSettings::default(), log.clone());
        let e = refusal(ok.modules(&request));
        assert!(e.starts_with("the certify executable is not frozen"), "{e}");
        ok.checker = Some(Checker {
            certify: frozen_certify(t.path()),
            toolchain: "/opt/lean".into(),
            watched: Vec::new(),
            fingerprint: String::new(),
        });
        let e = refusal(ok.modules(&request));
        assert!(
            e.starts_with("lake env .lake/certify-tool/certify modules wrote no lean_report at "),
            "{e}"
        );
        assert!(!run.join("out/lean_report.json").exists());
        ok.iso = Some(sysroot(t.path(), Some(0)));
        ok.build(&["A".into()]).unwrap();

        let mut fail =
            LakeLean::new("false".into(), t.path().into(), LakeSettings::default(), log.clone());
        fail.checker = ok.checker.clone();
        fail.iso = Some(sysroot(t.path(), Some(1)));
        let e = fail.build(&["A".into(), "B".into()]).unwrap_err();
        assert!(matches!(e, Error::NotChecked(_)), "{e:?}");
        assert!(e.to_string().starts_with("A does not check (exit status 1; see "), "{e}");
        // A step wrapper that refused to start the build: never a module that does not check.
        fail.iso = Some(sysroot(t.path(), Some(step::REFUSED)));
        let e = fail.build(&["A".into()]).unwrap_err();
        assert!(matches!(e, Error::Refused { .. }), "{e:?}");
        let refused = "A was not built: its step refused to start it (exit status 125; see ";
        assert!(e.to_string().starts_with(refused), "{e}");
        let e = refusal(fail.replay(&request));
        assert!(
            e.starts_with("lake env .lake/certify-tool/certify replay failed (exit status 1; see "),
            "{e}"
        );
        assert!(log.exists());

        let mut missing =
            LakeLean::new(t.path().join("no-lake"), t.path().into(), LakeSettings::default(), log);
        let e = refusal(missing.modules_invocation(&request).run(&t.path().join("l").into()));
        assert!(e.starts_with("running "), "{e}");
        missing.iso = Some(sysroot(t.path(), None));
        let e = refusal(missing.build(&["A".into()]));
        assert!(e.starts_with("A does not check (exit status 127; see "), "{e}");
    }

    /// With a run directory, a certify step runs in its sandbox and gets its request at
    /// [RUN_MOUNT], mounted from the directory's handle: a request renamed over, linked in place or
    /// never written by the run is refused before the step, and a step during which the directory
    /// A run's log is opened through the run's directory's handle: a link planted in its place is
    /// refused before the process starts, never followed, and so is a link at a log by path.
    #[test]
    fn a_log_link_is_never_followed() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let staging = Arc::new(util::private_run_dir(root, Path::new("runs"), "r").unwrap());
        let outside = root.join("outside.log");
        util::write(&outside, "kept\n").unwrap();
        let ran = root.join("ran");
        let inv = Invocation {
            argv: vec!["sh".into(), "-c".into(), format!("echo out; : > {}", ran.display())],
            env: Vec::new(),
            dir: root.into(),
            keep_fds: Vec::new(),
        };
        let held = Log::Held { dir: staging.clone(), name: "lake.log".into() };
        inv.run(&held).unwrap();
        let mut out = vec![format!(
            "log: {}",
            util::read_to_string(&staging.path().join("lake.log")).unwrap().trim_end()
        )];
        std::fs::remove_file(&ran).unwrap();
        std::fs::remove_file(staging.path().join("lake.log")).unwrap();
        std::os::unix::fs::symlink(&outside, staging.path().join("lake.log")).unwrap();
        out.push(refusal(inv.run(&held)).replace(staging.shown().to_str().unwrap(), "<run>"));
        out.push(format!("ran: {}", ran.exists()));
        std::os::unix::fs::symlink(&outside, root.join("link.log")).unwrap();
        out.push(
            refusal(inv.run(&Log::Path(root.join("link.log"))))
                .replace(root.to_str().unwrap(), "<tmp>"),
        );
        out.push(format!("ran: {}", ran.exists()));
        out.push(format!("outside: {}", util::read_to_string(&outside).unwrap().trim_end()));
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
log: out
<run>/lake.log is a symbolic link: a run's log is never followed elsewhere
ran: false
opening <tmp>/link.log: Too many levels of symbolic links (os error 40)
ran: false
outside: kept
"#]]
        );
    }

    /// Only the modules step's sandbox may write the run's library: it binds exactly
    /// `Certified/<name>` writable, made where missing, and every other step binds nothing more;
    /// a link at `Certified` or `Certified/<name>`, or a name that is not one module component,
    /// is refused.
    #[test]
    fn only_the_modules_step_writes_the_run_library() {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let t = tempfile::tempdir_in(target).unwrap();
        let root = t.path().canonicalize().unwrap();
        let staging = Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap());
        let request = staging.path().join("request.json");
        let req = run::whole_request(staging.path());
        util::write(&request, &req).unwrap();
        let mut lean = LakeLean::new(
            "lake".into(),
            root.clone(),
            LakeSettings::default(),
            root.join("lake.log"),
        );
        lean.staging = Some(staging);
        lean.expect(&request, util::sha256(req.as_bytes()));
        let base = SandboxConfig::home_from_env(root.join(".lake/build")).unwrap().mounts.len();
        let pkg = |e: String| e.replace(root.to_str().unwrap(), "<pkg>");
        let extra = |lean: &LakeLean, modules: bool| match lean.step_sandbox(&request, &[], modules)
        {
            Ok(cfg) => {
                let mounts = cfg.unwrap().mounts;
                let added = &mounts[base..mounts.len() - 1];
                pkg(format!(
                    "{added:?}, then {:?}",
                    mounts.last().map(|m| matches!(m, sandbox::Mount::Sealed { .. }))
                ))
            }
            Err(e) => pkg(e.to_string()),
        };
        let mut out = vec![format!("modules: {}", extra(&lean, true))];
        out.push(format!("made: {}", root.join("Certified/entry_f4f02513").is_dir()));
        out.push(format!("other steps: {}", extra(&lean, false)));
        let outside = root.join("outside");
        util::create_dir(&outside).unwrap();
        std::fs::remove_dir(root.join("Certified/entry_f4f02513")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Certified/entry_f4f02513")).unwrap();
        out.push(format!("linked library: {}", extra(&lean, true)));
        std::fs::remove_file(root.join("Certified/entry_f4f02513")).unwrap();
        std::fs::remove_dir(root.join("Certified")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Certified")).unwrap();
        out.push(format!("linked Certified: {}", extra(&lean, true)));
        out.push(format!("outside: {}", std::fs::read_dir(&outside).unwrap().count()));
        out.push(pkg(refusal(run_library(&root, "a/b"))));
        out.push(pkg(refusal(run_library(&root, ""))));
        assert_data_eq!(
            out.join(
                "
"
            ),
            str![[r#"
modules: [Bind { path: "<pkg>/Certified/entry_f4f02513", writable: true, hardened: true }], then Some(true)
made: true
other steps: [], then Some(true)
linked library: <pkg>/Certified/entry_f4f02513 is a symbolic link or not a directory: a run's directories must be plain directories of the checkout
linked Certified: <pkg>/Certified is a symbolic link or not a directory: a run's directories must be plain directories of the checkout
outside: 0
the run name "a/b" is not one Lean module component ([A-Za-z0-9_])
the run name "" is not one Lean module component ([A-Za-z0-9_])
"#]]
        );
    }

    /// is moved, a link to another put where it was, and then put back writes only to the run's
    /// directory.
    #[test]
    fn a_step_gets_the_run_directory_from_its_handle() {
        if let Err(e) = sandbox::check_userns() {
            eprintln!("skipped: {e}");
            return;
        }
        // Outside /tmp, which the sandbox replaces.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let t = tempfile::tempdir_in(target).unwrap();
        let root = t.path().canonicalize().unwrap();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        // A stand-in certify: records the request it got in the run's out directory and tries to
        // overwrite the request and to write beside it; for a run whose out directory holds a race
        // file, says it is ready and waits for a go file first; then writes the report, says it is
        // done and, racing, waits for a back file.
        let certify = root.join("certify");
        util::write_executable(
            &certify,
            format!(
                "#!/bin/sh\nd=$(dirname \"$2\"); o=\"$d/out\"\necho \"$2\" >> \"$o/ran\"\n(echo '{{}}' > \"$2\") 2>/dev/null && : > \"$o/overwrote\"\n(: > \"$d/beside\") 2>/dev/null && : > \"$o/beside\"\nif [ -f \"$o/race\" ]; then\n  : > \"$o/ready\"\n  n=0; while [ ! -f \"$o/go\" ] && [ $n -lt 2000 ]; do sleep 0.01; n=$((n+1)); done\nfi\ncp {report} \"$o/lean_report.json\"\n: > \"$o/done\"\nif [ -f \"$o/race\" ]; then\n  n=0; while [ ! -f \"$o/back\" ] && [ $n -lt 2000 ]; do sleep 0.01; n=$((n+1)); done\nfi\n",
                report = fixture("modules.json").display(),
            ),
            0o755,
        );
        let lake = root.join("lake");
        util::write_executable(&lake, "#!/bin/sh\n[ \"$1\" = env ] && shift\nexec \"$@\"\n", 0o755);
        let req = run::whole_request(&root.join("first"));
        let digest = util::sha256(req.as_bytes());
        let mut lean =
            LakeLean::new(lake, root.clone(), LakeSettings::default(), root.join("lake.log"));
        lean.checker = Some(Checker {
            certify,
            toolchain: "/opt/lean".into(),
            watched: Vec::new(),
            fingerprint: String::new(),
        });
        let staged = |lean: &mut LakeLean| {
            let staging = Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap());
            for d in RUN_OUTPUTS {
                staging.mkdir(d).unwrap();
            }
            let request = staging.path().join("request.json");
            util::write(&request, run::whole_request(staging.path())).unwrap();
            lean.staging = Some(staging.clone());
            lean.expect(&request, digest);
            (staging, request)
        };
        let ran =
            |s: &HeldDir| std::fs::read_to_string(s.path().join("out/ran")).unwrap_or_default();
        let name = |e: String, s: &HeldDir| e.replace(s.shown().to_str().unwrap(), "<run>");
        let mut out = Vec::new();

        // The step gets the request at the fixed path and its report is read.
        let (staging, request) = staged(&mut lean);
        out.push(format!("modules: {}", lean.modules(&request).unwrap().module));
        out.push(format!("handed: {}", ran(&staging).trim_end()));
        // The request is mounted read-only: the step can neither overwrite it nor write beside it.
        let kept = util::sha256(&util::read(&request).unwrap()) == digest;
        out.push(format!("request kept: {kept}"));
        let wrote = ["overwrote", "beside"].map(|f| staging.path().join("out").join(f).exists());
        out.push(format!("overwrote, wrote beside: {wrote:?}"));
        out.push(format!("beside: {}", staging.path().join("beside").exists()));

        // Renamed over before the step: refused, and the step never runs.
        let (staging, request) = staged(&mut lean);
        util::write(&root.join("other.json"), req.replace("Certified", "Other")).unwrap();
        std::fs::rename(root.join("other.json"), staging.shown().join("request.json")).unwrap();
        out.push(name(refusal(lean.modules(&request)), &staging));
        out.push(format!("ran: {:?}", ran(&staging)));

        // A link to a copy of the same bytes: refused.
        let (staging, request) = staged(&mut lean);
        util::write(&root.join("copy.json"), &req).unwrap();
        std::fs::remove_file(staging.shown().join("request.json")).unwrap();
        std::os::unix::fs::symlink(root.join("copy.json"), staging.shown().join("request.json"))
            .unwrap();
        out.push(name(refusal(lean.modules(&request)), &staging));

        // A request the run did not write: refused.
        let (staging, _) = staged(&mut lean);
        let stray = staging.path().join("stray.json");
        util::write(&stray, &req).unwrap();
        out.push(refusal(lean.modules(&stray)).replace(staging.path().to_str().unwrap(), "<held>"));

        // Moved while the step runs, a link to the outside directory in its place, and put back
        // before it ends: the step's writes all land in the run's directory.
        let (staging, request) = staged(&mut lean);
        util::write(&staging.path().join("out/race"), "").unwrap();
        let (held, shown) = (staging.path().to_path_buf(), staging.shown().to_path_buf());
        let (moved, link_to) = (root.join("moved"), outside.clone());
        let racer = std::thread::spawn(move || {
            let wait = |f: &str| {
                for _ in 0..2000 {
                    if held.join(f).exists() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                panic!("the step never wrote {f}");
            };
            wait("out/ready");
            std::fs::rename(&shown, &moved).unwrap();
            std::os::unix::fs::symlink(&link_to, &shown).unwrap();
            util::write(&held.join("out/go"), "").unwrap();
            wait("out/done");
            std::fs::remove_file(&shown).unwrap();
            std::fs::rename(&moved, &shown).unwrap();
            util::write(&held.join("out/back"), "").unwrap();
        });
        let raced = lean.modules(&request).map(|r| r.module);
        racer.join().unwrap();
        out.push(format!("raced: {raced:?}"));
        out.push(format!("outside: {:?}", std::fs::read_dir(&outside).unwrap().count()));
        let kept = staging.path().join("out/lean_report.json").is_file();
        out.push(format!("report kept: {kept}"));
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
modules: Certified.r
handed: /tmp/certify-run/request.json
request kept: true
overwrote, wrote beside: [false, false]
beside: false
<run>/request.json is not the file the run wrote: its contents changed
ran: ""
<run>/request.json is not the file the run wrote: it is a symbolic link
<held>/stray.json is not a request the run wrote
raced: Ok("Certified.r")
outside: 0
report kept: true
"#]]
        );
    }

    /// A step's output directory is opened once below the run's handle without following a link,
    /// before anything is removed: an `out` that is a link to another directory is refused before
    /// the step runs, and the stale report there, outside the run, is kept.
    #[test]
    fn an_output_directory_link_is_never_followed() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let ran = root.join("ran");
        let certify = root.join("certify");
        util::write_executable(&certify, format!("#!/bin/sh\n: > {}\n", ran.display()), 0o755);
        let lake = root.join("lake");
        util::write_executable(&lake, "#!/bin/sh\n[ \"$1\" = env ] && shift\nexec \"$@\"\n", 0o755);
        let mut lean =
            LakeLean::new(lake, root.clone(), LakeSettings::default(), root.join("lake.log"));
        lean.checker = Some(Checker {
            certify,
            toolchain: "/opt/lean".into(),
            watched: Vec::new(),
            fingerprint: String::new(),
        });
        let staging = Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap());
        staging.mkdir(sandbox::RUN_REPLAY).unwrap();
        let outside = root.join("outside");
        util::write(&outside.join("lean_report.json"), "canary\n").unwrap();
        std::os::unix::fs::symlink(&outside, staging.shown().join(sandbox::RUN_OUT)).unwrap();
        let req = util::read_to_string(&fixture("request.json")).unwrap();
        let request = staging.path().join("request.json");
        util::write(&request, &req).unwrap();
        lean.staging = Some(staging.clone());
        lean.expect(&request, util::sha256(req.as_bytes()));
        let e = refusal(lean.modules(&request)).replace(staging.shown().to_str().unwrap(), "<run>");
        let canary = util::read_to_string(&outside.join("lean_report.json")).unwrap();
        assert_data_eq!(
            format!("{e}\nran: {}\ncanary: {canary}", ran.exists()),
            str![[r#"
<run>/out is a symbolic link or not a directory: a run's directories are never followed elsewhere
ran: false
canary: canary

"#]]
        );
    }

    /// A report is read through the output directory the current request's steps hold, the one its
    /// builds wrote through: an out directory put in its place since is never read, and nothing is
    /// read before a step of the request holds one, or outside the run's outputs.
    #[test]
    fn a_report_is_read_through_the_held_output() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let staging = Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap());
        for d in RUN_OUTPUTS {
            staging.mkdir(d).unwrap();
        }
        let request = staging.path().join("request.json");
        let mut lean =
            LakeLean::new("lake".into(), root.clone(), LakeSettings::default(), root.join("log"));
        lean.staging = Some(staging.clone());
        lean.current = Some(request.clone());
        let report = staging.path().join("out/lean_report.json");
        let held = |e: String| e.replace(staging.path().to_str().unwrap(), "<held>");
        let mut out = vec![held(refusal(lean.read_report(&report)))];
        lean.hold_outputs(&request, true).unwrap();
        util::write(&report, "held\n").unwrap();
        let shown = staging.shown();
        std::fs::rename(shown.join("out"), root.join("old-out")).unwrap();
        util::write(&shown.join("out/lean_report.json"), "swapped\n").unwrap();
        out.push(lean.read_report(&report).unwrap());
        out.push(held(refusal(lean.read_report(&staging.path().join("lean_report.json")))));
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
<held>/out/lean_report.json is not a report of the run's out or replay that the current request's steps hold
held

<held>/lean_report.json is not a report of the run's out or replay that the current request's steps hold
"#]]
        );
    }

    /// A control's steps run in the mutant's own directory, held below the run's: only a mutant's
    /// request is entered, with the digest the run took; its outputs are made, the builds get its
    /// descriptor, and the run's own steps come back after.
    #[test]
    fn a_control_runs_in_the_mutant_directory() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let staging = Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap());
        let request = staging.path().join("certify_request.json");
        let mutant = staging.path().join("negatives/evm-add-sub/certify_request.json");
        util::write(&mutant, "{}\n").unwrap();
        let digest = util::sha256(b"{}\n");
        let mut lean =
            LakeLean::new("lake".into(), root.clone(), LakeSettings::default(), root.join("log"));
        lean.staging = Some(staging.clone());
        lean.current = Some(request.clone());
        lean.replay_receipt = Some(staging.path().join("out/replay_receipt.json"));
        let run = |e: String| {
            e.replace(staging.path().to_str().unwrap(), "<held>")
                .replace(staging.shown().to_str().unwrap(), "<run>")
        };
        let mut out = vec![
            run(refusal(lean.enter_control(&request, digest))),
            run(refusal(lean.enter_control(&mutant, util::sha256(b"other")))),
        ];
        let held = lean.enter_control(&mutant, digest).unwrap();
        let inner = lean.staging.clone().unwrap();
        let dir = staging.shown().join("negatives/evm-add-sub");
        out.extend([
            format!("request: {}", held == inner.path().join("certify_request.json")),
            format!("shown: {}", run(inner.shown().display().to_string())),
            format!("outputs: {}", RUN_OUTPUTS.iter().all(|d| dir.join(d).is_dir())),
            format!(
                "words: {}",
                lean.run_words().0 == ["--run-fd".to_string(), inner.fd().to_string()]
            ),
            format!("set aside: {:?} {:?}", lean.current, lean.replay_receipt),
        ]);
        lean.leave_controls();
        out.push(format!(
            "back: {} {} {}",
            Arc::ptr_eq(lean.staging.as_ref().unwrap(), &staging),
            lean.current == Some(request),
            lean.replay_receipt.is_some()
        ));
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
<held>/certify_request.json is not a mutant's request in the run's negatives
<run>/negatives/evm-add-sub/certify_request.json is not the file the run wrote: its contents changed
request: true
shown: <run>/negatives/evm-add-sub
outputs: true
words: true
set aside: None None
back: true true true
"#]]
        );
    }

    /// The freeze's `lake build certify` runs the sysroot's lake, whose lean is the further
    /// sandbox, with its variables, never the plain lake; without the sysroot nothing builds.
    #[test]
    fn the_freeze_builds_through_the_sysroot() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let exec = |path: &Path, text: String| util::write_executable(path, text, 0o755);
        let ran = root.join("ran");
        let plain = root.join("lake");
        exec(&plain, format!("#!/bin/sh\necho \"plain lake $*\" >> {}\nexit 1\n", ran.display()));
        let bin = root.join("sysroot/bin");
        exec(
            &bin.join("lake"),
            format!(
                "#!/bin/sh\necho \"sysroot lake $* (CERTIFY_REAL_LEAN=$CERTIFY_REAL_LEAN)\" >> {}\nmkdir -p .lake/build/bin && printf '#!/bin/sh\\n' > .lake/build/bin/certify\n",
                ran.display()
            ),
        );
        let project = root.join("lean");
        util::write(&project.join("lakefile.lean"), "import Lake\n").unwrap();
        let toolchain =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provenance/toolchain");
        let mut l =
            LakeLean::new(plain, project.clone(), LakeSettings::default(), root.join("lake.log"));
        let mut out =
            vec![format!("no sysroot: {}", refusal(l.freeze_checker(&toolchain, Vec::new())))];
        l.iso = Some(IsoLean::new(bin, &toolchain, &project.join(".lake/build")));
        l.freeze_checker(&toolchain, Vec::new()).unwrap();
        out.push(format!("frozen: {}", frozen_certify(&project).is_file()));
        out.push(util::read_to_string(&ran).unwrap_or_default());
        let out = out.join("\n").replace(root.to_str().unwrap(), "<tmp>");
        assert_data_eq!(
            out,
            str![[r#"
no sysroot: the certify executable builds only from the sysroot whose lean sandboxes every Lean process lake starts
frozen: true
sysroot lake -KleanMemory=3000 build certify (CERTIFY_REAL_LEAN=[..]/tests/fixtures/provenance/toolchain/bin/lean)

"#]]
        );
    }

    /// The SHA-256 of `tests/fixtures/lake/lean_cli.txt`, the copy of the pinned checkout's
    /// command line lines the argv tests read: a pin that changes them fails until the copy and
    /// this digest are taken from the new pin (`CERTIFY_LEAN_CHECKOUT`, below).
    const LEAN_CLI_SHA256: &str =
        "6fda7cd624c1b664ec136f9e7b68a12548ff5153a3cd4eaccd8da0d4626d2147";

    /// The copy's blocks: each file, its SHA-256 at the pin and its lines, in order.
    fn lean_cli() -> Vec<(String, String, Vec<String>)> {
        let text = util::read_to_string(&fixture("lean_cli.txt")).unwrap();
        assert_eq!(util::sha256_hex(text.as_bytes()), LEAN_CLI_SHA256);
        let mut blocks: Vec<(String, String, Vec<String>)> = Vec::new();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            match line.strip_prefix("== ") {
                Some(head) => {
                    let (file, sha) = head.split_once(' ').unwrap();
                    blocks.push((file.into(), sha.into(), Vec::new()));
                }
                None => blocks.last_mut().unwrap().2.push(line.into()),
            }
        }
        blocks
    }

    /// The lines of `file` in the copy.
    fn cli_lines(file: &str) -> Vec<String> {
        lean_cli().into_iter().find(|(f, ..)| f == file).unwrap().2
    }

    /// The options a Lean spec, `("--opt", n)` each, in `lines` lists, with their counts.
    fn spec_of(lines: &[String]) -> Vec<(String, usize)> {
        let text = lines.concat();
        text.split("(\"--")
            .skip(1)
            .map(|rest| {
                let (name, rest) = rest.split_once("\", ").unwrap();
                let n = rest[..rest.find(')').unwrap()].parse().unwrap();
                (format!("--{name}"), n)
            })
            .collect()
    }

    /// Options by name, and the positional words, as `parse_args` splits them.
    type Parsed = (BTreeMap<String, Vec<String>>, Vec<String>);

    /// Lean's `Certify.Audit.parseArgs`, as the copy's `Certify/Audit/Common.lean` lines read: a
    /// word that starts with `-` is an option of `spec`, given once, taking its count of
    /// values, none of them a word that starts with `--`; every other word is positional.
    fn parse_args(
        spec: &[(String, usize)],
        args: &[String],
    ) -> std::result::Result<Parsed, String> {
        let (mut opts, mut pos) = (BTreeMap::new(), Vec::new());
        let mut rest = args;
        while let [a, tail @ ..] = rest {
            rest = tail;
            if !a.starts_with('-') {
                pos.push(a.clone());
                continue;
            }
            let Some((_, k)) = spec.iter().find(|(o, _)| o == a) else {
                return Err(format!("unknown option {a}"));
            };
            if opts.contains_key(a) {
                return Err(format!("{a} is given twice"));
            }
            if rest.len() < *k {
                return Err(format!("{a} takes {k} value(s), got {}", rest.len()));
            }
            let (vals, tail) = rest.split_at(*k);
            if let Some(v) = vals.iter().find(|v| v.starts_with("--")) {
                return Err(format!("{a} takes {k} value(s), got the option {v}"));
            }
            opts.insert(a.clone(), vals.to_vec());
            rest = tail;
        }
        Ok((opts, pos))
    }

    /// The words after the verb of `inv`, which must run `lake env CERTIFY VERB`, CERTIFY the
    /// frozen checker.
    fn certify_words(l: &LakeLean, inv: &Invocation, verb: &str) -> Vec<String> {
        let certify = frozen_certify(&l.project).display().to_string();
        let head = [l.lake(), "env".into(), certify, verb.into()];
        let at = inv.argv.windows(4).position(|w| w == head).expect("lake env CERTIFY VERB");
        inv.argv[at + 4..].to_vec()
    }

    /// Lean's Replay.lean, the copy's lines: the options of `replaySpec`, then the form
    /// `REQUEST` (one positional word) and `--memory` a positive number, `--shards` one when
    /// given.
    fn replay_accepts(args: &[String]) -> std::result::Result<(), String> {
        let lines = cli_lines("Certify/Audit/Replay.lean");
        let spec = spec_of(&lines[1..3]);
        let (o, pos) = parse_args(&spec, args)?;
        assert!(lines.iter().any(|l| l == "    | #[req] =>"));
        if pos.len() != 1 {
            return Err(format!("not the REQUEST form: {pos:?}"));
        }
        let positive = |v: &str| v.parse::<u64>().is_ok_and(|n| n > 0);
        let Some([mb]) = o.get("--memory").map(Vec::as_slice) else {
            return Err("--memory MB (each shard's memory cap) is required".into());
        };
        if !positive(mb) {
            return Err(format!("--memory {mb} is not a positive number"));
        }
        if let Some([n]) = o.get("--shards").map(Vec::as_slice)
            && !positive(n)
        {
            return Err(format!("--shards {n} is not a positive number"));
        }
        Ok(())
    }

    /// Lean's CheckFinal.lean, the copy's lines: the options of its spec, then the form
    /// `REQUEST PROOF_MODULE [HEX]`, REQUEST a word ending in `.json`.
    fn check_final_accepts(args: &[String]) -> std::result::Result<(), String> {
        let lines = cli_lines("Certify/Audit/CheckFinal.lean");
        let spec = spec_of(&lines[1..2]);
        let (o, pos) = parse_args(&spec, args)?;
        if o.contains_key("--closure") || o.contains_key("--request") {
            return Err("not the REQUEST form".into());
        }
        let Some((req, rest)) = pos.split_first() else { return Err("no REQUEST".into()) };
        if !req.ends_with(".json") {
            return Err(format!("{req} is read as a run's name"));
        }
        match rest {
            [p] | [p, _] if is_module_name(p) => {}
            _ => return Err("PROOF_MODULE is required".into()),
        }
        if let [_, hex] = rest
            && (hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!("{hex} is not hex"));
        }
        Ok(())
    }

    fn final_args_example() -> FinalArgs {
        FinalArgs { proof_module: "r.Shape".into(), hex: "6001".into() }
    }

    /// Every certify step's argv is one the pinned checkout's command line parses, read from the
    /// copy of its lines; the argvs the driver passed before (no `--memory`, no PROOF_MODULE) are
    /// not, nor is a word the spec does not list.
    #[test]
    fn invocations_parse_under_the_pinned_cli() {
        let l = lake();
        let req = Path::new("/run/certify_request.json");
        let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let cli = cli_lines("Certify/Cli.lean");
        assert!(cli[0].contains("name := \"modules\", usage := \"REQUEST\""));
        assert_eq!(cli_lines("Certify/Modules.lean"), ["  let [reqPath] := args"]);
        let modules = certify_words(&l, &l.modules_invocation(req), "modules");
        assert_eq!(modules, [req.display().to_string()]);

        let replay = l.replay_invocation(req, Path::new("/run/out/replay_receipt.json"));
        let replay = certify_words(&l, &replay, "replay");
        let check = l.check_final_invocation(
            req,
            &final_args_example(),
            Path::new("/run/out/check_final.json"),
        );
        let check = certify_words(&l, &check, "check-final");
        let before_replay =
            words("/run/certify_request.json --toolchain /opt/lean --document /run/out/r.json");
        let lines = [
            format!("replay {}: {:?}", replay.join(" "), replay_accepts(&replay)),
            format!("check-final {}: {:?}", check.join(" "), check_final_accepts(&check)),
            format!("before: replay: {:?}", replay_accepts(&before_replay)),
            format!(
                "before: check-final: {:?}",
                check_final_accepts(&words("/run/certify_request.json --report /run/out/c.json"))
            ),
            format!(
                "unknown option: {:?}",
                replay_accepts(&words("/run/certify_request.json --memory 8 --cap 1"))
            ),
            format!(
                "a name for REQUEST: {:?}",
                check_final_accepts(&words("/run/request r.Shape 6001"))
            ),
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
replay /run/certify_request.json --memory 8000 --shards 1 --toolchain /opt/lean --document /run/out/replay_receipt.json: Ok(())
check-final /run/certify_request.json r.Shape 6001 --report /run/out/check_final.json: Ok(())
before: replay: Err("--memory MB (each shard's memory cap) is required")
before: check-final: Err("PROOF_MODULE is required")
unknown option: Err("unknown option --cap")
a name for REQUEST: Err("/run/request is read as a run's name")
"#]]
        );
    }

    /// With `CERTIFY_LEAN_CHECKOUT` set to a solidity-lean checkout, each file the copy quotes
    /// has the SHA-256 the copy records and holds its lines in order.
    #[test]
    fn lean_cli_copy_is_the_checkouts() {
        let Some(checkout) = std::env::var_os("CERTIFY_LEAN_CHECKOUT") else { return };
        for (file, sha, lines) in lean_cli() {
            let bytes = std::fs::read(Path::new(&checkout).join(&file)).unwrap();
            assert_eq!(util::sha256_hex(&bytes), sha, "{file}");
            let text = String::from_utf8(bytes).unwrap();
            let all: Vec<&str> = text.lines().collect();
            let at: Vec<usize> = lines
                .iter()
                .map(|l| all.iter().position(|a| a == l).unwrap_or_else(|| panic!("{file}: {l}")))
                .collect();
            assert!(at.is_sorted(), "{file}: {at:?}");
        }
    }

    /// The final check's proof module and bytecode, from the request and its stage manifest: the
    /// run's own modules or a negative control's, `CallProof` for `open_functional`, and a
    /// manifest whose bytes are not its digest's refused.
    #[test]
    fn final_args_name_the_proof_module() {
        let schema = |name: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../certify-schema/tests/fixtures")
                .join(name)
        };
        let mut request =
            CertifyRequest::read(&util::read_to_string(&schema("certify_request.json")).unwrap())
                .unwrap();
        let manifest =
            StageManifest::read(&util::read_to_string(&schema("stage_manifest.json")).unwrap())
                .unwrap();
        let mut out = Vec::new();
        let mut show = |what: &str, r: Result<FinalArgs>| {
            out.push(match r {
                Ok(a) => format!("{what}: {} {}", a.proof_module, a.hex),
                Err(e) => format!("{what}: {e}"),
            })
        };
        show("negative", final_args(&request, &manifest));
        request.tier = Tier::OpenFunctional;
        show("open", final_args(&request, &manifest));
        request.tier = Tier::Compiled;
        request.negative = None;
        show("run", final_args(&request, &manifest));
        let mut stale = manifest.clone();
        stale.bytecode.hex.0.push(0);
        show("stale", final_args(&request, &stale));
        let mut empty = manifest;
        empty.bytecode.hex.0.clear();
        show("empty", final_args(&request, &empty));
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
negative: entry_f4f02513.Negative.stage_opcode.Shape 346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd
open: entry_f4f02513.Negative.stage_opcode.CallProof 346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd
run: entry_f4f02513.Shape 346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd
stale: the stage manifest's runtime bytecode is not the bytes its digest names
empty: the stage manifest has no runtime bytecode
"#]]
        );
    }

    /// The final check reads its arguments from the request on disk: the stage manifest must
    /// have the digest the request records, and the proof module must be one the run built.
    #[test]
    fn check_final_args_are_read_from_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let schema = |name: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../certify-schema/tests/fixtures")
                .join(name)
        };
        let manifest = util::read(&schema("stage_manifest.json")).unwrap();
        let path = dir.path().join("gen/Entry/stages.json");
        util::write(&path, &manifest).unwrap();
        let mut request =
            CertifyRequest::read(&util::read_to_string(&schema("certify_request.json")).unwrap())
                .unwrap();
        for d in request.documents.iter_mut().filter(|d| d.kind == Kind::StageManifest) {
            d.sha256 = util::sha256(&manifest);
        }
        let req = dir.path().join("certify_request.json");
        util::write(&req, request.write()).unwrap();
        let mut l = lake();
        let mut out = vec![format!("unbuilt: {}", refusal(l.final_args(&req)))];
        l.built = vec!["entry_f4f02513.Negative.stage_opcode.Shape".into()];
        out.push(format!("built: {}", l.final_args(&req).unwrap().proof_module));
        util::write(&path, b"{}").unwrap();
        out.push(format!("changed: {}", refusal(l.final_args(&req))));
        let out = out.join("\n").replace(dir.path().to_str().unwrap(), "<tmp>");
        assert_data_eq!(
            out,
            str![[r#"
unbuilt: the final check's proof module entry_f4f02513.Negative.stage_opcode.Shape is not a module the run built
built: entry_f4f02513.Negative.stage_opcode.Shape
changed: <tmp>/gen/Entry/stages.json is not the file the run wrote: its contents changed
"#]]
        );
    }

    #[test]
    fn the_replay_gets_its_own_step_cgroup() {
        let mib = |shards, mb| {
            let settings =
                LakeSettings { replay_shards: shards, replay_memory_mb: mb, ..Default::default() };
            replay_cgroup_bytes(&settings) / 1_048_576
        };
        assert_eq!((mib(1, 3000), mib(2, 8000), mib(4, 32000)), (4024, 17024, 129024));
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let t = tempfile::tempdir_in(target).unwrap();
        let root = t.path().canonicalize().unwrap();
        let mut lean = LakeLean::new(
            "lake".into(),
            root.clone(),
            LakeSettings::default(),
            root.join("lake.log"),
        );
        assert!(lean.replay_cgroup().unwrap().is_none());
        lean.staging =
            Some(Arc::new(util::private_run_dir(&root, Path::new("runs"), "r").unwrap()));
        assert_eq!(
            refusal(lean.replay_cgroup()),
            "the kernel replay runs only in a step cgroup of the delegated CERTIFY_CGROUP_PARENT, which is not set"
        );
    }
}
