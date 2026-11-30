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
//! - `lake build MODULE`, once per module of that list, one module at a time;
//! - `lake env CERTIFY replay REQUEST --memory MB --shards N --document FILE`: writes a
//!   `replay_receipt`, run in a fresh step cgroup of the delegated `CERTIFY_CGROUP_PARENT`
//!   ([`ReplayCgroup`]);
//! - `lake env CERTIFY check-final REQUEST PROOF_MODULE HEX --report FILE`: writes the final
//!   check's `lean_report`, the proof module being the module `NAME.Final` imports besides
//!   `NAME.Statement` ([`final_proof_module`]) and HEX the run's runtime bytecode
//!   ([`LakeLean::runtime_bytecode`]), so its fresh-byte gate runs.
//!
//! Every option is passed exactly once, with its value: the Lean side refuses any other use.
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
    Error, Result,
    resources::{ReplayAdmission, Roots},
    run::{self, Published},
    sandbox::SandboxConfig,
    util,
};
use solar_certify_schema::{
    Body, Hex,
    lean::{LeanReport, ReplayReceipt, TheoremStatus},
    request::CertifyRequest,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::OpenOptions,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What the driver asks of Lean. Every answer is a schema document Lean wrote, never its output.
pub trait Lean {
    /// Writes the request's thin modules and returns the `lean_report` whose `modules` probe
    /// lists the modules to build, in order.
    fn modules(&mut self, request: &Path) -> Result<LeanReport>;

    /// Builds the modules, one at a time, in order; refused at the first that does not check.
    fn build(&mut self, modules: &[String]) -> Result<()>;

    /// Replays the published theorem's whole closure in the kernel and returns the receipt.
    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt>;

    /// Checks the published statement against the compiled environments and returns the
    /// checker's `lean_report`; `plan` is the modules step's report, whose `plan` probe names
    /// the module `NAME.Final` (whose other import is the proof module).
    fn check_final(&mut self, request: &Path, plan: &LeanReport) -> Result<LeanReport>;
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
}

impl Invocation {
    /// The command, its output appended to `log`.
    pub fn command(&self, log: &Path) -> Result<Command> {
        let (program, args) =
            self.argv.split_first().ok_or_else(|| Error::Other("an empty command line".into()))?;
        if let Some(parent) = log.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
        }
        let open = || {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .map_err(|e| Error::io(format!("opening {}", log.display()), e))
        };
        let mut cmd = Command::new(program);
        cmd.args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(open()?)
            .stderr(open()?);
        Ok(cmd)
    }

    /// Runs it to completion, its output appended to `log`; its exit status, or none when a
    /// signal ended it.
    pub fn run(&self, log: &Path) -> Result<Option<i32>> {
        let status = self
            .command(log)?
            .status()
            .map_err(|e| Error::io(format!("running {}", self.argv[0]), e))?;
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
    pub log: PathBuf,
    /// Where the replay writes its receipt; by default `replay_receipt.json` beside the request.
    pub replay_receipt: Option<PathBuf>,
    /// Where the final check writes its report; by default `check_final.json` beside the request.
    pub check_final_report: Option<PathBuf>,
    /// Where the replay runs; the replay is refused without it.
    pub replay_cgroup: Option<ReplayCgroup>,
    /// The run's runtime bytecode (the stage manifest's `bytecode.hex`), which `check-final`
    /// takes as HEX for its fresh-byte gate: the statement module's `runtimeBytes` must be
    /// exactly these bytes. The final check is refused without it.
    pub runtime_bytecode: Option<Hex>,
    /// The frozen checker every certify step runs; none refuses them.
    pub checker: Option<Checker>,
    /// The sysroot every build runs lake from, whose lean is the further sandbox; none refuses
    /// the builds.
    pub iso: Option<IsoLean>,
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

/// What must not change while a run's modules build: every file of the toolchain, the frozen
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
    pub fn new(lake: PathBuf, project: PathBuf, settings: LakeSettings, log: PathBuf) -> Self {
        Self {
            lake,
            project,
            settings,
            build_prefix: Vec::new(),
            log,
            replay_receipt: None,
            check_final_report: None,
            checker: None,
            iso: None,
            replay_cgroup: None,
            runtime_bytecode: None,
        }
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
        let inv = Invocation { argv, env, dir: self.project.clone() };
        let status = inv.run(&self.log)?;
        if status != Some(0) {
            return Err(Error::refused(format!(
                "solidity-lean's certify executable does not build ({}; see {})",
                exit_words(status),
                self.log.display()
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
        }
    }

    /// The build of one module: `CERTIFY_WRAP`, the build prefix, then
    /// `env LEAN_NUM_THREADS=JOBS lake -KleanMemory=MB build MODULE`, lake the sysroot's
    /// ([`IsoLean`]) with its variables.
    pub fn build_invocation(&self, module: &str) -> Invocation {
        let s = &self.settings;
        let mut argv = s.wrap.clone();
        argv.extend(self.build_prefix.iter().cloned());
        let mut env = s.env();
        let lake = match &self.iso {
            Some(iso) => {
                env.extend(iso.env.iter().cloned());
                iso.bin.join("lake").display().to_string()
            }
            None => self.lake(),
        };
        argv.extend([
            "env".into(),
            format!("LEAN_NUM_THREADS={}", s.jobs),
            lake,
            format!("-KleanMemory={}", s.memory_mb),
            "build".into(),
            module.into(),
        ]);
        Invocation { argv, env, dir: self.project.clone() }
    }

    /// `lake env CERTIFY replay REQUEST --memory MB --shards N --document FILE --toolchain DIR`,
    /// never through `CERTIFY_WRAP`: each shard's cap, the shard count, where the receipt document
    /// goes, and the frozen checker's toolchain, whose `bin/lean` the replay checks its kernel
    /// against.
    pub fn replay_invocation(&self, request: &Path) -> Invocation {
        let s = &self.settings;
        let mut argv = self.certify(false, "replay", request);
        argv.extend([
            "--memory".into(),
            s.replay_memory_mb.to_string(),
            "--shards".into(),
            s.replay_shards.to_string(),
            "--document".into(),
            self.replay_receipt_path(request).display().to_string(),
        ]);
        if let Some(c) = &self.checker {
            argv.extend(["--toolchain".into(), c.toolchain.display().to_string()]);
        }
        Invocation { argv, env: s.env(), dir: self.project.clone() }
    }

    /// `lake env CERTIFY check-final REQUEST PROOF_MODULE HEX --report FILE`, never through
    /// `CERTIFY_WRAP`: HEX is `runtime`, lowercase.
    pub fn check_final_invocation(
        &self,
        request: &Path,
        proof_module: &str,
        runtime: &Hex,
    ) -> Invocation {
        let mut argv = self.certify(false, "check-final", request);
        argv.extend([
            proof_module.to_string(),
            runtime.to_string(),
            "--report".into(),
            self.check_final_path(request).display().to_string(),
        ]);
        Invocation { argv, env: self.settings.env(), dir: self.project.clone() }
    }

    /// Where the modules step writes its report: the request's `report`, relative to it.
    pub fn report_path(request: &Path) -> Result<PathBuf> {
        let req = CertifyRequest::read(&util::read_to_string(request)?)
            .map_err(|e| Error::Other(format!("{}: {e}", request.display())))?;
        Ok(beside(request, &req.report))
    }

    fn replay_receipt_path(&self, request: &Path) -> PathBuf {
        self.replay_receipt.clone().unwrap_or_else(|| beside(request, "replay_receipt.json"))
    }

    fn check_final_path(&self, request: &Path) -> PathBuf {
        self.check_final_report.clone().unwrap_or_else(|| beside(request, "check_final.json"))
    }

    /// Runs `inv` after removing a stale `out`, then reads the document it wrote there.
    fn answer<T: Body>(&self, inv: &Invocation, out: &Path, what: &str) -> Result<T> {
        remove_stale(out)?;
        let status = inv.run(&self.log)?;
        self.read_answer(status, out, what)
    }

    /// The document a step that exited with `status` wrote at `out`.
    fn read_answer<T: Body>(&self, status: Option<i32>, out: &Path, what: &str) -> Result<T> {
        match status {
            Some(0) => {}
            status => {
                return Err(Error::refused(format!(
                    "{what} failed ({}; see {})",
                    exit_words(status),
                    self.log.display()
                )));
            }
        }
        if !out.is_file() {
            return Err(Error::refused(format!(
                "{what} wrote no {} at {}",
                T::KIND,
                out.display()
            )));
        }
        T::read(&util::read_to_string(out)?)
            .map_err(|e| Error::refused(format!("{what} wrote {}: {e}", out.display())))
    }
}

impl Lean for LakeLean {
    fn modules(&mut self, request: &Path) -> Result<LeanReport> {
        self.frozen()?;
        let out = Self::report_path(request)?;
        self.answer(&self.modules_invocation(request), &out, &certify_step("modules"))
    }

    fn build(&mut self, modules: &[String]) -> Result<()> {
        if self.iso.is_none() {
            return Err(Error::refused(
                "a build runs only from the sysroot whose lean sandboxes every Lean process lake starts",
            ));
        }
        for module in modules {
            let status = self.build_invocation(module).run(&self.log)?;
            if status != Some(0) {
                return Err(Error::refused(format!(
                    "{module} does not check ({}; see {})",
                    exit_words(status),
                    self.log.display()
                )));
            }
        }
        Ok(())
    }

    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt> {
        self.frozen()?;
        no_planted_bins(&self.project)?;
        let what = certify_step("replay");
        let Some(cgroup) = &self.replay_cgroup else {
            return Err(Error::refused(format!(
                "{what} runs only in a fresh step cgroup of a delegated cgroup: set CERTIFY_CGROUP_PARENT"
            )));
        };
        let out = self.replay_receipt_path(request);
        remove_stale(&out)?;
        let s = &self.settings;
        let (status, _) = cgroup.run(
            &self.replay_invocation(request),
            &self.log,
            s.replay_shards,
            s.replay_memory_mb,
        )?;
        self.read_answer(status, &out, &what)
    }

    fn check_final(&mut self, request: &Path, plan: &LeanReport) -> Result<LeanReport> {
        self.frozen()?;
        no_planted_bins(&self.project)?;
        let runtime = match &self.runtime_bytecode {
            Some(h) if !h.0.is_empty() => h,
            _ => {
                return Err(Error::refused(format!(
                    "{} needs the run's runtime bytecode (the stage manifest's bytecode.hex) for its fresh-byte gate",
                    certify_step("check-final")
                )));
            }
        };
        let proof = final_proof_module(plan, &self.project)?;
        let out = self.check_final_path(request);
        self.answer(
            &self.check_final_invocation(request, &proof, runtime),
            &out,
            &certify_step("check-final"),
        )
    }
}

/// Where the frozen checker's `replay` runs: a fresh step cgroup of the delegated cgroup `parent`
/// ([`Roots::create_replay`]), which only the replay's launcher (lake) and the replay itself
/// enter, and where the admissions go.
#[derive(Clone, Debug)]
pub struct ReplayCgroup {
    /// The cgroup v2 and process roots.
    pub roots: Roots,
    /// The delegated cgroup (`CERTIFY_CGROUP_PARENT`).
    pub parent: String,
    /// The command that holds the launcher in the cgroup until its admission is read
    /// (`solar-certify hold --`), so that it runs only once admitted.
    pub hold: Vec<String>,
    /// Where the admissions go: the step cgroup's and each shard's.
    pub admission_dir: PathBuf,
    /// Where the replay result's `admission` object goes, as it printed it.
    pub result: PathBuf,
    /// The sandbox the launcher runs in ([`replay_sandbox`]), and the executables that must run
    /// there (the hold command and the package's `certify`), each checked to be an executable
    /// file before it starts; no sandbox when unset.
    pub sandbox: Option<(SandboxConfig, Vec<PathBuf>)>,
}

/// The kernel replay's sandbox ([`SandboxConfig::replay`]), in no PID namespace: `home`
/// read-only but the package's build directory `build`, where lake takes its build lock, and the
/// run's directory `run`, where the replay writes its receipt (`replay_receipt.json`) and its
/// shard records (`replay/`); the directory of `certify` read-only again. Refused unless
/// `certify`, the frozen executable the replay runs ([`certify_executable`]) and re-invokes as
/// `certify replay-shard` for every shard, and `hold`, the driver that
/// holds the launcher until its cgroup admits it, run there unchanged
/// ([`SandboxConfig::check_runs`]): under a read-only mount, neither hidden by a fresh
/// temporary directory nor writable, so no step can replace the checker it runs.
pub fn replay_sandbox(
    home: &Path,
    build: &Path,
    run: &Path,
    certify: &Path,
    hold: &Path,
) -> Result<(SandboxConfig, Vec<PathBuf>)> {
    let bin = certify.parent().unwrap_or(certify);
    let cfg = SandboxConfig::replay(home, [build, run], [bin]);
    cfg.check_runs(certify, "the replay's executable")?;
    cfg.check_runs(hold, "the replay's hold command")?;
    Ok((cfg, vec![hold.to_path_buf(), certify.to_path_buf()]))
}

/// The certify executable the replay runs in the Lean project `project`: the frozen copy
/// ([`frozen_certify`]), never the package's `.lake/build/bin/certify`, which a build may write.
pub fn certify_executable(project: &Path) -> PathBuf {
    frozen_certify(project)
}

impl ReplayCgroup {
    /// Runs `inv` (the replay) in a fresh step cgroup, its output appended to `log` and its
    /// standard output returned: the launcher starts held in the cgroup, runs once the cgroup
    /// admits it, and after it exits the cgroup's and the shards' admissions (read from the
    /// replay's result) are written and the cgroup, with the coordinator leaf the replay left in
    /// it, is removed. Refused when the cgroup cannot be made, does not admit the launcher, or
    /// cannot be removed. A TERM, INT or HUP to the driver (one it does not ignore) kills the
    /// replay and everything in its cgroup, releases the cgroup and ends the driver with that
    /// signal, as the step wrapper does ([`step::run`](crate::step::run)).
    pub fn run(
        &self,
        inv: &Invocation,
        log: &Path,
        shards: u64,
        mb: u64,
    ) -> Result<(Option<i32>, String)> {
        let unit = "replay";
        // NOTE: the signals are blocked before the cgroup exists, so one that comes once it does
        // is waited for rather than ending the driver with the cgroup left behind.
        let signals = crate::step::Signals::block();
        let cg =
            self.roots.create_replay(&self.parent, &crate::step::cgroup_name(unit), shards, mb)?;
        let held = Invocation {
            argv: self.hold.iter().chain(&inv.argv).cloned().collect(),
            env: inv.env.clone(),
            dir: inv.dir.clone(),
        };
        let started = (|| -> Result<_> {
            let mut cmd = held.command(log)?;
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
            // The cgroup move comes before the sandbox's hook, with the caller's credentials.
            cg.attach(&mut cmd);
            match &self.sandbox {
                Some((cfg, executables)) => {
                    for exe in executables {
                        check_executable(exe)?;
                    }
                    crate::sandbox::spawn(&mut cmd, cfg)
                }
                None => cmd.spawn().map_err(|e| Error::io(format!("running {}", held.argv[0]), e)),
            }
        })();
        let mut child = match started {
            Ok(child) => child,
            Err(e) => {
                let _ = cg.release();
                return Err(e);
            }
        };
        let pid = child.id();
        let admitted = cg.admission(&self.roots, unit, pid);
        if let Some(mut stdin) = child.stdin.take() {
            // NOTE: the held launcher runs only once admitted; otherwise its stdin closes empty.
            if admitted.is_ok() {
                use std::io::Write as _;
                let _ = stdin.write_all(b"1");
            }
        }
        // NOTE: the output is read on a thread of its own, which keeps the blocked mask, so that
        // this one waits for the replay or an ending signal.
        let pipe = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                use std::io::Read as _;
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(e) => break Err(Error::io("waiting for the replay", e)),
            }
            if let Some(sig) = signals.wait() {
                // The replay, its shards and everything else in its cgroup.
                let _ = std::fs::write(cg.dir().join("cgroup.kill"), "1");
                let _ = child.kill();
                let _ = child.wait();
                if let Err(e) = cg.release() {
                    eprintln!("certify: warning: {e}");
                }
                let exit = signals.raise(sig);
                return Err(Error::Refused {
                    message: format!("the replay was stopped by signal {sig}"),
                    exit,
                });
            }
        };
        let ran = (|| -> Result<(Option<i32>, String)> {
            let status = status?;
            let bytes = reader.join().unwrap_or_default();
            let stdout = String::from_utf8_lossy(&bytes).into_owned();
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .map_err(|e| Error::io(format!("opening {}", log.display()), e))?;
            use std::io::Write as _;
            let _ = file.write_all(&bytes);
            let mut admission = admitted?;
            admission.memory_peak = cg.memory_peak();
            util::write(&self.admission_dir.join(format!("{unit}.json")), admission.write())?;
            if let Some(result) = ReplayAdmission::from_output(&stdout) {
                for a in result.shard_admissions(pid) {
                    util::write(&self.admission_dir.join(format!("{}.json", a.unit)), a.write())?;
                }
                let value = serde_json::to_string_pretty(
                    &serde_json::from_str::<serde_json::Value>(
                        stdout.lines().rev().find(|l| l.contains("\"admission\"")).unwrap_or("{}"),
                    )
                    .ok()
                    .and_then(|v| v.get("admission").cloned())
                    .unwrap_or_default(),
                )
                .expect("a JSON value serializes");
                util::write(&self.result, value + "\n")?;
                if let Some(why) = result.trouble() {
                    return Err(Error::refused(why));
                }
            }
            Ok((status.code(), stdout))
        })();
        let removed = cg.release();
        drop(signals);
        let ran = ran?;
        removed?;
        Ok(ran)
    }
}

/// Refused unless `path` is a regular file someone may execute, on a file system not mounted
/// `noexec` (which the sandbox's bind mounts keep).
fn check_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.permissions().mode() & 0o111 != 0 => {}
        _ => {
            return Err(Error::refused(format!("no executable {} for the replay", path.display())));
        }
    }
    if crate::sandbox::noexec(path)? {
        return Err(Error::refused(format!(
            "{} is on a file system mounted noexec, so the replay cannot run it",
            path.display()
        )));
    }
    Ok(())
}

/// The proof module `check-final` takes: the first module `NAME.Final` imports (its file read
/// where the modules step's `plan` probe puts it, relative to `project`) that is `NAME.<...>`
/// but neither `NAME.Statement` nor `NAME.Final`. Refused when the plan names no final module or
/// it imports no such module.
pub fn final_proof_module(plan: &LeanReport, project: &Path) -> Result<String> {
    let refuse = |why: String| Error::refused(format!("the final check's proof module: {why}"));
    let entries =
        plan.probes.get("plan").and_then(|p| p.as_array()).ok_or_else(|| {
            refuse(format!("the module plan of {} has no plan probe", plan.module))
        })?;
    let field =
        |e: &serde_json::Value, k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    let (module, path) = entries
        .iter()
        .find(|e| field(e, "part").as_deref() == Some("final"))
        .and_then(|e| Some((field(e, "module")?, field(e, "path")?)))
        .ok_or_else(|| refuse(format!("the plan of {} names no final module", plan.module)))?;
    let name = module
        .strip_suffix(".Final")
        .ok_or_else(|| refuse(format!("the final module {module} is not NAME.Final")))?;
    let text = util::read_to_string(&project.join(&path))?;
    let (statement, prefix) = (format!("{name}.Statement"), format!("{name}."));
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("import ").map(str::trim))
        .find(|m| m.starts_with(&prefix) && *m != statement && *m != module)
        .map(str::to_owned)
        .ok_or_else(|| refuse(format!("{path} imports no module of {name} besides {statement}")))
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
    let check_final = lean.check_final(request, &modules)?;
    check_final_report(&check_final)?;
    Ok(Proved { modules, built, replay, check_final })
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
    /// The report each module's build writes, by module, as a part writes
    /// `<module>.report.json` into [`Self::report_dir`].
    pub parts: BTreeMap<String, LeanReport>,
    /// Where the builds write their parts' reports and the final check its `check_final.json`;
    /// nowhere when unset.
    pub report_dir: Option<PathBuf>,
    /// Each call, in order: the step and its argument.
    pub calls: Vec<String>,
}

impl ScriptedLean {
    fn answer<T: Clone>(v: &Option<T>, step: &str) -> Result<T> {
        v.clone().ok_or_else(|| Error::refused(format!("{step} wrote nothing")))
    }
}

impl Lean for ScriptedLean {
    fn modules(&mut self, request: &Path) -> Result<LeanReport> {
        self.calls.push(format!("modules {}", request.display()));
        Self::answer(&self.modules, "modules")
    }

    fn build(&mut self, modules: &[String]) -> Result<()> {
        for m in modules {
            self.calls.push(format!("build {m}"));
            if let (Some(dir), Some(report)) = (&self.report_dir, self.parts.get(m)) {
                util::write(&dir.join(format!("{m}.report.json")), report.clone().write())?;
            }
            if self.failing_module.as_deref() == Some(m) {
                return Err(Error::refused(format!("{m} does not check")));
            }
        }
        Ok(())
    }

    fn replay(&mut self, request: &Path) -> Result<ReplayReceipt> {
        self.calls.push(format!("replay {}", request.display()));
        Self::answer(&self.replay, "replay")
    }

    fn check_final(&mut self, request: &Path, _plan: &LeanReport) -> Result<LeanReport> {
        self.calls.push(format!("check-final {}", request.display()));
        if let (Some(dir), Some(report)) = (&self.report_dir, &self.check_final) {
            util::write(&dir.join("check_final.json"), report.clone().write())?;
        }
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
            "/work/lean/.lake/certify-r.log".into(),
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
        // The runtime bytecode, as the stage manifest holds it: check-final's HEX, lowercase.
        let code: Hex = "6080ab00".parse().unwrap();
        let all = [
            l.modules_invocation(req),
            l.build_invocation("Certified.r.Final"),
            l.replay_invocation(req),
            l.check_final_invocation(req, "Certified.r.Proof", &code),
        ]
        .map(|i| i.to_string())
        .join("\n\n");
        // Every option is passed exactly once, with its value.
        for inv in [l.replay_invocation(req), l.check_final_invocation(req, "M", &code)] {
            let options: Vec<&String> = inv.argv.iter().filter(|a| a.starts_with("--")).collect();
            let unique: BTreeSet<&&String> = options.iter().collect();
            assert_eq!(options.len(), unique.len(), "{inv}");
            for o in options {
                let at = inv.argv.iter().position(|a| a == o).unwrap();
                assert!(inv.argv.get(at + 1).is_some_and(|v| !v.starts_with("--")), "{inv}");
            }
        }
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
/opt/lean/bin/lake env /work/lean/.lake/certify-tool/certify replay /work/run/request.json --memory 8000 --shards 1 --document /work/run/replay_receipt.json --toolchain /opt/lean

cd /work/lean
LEAN_NUM_THREADS=2
CERTIFY_LAKE_JOBS=3
CERTIFY_LEAN_THREADS=2
LEAN_MEMORY=4000
/opt/lean/bin/lake env /work/lean/.lake/certify-tool/certify check-final /work/run/request.json Certified.r.Proof 6080ab00 --report /work/run/check_final.json
"#]]
        );
    }

    #[test]
    fn proof_module_of_the_final() {
        let t = tempfile::tempdir().unwrap();
        let final_lean = t.path().join("Certified/r_00000000/Final.lean");
        let write = |text: &str| util::write(&final_lean, text).unwrap();
        let mut plan = report("modules.json");
        plan.probes.insert(
            "plan".into(),
            serde_json::json!([
                {"module": "r_00000000.Statement", "path": "Certified/r_00000000/Statement.lean", "part": "statement"},
                {"module": "r_00000000.Final", "path": "Certified/r_00000000/Final.lean", "part": "final"},
            ]),
        );
        write(
            "import Certify.Statement.Command\nimport r_00000000.Statement\nimport r_00000000.Shape\n\n#certify final \"x\"\n",
        );
        assert_eq!(final_proof_module(&plan, t.path()).unwrap(), "r_00000000.Shape");
        write("import Certify.Statement.Command\nimport r_00000000.Statement\n");
        let none = refusal(final_proof_module(&plan, t.path()));
        let mut bare = plan.clone();
        bare.probes.remove("plan");
        assert_data_eq!(
            format!("{none}\n{}", refusal(final_proof_module(&bare, t.path()))),
            str![[r#"
the final check's proof module: Certified/r_00000000/Final.lean imports no module of r_00000000 besides r_00000000.Statement
the final check's proof module: the module plan of Certified.r has no plan probe
"#]]
        );
    }

    #[test]
    fn replay_sandbox_keeps_its_executables() {
        let sl = Path::new("/home/u/sl");
        let (build, run) = (sl.join(".lake/build"), sl.join(".lake/certify-runs/x_00000000"));
        let certify = certify_executable(sl);
        let hold = Path::new("/home/u/solar/target/debug/solar-certify");
        let (cfg, executables) =
            replay_sandbox(Path::new("/home/u"), &build, &run, &certify, hold).unwrap();
        // lake's lock and the replay's records are writable, the executable it runs is not, and
        // there is no PID namespace, whose waiting parent the replay could not move.
        assert_data_eq!(
            format!("{cfg:?}\n{executables:?}"),
            str![[r#"
SandboxConfig { mounts: [Bind { path: "/home/u", writable: false, hardened: false }, Tmpfs("/tmp"), Tmpfs("/dev/shm"), Tmpfs("/var/tmp"), Tmpfs("/run/user"), Bind { path: "/home/u/sl/.lake/build", writable: true, hardened: false }, Bind { path: "/home/u/sl/.lake/certify-runs/x_00000000", writable: true, hardened: false }, Bind { path: "/home/u/sl/.lake/certify-tool", writable: false, hardened: false }], pid_namespace: false, cwd: None }
["/home/u/solar/target/debug/solar-certify", "/home/u/sl/.lake/certify-tool/certify"]
"#]]
        );
        cfg.check_runs(&certify, "x").unwrap();
        cfg.check_runs(Path::new("/usr/bin/env"), "x").unwrap();
        let refused = [
            cfg.check_runs(&build.join("lib/lean/x.olean"), "a build file").unwrap_err(),
            // A project under a fresh temporary directory, or a driver inside the run.
            replay_sandbox(
                Path::new("/home/u"),
                Path::new("/tmp/sl/.lake/build"),
                Path::new("/tmp/sl/.lake/certify-runs/x"),
                Path::new("/tmp/sl/.lake/build/bin/certify"),
                hold,
            )
            .unwrap_err(),
            replay_sandbox(Path::new("/home/u"), &build, &run, &certify, &run.join("hold"))
                .unwrap_err(),
        ]
        .map(|e| e.to_string())
        .join("\n");
        assert_data_eq!(
            refused,
            str![[r#"
a build file /home/u/sl/.lake/build/lib/lean/x.olean would not run in the sandbox: it is under the writable directory /home/u/sl/.lake/build
the replay's executable /tmp/sl/.lake/build/bin/certify would not run in the sandbox: the fresh temporary directory /tmp hides it
the replay's hold command /home/u/sl/.lake/certify-runs/x_00000000/hold would not run in the sandbox: it is under the writable directory /home/u/sl/.lake/certify-runs/x_00000000
"#]]
        );
        let t = tempfile::tempdir().unwrap();
        let plain = t.path().join("certify");
        util::write(&plain, "").unwrap();
        let missing = refusal(check_executable(&t.path().join("none")));
        let not_exec = refusal(check_executable(&plain));
        assert_eq!(
            [missing, not_exec].join("\n").replace(t.path().to_str().unwrap(), "<tmp>"),
            "no executable <tmp>/none for the replay\nno executable <tmp>/certify for the replay"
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
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join(format!("sysroot-{code:?}/bin"));
        std::fs::create_dir_all(&bin).unwrap();
        if let Some(code) = code {
            util::write(&bin.join("lake"), format!("#!/bin/sh\nexit {code}\n")).unwrap();
            std::fs::set_permissions(bin.join("lake"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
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
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let exec = |path: &Path, text: String| {
            util::write(path, text).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let ran = root.join("ran");
        // A stand-in lake: `build certify` makes the package's certify, which writes the replay's
        // receipt; `env PROG ARGS` runs PROG; `exe certify ARGS` the package's certify.
        let certify = format!(
            "#!/bin/sh\necho \"built $*\" >> {ran}\n[ \"$1\" = replay ] && cp {receipt} \"$(dirname \"$2\")/replay_receipt.json\"\nexit 0\n",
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
        out.push(format!(
            "planted, check-final: {}",
            refusal(l.check_final(&request, &report("modules.json")))
        ));
        std::fs::remove_dir_all(project.join(".lake/build/bin")).unwrap();
        l.check_frozen().unwrap();
        // The certify steps run the frozen copy.
        let _ = l.modules(&request);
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
built modules <tmp>/lean/run/request.json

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
        util::write(&run.join("lean_report.json"), util::read(&fixture("modules.json")).unwrap())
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
        assert!(!run.join("lean_report.json").exists());
        ok.iso = Some(sysroot(t.path(), Some(0)));
        ok.build(&["A".into()]).unwrap();

        let mut fail =
            LakeLean::new("false".into(), t.path().into(), LakeSettings::default(), log.clone());
        fail.checker = ok.checker.clone();
        fail.iso = Some(sysroot(t.path(), Some(1)));
        let e = refusal(fail.build(&["A".into(), "B".into()]));
        assert!(e.starts_with("A does not check (exit status 1; see "), "{e}");
        // The replay runs only in a fresh step cgroup of a delegated cgroup.
        let e = refusal(fail.replay(&request));
        assert_data_eq!(
            e,
            str![
                "lake env .lake/certify-tool/certify replay runs only in a fresh step cgroup of a delegated cgroup: set CERTIFY_CGROUP_PARENT"
            ]
        );
        // The final check needs the runtime bytecode for its fresh-byte gate.
        let e = refusal(fail.check_final(&request, &report("modules.json")));
        assert_data_eq!(
            e,
            str![
                "lake env .lake/certify-tool/certify check-final needs the run's runtime bytecode (the stage manifest's bytecode.hex) for its fresh-byte gate"
            ]
        );
        assert!(log.exists());

        let mut missing =
            LakeLean::new(t.path().join("no-lake"), t.path().into(), LakeSettings::default(), log);
        let e = refusal(missing.modules_invocation(&request).run(&t.path().join("l")));
        assert!(e.starts_with("running "), "{e}");
        missing.iso = Some(sysroot(t.path(), None));
        let e = refusal(missing.build(&["A".into()]));
        assert!(e.starts_with("A does not check (exit status 127; see "), "{e}");
    }

    /// The freeze's `lake build certify` runs the sysroot's lake, whose lean is the further
    /// sandbox, with its variables, never the plain lake; without the sysroot nothing builds.
    #[test]
    fn the_freeze_builds_through_the_sysroot() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let exec = |path: &Path, text: String| {
            util::write(path, text).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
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
}
