//! Memory admission of a run in cgroup v2, and the checks of its receipts.
//!
//! Every check fails closed: anything it cannot read, or that differs from what is expected,
//! refuses with a message naming it, and only a check that read everything succeeds. The
//! refusals are the ones `tools/certify/box_admit.sh` and `tools/certify/admit.sh` print, byte
//! for byte. [`Roots`] points the checks at the cgroup and `/proc` trees, so tests run them on
//! fixture trees.

use crate::{Error, Result, util};
use solar_certify_schema::run::Admission;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fmt,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

/// The receipts a finished run must have, relative to its directory.
pub const REQUIRED_RECEIPTS: [&str; 5] =
    ["record/record.json", "bind.json", "replay-receipt.json", "axioms.out", "negative_any.out"];

/// The receipt manifest of a run directory.
pub const RECEIPTS_FILE: &str = "receipts.sha256";

/// A refusal of the scope checks.
fn abort(message: impl fmt::Display) -> Error {
    Error::refused(format!("box_admit: ABORT: {message}"))
}

/// Whether `s` is one or more ASCII digits.
fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `s` is a positive integer without leading zeros.
fn is_positive(s: &str) -> bool {
    is_digits(s) && !s.starts_with('0')
}

/// A file's contents with its trailing newlines removed, as a shell's `$(cat FILE)` reads it.
fn read_value(path: &Path) -> Option<String> {
    let bytes = util::read(path).ok()?;
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    while s.ends_with('\n') {
        s.pop();
    }
    Some(s)
}

/// The roots the checks read the cgroup v2 hierarchy and the process table under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    /// The cgroup v2 mount, `/sys/fs/cgroup` on a host.
    pub cgroup: PathBuf,
    /// The process table, `/proc` on a host.
    pub proc: PathBuf,
}

impl Roots {
    /// The roots of the running system: `/sys/fs/cgroup` and `/proc`.
    pub fn system() -> Self {
        Self::default()
    }
}

impl Default for Roots {
    fn default() -> Self {
        Self { cgroup: PathBuf::from("/sys/fs/cgroup"), proc: PathBuf::from("/proc") }
    }
}

/// A scope that passed [`Roots::admit`]; its `Display` is the line the check prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
    /// The admission, without a process sample or a memory peak.
    pub admission: Admission,
}

impl fmt::Display for Admitted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let a = &self.admission;
        write!(
            f,
            "ok admit: memory.max {}, memory.swap.max {}, inner pid {} in {}",
            a.memory_max, a.swap_max, a.pid, a.cgroup
        )
    }
}

/// One sample of a process tree that passed [`Roots::pidtree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PidTree {
    /// The scope's cgroup.
    pub cgroup: String,
    /// The process at the tree's root.
    pub root: u32,
    /// How many processes the tree had, the root included.
    pub processes: u32,
}

impl fmt::Display for PidTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ok pidtree: {} processes under inner pid {}, all in {}",
            self.processes, self.root, self.cgroup
        )
    }
}

/// A run directory whose receipts passed [`check_receipts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipts {
    /// The run directory.
    pub run: PathBuf,
    /// Each receipt `receipts.sha256` lists, and its SHA-256.
    pub listed: BTreeMap<String, String>,
}

impl fmt::Display for Receipts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ok receipts: {} receipts in {} match receipts.sha256",
            self.listed.len(),
            self.run.display()
        )
    }
}

impl Roots {
    /// The cgroup v2 path of a process: the `0::` line of its cgroup file.
    pub fn pid_cgroup(&self, pid: &str) -> Option<String> {
        let text = util::read(&self.proc.join(pid).join("cgroup")).ok()?;
        String::from_utf8_lossy(&text)
            .lines()
            .find_map(|l| l.strip_prefix("0::").map(str::to_owned))
    }

    /// The cgroup v2 path of the calling process, from `self/cgroup` under the process table.
    pub fn self_cgroup(&self) -> Option<String> {
        self.pid_cgroup("self").filter(|p| !p.is_empty())
    }

    /// The directory of a scope's cgroup, which must exist.
    fn scope_dir(&self, cgroup: &str) -> Result<PathBuf> {
        if !cgroup.starts_with('/') {
            return Err(abort(format_args!("cgroup '{cgroup}' is not an absolute cgroup path")));
        }
        let dir = self.cgroup_dir(cgroup);
        if !dir.is_dir() {
            return Err(abort(format_args!("scope cgroup {} does not exist", dir.display())));
        }
        Ok(dir)
    }

    /// The directory of a cgroup path under the cgroup root.
    fn cgroup_dir(&self, cgroup: &str) -> PathBuf {
        let mut s = self.cgroup.as_os_str().to_owned();
        s.push(cgroup);
        PathBuf::from(s)
    }

    /// Admits a scope: its directory exists, its `memory.max` reads back as `memory_max` bytes
    /// (never `max`), its `memory.swap.max` reads back as 0, and `pid` is in it, listed in its
    /// `cgroup.procs` and with the scope as its own cgroup. `unit` names what runs in it.
    pub fn admit(&self, unit: &str, cgroup: &str, pid: &str, memory_max: &str) -> Result<Admitted> {
        let not_bytes =
            || abort(format_args!("expected memory.max '{memory_max}' is not a byte count"));
        let not_pid = || abort(format_args!("inner pid '{pid}' is not a pid"));
        if !is_digits(memory_max) {
            return Err(not_bytes());
        }
        if !is_digits(pid) {
            return Err(not_pid());
        }
        let dir = self.scope_dir(cgroup)?;
        let mm_path = dir.join("memory.max");
        let mm = read_value(&mm_path)
            .ok_or_else(|| abort(format_args!("cannot read {}", mm_path.display())))?;
        if mm == "max" {
            return Err(abort(format_args!(
                "memory.max is 'max' (unlimited), expected {memory_max}"
            )));
        }
        if mm != memory_max {
            return Err(abort(format_args!("memory.max is '{mm}', expected {memory_max}")));
        }
        let sm_path = dir.join("memory.swap.max");
        let sm = read_value(&sm_path)
            .ok_or_else(|| abort(format_args!("cannot read {}", sm_path.display())))?;
        if sm != "0" {
            return Err(abort(format_args!("memory.swap.max is '{sm}', expected 0")));
        }
        let procs_path = dir.join("cgroup.procs");
        let procs = util::read(&procs_path)
            .map_err(|_| abort(format_args!("cannot read {}", procs_path.display())))?;
        if !String::from_utf8_lossy(&procs).lines().any(|p| p == pid) {
            return Err(abort(format_args!("inner pid {pid} is not in {}", procs_path.display())));
        }
        let icg = self
            .pid_cgroup(pid)
            .ok_or_else(|| abort(format_args!("cannot read the cgroup of inner pid {pid}")))?;
        if icg != cgroup {
            return Err(abort(format_args!(
                "inner pid {pid} is in cgroup {icg}, not the scope {cgroup}"
            )));
        }
        Ok(Admitted {
            admission: Admission {
                unit: unit.to_owned(),
                cgroup: cgroup.to_owned(),
                memory_max: mm.parse().map_err(|_| not_bytes())?,
                swap_max: 0,
                pid: pid.parse().map_err(|_| not_pid())?,
                processes: None,
                memory_peak: None,
            },
        })
    }

    /// Samples a process tree once: `root` and every descendant of it are in the scope's cgroup.
    /// A process that exits during the sample is skipped; one that is still there with another
    /// cgroup, or with a cgroup that cannot be read, is an escape.
    pub fn pidtree(&self, cgroup: &str, root: &str) -> Result<PidTree> {
        let not_pid = || abort(format_args!("inner pid '{root}' is not a pid"));
        if !is_digits(root) {
            return Err(not_pid());
        }
        self.scope_dir(cgroup)?;
        if std::fs::File::open(self.proc.join(root).join("stat")).is_err() {
            return Err(abort(format_args!("inner pid {root} is not running")));
        }
        // The parent of each process: the second field after the command's last closing paren.
        let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let entries = std::fs::read_dir(&self.proc)
            .map_err(|e| Error::io(format!("reading {}", self.proc.display()), e))?;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str() else { continue };
            if !pid.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let Ok(stat) = util::read(&entry.path().join("stat")) else { continue };
            let stat = String::from_utf8_lossy(&stat);
            let rest = stat.rfind(") ").map_or(&*stat, |i| &stat[i + 2..]);
            let Some(ppid) = rest.split_whitespace().nth(1) else { continue };
            children.entry(ppid.to_owned()).or_default().push(pid.to_owned());
        }
        let mut tree = BTreeSet::from([root.to_owned()]);
        let mut todo = vec![root.to_owned()];
        while let Some(p) = todo.pop() {
            for c in children.get(&p).into_iter().flatten() {
                if tree.insert(c.clone()) {
                    todo.push(c.clone());
                }
            }
        }
        let mut escaped: Vec<(u64, String)> = Vec::new();
        for p in &tree {
            let key = p.parse::<u64>().unwrap_or(u64::MAX);
            match self.pid_cgroup(p) {
                Some(c) if c == cgroup => {}
                Some(c) => escaped.push((key, format!(" {p}:{c}"))),
                None if self.proc.join(p).exists() => {
                    escaped.push((key, format!(" {p}:unreadable")))
                }
                None => {}
            }
        }
        if !escaped.is_empty() {
            escaped.sort();
            let list: String = escaped.into_iter().map(|(_, s)| s).collect();
            return Err(abort(format_args!(
                "descendants of inner pid {root} escaped the scope {cgroup}:{list}"
            )));
        }
        Ok(PidTree {
            cgroup: cgroup.to_owned(),
            root: root.parse().map_err(|_| not_pid())?,
            processes: u32::try_from(tree.len()).unwrap_or(u32::MAX),
        })
    }

    /// Admits the lake builds of a run, `jobs` Lean processes of `mb` megabytes at once, as
    /// `admit.sh JOBS MB` does: the caller's own cgroup (not the root) must have a `memory.max`
    /// that is a byte count (never `max`) of at least `jobs * mb` MiB and a `memory.swap.max`
    /// of 0. One job is checked like any other. Returns the limit admitted against.
    pub fn admit_jobs(&self, jobs: &str, mb: &str) -> Result<u64> {
        if !is_positive(jobs) {
            return Err(Error::refused("CERTIFY_LAKE_JOBS must be a positive integer"));
        }
        if !is_positive(mb) {
            return Err(Error::refused("LEAN_MEMORY must be a positive integer"));
        }
        let refuse = |m: String| Error::refused(format!("CERTIFY_LAKE_JOBS={jobs}: {m}"));
        let path = self.self_cgroup().ok_or_else(|| {
            refuse(
                "no cgroup v2 entry in /proc/self/cgroup, so no memory limit to admit against"
                    .into(),
            )
        })?;
        let path = path.strip_suffix('/').unwrap_or(&path);
        if path.is_empty() {
            return Err(refuse(
                "the driver runs in the root cgroup, which has no memory limit".into(),
            ));
        }
        let file = self.cgroup_dir(path).join("memory.max");
        let file_s = file.display();
        let limit = read_value(&file).ok_or_else(|| {
            refuse(format!("cannot read {file_s}, so no memory limit to admit against"))
        })?;
        if limit == "max" {
            return Err(refuse(format!(
                "{file_s} is max (no limit), so nothing bounds {jobs} Lean processes of {mb} MB"
            )));
        }
        let no_count = || refuse(format!("{file_s} holds no byte count: {limit}"));
        if !is_digits(&limit) {
            return Err(no_count());
        }
        let limit_n: u128 = limit.parse().map_err(|_| no_count())?;
        // Both are digits only, so they parse unless far out of range, which saturates.
        let j: u128 = jobs.parse().unwrap_or(u128::MAX);
        let m: u128 = mb.parse().unwrap_or(u128::MAX);
        let need = j.saturating_mul(m).saturating_mul(1024 * 1024);
        if need > limit_n {
            return Err(refuse(format!(
                "{jobs} Lean processes of {mb} MB (LEAN_MEMORY) need {} MB, more than the {} MB of {file_s}",
                need / 1_048_576,
                limit_n / 1_048_576
            )));
        }
        let swap_file = self.cgroup_dir(path).join("memory.swap.max");
        let swap_s = swap_file.display();
        let swap = read_value(&swap_file).ok_or_else(|| refuse(format!("cannot read {swap_s}")))?;
        if swap != "0" {
            return Err(refuse(format!("{swap_s} is {swap}, not 0: Lean may not swap")));
        }
        Ok(u64::try_from(limit_n).unwrap_or(u64::MAX))
    }

    /// Creates the fresh child cgroup `name` of the delegated cgroup `parent` for one step, capped
    /// at `memory_max` bytes without swap, as `admit.sh replay` makes its step: `parent` is an
    /// absolute cgroup path below the root that exists, the memory controller is enabled in its
    /// `cgroup.subtree_control` (written when missing, which needs `parent` to hold no process),
    /// the caller's own cgroup is inside it (so that it may move a process into the step), the
    /// step did not exist before, and its `memory.max` and `memory.swap.max` read back as written.
    /// A refusal once the step exists removes it.
    pub fn create_step(&self, parent: &str, name: &str, memory_max: u64) -> Result<StepCgroup> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(Error::Other(format!("'{name}' is not a cgroup name")));
        }
        if !parent.starts_with('/') || parent == "/" || format!("/{parent}/").contains("/../") {
            return Err(Error::refused(format!(
                "CERTIFY_CGROUP_PARENT '{parent}' is not an absolute cgroup path below the root"
            )));
        }
        let parent = parent.strip_suffix('/').unwrap_or(parent);
        let parent_dir = self.cgroup_dir(parent);
        if !parent_dir.is_dir() {
            return Err(Error::refused(format!(
                "CERTIFY_CGROUP_PARENT: no cgroup {}",
                parent_dir.display()
            )));
        }
        let control = parent_dir.join("cgroup.subtree_control");
        let enabled = |ctl: &str| ctl.split_whitespace().any(|c| c == "memory");
        let read_control = || {
            read_value(&control)
                .ok_or_else(|| Error::refused(format!("cannot read {}", control.display())))
        };
        let mut ctl = read_control()?;
        if !enabled(&ctl) {
            // NOTE: writing fails unless the parent holds no process itself; the read below
            // decides either way.
            let _ = std::fs::write(&control, "+memory");
            ctl = read_control()?;
        }
        if !enabled(&ctl) {
            return Err(Error::refused(format!(
                "{} does not enable memory for its children: '{ctl}'",
                control.display()
            )));
        }
        let own = self.self_cgroup().ok_or_else(|| {
            Error::refused(format!(
                "no cgroup v2 entry in {}",
                self.proc.join("self/cgroup").display()
            ))
        })?;
        if !own.starts_with(&format!("{parent}/")) {
            return Err(Error::refused(format!(
                "the driver's cgroup {own} is not inside CERTIFY_CGROUP_PARENT {parent}, so it cannot move the step there"
            )));
        }
        let cgroup = format!("{parent}/{name}");
        let dir = self.cgroup_dir(&cgroup);
        std::fs::create_dir(&dir).map_err(|_| {
            Error::refused(format!("cannot create the step cgroup {}", dir.display()))
        })?;
        let configured = (|| {
            for (file, value) in
                [("memory.max", memory_max.to_string()), ("memory.swap.max", "0".to_owned())]
            {
                let path = dir.join(file);
                let p = path.display();
                std::fs::write(&path, &value)
                    .map_err(|_| Error::refused(format!("cannot write {p}")))?;
                let got =
                    read_value(&path).ok_or_else(|| Error::refused(format!("cannot read {p}")))?;
                if got != value {
                    return Err(Error::refused(format!("{p} reads back '{got}', not {value}")));
                }
            }
            CString::new(dir.join("cgroup.procs").as_os_str().as_bytes())
                .map_err(|_| Error::Other(format!("{} holds a NUL byte", dir.display())))
        })();
        match configured {
            Ok(procs) => Ok(StepCgroup { cgroup, dir, procs, memory_max }),
            Err(e) => {
                let _ = std::fs::remove_dir(&dir);
                Err(e)
            }
        }
    }

    /// Creates the fresh step cgroup `name` of the delegated cgroup `parent` that the frozen
    /// checker's `replay --memory MB --shards N` runs in, as the Lean side requires of it
    /// (`Certify/README.md`, "What certify replay requires of its cgroup"): `memory.max` is `N ×
    /// MB` MiB plus [`REPLAY_HEADROOM_MB`] for the replay's coordinator and launcher (exactly `N ×
    /// MB` let one step-wide OOM kill the coordinator), `memory.swap.max` is 0, both read back
    /// exactly; the cgroup, its `cgroup.procs` and its `cgroup.subtree_control` belong to the
    /// running user; the parent holds the driver's own cgroup (so that it may move the launcher in,
    /// checked before anything is made) and enables the memory controller in its subtree, and the
    /// cgroup itself does not (the replay moves the cgroup's processes into its coordinator leaf
    /// and enables it).
    /// A cgroup of that name that holds a process or a child cgroup is not fresh and is refused.
    pub fn create_replay(
        &self,
        parent: &str,
        name: &str,
        shards: u64,
        mb: u64,
    ) -> Result<StepCgroup> {
        let refuse = |m: String| Error::refused(format!("replay cgroup: {m}"));
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(Error::Other(format!("'{name}' is not a cgroup name")));
        }
        let parent_dir = self.scope_dir(parent)?;
        let parent = parent.strip_suffix('/').unwrap_or(parent);
        // NOTE: the driver moves the launcher into the cgroup, which it may only do from inside
        // the parent, so a driver outside it is refused before anything is made or enabled.
        let own = self.self_cgroup().ok_or_else(|| {
            refuse(format!("no cgroup v2 entry in {}", self.proc.join("self/cgroup").display()))
        })?;
        if !own.starts_with(&format!("{parent}/")) {
            return Err(refuse(format!(
                "the driver's cgroup {own} is not inside CERTIFY_CGROUP_PARENT {parent}, so it cannot move the replay there"
            )));
        }
        let control = parent_dir.join("cgroup.subtree_control");
        let enables = |path: &Path| {
            read_value(path).is_some_and(|v| v.split_whitespace().any(|c| c == "memory"))
        };
        if !enables(&control) {
            // NOTE: writing fails unless the parent holds no process itself; the read below
            // decides either way.
            let _ = std::fs::write(&control, "+memory");
            if !enables(&control) {
                return Err(refuse(format!(
                    "{} does not enable the memory controller, so the replay's shard cgroups cannot be capped",
                    control.display()
                )));
            }
        }
        let cgroup = format!("{parent}/{name}");
        let dir = self.cgroup_dir(&cgroup);
        let made = match std::fs::create_dir(&dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(Error::io(format!("creating {}", dir.display()), e)),
        };
        // A refusal once the cgroup is made removes it, as a refused build step's is.
        let configured = (|| {
            let procs = dir.join("cgroup.procs");
            let held = read_value(&procs)
                .ok_or_else(|| refuse(format!("cannot read {}", procs.display())))?;
            let children = std::fs::read_dir(&dir)
                .map_err(|e| Error::io(format!("reading {}", dir.display()), e))?
                .filter_map(|e| e.ok())
                .any(|e| e.file_type().is_ok_and(|t| t.is_dir()));
            if !held.trim().is_empty() || children {
                return Err(refuse(format!(
                    "{cgroup} is not fresh: it holds a process or a child cgroup"
                )));
            }
            let memory_max = replay_memory_max(shards, mb);
            for (file, value) in
                [("memory.max", memory_max.to_string()), ("memory.swap.max", "0".to_owned())]
            {
                let path = dir.join(file);
                std::fs::write(&path, &value)
                    .map_err(|e| Error::io(format!("writing {}", path.display()), e))?;
                let back = read_value(&path)
                    .ok_or_else(|| refuse(format!("cannot read {}", path.display())))?;
                if back != value {
                    return Err(refuse(format!(
                        "{} reads back '{back}', not {value}",
                        path.display()
                    )));
                }
            }
            // SAFETY: getuid and getgid cannot fail.
            let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
            let subtree = dir.join("cgroup.subtree_control");
            for path in [&dir, &procs, &subtree] {
                std::os::unix::fs::chown(path, Some(uid), Some(gid)).map_err(|e| {
                    refuse(format!("cannot give {} to the running user: {e}", path.display()))
                })?;
                let owner = std::fs::metadata(path)
                    .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
                if std::os::unix::fs::MetadataExt::uid(&owner) != uid {
                    return Err(refuse(format!("{} is not the running user's", path.display())));
                }
            }
            if enables(&subtree) {
                return Err(refuse(format!(
                    "{} enables the memory controller, so {cgroup} could hold no process",
                    subtree.display()
                )));
            }
            let procs = CString::new(procs.as_os_str().as_bytes())
                .map_err(|_| Error::Other(format!("{} holds a NUL byte", dir.display())))?;
            Ok((procs, memory_max))
        })();
        match configured {
            Ok((procs, memory_max)) => Ok(StepCgroup { cgroup, dir, procs, memory_max }),
            Err(e) => {
                if made {
                    let _ = std::fs::remove_dir(&dir);
                }
                Err(e)
            }
        }
    }
}

/// What the replay's step cgroup holds beyond its shards' caps, in MiB: its coordinator and
/// launcher (lake), which an exact `N × MB` cap let one step-wide OOM kill.
pub const REPLAY_HEADROOM_MB: u64 = 1024;

/// The `memory.max` of the replay's step cgroup, in bytes: `shards × mb` MiB plus
/// [`REPLAY_HEADROOM_MB`].
pub fn replay_memory_max(shards: u64, mb: u64) -> u64 {
    shards.saturating_mul(mb).saturating_add(REPLAY_HEADROOM_MB).saturating_mul(1 << 20)
}

/// One shard's usage, as the replay's result reports it under `admission.shards`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct ShardUsage {
    /// The shard's index.
    pub shard: u64,
    /// Its cgroup.
    pub cgroup: String,
    /// What its `memory.peak` read after its worker ran, when readable.
    pub memory_peak: Option<u64>,
    /// How many times the kernel's OOM killer ran in it, when readable.
    pub oom_kill: Option<u64>,
}

/// The `admission` object of the frozen checker's `replay` result: the cgroup it was admitted in,
/// each shard's cgroup and usage, and the shard cgroups it could not remove.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct ReplayAdmission {
    /// The replay's own cgroup (the driver's step cgroup).
    pub cgroup: String,
    /// Its `memory.max`, as the replay read it.
    pub memory_max: u64,
    /// Each shard's cap, in MiB.
    pub memory_per_shard_mb: u64,
    /// Each shard.
    pub shards: Vec<ShardUsage>,
    /// The shard cgroups the replay could not remove.
    pub unreleased: Vec<String>,
}

impl ReplayAdmission {
    /// Reads the admission from the replay's standard output: the last line that is a JSON object
    /// with an `admission` (a refusal before admission has none).
    pub fn from_output(stdout: &str) -> Option<Self> {
        stdout.lines().rev().find_map(|line| {
            let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
            serde_json::from_value(v.get("admission")?.clone()).ok()
        })
    }

    /// The run's admission records of the shards: each shard's cgroup, capped at
    /// `memory_per_shard_mb` MiB without swap, with its `memory.peak`; `pid` is the replay's
    /// launcher, the process the driver started.
    pub fn shard_admissions(&self, pid: u32) -> Vec<Admission> {
        self.shards
            .iter()
            .map(|s| Admission {
                unit: format!("replay-shard-{}", s.shard),
                cgroup: s.cgroup.clone(),
                memory_max: self.memory_per_shard_mb.saturating_mul(1 << 20),
                swap_max: 0,
                pid,
                processes: None,
                memory_peak: s.memory_peak,
            })
            .collect()
    }

    /// Why the replay's memory did not hold up: a shard the OOM killer ran in, or a shard cgroup
    /// left behind; `None` when neither.
    pub fn trouble(&self) -> Option<String> {
        if let Some(s) = self.shards.iter().find(|s| s.oom_kill.is_some_and(|n| n > 0)) {
            return Some(format!(
                "replay shard {} of {} was killed for memory (oom_kill {}, memory.peak {}, cap {} MiB)",
                s.shard,
                self.shards.len(),
                s.oom_kill.unwrap_or(0),
                s.memory_peak.map_or_else(|| "unknown".into(), |p| p.to_string()),
                self.memory_per_shard_mb
            ));
        }
        if !self.unreleased.is_empty() {
            return Some(format!(
                "the replay left its shard cgroups {}",
                self.unreleased.join(", ")
            ));
        }
        None
    }
}

/// A step's child cgroup, made by [`Roots::create_step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepCgroup {
    cgroup: String,
    dir: PathBuf,
    procs: CString,
    memory_max: u64,
}

impl StepCgroup {
    /// Its cgroup v2 path.
    pub fn cgroup(&self) -> &str {
        &self.cgroup
    }

    /// Its directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Its `memory.max`, in bytes.
    pub fn memory_max(&self) -> u64 {
        self.memory_max
    }

    /// Makes `cmd`'s process move itself into the cgroup before it executes, by writing `0` to
    /// the cgroup's `cgroup.procs` with async-signal-safe calls only. Register it before any
    /// other `pre_exec` hook, such as the sandbox's, so the move happens with the caller's
    /// credentials.
    pub fn attach(&self, cmd: &mut Command) {
        let procs = self.procs.clone();
        // SAFETY: the hook only calls open, write and close, which are async-signal-safe, on a
        // path made before the fork, and allocates nothing.
        unsafe {
            cmd.pre_exec(move || {
                let fd = libc::open(procs.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if fd < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let n = libc::write(fd, b"0".as_ptr().cast(), 1);
                let err = std::io::Error::last_os_error();
                libc::close(fd);
                if n != 1 {
                    return Err(err);
                }
                Ok(())
            });
        }
    }

    /// What `memory.peak` reads, or `None` when the kernel does not have it.
    pub fn memory_peak(&self) -> Option<u64> {
        read_value(&self.dir.join("memory.peak"))?.trim().parse().ok()
    }

    /// Checks the cgroup with [`Roots::admit`] for `pid`, samples its process tree, reads its
    /// memory peak and returns the admission.
    pub fn admission(&self, roots: &Roots, unit: &str, pid: u32) -> Result<Admission> {
        let pid_s = pid.to_string();
        let mut admission =
            roots.admit(unit, &self.cgroup, &pid_s, &self.memory_max.to_string())?.admission;
        admission.processes = Some(roots.pidtree(&self.cgroup, &pid_s)?.processes);
        admission.memory_peak = self.memory_peak();
        Ok(admission)
    }

    /// Whether `cgroup.events` says a process is left in the cgroup or below it.
    pub fn populated(&self) -> bool {
        read_value(&self.dir.join("cgroup.events"))
            .is_some_and(|e| e.lines().any(|l| l == "populated 1"))
    }

    /// Ends the step as `admit.sh replay` does on every way out: kills whatever is left in the
    /// cgroup (the command's descendants among them) with `cgroup.kill` when it is populated,
    /// waits up to two seconds for it to empty, and removes it with the cgroups made in it,
    /// deepest first. Refuses, naming it, at the first cgroup it cannot remove, so a step that
    /// leaves a process behind fails rather than only warning.
    pub fn release(self) -> Result<()> {
        if self.populated() {
            // NOTE: a write that fails leaves the cgroup populated, and its removal below fails.
            let _ = std::fs::write(self.dir.join("cgroup.kill"), "1");
            for _ in 0..100 {
                if !self.populated() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        fn remove(dir: &Path) -> Result<()> {
            let entries = std::fs::read_dir(dir)
                .map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
            for entry in entries.filter_map(|e| e.ok()) {
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    remove(&entry.path())?;
                }
            }
            std::fs::remove_dir(dir).map_err(|e| {
                Error::refused(format!("cannot remove the step cgroup {}: {e}", dir.display()))
            })
        }
        remove(&self.dir)
    }
}

/// Parses one `receipts.sha256` line, `<64 hex digits> <space or *><path>`.
fn receipt_line(line: &str) -> Option<(&str, &str)> {
    let b = line.as_bytes();
    if b.len() < 67
        || !b[..64].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        || b[64] != b' '
        || !matches!(b[65], b' ' | b'*')
    {
        return None;
    }
    Some((&line[..64], &line[66..]))
}

/// Whether a line holds `every-caller negative tests: N cases, M failed`.
fn is_summary(line: &str) -> bool {
    const HEAD: &str = "every-caller negative tests: ";
    line.match_indices(HEAD).any(|(i, _)| {
        let rest = &line[i + HEAD.len()..];
        let n = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Some(rest) = rest[n..].strip_prefix(" cases, ").filter(|_| n > 0) else {
            return false;
        };
        let m = rest.bytes().take_while(u8::is_ascii_digit).count();
        m > 0 && rest[m..].starts_with(" failed")
    })
}

/// Whether a summary line says a positive number of cases with none failed.
fn none_failed(summary: &str) -> bool {
    let b = summary.as_bytes();
    (0..b.len()).any(|i| {
        if b[i] != b' ' || !matches!(b.get(i + 1), Some(b'1'..=b'9')) {
            return false;
        }
        let n = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        summary[i + 1 + n..].starts_with(" cases, 0 failed")
    })
}

/// Checks a finished run directory: it has every required receipt, `receipts.sha256` lists each
/// of them, every file it lists matches its digest, and the every-caller negative tests report no
/// failure.
pub fn check_receipts(run: &Path) -> Result<Receipts> {
    let rd = run.display();
    if !run.is_dir() {
        return Err(abort(format_args!("run directory {rd} does not exist")));
    }
    for r in REQUIRED_RECEIPTS.iter().chain([&RECEIPTS_FILE]) {
        if !run.join(r).is_file() {
            return Err(abort(format_args!("required receipt {r} is missing from {rd}")));
        }
    }
    let manifest = util::read(&run.join(RECEIPTS_FILE))?;
    let manifest = String::from_utf8_lossy(&manifest);
    let mut listed = BTreeMap::new();
    for line in manifest.lines() {
        let (sum, path) = receipt_line(line)
            .ok_or_else(|| abort(format_args!("malformed receipts.sha256 line: {line}")))?;
        if path.starts_with('/') || format!("/{path}/").contains("/../") {
            return Err(abort(format_args!("receipts.sha256 names {path} outside the run")));
        }
        let file = run.join(path);
        if !file.is_file() {
            return Err(abort(format_args!("receipt {path} listed in receipts.sha256 is missing")));
        }
        let bytes =
            util::read(&file).map_err(|_| abort(format_args!("cannot digest receipt {path}")))?;
        let got = util::sha256_hex(&bytes);
        if got != sum {
            return Err(abort(format_args!(
                "receipt {path} has sha256 {got}, receipts.sha256 says {sum}"
            )));
        }
        listed.insert(path.to_owned(), got);
    }
    for r in REQUIRED_RECEIPTS {
        if !listed.contains_key(r) {
            return Err(abort(format_args!(
                "required receipt {r} is not listed in receipts.sha256"
            )));
        }
    }
    let negatives = util::read(&run.join("negative_any.out"))?;
    let negatives = String::from_utf8_lossy(&negatives);
    let Some(summary) = negatives.lines().rfind(|l| is_summary(l)) else {
        return Err(abort("negative_any.out has no summary line"));
    };
    if !none_failed(summary) {
        return Err(abort(format_args!("negative_any.out reports failures: {summary}")));
    }
    Ok(Receipts { run: run.to_owned(), listed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use std::{fmt::Write as _, os::unix::fs::PermissionsExt as _};

    const CG: &str = "/system.slice/run-1.scope";
    const MEM: &str = "47244640256";

    /// Copies a fixture tree.
    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy_tree(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    /// A fresh copy of the valid fixture: a scope at 44G without swap, the inner pid 100 with two
    /// levels of descendants in it, an unrelated process outside it, and a finished run.
    struct Fixture {
        tmp: tempfile::TempDir,
        roots: Roots,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/resources");
            copy_tree(&src, tmp.path());
            let roots = Roots { cgroup: tmp.path().join("cgroup"), proc: tmp.path().join("proc") };
            Self { tmp, roots }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.tmp.path().join(rel)
        }

        fn scope(&self, file: &str) -> PathBuf {
            self.path(&format!("cgroup{CG}/{file}"))
        }

        fn write(&self, rel: &str, contents: &str) {
            std::fs::create_dir_all(self.path(rel).parent().unwrap()).unwrap();
            std::fs::write(self.path(rel), contents).unwrap();
        }

        fn proc_add(&self, pid: u32, ppid: u32, cg: &str) {
            self.write(&format!("proc/{pid}/stat"), &format!("{pid} (some cmd) S {ppid} 1 1 0\n"));
            self.write(&format!("proc/{pid}/cgroup"), &format!("0::{cg}\n"));
        }

        /// Rewrites receipts.sha256 over the five required receipts.
        fn reseal(&self) {
            let run = self.path("run");
            let mut s = String::new();
            for r in REQUIRED_RECEIPTS {
                let sum = util::sha256_hex(&util::read(&run.join(r)).unwrap());
                writeln!(s, "{sum}  {r}").unwrap();
            }
            std::fs::write(run.join(RECEIPTS_FILE), s).unwrap();
        }

        /// One line for an outcome, with the fixture's directory as [ROOT].
        fn line<T: fmt::Display>(&self, name: &str, r: Result<T>) -> String {
            let out = match r {
                Ok(v) => format!("{name}: {v}"),
                Err(e) => format!("{name}: exit {}: {e}", e.exit()),
            };
            out.replace(&self.tmp.path().display().to_string(), "[ROOT]") + "\n"
        }
    }

    #[test]
    fn admit() {
        let mut out = String::new();
        let case = |out: &mut String, name: &str, setup: &dyn Fn(&Fixture), cg: &str, pid: &str| {
            let f = Fixture::new();
            setup(&f);
            out.push_str(&f.line(name, f.roots.admit("certify", cg, pid, MEM)));
        };
        case(&mut out, "the valid scope", &|_| {}, CG, "100");
        case(
            &mut out,
            "an unreadable memory.max",
            &|f| std::fs::remove_file(f.scope("memory.max")).unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "memory.max max",
            &|f| std::fs::write(f.scope("memory.max"), "max\n").unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "another memory.max",
            &|f| std::fs::write(f.scope("memory.max"), "8589934592\n").unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "an unlimited swap.max",
            &|f| std::fs::write(f.scope("memory.swap.max"), "max\n").unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "a nonzero swap.max",
            &|f| std::fs::write(f.scope("memory.swap.max"), "1048576\n").unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "an unreadable swap.max",
            &|f| std::fs::remove_file(f.scope("memory.swap.max")).unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "a missing scope",
            &|f| std::fs::remove_dir_all(f.scope("")).unwrap(),
            CG,
            "100",
        );
        case(&mut out, "an empty scope name", &|_| {}, "", "100");
        case(
            &mut out,
            "an inner pid not listed in the scope",
            &|f| std::fs::write(f.scope("cgroup.procs"), "101\n102\n").unwrap(),
            CG,
            "100",
        );
        case(
            &mut out,
            "an inner pid in another cgroup",
            &|f| f.write("proc/100/cgroup", "0::/user.slice\n"),
            CG,
            "100",
        );
        case(
            &mut out,
            "an inner pid whose cgroup is unreadable",
            &|f| std::fs::remove_file(f.path("proc/100/cgroup")).unwrap(),
            CG,
            "100",
        );
        case(&mut out, "an inner pid that is not a pid", &|_| {}, CG, "");
        let f = Fixture::new();
        out.push_str(&f.line(
            "a memory.max that is not a byte count",
            f.roots.admit("certify", CG, "100", "44G"),
        ));
        assert_data_eq!(
            out,
            str![[r#"
the valid scope: ok admit: memory.max 47244640256, memory.swap.max 0, inner pid 100 in /system.slice/run-1.scope
an unreadable memory.max: exit 1: box_admit: ABORT: cannot read [ROOT]/cgroup/system.slice/run-1.scope/memory.max
memory.max max: exit 1: box_admit: ABORT: memory.max is 'max' (unlimited), expected 47244640256
another memory.max: exit 1: box_admit: ABORT: memory.max is '8589934592', expected 47244640256
an unlimited swap.max: exit 1: box_admit: ABORT: memory.swap.max is 'max', expected 0
a nonzero swap.max: exit 1: box_admit: ABORT: memory.swap.max is '1048576', expected 0
an unreadable swap.max: exit 1: box_admit: ABORT: cannot read [ROOT]/cgroup/system.slice/run-1.scope/memory.swap.max
a missing scope: exit 1: box_admit: ABORT: scope cgroup [ROOT]/cgroup/system.slice/run-1.scope does not exist
an empty scope name: exit 1: box_admit: ABORT: cgroup '' is not an absolute cgroup path
an inner pid not listed in the scope: exit 1: box_admit: ABORT: inner pid 100 is not in [ROOT]/cgroup/system.slice/run-1.scope/cgroup.procs
an inner pid in another cgroup: exit 1: box_admit: ABORT: inner pid 100 is in cgroup /user.slice, not the scope /system.slice/run-1.scope
an inner pid whose cgroup is unreadable: exit 1: box_admit: ABORT: cannot read the cgroup of inner pid 100
an inner pid that is not a pid: exit 1: box_admit: ABORT: inner pid '' is not a pid
a memory.max that is not a byte count: exit 1: box_admit: ABORT: expected memory.max '44G' is not a byte count

"#]]
        );
    }

    #[test]
    fn pidtree() {
        let mut out = String::new();
        let case = |out: &mut String, name: &str, setup: &dyn Fn(&Fixture)| {
            let f = Fixture::new();
            setup(&f);
            out.push_str(&f.line(name, f.roots.pidtree(CG, "100")));
        };
        case(&mut out, "the valid process tree", &|_| {});
        case(&mut out, "a missing scope in a sample", &|f| {
            std::fs::remove_dir_all(f.scope("")).unwrap()
        });
        case(&mut out, "a grandchild outside the scope", &|f| {
            f.proc_add(103, 102, "/user.slice/escaped.scope")
        });
        case(&mut out, "a descendant whose cgroup is unreadable", &|f| {
            f.proc_add(103, 102, CG);
            std::fs::remove_file(f.path("proc/103/cgroup")).unwrap();
        });
        case(&mut out, "two escapes, in pid order", &|f| {
            f.proc_add(1000, 100, "/a");
            f.proc_add(200, 101, "/b");
        });
        case(&mut out, "a command with a paren", &|f| {
            f.write("proc/104/stat", "104 (a) b) S 102 1 1 0\n");
            f.write("proc/104/cgroup", &format!("0::{CG}\n"));
        });
        case(&mut out, "a sample of an inner pid that is gone", &|f| {
            std::fs::remove_dir_all(f.path("proc/100")).unwrap()
        });
        assert_data_eq!(
            out,
            str![[r#"
the valid process tree: ok pidtree: 3 processes under inner pid 100, all in /system.slice/run-1.scope
a missing scope in a sample: exit 1: box_admit: ABORT: scope cgroup [ROOT]/cgroup/system.slice/run-1.scope does not exist
a grandchild outside the scope: exit 1: box_admit: ABORT: descendants of inner pid 100 escaped the scope /system.slice/run-1.scope: 103:/user.slice/escaped.scope
a descendant whose cgroup is unreadable: exit 1: box_admit: ABORT: descendants of inner pid 100 escaped the scope /system.slice/run-1.scope: 103:unreadable
two escapes, in pid order: exit 1: box_admit: ABORT: descendants of inner pid 100 escaped the scope /system.slice/run-1.scope: 200:/b 1000:/a
a command with a paren: ok pidtree: 4 processes under inner pid 100, all in /system.slice/run-1.scope
a sample of an inner pid that is gone: exit 1: box_admit: ABORT: inner pid 100 is not running

"#]]
        );
    }

    #[test]
    fn receipts() {
        let mut out = String::new();
        let case = |out: &mut String, name: &str, setup: &dyn Fn(&Fixture)| {
            let f = Fixture::new();
            setup(&f);
            out.push_str(&f.line(name, check_receipts(&f.path("run"))));
        };
        case(&mut out, "the valid run directory", &|_| {});
        for r in REQUIRED_RECEIPTS.iter().chain([&RECEIPTS_FILE]) {
            case(&mut out, &format!("a missing {r}"), &|f| {
                std::fs::remove_file(f.path("run").join(r)).unwrap()
            });
        }
        case(&mut out, "a missing run directory", &|f| {
            std::fs::remove_dir_all(f.path("run")).unwrap()
        });
        case(&mut out, "a receipt that differs", &|f| f.write("run/bind.json", "{\"bind\": 2}\n"));
        case(&mut out, "a receipt not listed", &|f| {
            let s = util::read_to_string(&f.path("run/receipts.sha256")).unwrap();
            let kept: String = s
                .lines()
                .filter(|l| !l.ends_with(" axioms.out"))
                .map(|l| format!("{l}\n"))
                .collect();
            f.write("run/receipts.sha256", &kept);
        });
        case(&mut out, "a malformed receipts.sha256", &|f| {
            let s = util::read_to_string(&f.path("run/receipts.sha256")).unwrap();
            f.write("run/receipts.sha256", &format!("{s}not a digest line\n"));
        });
        case(&mut out, "a receipt outside the run", &|f| {
            let s = util::read_to_string(&f.path("run/receipts.sha256")).unwrap();
            f.write("run/receipts.sha256", &format!("{s}{}  ../x\n", "0".repeat(64)));
        });
        case(&mut out, "a listed receipt that is missing", &|f| {
            let s = util::read_to_string(&f.path("run/receipts.sha256")).unwrap();
            f.write("run/receipts.sha256", &format!("{s}{} *extra.out\n", "0".repeat(64)));
        });
        case(&mut out, "negative tests with failures", &|f| {
            f.write(
                "run/negative_any.out",
                "c every-caller negative tests: 19 cases, 2 failed, 0 skipped\n",
            );
            f.reseal();
        });
        case(&mut out, "negative tests with no cases", &|f| {
            f.write("run/negative_any.out", "c every-caller negative tests: 0 cases, 0 failed\n");
            f.reseal();
        });
        case(&mut out, "negative tests without a summary", &|f| {
            f.write("run/negative_any.out", "no summary\n");
            f.reseal();
        });
        assert_data_eq!(
            out,
            str![[r#"
the valid run directory: ok receipts: 5 receipts in [ROOT]/run match receipts.sha256
a missing record/record.json: exit 1: box_admit: ABORT: required receipt record/record.json is missing from [ROOT]/run
a missing bind.json: exit 1: box_admit: ABORT: required receipt bind.json is missing from [ROOT]/run
a missing replay-receipt.json: exit 1: box_admit: ABORT: required receipt replay-receipt.json is missing from [ROOT]/run
a missing axioms.out: exit 1: box_admit: ABORT: required receipt axioms.out is missing from [ROOT]/run
a missing negative_any.out: exit 1: box_admit: ABORT: required receipt negative_any.out is missing from [ROOT]/run
a missing receipts.sha256: exit 1: box_admit: ABORT: required receipt receipts.sha256 is missing from [ROOT]/run
a missing run directory: exit 1: box_admit: ABORT: run directory [ROOT]/run does not exist
a receipt that differs: exit 1: box_admit: ABORT: receipt bind.json has sha256 1aea49d7cbbf0f39b8b00c779916b92eed52a51ccc7afe72e34e7f7ae62fd624, receipts.sha256 says 06f2e7507be1c41daae784971946a466cbe18fb281ac9d048ea54b3b86265288
a receipt not listed: exit 1: box_admit: ABORT: required receipt axioms.out is not listed in receipts.sha256
a malformed receipts.sha256: exit 1: box_admit: ABORT: malformed receipts.sha256 line: not a digest line
a receipt outside the run: exit 1: box_admit: ABORT: receipts.sha256 names ../x outside the run
a listed receipt that is missing: exit 1: box_admit: ABORT: receipt extra.out listed in receipts.sha256 is missing
negative tests with failures: exit 1: box_admit: ABORT: negative_any.out reports failures: c every-caller negative tests: 19 cases, 2 failed, 0 skipped
negative tests with no cases: exit 1: box_admit: ABORT: negative_any.out reports failures: c every-caller negative tests: 0 cases, 0 failed
negative tests without a summary: exit 1: box_admit: ABORT: negative_any.out has no summary line

"#]]
        );
    }

    #[test]
    fn admit_jobs() {
        let mut out = String::new();
        let case =
            |out: &mut String, name: &str, setup: &dyn Fn(&Fixture), jobs: &str, mb: &str| {
                let f = Fixture::new();
                setup(&f);
                let r = f.roots.admit_jobs(jobs, mb);
                out.push_str(&f.line(name, r));
            };
        let none = &|_: &Fixture| {};
        case(&mut out, "one job", none, "1", "8192");
        case(&mut out, "jobs that fit", none, "4", "8192");
        case(&mut out, "jobs that do not fit", none, "8", "8192");
        case(&mut out, "one job that does not fit", none, "1", "50000");
        case(&mut out, "zero jobs", none, "0", "8192");
        case(&mut out, "a memory that is not a number", none, "2", "8G");
        case(
            &mut out,
            "one job without a cgroup entry",
            &|f| std::fs::remove_file(f.path("proc/self/cgroup")).unwrap(),
            "1",
            "8192",
        );
        case(
            &mut out,
            "no cgroup v2 entry",
            &|f| f.write("proc/self/cgroup", "1:name=x:/\n"),
            "2",
            "8192",
        );
        case(&mut out, "the root cgroup", &|f| f.write("proc/self/cgroup", "0::/\n"), "1", "8192");
        case(
            &mut out,
            "an unreadable limit",
            &|f| std::fs::remove_file(f.scope("memory.max")).unwrap(),
            "2",
            "8192",
        );
        case(
            &mut out,
            "no limit",
            &|f| std::fs::write(f.scope("memory.max"), "max\n").unwrap(),
            "1",
            "8192",
        );
        case(
            &mut out,
            "a limit that is not a number",
            &|f| std::fs::write(f.scope("memory.max"), "lots\n").unwrap(),
            "2",
            "8192",
        );
        case(
            &mut out,
            "swap",
            &|f| std::fs::write(f.scope("memory.swap.max"), "max\n").unwrap(),
            "1",
            "8192",
        );
        case(
            &mut out,
            "an unreadable swap limit",
            &|f| std::fs::remove_file(f.scope("memory.swap.max")).unwrap(),
            "2",
            "8192",
        );
        case(
            &mut out,
            "a trailing slash",
            &|f| f.write("proc/self/cgroup", &format!("0::{CG}/\n")),
            "2",
            "8192",
        );
        assert_data_eq!(
            out,
            str![[r#"
one job: 47244640256
jobs that fit: 47244640256
jobs that do not fit: exit 1: CERTIFY_LAKE_JOBS=8: 8 Lean processes of 8192 MB (LEAN_MEMORY) need 65536 MB, more than the 45056 MB of [ROOT]/cgroup/system.slice/run-1.scope/memory.max
one job that does not fit: exit 1: CERTIFY_LAKE_JOBS=1: 1 Lean processes of 50000 MB (LEAN_MEMORY) need 50000 MB, more than the 45056 MB of [ROOT]/cgroup/system.slice/run-1.scope/memory.max
zero jobs: exit 1: CERTIFY_LAKE_JOBS must be a positive integer
a memory that is not a number: exit 1: LEAN_MEMORY must be a positive integer
one job without a cgroup entry: exit 1: CERTIFY_LAKE_JOBS=1: no cgroup v2 entry in /proc/self/cgroup, so no memory limit to admit against
no cgroup v2 entry: exit 1: CERTIFY_LAKE_JOBS=2: no cgroup v2 entry in /proc/self/cgroup, so no memory limit to admit against
the root cgroup: exit 1: CERTIFY_LAKE_JOBS=1: the driver runs in the root cgroup, which has no memory limit
an unreadable limit: exit 1: CERTIFY_LAKE_JOBS=2: cannot read [ROOT]/cgroup/system.slice/run-1.scope/memory.max, so no memory limit to admit against
no limit: exit 1: CERTIFY_LAKE_JOBS=1: [ROOT]/cgroup/system.slice/run-1.scope/memory.max is max (no limit), so nothing bounds 1 Lean processes of 8192 MB
a limit that is not a number: exit 1: CERTIFY_LAKE_JOBS=2: [ROOT]/cgroup/system.slice/run-1.scope/memory.max holds no byte count: lots
swap: exit 1: CERTIFY_LAKE_JOBS=1: [ROOT]/cgroup/system.slice/run-1.scope/memory.swap.max is max, not 0: Lean may not swap
an unreadable swap limit: exit 1: CERTIFY_LAKE_JOBS=2: cannot read [ROOT]/cgroup/system.slice/run-1.scope/memory.swap.max
a trailing slash: 47244640256

"#]]
        );
    }

    #[test]
    fn step_cgroup_on_a_fixture() {
        let f = Fixture::new();
        f.write("cgroup/system.slice/cgroup.subtree_control", "cpu memory\n");
        let step = f.roots.create_step("/system.slice/", "step-1", 1 << 30).unwrap();
        assert_eq!(step.cgroup(), "/system.slice/step-1");
        let read = |p: &str| util::read_to_string(&f.path(p)).unwrap();
        assert_eq!(read("cgroup/system.slice/step-1/memory.max"), "1073741824");
        assert_eq!(read("cgroup/system.slice/step-1/memory.swap.max"), "0");
        assert_eq!(step.memory_peak(), None);
        f.write("cgroup/system.slice/step-1/memory.peak", "4096\n");
        assert_eq!(step.memory_peak(), Some(4096));
        assert!(f.roots.create_step("/system.slice", "../x", 1).is_err());

        let mut out = String::new();
        let case = |out: &mut String, name: &str, parent: &str, setup: &dyn Fn(&Fixture)| {
            let f = Fixture::new();
            f.write("cgroup/system.slice/cgroup.subtree_control", "cpu memory\n");
            setup(&f);
            let r = f.roots.create_step(parent, "step-1", 1 << 30).map(|c| c.cgroup().to_owned());
            out.push_str(&f.line(name, r));
        };
        let none = &|_: &Fixture| {};
        case(&mut out, "admitted", "/system.slice", none);
        case(&mut out, "a relative parent", "system.slice", none);
        case(&mut out, "the root as parent", "/", none);
        case(&mut out, "a parent above another", "/system.slice/../x", none);
        case(&mut out, "no parent", "/run.slice", none);
        case(&mut out, "an unreadable subtree_control", "/system.slice", &|f| {
            std::fs::remove_file(f.path("cgroup/system.slice/cgroup.subtree_control")).unwrap()
        });
        case(&mut out, "no memory for the children", "/system.slice", &|f| {
            let control = f.path("cgroup/system.slice/cgroup.subtree_control");
            std::fs::write(&control, "cpu\n").unwrap();
            std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o444)).unwrap();
        });
        case(&mut out, "the driver outside the parent", "/system.slice", &|f| {
            f.write("proc/self/cgroup", "0::/user.slice/u.scope\n")
        });
        case(&mut out, "the driver in the parent itself", "/system.slice", &|f| {
            f.write("proc/self/cgroup", "0::/system.slice\n")
        });
        case(&mut out, "the driver in a sibling of the parent", "/system.slice", &|f| {
            f.write("proc/self/cgroup", "0::/system.slice2/x\n")
        });
        case(&mut out, "no cgroup v2 entry", "/system.slice", &|f| {
            f.write("proc/self/cgroup", "1:name=x:/\n")
        });
        case(&mut out, "a step that exists", "/system.slice", &|f| {
            f.write("cgroup/system.slice/step-1/cgroup.procs", "")
        });
        assert_data_eq!(
            out,
            str![[r#"
admitted: /system.slice/step-1
a relative parent: exit 1: CERTIFY_CGROUP_PARENT 'system.slice' is not an absolute cgroup path below the root
the root as parent: exit 1: CERTIFY_CGROUP_PARENT '/' is not an absolute cgroup path below the root
a parent above another: exit 1: CERTIFY_CGROUP_PARENT '/system.slice/../x' is not an absolute cgroup path below the root
no parent: exit 1: CERTIFY_CGROUP_PARENT: no cgroup [ROOT]/cgroup/run.slice
an unreadable subtree_control: exit 1: cannot read [ROOT]/cgroup/system.slice/cgroup.subtree_control
no memory for the children: exit 1: [ROOT]/cgroup/system.slice/cgroup.subtree_control does not enable memory for its children: 'cpu'
the driver outside the parent: exit 1: the driver's cgroup /user.slice/u.scope is not inside CERTIFY_CGROUP_PARENT /system.slice, so it cannot move the step there
the driver in the parent itself: exit 1: the driver's cgroup /system.slice is not inside CERTIFY_CGROUP_PARENT /system.slice, so it cannot move the step there
the driver in a sibling of the parent: exit 1: the driver's cgroup /system.slice2/x is not inside CERTIFY_CGROUP_PARENT /system.slice, so it cannot move the step there
no cgroup v2 entry: exit 1: no cgroup v2 entry in [ROOT]/proc/self/cgroup
a step that exists: exit 1: cannot create the step cgroup [ROOT]/cgroup/system.slice/step-1

"#]]
        );
    }

    #[test]
    fn release_a_step_on_a_fixture() {
        let f = Fixture::new();
        f.write("cgroup/system.slice/cgroup.subtree_control", "memory\n");
        let make = |f: &Fixture| f.roots.create_step("/system.slice", "step-1", 1 << 30).unwrap();
        // What the cgroup's interface files would be; a fixture's are plain files, removed here
        // as the kernel removes them with the cgroup.
        let unfile = |f: &Fixture| {
            for file in ["memory.max", "memory.swap.max", "cgroup.events", "cgroup.kill"] {
                let _ = std::fs::remove_file(f.path(&format!("cgroup/system.slice/step-1/{file}")));
            }
        };

        // Cgroups made in the step go first, deepest first.
        let step = make(&f);
        std::fs::create_dir_all(f.path("cgroup/system.slice/step-1/a/b")).unwrap();
        f.write("cgroup/system.slice/step-1/cgroup.events", "populated 0\n");
        unfile(&f);
        step.release().unwrap();
        assert!(!f.path("cgroup/system.slice/step-1").exists());

        // A populated step is killed first; one that stays populated cannot be removed.
        let step = make(&f);
        f.write("cgroup/system.slice/step-1/cgroup.events", "populated 1\nfrozen 0\n");
        assert!(step.populated());
        let e = step.release().unwrap_err();
        let kill = util::read_to_string(&f.path("cgroup/system.slice/step-1/cgroup.kill")).unwrap();
        assert_eq!(kill, "1");
        assert_data_eq!(
            f.line("a step left populated", Err::<String, _>(e)),
            str![[r#"
a step left populated: exit 1: cannot remove the step cgroup [ROOT]/cgroup/system.slice/step-1: Directory not empty (os error 39)

"#]]
        );
    }

    /// A fresh replay cgroup as the kernel makes it: empty `cgroup.procs` and
    /// `cgroup.subtree_control`.
    fn kernel_cgroup(f: &Fixture, cgroup: &str) {
        f.write(&format!("cgroup{cgroup}/cgroup.procs"), "");
        f.write(&format!("cgroup{cgroup}/cgroup.subtree_control"), "");
    }

    #[test]
    fn replay_cgroup_on_a_fixture() {
        let f = Fixture::new();
        f.write("proc/self/cgroup", "0::/run.slice/driver\n");
        f.write("cgroup/run.slice/cgroup.subtree_control", "cpu memory\n");
        kernel_cgroup(&f, "/run.slice/r");
        let cg = f.roots.create_replay("/run.slice", "r", 2, 3000).unwrap();
        let read = |p: &str| util::read_to_string(&f.path(p)).unwrap();
        // Two shards of 3000 MiB and the coordinator's and launcher's 1024 MiB.
        assert_eq!(cg.memory_max(), (2 * 3000 + 1024u64) << 20);
        assert_eq!(read("cgroup/run.slice/r/memory.max"), ((2 * 3000 + 1024u64) << 20).to_string());
        assert_eq!(read("cgroup/run.slice/r/memory.swap.max"), "0");
        assert_eq!(cg.cgroup(), "/run.slice/r");

        // The replay leaves its coordinator leaf; the cgroup goes with it once the kernel's files
        // are gone (on a fixture, removed by hand), and a cgroup that cannot be removed is named.
        f.write("cgroup/run.slice/r/certify-replay-7-coordinator/cgroup.procs", "");
        let stuck = cg.clone().release().unwrap_err().to_string();
        assert!(
            stuck.starts_with(
                "cannot remove the step cgroup [ROOT]/cgroup/run.slice/r/certify-replay-7-coordinator"
                    .replace("[ROOT]", &f.tmp.path().display().to_string())
                    .as_str()
            ),
            "{stuck}"
        );
        for file in [
            "memory.max",
            "memory.swap.max",
            "cgroup.procs",
            "cgroup.subtree_control",
            "certify-replay-7-coordinator/cgroup.procs",
        ] {
            std::fs::remove_file(f.path(&format!("cgroup/run.slice/r/{file}"))).unwrap();
        }
        cg.release().unwrap();
        assert!(!f.path("cgroup/run.slice/r").exists());

        let mut out = String::new();
        let case = |out: &mut String, name: &str, setup: &dyn Fn(&Fixture)| {
            let f = Fixture::new();
            f.write("proc/self/cgroup", "0::/run.slice/driver\n");
            f.write("cgroup/run.slice/cgroup.subtree_control", "memory\n");
            kernel_cgroup(&f, "/run.slice/r");
            setup(&f);
            let r = f.roots.create_replay("/run.slice", "r", 1, 100).map(|c| c.memory_max());
            out.push_str(&f.line(name, r));
        };
        case(&mut out, "admitted", &|_| {});
        case(&mut out, "no memory in the parent", &|f| {
            let control = f.path("cgroup/run.slice/cgroup.subtree_control");
            std::fs::write(&control, "cpu\n").unwrap();
            std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o444)).unwrap();
        });
        case(&mut out, "not fresh", &|f| f.write("cgroup/run.slice/r/cgroup.procs", "123\n"));
        case(&mut out, "a child cgroup", &|f| f.write("cgroup/run.slice/r/old/cgroup.procs", ""));
        case(&mut out, "memory in its own subtree", &|f| {
            f.write("cgroup/run.slice/r/cgroup.subtree_control", "memory\n");
        });
        case(&mut out, "memory.max does not read back", &|f| {
            std::os::unix::fs::symlink("/dev/null", f.path("cgroup/run.slice/r/memory.max"))
                .unwrap();
        });
        case(&mut out, "no parent", &|f| {
            std::fs::remove_dir_all(f.path("cgroup/run.slice")).unwrap();
        });
        case(&mut out, "the driver outside the parent", &|f| {
            f.write("proc/self/cgroup", "0::/user.slice/u.scope\n")
        });
        case(&mut out, "the driver in the parent itself", &|f| {
            f.write("proc/self/cgroup", "0::/run.slice\n")
        });
        case(&mut out, "the driver in a sibling of the parent", &|f| {
            f.write("proc/self/cgroup", "0::/run.slice2/x\n")
        });
        case(&mut out, "no cgroup v2 entry", &|f| f.write("proc/self/cgroup", "1:name=x:/\n"));
        assert_data_eq!(
            out,
            str![[r#"
admitted: 1178599424
no memory in the parent: exit 1: replay cgroup: [ROOT]/cgroup/run.slice/cgroup.subtree_control does not enable the memory controller, so the replay's shard cgroups cannot be capped
not fresh: exit 1: replay cgroup: /run.slice/r is not fresh: it holds a process or a child cgroup
a child cgroup: exit 1: replay cgroup: /run.slice/r is not fresh: it holds a process or a child cgroup
memory in its own subtree: exit 1: replay cgroup: [ROOT]/cgroup/run.slice/r/cgroup.subtree_control enables the memory controller, so /run.slice/r could hold no process
memory.max does not read back: exit 1: replay cgroup: [ROOT]/cgroup/run.slice/r/memory.max reads back '', not 1178599424
no parent: exit 1: box_admit: ABORT: scope cgroup [ROOT]/cgroup/run.slice does not exist
the driver outside the parent: exit 1: replay cgroup: the driver's cgroup /user.slice/u.scope is not inside CERTIFY_CGROUP_PARENT /run.slice, so it cannot move the replay there
the driver in the parent itself: exit 1: replay cgroup: the driver's cgroup /run.slice is not inside CERTIFY_CGROUP_PARENT /run.slice, so it cannot move the replay there
the driver in a sibling of the parent: exit 1: replay cgroup: the driver's cgroup /run.slice2/x is not inside CERTIFY_CGROUP_PARENT /run.slice, so it cannot move the replay there
no cgroup v2 entry: exit 1: replay cgroup: no cgroup v2 entry in [ROOT]/proc/self/cgroup

"#]]
        );

        // A refusal once the replay cgroup is made removes it: one the kernel did not fill has no
        // cgroup.procs to read.
        let f = Fixture::new();
        f.write("proc/self/cgroup", "0::/run.slice/driver\n");
        f.write("cgroup/run.slice/cgroup.subtree_control", "memory\n");
        assert!(f.roots.create_replay("/run.slice", "fresh", 1, 100).is_err());
        assert!(!f.path("cgroup/run.slice/fresh").exists());

        // A driver outside the parent makes no cgroup and enables no controller.
        let f = Fixture::new();
        f.write("cgroup/run.slice/cgroup.subtree_control", "cpu\n");
        assert!(f.roots.create_replay("/run.slice", "fresh", 1, 100).is_err());
        assert!(!f.path("cgroup/run.slice/fresh").exists());
        assert_eq!(
            util::read_to_string(&f.path("cgroup/run.slice/cgroup.subtree_control")).unwrap(),
            "cpu\n"
        );
    }

    #[test]
    fn replay_result_admission() {
        let stdout = "Build completed successfully.\n{\"ok\":true,\"command\":\"replay\",\"admission\":{\"cgroup\":\"/run.slice/r\",\"memory_max\":7423918080,\"memory_per_shard_mb\":3000,\"shards\":[{\"shard\":0,\"cgroup\":\"/run.slice/r/certify-replay-7-shard-0\",\"memory_peak\":104857600,\"oom_kill\":0},{\"shard\":1,\"cgroup\":\"/run.slice/r/certify-replay-7-shard-1\",\"memory_peak\":null,\"oom_kill\":2}],\"unreleased\":[]}}\n";
        let a = ReplayAdmission::from_output(stdout).unwrap();
        let lines: Vec<String> = a
            .shard_admissions(42)
            .iter()
            .map(|s| {
                format!(
                    "{} {} {} {} {} {:?}",
                    s.unit, s.cgroup, s.memory_max, s.swap_max, s.pid, s.memory_peak
                )
            })
            .collect();
        let mut clean = a.clone();
        clean.shards[1].oom_kill = Some(0);
        let mut left = clean.clone();
        left.unreleased.push("/run.slice/r/certify-replay-7-shard-1".into());
        assert_data_eq!(
            format!(
                "{}\n{}\n{:?}\n{}",
                lines.join("\n"),
                a.trouble().unwrap(),
                clean.trouble(),
                left.trouble().unwrap()
            ),
            str![[r#"
replay-shard-0 /run.slice/r/certify-replay-7-shard-0 3145728000 0 42 Some(104857600)
replay-shard-1 /run.slice/r/certify-replay-7-shard-1 3145728000 0 42 None
replay shard 1 of 2 was killed for memory (oom_kill 2, memory.peak unknown, cap 3000 MiB)
None
the replay left its shard cgroups /run.slice/r/certify-replay-7-shard-1
"#]]
        );
        // A refusal before admission has no admission object.
        assert!(
            ReplayAdmission::from_output("{\"ok\":false,\"error\":\"memory admission: x\"}\n")
                .is_none()
        );
    }
}
