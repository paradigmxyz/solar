//! Process isolation for steps that may run code of an untrusted Lean module, and the check of
//! the package build directory around them.
//!
//! [`sandboxed`] makes a [`Command`] enter, before it executes, new user and mount namespaces (and
//! optionally a PID namespace it is killed with), mapped to the caller's uid and gid, where the
//! mounts of a [`SandboxConfig`] are made in order: read-only and writable bind mounts and fresh
//! temporary directories. [`SandboxConfig::home`] is `tools/certify/sandbox.sh`'s isolation and
//! [`SandboxConfig::lean_iso`] `tools/certify/lean_iso.sh`'s. [`BuildSnapshot`] is
//! `tools/certify/guard_build.py`'s `snap` and `check`: the files of a build tree before a step,
//! and which of them the step was allowed to change.

use crate::{Error, Result, util};
use nix::{
    errno::Errno,
    mount::{MsFlags, mount},
    sched::{CloneFlags, unshare},
    sys::wait::{WaitStatus, waitpid},
    unistd::{ForkResult, fork},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CStr, CString, OsStr, OsString},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command},
};

/// The temporary directories every sandbox gets fresh, when they exist.
pub const TEMP_DIRS: [&str; 4] = ["/tmp", "/dev/shm", "/var/tmp", "/run/user"];

/// One mount a sandbox makes, in its namespace only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mount {
    /// `path` bound onto itself and remounted read-only or writable.
    Bind {
        /// The directory.
        path: PathBuf,
        /// Whether it stays writable.
        writable: bool,
        /// Whether it is remounted `nosuid,nodev` too.
        hardened: bool,
    },
    /// A fresh tmpfs over `path`, skipped when `path` is not a directory.
    Tmpfs(PathBuf),
}

/// What a sandbox isolates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxConfig {
    /// The mounts, made in order.
    pub mounts: Vec<Mount>,
    /// Whether the command runs as the first process of its own PID namespace, with a fresh
    /// `/proc`, and is killed when the process that waits for it dies.
    pub pid_namespace: bool,
    /// The directory the command starts in, entered once the mounts are made; the command's
    /// own current directory, or the caller's, when unset.
    pub cwd: Option<PathBuf>,
}

impl SandboxConfig {
    /// `sandbox.sh`: all of `home` is read-only but `rw`, with fresh temporary directories, in
    /// its own PID namespace.
    pub fn home(home: impl Into<PathBuf>, rw: impl Into<PathBuf>) -> Self {
        let mut mounts = vec![Mount::Bind { path: home.into(), writable: false, hardened: false }];
        mounts.extend(TEMP_DIRS.iter().map(|t| Mount::Tmpfs(PathBuf::from(t))));
        mounts.push(Mount::Bind { path: rw.into(), writable: true, hardened: false });
        Self { mounts, pid_namespace: true, cwd: None }
    }

    /// [`Self::home`] for the caller's `HOME`; refuses when it is unset.
    pub fn home_from_env(rw: impl Into<PathBuf>) -> Result<Self> {
        match std::env::var_os("HOME") {
            Some(home) if !home.is_empty() => Ok(Self::home(home, rw)),
            _ => Err(Error::refused(
                "certify: error: HOME is not set, so the sandbox has no home to make read-only",
            )),
        }
    }

    /// `lean_iso.sh`: `ro` is read-only and `scratch` writable, both `nosuid,nodev`, with fresh
    /// temporary directories, in its own PID namespace.
    pub fn lean_iso(ro: impl Into<PathBuf>, scratch: impl Into<PathBuf>) -> Self {
        let mut mounts = vec![
            Mount::Bind { path: ro.into(), writable: false, hardened: true },
            Mount::Bind { path: scratch.into(), writable: true, hardened: true },
        ];
        mounts.extend(TEMP_DIRS.iter().map(|t| Mount::Tmpfs(PathBuf::from(t))));
        Self { mounts, pid_namespace: true, cwd: None }
    }
}

/// A mount, ready to be made after the fork without allocating.
#[derive(Debug)]
enum Prepared {
    Bind { path: CString, remount: MsFlags },
    Tmpfs { path: CString },
}

/// Everything the hook needs, made before the fork.
#[derive(Debug)]
struct Plan {
    mounts: Vec<Prepared>,
    uid_map: Vec<u8>,
    gid_map: Vec<u8>,
    cwd: CString,
    pid_namespace: bool,
}

/// A path as a C string.
fn c_path(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::Other(format!("{} holds a NUL byte", path.display())))
}

/// The flags of the mount `path` is on that a remount in a user namespace must keep: the kernel
/// refuses to clear them there.
fn locked_flags(path: &CStr) -> Result<MsFlags> {
    // SAFETY: statvfs writes only the struct it is given, which is zeroed and large enough.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return Err(Error::io(
            format!("reading the mount flags of {}", path.to_string_lossy()),
            io::Error::last_os_error(),
        ));
    }
    let f = st.f_flag;
    let mut out = MsFlags::empty();
    for (st_flag, ms) in [
        (libc::ST_NOSUID, MsFlags::MS_NOSUID),
        (libc::ST_NODEV, MsFlags::MS_NODEV),
        (libc::ST_NOEXEC, MsFlags::MS_NOEXEC),
        (libc::ST_NOATIME, MsFlags::MS_NOATIME),
        (libc::ST_NODIRATIME, MsFlags::MS_NODIRATIME),
        (libc::ST_RELATIME, MsFlags::MS_RELATIME),
    ] {
        if f & st_flag != 0 {
            out |= ms;
        }
    }
    if f & (libc::ST_NOATIME | libc::ST_RELATIME) == 0 {
        out |= MsFlags::MS_STRICTATIME;
    }
    Ok(out)
}

impl Plan {
    fn new(cfg: &SandboxConfig, cmd: &Command) -> Result<Self> {
        let mut mounts = Vec::with_capacity(cfg.mounts.len());
        for m in &cfg.mounts {
            match m {
                Mount::Bind { path, writable, hardened } => {
                    let c = c_path(path)?;
                    let mut remount = MsFlags::MS_BIND | MsFlags::MS_REMOUNT | locked_flags(&c)?;
                    if !writable {
                        remount |= MsFlags::MS_RDONLY;
                    }
                    if *hardened {
                        remount |= MsFlags::MS_NOSUID | MsFlags::MS_NODEV;
                    }
                    mounts.push(Prepared::Bind { path: c, remount });
                }
                Mount::Tmpfs(path) if path.is_dir() => {
                    mounts.push(Prepared::Tmpfs { path: c_path(path)? })
                }
                Mount::Tmpfs(_) => {}
            }
        }
        let cwd = match (&cfg.cwd, cmd.get_current_dir()) {
            (Some(d), _) => d.clone(),
            (None, Some(d)) => d.to_owned(),
            (None, None) => std::env::current_dir()
                .map_err(|e| Error::io("reading the current directory", e))?,
        };
        // SAFETY: getuid and getgid cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Ok(Self {
            mounts,
            uid_map: format!("0 {uid} 1\n").into_bytes(),
            gid_map: format!("0 {gid} 1\n").into_bytes(),
            cwd: c_path(&cwd)?,
            pid_namespace: cfg.pid_namespace,
        })
    }
}

/// The last OS error, without allocating.
fn last_error() -> io::Error {
    io::Error::from_raw_os_error(Errno::last_raw())
}

/// Writes all of `data` to `path` with async-signal-safe calls only.
fn write_file(path: &CStr, data: &[u8]) -> io::Result<()> {
    // SAFETY: open, write and close on a valid C string and buffer.
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(last_error());
        }
        let n = libc::write(fd, data.as_ptr().cast(), data.len());
        let err = last_error();
        libc::close(fd);
        if n < 0 || n as usize != data.len() {
            return Err(err);
        }
    }
    Ok(())
}

/// Enters new user and mount namespaces mapped to the caller's uid and gid, with every mount
/// private. Async-signal-safe.
fn enter_namespaces(extra: CloneFlags, uid_map: &[u8], gid_map: &[u8]) -> io::Result<()> {
    unshare(CloneFlags::CLONE_NEWUSER | CloneFlags::CLONE_NEWNS | extra)?;
    match write_file(c"/proc/self/setgroups", b"deny") {
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {}
        r => r?,
    }
    write_file(c"/proc/self/uid_map", uid_map)?;
    write_file(c"/proc/self/gid_map", gid_map)?;
    mount(
        None::<&CStr>,
        c"/",
        None::<&CStr>,
        MsFlags::MS_REC | MsFlags::MS_PRIVATE,
        None::<&CStr>,
    )?;
    Ok(())
}

/// Closes every file descriptor from 3 up. Async-signal-safe.
fn close_from_3() {
    // SAFETY: close_range and close only close descriptors.
    unsafe {
        if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0 {
            for fd in 3..4096 {
                libc::close(fd);
            }
        }
    }
}

/// Forks the first process of the new PID namespace. The calling process waits for it and exits
/// as it does; it never returns. The new process is killed when the waiting one dies, mounts a
/// fresh `/proc` and returns. Async-signal-safe.
fn fork_into_pid_namespace() -> io::Result<()> {
    // SAFETY: the process is single-threaded here (the child of a fork), and both sides only
    // make async-signal-safe calls.
    match unsafe { fork() }? {
        ForkResult::Child => {
            // SAFETY: prctl with integer arguments.
            if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } != 0 {
                return Err(last_error());
            }
            let flags = MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC;
            mount(Some(c"proc"), c"/proc", Some(c"proc"), flags, None::<&CStr>)?;
            Ok(())
        }
        ForkResult::Parent { child } => {
            // The waiting process holds no descriptor but the standard ones, so that the spawner's
            // pipes see their end when the command closes them.
            close_from_3();
            let code = loop {
                match waitpid(child, None) {
                    Ok(WaitStatus::Exited(_, code)) => break code,
                    Ok(WaitStatus::Signaled(_, sig, _)) => {
                        let sig = sig as libc::c_int;
                        // SAFETY: resetting a handler and signalling oneself.
                        unsafe {
                            libc::signal(sig, libc::SIG_DFL);
                            libc::kill(libc::getpid(), sig);
                        }
                        break 128 + sig;
                    }
                    Ok(_) | Err(Errno::EINTR) => {}
                    Err(_) => break 1,
                }
            };
            // SAFETY: _exit ends the process without running anything of the parent's.
            unsafe { libc::_exit(code) }
        }
    }
}

/// The hook that runs in the spawned process before it executes. Async-signal-safe.
fn enter(plan: &Plan) -> io::Result<()> {
    let extra = if plan.pid_namespace { CloneFlags::CLONE_NEWPID } else { CloneFlags::empty() };
    enter_namespaces(extra, &plan.uid_map, &plan.gid_map)?;
    if plan.pid_namespace {
        fork_into_pid_namespace()?;
    }
    for m in &plan.mounts {
        match m {
            Prepared::Bind { path, remount } => {
                let p = path.as_c_str();
                mount(Some(p), p, None::<&CStr>, MsFlags::MS_BIND, None::<&CStr>)?;
                mount(Some(p), p, None::<&CStr>, *remount, None::<&CStr>)?;
            }
            Prepared::Tmpfs { path } => {
                let p = path.as_c_str();
                mount(Some(c"tmpfs"), p, Some(c"tmpfs"), MsFlags::empty(), None::<&CStr>)?;
            }
        }
    }
    // Entered again so that it resolves through the new mounts.
    // SAFETY: chdir on a valid C string.
    if unsafe { libc::chdir(plan.cwd.as_ptr()) } != 0 {
        return Err(last_error());
    }
    Ok(())
}

/// The refusal when user namespaces cannot be used.
fn userns_refusal(e: &io::Error) -> Error {
    Error::refused(format!(
        "certify: error: unprivileged user namespaces are unavailable ({e}), so steps that may run untrusted Lean code cannot be sandboxed"
    ))
}

/// Checks, in a short-lived child, that this process may enter user and mount namespaces and
/// map its uid there; refuses with a clear message otherwise.
pub fn check_userns() -> Result<()> {
    // SAFETY: getuid and getgid cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let uid_map = format!("0 {uid} 1\n").into_bytes();
    let gid_map = format!("0 {gid} 1\n").into_bytes();
    // SAFETY: the child only makes async-signal-safe calls and exits.
    match unsafe { fork() }.map_err(|e| Error::io("forking", e.into()))? {
        ForkResult::Child => {
            let code = match enter_namespaces(CloneFlags::empty(), &uid_map, &gid_map) {
                Ok(()) => 0,
                Err(e) => e.raw_os_error().unwrap_or(libc::EPERM),
            };
            // SAFETY: ends the child.
            unsafe { libc::_exit(code) }
        }
        ForkResult::Parent { child } => loop {
            match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, 0)) => return Ok(()),
                Ok(WaitStatus::Exited(_, code)) => {
                    return Err(userns_refusal(&io::Error::from_raw_os_error(code)));
                }
                Ok(WaitStatus::Signaled(..)) => {
                    return Err(userns_refusal(&io::Error::other("the probe was killed")));
                }
                Ok(_) | Err(Errno::EINTR) => {}
                Err(e) => return Err(Error::io("waiting for the probe", e.into())),
            }
        },
    }
}

/// Makes `cmd` run in the sandbox `cfg` describes: its process enters the namespaces and makes
/// the mounts before it executes. Everything the hook needs is prepared here, before the fork.
/// Register a cgroup move ([`crate::resources::StepCgroup::attach`]) before this.
pub fn sandboxed(cmd: &mut Command, cfg: &SandboxConfig) -> Result<()> {
    let plan = Plan::new(cfg, cmd)?;
    // SAFETY: the hook allocates nothing and makes only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(move || enter(&plan));
    }
    Ok(())
}

/// Checks user namespaces, then spawns `cmd` in the sandbox `cfg` describes.
pub fn spawn(cmd: &mut Command, cfg: &SandboxConfig) -> Result<Child> {
    check_userns()?;
    sandboxed(cmd, cfg)?;
    cmd.spawn().map_err(|e| {
        Error::refused(format!(
            "certify: error: cannot start {} in the sandbox: {e}",
            cmd.get_program().to_string_lossy()
        ))
    })
}

/// The arguments of a sandboxed lean with its outputs redirected to a scratch directory, and
/// where each output goes once it succeeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoArgs {
    /// The arguments to run lean with.
    pub args: Vec<OsString>,
    /// Where each output `scratch/outN` is moved, by `N`.
    pub moves: Vec<PathBuf>,
}

/// Rewrites lean's output arguments (`-o`, `-i`, `-c`, `-b`) to files in `scratch`, as
/// `lean_iso.sh` does; any other spelling of an output argument refuses with exit status 2.
pub fn iso_args(args: &[OsString], scratch: &Path) -> Result<IsoArgs> {
    let refuse = |message: String| Error::Refused { message, exit: 2 };
    let mut out = IsoArgs { args: Vec::with_capacity(args.len()), moves: Vec::new() };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let b = arg.as_bytes();
        if matches!(b, b"-o" | b"-i" | b"-c" | b"-b") {
            let path = it.next().ok_or_else(|| {
                refuse(format!("lean_iso: {} needs a path", arg.to_string_lossy()))
            })?;
            out.args.push(arg.clone());
            out.args.push(scratch.join(format!("out{}", out.moves.len())).into());
            out.moves.push(PathBuf::from(path));
        } else if (b.len() > 2 && matches!(&b[..2], b"-o" | b"-i" | b"-c" | b"-b"))
            || ["--o=", "--i=", "--c=", "--bc=", "--olean=", "--ilean="]
                .iter()
                .any(|p| b.starts_with(p.as_bytes()))
        {
            return Err(refuse(format!(
                "lean_iso: unsupported output argument {}",
                arg.to_string_lossy()
            )));
        } else {
            out.args.push(arg.clone());
        }
    }
    Ok(out)
}

/// Moves each output lean wrote in `scratch` to where it was asked for. An output lean did not
/// write is skipped; one that is not a regular file refuses, since a link could point at a file a
/// later step may change.
pub fn move_outputs(scratch: &Path, moves: &[PathBuf]) -> Result<()> {
    for (n, to) in moves.iter().enumerate() {
        let from = scratch.join(format!("out{n}"));
        let Ok(meta) = std::fs::symlink_metadata(&from) else { continue };
        if !meta.file_type().is_file() {
            return Err(Error::refused(format!("lean_iso: output {n} is not a regular file")));
        }
        if let Some(parent) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
        }
        if std::fs::rename(&from, to).is_err() {
            std::fs::copy(&from, to).map_err(|e| {
                Error::io(format!("moving {} to {}", from.display(), to.display()), e)
            })?;
            std::fs::remove_file(&from)
                .map_err(|e| Error::io(format!("removing {}", from.display()), e))?;
        }
    }
    Ok(())
}

/// The files a module's build leaves, by extension, which a failed check removes.
pub const BUILD_EXTENSIONS: [&str; 7] =
    [".olean", ".ilean", ".trace", ".c", ".olean.hash", ".ilean.hash", ".c.hash"];

/// How many changed files a failed check names.
const NAMED: usize = 20;

/// The files of a package build directory and their SHA-256 (a symbolic link as `link:TARGET`),
/// by path, taken before a sandboxed step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildSnapshot {
    /// The build's library directory (`.lake/build/lib/lean`).
    pub lib: PathBuf,
    /// Each file under it, by its path (`lib` joined with its relative path).
    pub files: BTreeMap<String, String>,
}

/// The module a build file belongs to: its path under `lib` up to the first dot of its name, with
/// dots for slashes (`Foo/Bar.olean.hash` is `Foo.Bar`).
pub fn module_of(lib: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(lib).unwrap_or(path);
    let name = rel.file_name().map(OsStr::to_string_lossy).unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    let mut parts: Vec<String> = rel
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.push(stem.to_owned());
    parts.join(".")
}

/// Records every file under `dir` into `out`. A link to a directory is not followed or recorded.
fn scan(dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if meta.is_dir() {
            scan(&path, out)?;
        } else if meta.file_type().is_symlink() {
            if path.is_dir() {
                continue;
            }
            let target = std::fs::read_link(&path)
                .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
            out.insert(
                path.to_string_lossy().into_owned(),
                format!("link:{}", target.to_string_lossy()),
            );
        } else {
            out.insert(path.to_string_lossy().into_owned(), util::sha256_hex(&util::read(&path)?));
        }
    }
    Ok(())
}

/// Reads an allow list: one module per line, as the driver writes it before the step.
pub fn read_allow(path: &Path) -> Result<BTreeSet<String>> {
    Ok(util::read_to_string(path)?.split_whitespace().map(str::to_owned).collect())
}

impl BuildSnapshot {
    /// Takes a snapshot of the files under `lib`.
    pub fn take(lib: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        scan(lib, &mut files)?;
        Ok(Self { lib: lib.to_owned(), files })
    }

    /// The snapshot as `guard_build.py snap` writes it: `<digest> <path>` lines, sorted by path.
    pub fn to_text(&self) -> String {
        self.files.iter().map(|(p, h)| format!("{h} {p}\n")).collect()
    }

    /// Reads a snapshot [`Self::to_text`] wrote.
    pub fn parse(lib: &Path, text: &str) -> Result<Self> {
        let mut files = BTreeMap::new();
        for line in text.lines() {
            let (h, p) = line
                .split_once(' ')
                .ok_or_else(|| Error::Other(format!("malformed build snapshot line: {line}")))?;
            files.insert(p.to_owned(), h.to_owned());
        }
        Ok(Self { lib: lib.to_owned(), files })
    }

    /// Checks the build directory after the step: every file that is new, changed or gone since
    /// the snapshot must belong to a module in `allowed`, and none may now be a link. On failure
    /// the files of every changed module are removed (so that the next build compiles them again
    /// from their sources), and the refusal names the first changed files.
    pub fn check(&self, allowed: &BTreeSet<String>) -> Result<()> {
        let after = Self::take(&self.lib)?;
        let paths: BTreeSet<&String> = self.files.keys().chain(after.files.keys()).collect();
        let bad: Vec<&String> = paths
            .into_iter()
            .filter(|p| {
                let (b, a) = (self.files.get(*p), after.files.get(*p));
                b != a
                    && (!allowed.contains(&module_of(&self.lib, Path::new(p)))
                        || a.is_some_and(|h| h.starts_with("link:")))
            })
            .collect();
        if bad.is_empty() {
            return Ok(());
        }
        let message = bad
            .iter()
            .take(NAMED)
            .map(|p| format!("guard_build: changed outside the modules this step may build: {p}"))
            .collect::<Vec<_>>()
            .join("\n");
        for p in &bad {
            let p = Path::new(p);
            let name = p.file_name().map(OsStr::to_string_lossy).unwrap_or_default();
            let stem = name.split('.').next().unwrap_or_default();
            let dir = p.parent().unwrap_or(Path::new(""));
            for ext in BUILD_EXTENSIONS {
                let _ = std::fs::remove_file(dir.join(format!("{stem}{ext}")));
            }
        }
        Err(Error::refused(message))
    }
}
