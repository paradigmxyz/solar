//! Process isolation for steps that may run code of an untrusted Lean module, and the check of
//! the package build directory around them.
//!
//! [`sandboxed`] makes a [`Command`] enter, before it executes, new user and mount namespaces (and
//! optionally a PID namespace it is killed with), mapped to the caller's uid and gid, where the
//! mounts of a [`SandboxConfig`] are made in order: read-only and writable bind mounts and fresh
//! temporary directories; the command then executes as the caller's uid in a further user
//! namespace, with no capability to change those mounts (`drop_privileges`).
//! A step sees a run's private directory, held open by the driver, at the fixed path
//! [`RUN_MOUNT`] as a sealed copy ([`Mount::Sealed`]): a fresh tmpfs holding the run's inputs,
//! written from the bytes the caller read and checked and then made read-only, with only the
//! directories a step writes mounted there from the handles the caller holds. No path, name or
//! link outside the sandbox reaches those copies, so whatever a step writes by the directory's
//! own path, through a hard link or after the directory moved, what it reads at [`RUN_MOUNT`] is
//! what the caller checked, and a process that renames the directory or links another in its
//! place cannot redirect what a step writes there. A further sandbox mounts that copy again from
//! its handle ([`Mount::Held`]).
//! [`SandboxConfig::home`] is `tools/certify/sandbox.sh`'s isolation and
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
    os::{
        fd::{AsRawFd, RawFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command},
};

/// The temporary directories every sandbox gets fresh, when they exist.
pub const TEMP_DIRS: [&str; 4] = ["/tmp", "/dev/shm", "/var/tmp", "/run/user"];

/// Where a step sees the run's private directory ([`Mount::Sealed`], [`Mount::Held`]): in the
/// sandbox's own fresh `/tmp`, which no process outside it can rename or replace.
pub const RUN_MOUNT: &str = "/tmp/certify-run";

/// Where a step that runs a program of the driver's store ([`crate::store::Store`]) sees that store
/// ([`SandboxConfig::with_store`]): mounted from the descriptor the store is held open at, in the
/// sandbox's own fresh `/tmp`, so no rename of the store or of a directory above it, and nothing
/// put at its path later, reaches what the step runs or reads there.
pub const STORE_MOUNT: &str = "/tmp/certify-store";

/// Set for a build's lake by the step wrapper when [`RUN_MOUNT`] holds the run's directory, so
/// that the further sandbox of each Lean process it starts ([`lean_iso`]) mounts it again over
/// its own fresh `/tmp`.
pub const RUN_MOUNT_VAR: &str = "CERTIFY_RUN_MOUNT";

/// The run directory's subdirectory a step writes its answers to: the one part of the run's
/// directory, with [`RUN_REPLAY`], that a step may write ([`SandboxConfig::with_run_sealed`]).
pub const RUN_OUT: &str = "out";

/// The run directory's subdirectory the replay writes its closure to.
pub const RUN_REPLAY: &str = "replay";

/// The run directory's subdirectories a step may write; the rest of it, the request and the
/// source it names, is read-only to every step.
pub const RUN_OUTPUTS: [&str; 2] = [RUN_OUT, RUN_REPLAY];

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
    /// The directory open at `fd` mounted, read-only and `nosuid,nodev`, at `at`, a new directory
    /// of a fresh tmpfs mounted before it, with the mounts below it as they are: from the
    /// descriptor, never by a name, so whatever the directory is named, or whatever another name
    /// now holds, the command sees the open directory there. A sandbox mounts at most one held or
    /// sealed directory.
    Held {
        /// The open directory, inherited by the process that enters the sandbox.
        fd: RawFd,
        /// Where the command sees it.
        at: PathBuf,
    },
    /// A sealed copy of the inputs of the directory open at `fd` at `at`, a new directory of a
    /// fresh tmpfs mounted before it: a further fresh tmpfs holding exactly `files`, written in the
    /// sandbox before the command starts and then remounted read-only, so they are new files no
    /// path, name or link outside the sandbox reaches. Each directory of `writable` is made there
    /// and the directory of that name in the directory open at `fd`, opened below it without
    /// following a symbolic link, mounted on it writable and `nosuid,nodev`; it must be the
    /// directory open at its own descriptor. A sandbox mounts at most one held or sealed directory.
    Sealed {
        /// The open directory, inherited by the process that enters the sandbox.
        fd: RawFd,
        /// Where the command sees the copy.
        at: PathBuf,
        /// Each file of the copy, a plain relative path, with its bytes.
        files: Vec<(PathBuf, Vec<u8>)>,
        /// The directories in it, each one plain name with the descriptor the caller opened it
        /// at, mounted writable.
        writable: Vec<(String, RawFd)>,
    },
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
            _ => {
                Err(Error::refused("HOME is not set, so the sandbox has no home to make read-only"))
            }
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

    /// This sandbox with the run's open directory `fd` mounted read-only at [`RUN_MOUNT`]
    /// ([`Mount::Held`]), with the mounts below it as they are.
    pub fn with_run(mut self, fd: RawFd) -> Self {
        self.mounts.push(Mount::Held { fd, at: PathBuf::from(RUN_MOUNT) });
        self
    }

    /// This sandbox with the store open at `fd` mounted read-only at [`STORE_MOUNT`]
    /// ([`Mount::Held`]).
    pub fn with_store(mut self, fd: RawFd) -> Self {
        self.mounts.push(Mount::Held { fd, at: PathBuf::from(STORE_MOUNT) });
        self
    }

    /// This sandbox with the sealed copy `files` of the inputs of the run's open directory `fd`
    /// at [`RUN_MOUNT`] ([`Mount::Sealed`]), and the directories `writable` of the run's
    /// directory, such as [`RUN_OUTPUTS`], each with the descriptor it is open at, mounted there
    /// writable.
    pub fn with_run_sealed(
        mut self,
        fd: RawFd,
        files: Vec<(PathBuf, Vec<u8>)>,
        writable: &[(&str, RawFd)],
    ) -> Self {
        let writable = writable.iter().map(|(w, fd)| (w.to_string(), *fd)).collect();
        self.mounts.push(Mount::Sealed { fd, at: PathBuf::from(RUN_MOUNT), files, writable });
        self
    }
}

/// A mount, ready to be made after the fork without allocating.
#[derive(Debug)]
enum Prepared {
    Bind {
        path: CString,
        remount: MsFlags,
    },
    Tmpfs {
        path: CString,
    },
    Held {
        at: CString,
        remount: MsFlags,
    },
    Sealed {
        at: CString,
        /// The directories of the copy, each before those in it.
        dirs: Vec<CString>,
        files: Vec<(CString, Vec<u8>)>,
        /// Where each writable directory is mounted, its name in the run's directory and the
        /// device and inode it must have.
        writable: Vec<(CString, CString, Id)>,
        rw_remount: MsFlags,
    },
}

/// A directory's device and inode.
type Id = (u64, u64);

/// The device and inode of the open directory `fd`, or None when it is not one.
/// Async-signal-safe.
fn dir_id(fd: RawFd) -> Option<Id> {
    // SAFETY: fstat writes only the struct it is given, zeroed and large enough.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 || st.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return None;
    }
    Some((st.st_dev as u64, st.st_ino as u64))
}

/// Everything the hook needs, made before the fork.
#[derive(Debug)]
struct Plan {
    mounts: Vec<Prepared>,
    uid_map: Vec<u8>,
    gid_map: Vec<u8>,
    /// The maps of the user namespace the command executes in: the caller's ids, not root.
    inner_uid_map: Vec<u8>,
    inner_gid_map: Vec<u8>,
    cwd: CString,
    pid_namespace: bool,
    /// The directory of the [`Mount::Held`] or [`Mount::Sealed`], entered before the namespaces so
    /// that the new mount namespace gives it back as the current directory, which is then mounted
    /// or copied from.
    held: Option<RawFd>,
    /// An open `cgroup.procs` the command moves itself into once it is in the namespaces
    /// ([sandboxed_into]).
    cgroup: Option<RawFd>,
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
        let mut fresh: Vec<&Path> = Vec::new();
        let mut held = None;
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
                    fresh.push(path);
                    mounts.push(Prepared::Tmpfs { path: c_path(path)? })
                }
                Mount::Tmpfs(_) => {}
                Mount::Held { fd, at } => {
                    let rw_remount = hold(&mut held, &fresh, *fd, at)?;
                    let remount = rw_remount | MsFlags::MS_RDONLY;
                    mounts.push(Prepared::Held { at: c_path(at)?, remount });
                }
                Mount::Sealed { fd, at, files, writable } => {
                    let rw_remount = hold(&mut held, &fresh, *fd, at)?;
                    let writable = writable_dirs(at, writable)?;
                    let (dirs, files) = sealed_files(at, files, writable.iter().map(|w| &w.1))?;
                    mounts.push(Prepared::Sealed {
                        at: c_path(at)?,
                        dirs,
                        files,
                        writable,
                        rw_remount,
                    });
                }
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
            inner_uid_map: format!("{uid} 0 1\n").into_bytes(),
            inner_gid_map: format!("{gid} 0 1\n").into_bytes(),
            cwd: c_path(&cwd)?,
            pid_namespace: cfg.pid_namespace,
            held,
            cgroup: None,
        })
    }
}

/// Takes `fd` as the sandbox's one held directory, to mount or copy at `at`, a new directory of
/// one of the `fresh` temporary directories mounted before it, and returns the flags that remount
/// a directory of it writable and `nosuid,nodev`.
fn hold(held: &mut Option<RawFd>, fresh: &[&Path], fd: RawFd, at: &Path) -> Result<MsFlags> {
    if held.replace(fd).is_some() {
        return Err(Error::refused("a sandbox mounts at most one held directory"));
    }
    if !at.parent().is_some_and(|p| fresh.contains(&p)) || at.file_name().is_none() {
        return Err(Error::refused(format!(
            "{} is not a new directory of a fresh temporary directory the sandbox mounts before it",
            at.display()
        )));
    }
    if dir_id(fd).is_none() {
        return Err(Error::refused(format!(
            "descriptor {fd} is not an open directory to mount at {}",
            at.display()
        )));
    }
    let open = c_path(Path::new(&format!("/proc/self/fd/{fd}")))?;
    Ok(MsFlags::MS_BIND
        | MsFlags::MS_REMOUNT
        | MsFlags::MS_NOSUID
        | MsFlags::MS_NODEV
        | locked_flags(&open)?)
}

/// The writable directories of a [`Mount::Sealed`] at `at`: where each is mounted, its name and the
/// device and inode of the directory open at its descriptor.
fn writable_dirs(at: &Path, writable: &[(String, RawFd)]) -> Result<Vec<(CString, CString, Id)>> {
    writable
        .iter()
        .map(|(w, wfd)| {
            let mut parts = Path::new(w).components();
            let (Some(Component::Normal(_)), None) = (parts.next(), parts.next()) else {
                return Err(Error::refused(format!(
                    "{w} is not a plain name of a directory in {}",
                    at.display()
                )));
            };
            let id = dir_id(*wfd).ok_or_else(|| {
                Error::refused(format!(
                    "descriptor {wfd} is not an open directory to mount at {}/{w}",
                    at.display()
                ))
            })?;
            Ok((c_path(&at.join(w))?, c_path(Path::new(w))?, id))
        })
        .collect()
}

/// The directories of a sealed copy, each before those in it, and its files with their bytes.
type Copy = (Vec<CString>, Vec<(CString, Vec<u8>)>);

/// The directories and files of a [`Mount::Sealed`] copy at `at`, each directory before those in
/// it. A path that is not plain and relative, one given twice, one that is a file and a directory,
/// and one in a directory of `writable`, which the mount there would hide, are refused.
fn sealed_files<'a>(
    at: &Path,
    files: &[(PathBuf, Vec<u8>)],
    writable: impl Iterator<Item = &'a CString> + Clone,
) -> Result<Copy> {
    let refuse = |p: &Path, why: &str| {
        Err(Error::refused(format!("{} of the copy at {} {why}", p.display(), at.display())))
    };
    let mut names = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for (p, _) in files {
        let mut parts = p.components();
        let first = match parts.next() {
            Some(Component::Normal(first)) => first,
            _ => return refuse(p, "is not a plain relative path"),
        };
        if !parts.all(|c| matches!(c, Component::Normal(_))) {
            return refuse(p, "is not a plain relative path");
        }
        if writable.clone().any(|w| w.as_bytes() == first.as_bytes()) {
            return refuse(p, "is in a writable directory");
        }
        if !names.insert(p.as_path()) {
            return refuse(p, "is given twice");
        }
        dirs.extend(p.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()));
    }
    if let Some(p) = names.iter().find(|p| dirs.contains(*p)) {
        return refuse(p, "is a file and a directory");
    }
    let dirs = dirs.iter().map(|d| c_path(&at.join(d))).collect::<Result<_>>()?;
    let files = files
        .iter()
        .map(|(p, bytes)| Ok((c_path(&at.join(p))?, bytes.clone())))
        .collect::<Result<_>>()?;
    Ok((dirs, files))
}

/// Checks `files` as a step's sealed copy at [RUN_MOUNT] is checked before it is made
/// ([`Mount::Sealed`]), with the run's [RUN_OUTPUTS] writable: each path plain and relative,
/// given once, not both a file and a directory and outside every writable directory.
pub fn check_sealed(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    let writable = RUN_OUTPUTS.iter().map(|w| c_path(Path::new(w))).collect::<Result<Vec<_>>>()?;
    sealed_files(Path::new(RUN_MOUNT), files, writable.iter()).map(drop)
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

/// Leaves the sandbox's mounts to the command without the power to change them: it enters a
/// further user namespace, where it is the caller's uid and gid rather than root, so that it
/// executes with no capability, and sets no_new_privs, so that no set-user-ID program gives one
/// back. Its mount namespace stays the sandbox's, which only the sandbox's user namespace may
/// change; one the command makes itself gets every mount locked, so it can neither remount a
/// read-only directory writable nor unmount what hides another. Async-signal-safe.
fn drop_privileges(uid_map: &[u8], gid_map: &[u8]) -> io::Result<()> {
    unshare(CloneFlags::CLONE_NEWUSER)?;
    match write_file(c"/proc/self/setgroups", b"deny") {
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {}
        r => r?,
    }
    write_file(c"/proc/self/uid_map", uid_map)?;
    write_file(c"/proc/self/gid_map", gid_map)?;
    // SAFETY: prctl with integer arguments.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(last_error());
    }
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
    // NOTE: a descriptor opened before the namespaces names a mount of the caller's namespace,
    // which a bind mount in the new one refuses; the current directory is moved to the new
    // namespace's copy of its mount, so the held directory is entered first and bound as `.`.
    // SAFETY: fchdir on a descriptor.
    if let Some(fd) = plan.held
        && unsafe { libc::fchdir(fd) } != 0
    {
        return Err(last_error());
    }
    let extra = if plan.pid_namespace { CloneFlags::CLONE_NEWPID } else { CloneFlags::empty() };
    enter_namespaces(extra, &plan.uid_map, &plan.gid_map)?;
    if plan.pid_namespace {
        fork_into_pid_namespace()?;
    }
    // NOTE: after the fork, so that the process that waits for the command stays in the caller's
    // cgroup and only the command and what it starts are in this one.
    if let Some(fd) = plan.cgroup {
        move_into(fd)?;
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
            Prepared::Held { at, remount } => {
                let p = at.as_c_str();
                // SAFETY: mkdir on a valid C string; the fresh tmpfs holds nothing yet.
                if unsafe { libc::mkdir(p.as_ptr(), 0o700) } != 0 {
                    return Err(last_error());
                }
                // NOTE: recursive, since a held directory a sandbox mounts again (a build's
                // Lean in its own sandbox) carries its writable directories as locked submounts.
                let bind = MsFlags::MS_BIND | MsFlags::MS_REC;
                mount(Some(c"."), p, None::<&CStr>, bind, None::<&CStr>)?;
                mount(Some(c"."), p, None::<&CStr>, *remount, None::<&CStr>)?;
            }
            Prepared::Sealed { at, dirs, files, writable, rw_remount } => {
                seal(at, dirs, files, writable, *rw_remount)?;
            }
        }
    }
    // Entered again so that it resolves through the new mounts.
    // SAFETY: chdir on a valid C string.
    if unsafe { libc::chdir(plan.cwd.as_ptr()) } != 0 {
        return Err(last_error());
    }
    drop_privileges(&plan.inner_uid_map, &plan.inner_gid_map)
}

/// Makes the sealed copy at `at` ([`Mount::Sealed`]) of the run's directory, the current directory:
/// a fresh tmpfs with `dirs` and `files` written in it and each of the run's `writable` directories
/// mounted on its own directory there, then the tmpfs remounted read-only. Async-signal-safe.
fn seal(
    at: &CStr,
    dirs: &[CString],
    files: &[(CString, Vec<u8>)],
    writable: &[(CString, CString, Id)],
    rw_remount: MsFlags,
) -> io::Result<()> {
    let dir = libc::O_DIRECTORY | libc::O_RDONLY | libc::O_CLOEXEC;
    // SAFETY: open on a valid C string; the descriptor is closed below.
    let top = unsafe { libc::open(c".".as_ptr(), dir) };
    if top < 0 {
        return Err(last_error());
    }
    let filled = fill(at, dirs, files, writable, rw_remount, top);
    // SAFETY: close on a descriptor this function opened.
    unsafe { libc::close(top) };
    filled?;
    // mount -o remount,ro,nosuid,nodev at; mount -o remount,bind,ro,nosuid,nodev at
    let ro = MsFlags::MS_RDONLY | MsFlags::MS_NOSUID | MsFlags::MS_NODEV;
    mount(None::<&CStr>, at, None::<&CStr>, MsFlags::MS_REMOUNT | ro, None::<&CStr>)?;
    let bind = MsFlags::MS_BIND | MsFlags::MS_REMOUNT | ro;
    mount(None::<&CStr>, at, None::<&CStr>, bind, None::<&CStr>)?;
    Ok(())
}

/// Mounts a fresh tmpfs at `at`, writes `dirs` and `files` in it, and mounts each of the
/// `writable` directories of the directory open at `top` on its own new directory there, remounted
/// with `rw_remount` (writable). Async-signal-safe.
fn fill(
    at: &CStr,
    dirs: &[CString],
    files: &[(CString, Vec<u8>)],
    writable: &[(CString, CString, Id)],
    rw_remount: MsFlags,
    top: libc::c_int,
) -> io::Result<()> {
    // SAFETY: mkdir on valid C strings.
    let mkdir = |p: &CStr| match unsafe { libc::mkdir(p.as_ptr(), 0o755) } {
        0 => Ok(()),
        _ => Err(last_error()),
    };
    mkdir(at)?;
    // mount -t tmpfs -o nosuid,nodev,mode=0755 tmpfs at
    let fresh = MsFlags::MS_NOSUID | MsFlags::MS_NODEV;
    mount(Some(c"tmpfs"), at, Some(c"tmpfs"), fresh, Some(c"mode=0755"))?;
    for d in dirs {
        mkdir(d)?;
    }
    for (path, bytes) in files {
        create_file(path, bytes)?;
    }
    for (target, name, id) in writable {
        mkdir(target)?;
        // cd top/name, opened without following a link; mount --bind . target;
        // mount -o remount,bind,rw,nosuid,nodev target
        enter_below(top, name, *id)?;
        let t = target.as_c_str();
        mount(Some(c"."), t, None::<&CStr>, MsFlags::MS_BIND, None::<&CStr>)?;
        mount(None::<&CStr>, t, None::<&CStr>, rw_remount, None::<&CStr>)?;
    }
    Ok(())
}

/// Creates the file `path`, which must not exist yet, read-only and holding all of `data`.
/// Async-signal-safe.
fn create_file(path: &CStr, data: &[u8]) -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: open on a valid C string; the descriptor is closed below.
    let fd = unsafe { libc::open(path.as_ptr(), flags, 0o444 as libc::c_uint) };
    if fd < 0 {
        return Err(last_error());
    }
    let mut rest = data;
    let mut err = None;
    while !rest.is_empty() {
        // SAFETY: write from a valid buffer of the length given.
        let n = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
        if n > 0 {
            rest = &rest[n as usize..];
            continue;
        }
        let e = last_error();
        if n < 0 && e.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        err = Some(if n == 0 { io::Error::from_raw_os_error(libc::EIO) } else { e });
        break;
    }
    // SAFETY: close on a descriptor this function opened.
    unsafe { libc::close(fd) };
    err.map_or(Ok(()), Err)
}

/// Makes `name` in the directory open at `top` the current directory, opened without following a
/// symbolic link; refused (`EXDEV`) unless it is the directory `id`. Async-signal-safe.
fn enter_below(top: libc::c_int, name: &CStr, id: Id) -> io::Result<()> {
    let dir = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY | libc::O_CLOEXEC;
    // SAFETY: openat on a valid C string; enter_open closes the descriptor.
    let fd = unsafe { libc::openat(top, name.as_ptr(), dir) };
    if fd < 0 {
        return Err(last_error());
    }
    enter_open(fd, id)
}

/// Makes the directory open at `fd` the current directory and closes `fd`; refused (`EXDEV`)
/// unless it is the directory `id`. Async-signal-safe.
fn enter_open(fd: libc::c_int, id: Id) -> io::Result<()> {
    let err = if dir_id(fd) != Some(id) {
        Some(io::Error::from_raw_os_error(libc::EXDEV))
    // SAFETY: fchdir on a descriptor this function owns.
    } else if unsafe { libc::fchdir(fd) } != 0 {
        Some(last_error())
    } else {
        None
    };
    // SAFETY: close on a descriptor this function owns.
    unsafe { libc::close(fd) };
    err.map_or(Ok(()), Err)
}

/// The refusal when user namespaces cannot be used.
fn userns_refusal(e: &io::Error) -> Error {
    Error::refused(format!(
        "unprivileged user namespaces are unavailable ({e}), so steps that may run untrusted Lean code cannot be sandboxed"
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
    sandboxed_into(cmd, cfg, None)
}

/// [sandboxed], with the command moving itself into the cgroup whose `cgroup.procs` is open
/// for writing at `cgroup`, when given, once it is in the namespaces: in its own PID namespace,
/// the first process there moves after the fork, so the process that waits for it outside stays
/// in the caller's cgroup, and the cgroup holds only processes of the namespace, which the
/// command can move again (the kernel replay delegates in its own cgroup). The descriptor was
/// opened by the caller, whose credentials the kernel checks the move against; it must stay open
/// until the command starts.
pub fn sandboxed_into(cmd: &mut Command, cfg: &SandboxConfig, cgroup: Option<RawFd>) -> Result<()> {
    let mut plan = Plan::new(cfg, cmd)?;
    plan.cgroup = cgroup;
    // SAFETY: the hook allocates nothing and makes only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(move || enter(&plan));
    }
    Ok(())
}

/// Moves the calling process into the cgroup whose `cgroup.procs` is open at `fd`, by
/// writing `0` there. Async-signal-safe.
pub fn move_into(fd: RawFd) -> io::Result<()> {
    // SAFETY: write from a valid one-byte buffer.
    if unsafe { libc::write(fd, b"0".as_ptr().cast(), 1) } == 1 {
        Ok(())
    } else {
        Err(last_error())
    }
}

/// [`spawn`], with the process that runs `cmd`, once in the sandbox, opening the file at `path`
/// there and putting it at descriptor `fd`, which must hold that same file (its device and inode):
/// a command that executes `/proc/self/fd/<fd>` then runs the file held at `fd` and finds itself
/// at `path`, a path only the sandbox's mounts resolve. A file at `path` other than the held one
/// starts nothing (`ESTALE`).
pub fn spawn_held(cmd: &mut Command, cfg: &SandboxConfig, path: &Path, fd: RawFd) -> Result<Child> {
    check_userns()?;
    sandboxed(cmd, cfg)?;
    let path = c_path(path)?;
    // SAFETY: the hook allocates nothing and makes only async-signal-safe calls; it runs after
    // the sandbox's own, which registered first.
    unsafe {
        cmd.pre_exec(move || reopen(&path, fd));
    }
    crate::util::retry_busy(|| cmd.spawn()).map_err(|e| {
        Error::refused(format!(
            "cannot start {} in the sandbox: {e}",
            cmd.get_program().to_string_lossy()
        ))
    })
}

/// Opens the regular file at `path`, following no link at its last component, and puts it at
/// `fd` when it is the file already open there. Async-signal-safe.
fn reopen(path: &CStr, fd: RawFd) -> io::Result<()> {
    // SAFETY: open on a valid C string.
    let new =
        unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if new < 0 {
        return Err(last_error());
    }
    let same = matches!((file_id(new), file_id(fd)), (Some(a), Some(b)) if a == b);
    // SAFETY: dup3 and close on descriptors this process holds.
    let moved = same && unsafe { libc::dup3(new, fd, 0) } == fd;
    let e = if moved {
        None
    } else if same {
        Some(last_error())
    } else {
        Some(io::Error::from_raw_os_error(libc::ESTALE))
    };
    // SAFETY: closing the descriptor opened above.
    unsafe { libc::close(new) };
    e.map_or(Ok(()), Err)
}

/// The device and inode of the regular file open at `fd`, or None when it is not one.
/// Async-signal-safe.
fn file_id(fd: RawFd) -> Option<Id> {
    // SAFETY: fstat writes only the struct it is given, zeroed and large enough.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 || st.st_mode & libc::S_IFMT != libc::S_IFREG {
        return None;
    }
    Some((st.st_dev as u64, st.st_ino as u64))
}

/// Checks user namespaces, then spawns `cmd` in the sandbox `cfg` describes.
pub fn spawn(cmd: &mut Command, cfg: &SandboxConfig) -> Result<Child> {
    check_userns()?;
    sandboxed(cmd, cfg)?;
    crate::util::retry_busy(|| cmd.spawn()).map_err(|e| {
        Error::refused(format!(
            "cannot start {} in the sandbox: {e}",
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

/// `tools/certify/lean_iso.sh`: the lean of a sandboxed build's sysroot ([`sysroot`]), which lake
/// runs for every module it compiles. Runs the toolchain's lean (`CERTIFY_REAL_LEAN`) with
/// `args` in a further sandbox ([`SandboxConfig::lean_iso`]) where `CERTIFY_ISO_RO` (the
/// package's build directory) is read-only but a fresh scratch directory under `CERTIFY_ISO_DIR`,
/// its outputs redirected there ([`iso_args`]) and, once it succeeds, moved to where they were
/// asked for ([`move_outputs`]), with `LEAN_NUM_THREADS` set to `CERTIFY_LEAN_THREADS` (default
/// 1). A module's code then never writes any file but its own outputs, whatever else the build
/// directory holds, and cannot change the mounts it runs under (`drop_privileges`). Returns
/// lean's exit status, or 128 + the signal that ended it.
pub fn lean_iso(args: &[OsString]) -> Result<i32> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| Error::Refused { message: format!("lean_iso: {k} is not set"), exit: 2 })
    };
    let real = var("CERTIFY_REAL_LEAN")?;
    let iso = var("CERTIFY_ISO_DIR")?;
    let ro = var("CERTIFY_ISO_RO")?;
    std::fs::create_dir_all(&iso)
        .map_err(|e| Error::io(format!("creating {}", iso.display()), e))?;
    let scratch = Scratch::new(&iso)?;
    let iso_args = iso_args(args, &scratch.0)?;
    let threads = std::env::var("CERTIFY_LEAN_THREADS").ok().filter(|t| !t.is_empty());
    let mut cmd = Command::new(&real);
    cmd.args(&iso_args.args).env("LEAN_NUM_THREADS", threads.as_deref().unwrap_or("1"));
    let mut cfg = SandboxConfig::lean_iso(&ro, &scratch.0);
    // The step's sandbox mounted the run's directory at RUN_MOUNT, in the fresh /tmp this one
    // replaces: it is held here, through the step's own mount, and mounted again.
    let run = match std::env::var_os(RUN_MOUNT_VAR).filter(|v| !v.is_empty()) {
        Some(_) => Some(std::fs::File::open(RUN_MOUNT).map_err(|e| Error::Refused {
            message: format!(
                "lean_iso: {RUN_MOUNT_VAR} is set but {RUN_MOUNT} cannot be opened: {e}"
            ),
            exit: 2,
        })?),
        None => None,
    };
    if let Some(run) = &run {
        cfg = cfg.with_run(run.as_raw_fd());
    }
    let status = spawn(&mut cmd, &cfg)?
        .wait()
        .map_err(|e| Error::io(format!("waiting for {}", real.display()), e))?;
    use std::os::unix::process::ExitStatusExt;
    let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    if code != 0 {
        return Ok(code);
    }
    move_outputs(&scratch.0, &iso_args.moves)?;
    Ok(0)
}

/// A fresh directory under a parent, removed with everything in it when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        for n in 0u32.. {
            let dir = parent.join(format!("lean.{}.{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(Error::io(format!("creating {}", dir.display()), e)),
            }
        }
        unreachable!("a free scratch directory name")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `tools/certify/sysroot.sh`: the bin directory of a copy of the toolchain `toolchain`'s
/// executables, made afresh under `out`, which every build puts first on `PATH` and whose `lake`
/// it runs. Its `lean` runs `exe lean-iso -- ARGS` ([`lean_iso`]); its `lake` is a copy of the
/// toolchain's, since lake runs the lean beside its own executable; every other entry of the
/// toolchain and of its `bin` is a link to it. Returns `out/bin`.
pub fn sysroot(toolchain: &Path, out: &Path, exe: &Path) -> Result<PathBuf> {
    let exe_text = exe.to_str().filter(|s| !s.contains('\'')).ok_or_else(|| {
        Error::refused(format!("sysroot: {} cannot be named in a shell script", exe.display()))
    })?;
    let io = |what: &str, p: &Path| {
        let shown = format!("sysroot: {what} {}", p.display());
        move |e: io::Error| Error::io(shown, e)
    };
    match std::fs::symlink_metadata(out) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(out).map_err(io("removing", out))?,
        Ok(_) => std::fs::remove_file(out).map_err(io("removing", out))?,
        Err(_) => {}
    }
    let bin = out.join("bin");
    std::fs::create_dir_all(&bin).map_err(io("creating", &bin))?;
    let entries = |dir: &Path| -> Result<Vec<std::fs::DirEntry>> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .map_err(io("reading", dir))?
            .collect::<io::Result<_>>()
            .map_err(io("reading", dir))?;
        v.sort_by_key(|e| e.file_name());
        Ok(v)
    };
    for e in entries(toolchain)? {
        if e.file_name() != "bin" {
            let link = out.join(e.file_name());
            std::os::unix::fs::symlink(e.path(), &link).map_err(io("linking", &link))?;
        }
    }
    for e in entries(&toolchain.join("bin"))? {
        let to = bin.join(e.file_name());
        match e.file_name().to_str() {
            Some("lean") => {}
            Some("lake") => {
                std::fs::copy(e.path(), &to).map_err(io("copying", &to))?;
            }
            _ => std::os::unix::fs::symlink(e.path(), &to).map_err(io("linking", &to))?,
        }
    }
    let lean = bin.join("lean");
    util::write(&lean, format!("#!/bin/sh\nexec '{exe_text}' lean-iso -- \"$@\"\n"))?;
    use std::os::unix::fs::PermissionsExt;
    for f in [&lean, &bin.join("lake")] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755))
            .map_err(io("making executable", f))?;
    }
    Ok(bin)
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

    /// The files of the snapshot whose bytes differ now or that are gone, by path; a file new
    /// since is none of them.
    pub fn changed(&self) -> Result<Vec<String>> {
        let after = Self::take(&self.lib)?;
        Ok(self
            .files
            .iter()
            .filter(|(p, h)| after.files.get(*p) != Some(*h))
            .map(|(p, _)| p.clone())
            .collect())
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
        let mut named: Vec<String> = bad
            .iter()
            .take(NAMED)
            .map(|p| format!("guard_build: changed outside the modules this step may build: {p}"))
            .collect();
        if bad.len() > NAMED {
            named.push(format!("guard_build: and {} more files", bad.len() - NAMED));
        }
        let message = named.join("\n");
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

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use std::{
        fmt::Write as _,
        process::Stdio,
        time::{Duration, Instant},
    };

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn configs() {
        let out = format!(
            "{:?}\n{:?}\n",
            SandboxConfig::home("/h", "/h/build"),
            SandboxConfig::lean_iso("/h/build", "/h/build/iso/lean.1")
        );
        assert_data_eq!(
            out,
            str![[r#"
SandboxConfig { mounts: [Bind { path: "/h", writable: false, hardened: false }, Tmpfs("/tmp"), Tmpfs("/dev/shm"), Tmpfs("/var/tmp"), Tmpfs("/run/user"), Bind { path: "/h/build", writable: true, hardened: false }], pid_namespace: true, cwd: None }
SandboxConfig { mounts: [Bind { path: "/h/build", writable: false, hardened: true }, Bind { path: "/h/build/iso/lean.1", writable: true, hardened: true }, Tmpfs("/tmp"), Tmpfs("/dev/shm"), Tmpfs("/var/tmp"), Tmpfs("/run/user")], pid_namespace: true, cwd: None }

"#]]
        );
        let old = std::env::var_os("HOME");
        assert!(
            SandboxConfig::home_from_env("/x").is_ok()
                == old.as_ref().is_some_and(|h| !h.is_empty())
        );
    }

    #[test]
    fn iso_arguments() {
        let scratch = Path::new("/s");
        let mut out = String::new();
        for args in [
            &["A.lean", "-o", "/b/A.olean", "-i", "/b/A.ilean", "-c", "/b/A.c", "-R", "."][..],
            &["-b", "/b/A.bc"],
            &["A.lean", "-o"],
            &["-o/b/A.olean"],
            &["--olean=/b/A.olean"],
            &["--bc=x"],
            &["-R", "-Dx=1", "--json"],
        ] {
            match iso_args(&os(args), scratch) {
                Ok(r) => writeln!(out, "{args:?} -> {:?} moves {:?}", r.args, r.moves),
                Err(e) => writeln!(out, "{args:?} -> exit {}: {e}", e.exit()),
            }
            .unwrap();
        }
        assert_data_eq!(
            out,
            str![[r#"
["A.lean", "-o", "/b/A.olean", "-i", "/b/A.ilean", "-c", "/b/A.c", "-R", "."] -> ["A.lean", "-o", "/s/out0", "-i", "/s/out1", "-c", "/s/out2", "-R", "."] moves ["/b/A.olean", "/b/A.ilean", "/b/A.c"]
["-b", "/b/A.bc"] -> ["-b", "/s/out0"] moves ["/b/A.bc"]
["A.lean", "-o"] -> exit 2: lean_iso: -o needs a path
["-o/b/A.olean"] -> exit 2: lean_iso: unsupported output argument -o/b/A.olean
["--olean=/b/A.olean"] -> exit 2: lean_iso: unsupported output argument --olean=/b/A.olean
["--bc=x"] -> exit 2: lean_iso: unsupported output argument --bc=x
["-R", "-Dx=1", "--json"] -> ["-R", "-Dx=1", "--json"] moves []

"#]]
        );
    }

    #[test]
    fn outputs_move() {
        let tmp = tempfile::tempdir().unwrap();
        let scratch = tmp.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        std::fs::write(scratch.join("out0"), "olean").unwrap();
        let moves = vec![tmp.path().join("b/A.olean"), tmp.path().join("b/A.ilean")];
        move_outputs(&scratch, &moves).unwrap();
        assert_eq!(util::read_to_string(&moves[0]).unwrap(), "olean");
        assert!(!moves[1].exists());
        std::os::unix::fs::symlink("/etc/hostname", scratch.join("out1")).unwrap();
        let e = move_outputs(&scratch, &moves).unwrap_err();
        assert_data_eq!(e.to_string(), str!["lean_iso: output 1 is not a regular file"]);
    }

    #[test]
    fn modules() {
        let lib = Path::new("/l/lib/lean");
        let out: Vec<String> = ["Foo.olean", "Foo/Bar.olean.hash", "Foo/Bar/Baz.c", "X"]
            .iter()
            .map(|p| module_of(lib, &lib.join(p)))
            .collect();
        assert_eq!(out, ["Foo", "Foo.Bar", "Foo.Bar.Baz", "X"]);
    }

    /// A fresh copy of the build tree fixture.
    fn build_fixture() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sandbox/lib");
        let lib = tmp.path().join("lib");
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    copy(&e.path(), &to.join(e.file_name()));
                } else {
                    std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
                }
            }
        }
        copy(&src, &lib);
        (tmp, lib)
    }

    #[test]
    fn build_snapshot_text() {
        let (tmp, lib) = build_fixture();
        let snap = BuildSnapshot::take(&lib).unwrap();
        let text = snap.to_text();
        assert_eq!(BuildSnapshot::parse(&lib, &text).unwrap(), snap);
        assert_data_eq!(
            text.replace(&tmp.path().display().to_string(), "[ROOT]"),
            str![[r#"
22f62e5b338b8cf38d8246cfed30228278688c7b4c27aa217e031ca28702b6a0 [ROOT]/lib/Baz.ilean
98d9981e7ac85f54e58d480131e60150526f46e8f9221b972d5340cc7be911d3 [ROOT]/lib/Baz.olean
717bd74dea7e13126be4ffe98bdb43fc7366c8b9c15b7eeb68295aaa5209523a [ROOT]/lib/Baz.trace
94f5fb45e8ab78fa25cc2add83276801a301289c10c4de2d2a59c6fda32c3402 [ROOT]/lib/Foo.ilean
93aef8f9eacdac3dc0cec4d6fb25f2957f964fd02b8193f46bb264e10d744b80 [ROOT]/lib/Foo.olean
1c8fdac62c84fcf138bebb6bd5f759022b7ae4dc9aea2b1ed8b25bd6f83e00dd [ROOT]/lib/Foo.trace
592d794877d5a222cb35ca89a23f5cc2a803c04393a73e26e65e4277611e007b [ROOT]/lib/Foo/Bar.ilean
f8252f290db43a0a41c32598afac91ebbbbfbf65f41f07161c30cbb95d40280d [ROOT]/lib/Foo/Bar.olean
c5755ac8f9a288073a09268a23748a94e4108cdc269954bbd7c6000f91f85959 [ROOT]/lib/Foo/Bar.olean.hash

"#]]
        );
        assert!(BuildSnapshot::parse(&lib, "nospace\n").is_err());
    }

    #[test]
    fn build_checks() {
        let allowed: BTreeSet<String> = ["Foo.Bar".to_owned()].into();
        let mut out = String::new();
        let case = |out: &mut String, name: &str, change: &dyn Fn(&Path)| {
            let (tmp, lib) = build_fixture();
            let snap = BuildSnapshot::take(&lib).unwrap();
            change(&lib);
            let r = snap.check(&allowed);
            let mut left: Vec<String> = BuildSnapshot::take(&lib)
                .unwrap()
                .files
                .into_keys()
                .map(|p| p.trim_start_matches(&format!("{}/", lib.display())).to_owned())
                .collect();
            left.sort();
            let r = match r {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("exit {}: {e}", e.exit()),
            };
            writeln!(out, "{name}: {r}\n  left: {}", left.join(" ")).unwrap();
            *out = out.replace(&tmp.path().display().to_string(), "[ROOT]");
        };
        case(&mut out, "nothing changed", &|_| {});
        case(&mut out, "an allowed module rebuilt", &|l| {
            std::fs::write(l.join("Foo/Bar.olean"), "new").unwrap();
            std::fs::write(l.join("Foo/Bar.trace"), "new").unwrap();
        });
        case(&mut out, "another module changed", &|l| {
            std::fs::write(l.join("Baz.olean"), "new").unwrap()
        });
        case(&mut out, "another module gone", &|l| {
            std::fs::remove_file(l.join("Foo.ilean")).unwrap()
        });
        case(&mut out, "a new module", &|l| std::fs::write(l.join("Qux.olean"), "new").unwrap());
        case(&mut out, "a link in an allowed module", &|l| {
            std::fs::remove_file(l.join("Foo/Bar.olean")).unwrap();
            std::os::unix::fs::symlink("../Baz.olean", l.join("Foo/Bar.olean")).unwrap();
        });
        case(&mut out, "a link to a directory", &|l| {
            std::os::unix::fs::symlink("Foo", l.join("Dir")).unwrap();
        });
        assert_data_eq!(
            out,
            str![[r#"
nothing changed: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
an allowed module rebuilt: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash Foo/Bar.trace
another module changed: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Baz.olean
  left: Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
another module gone: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Foo.ilean
  left: Baz.ilean Baz.olean Baz.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
a new module: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Qux.olean
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
a link in an allowed module: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Foo/Bar.olean
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace
a link to a directory: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash

"#]]
        );
    }

    /// Whether this host lets the tests enter user namespaces.
    fn userns() -> bool {
        match check_userns() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("skipped: {e}");
                false
            }
        }
    }

    #[test]
    fn read_only_home() {
        if !userns() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let rw = home.join("build");
        std::fs::create_dir_all(&rw).unwrap();
        let cfg = SandboxConfig {
            mounts: vec![
                Mount::Bind { path: home.clone(), writable: false, hardened: false },
                Mount::Bind { path: rw.clone(), writable: true, hardened: true },
            ],
            pid_namespace: true,
            cwd: Some(rw.clone()),
        };
        let status = |args: &[&Path]| {
            let mut cmd = Command::new("touch");
            cmd.args(args).stderr(Stdio::null());
            spawn(&mut cmd, &cfg).unwrap().wait().unwrap().success()
        };
        assert!(!status(&[&home.join("x")]));
        assert!(status(&[&rw.join("y"), Path::new("relative")]));
        assert!(!home.join("x").exists());
        assert!(rw.join("y").exists() && rw.join("relative").exists());

        // The command is the first process of its PID namespace, with its own /proc.
        let out = Command::new("readlink").arg("/proc/self").output_sandboxed(&cfg);
        assert_eq!(out.trim(), "1");
    }

    #[test]
    fn the_command_moves_itself_after_the_fork() {
        if !userns() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        // A pipe stands in for the cgroup's procs file: the command writes 0 to it once, and the
        // process that waits for it outside never does.
        let (mut rx, tx) = std::io::pipe().unwrap();
        let mut moves = vec![];
        for pid_namespace in [true, false] {
            let cfg = SandboxConfig {
                mounts: vec![Mount::Bind {
                    path: tmp.path().to_owned(),
                    writable: false,
                    hardened: false,
                }],
                pid_namespace,
                cwd: None,
            };
            let mut cmd = Command::new("true");
            check_userns().unwrap();
            sandboxed_into(&mut cmd, &cfg, Some(tx.as_raw_fd())).unwrap();
            assert!(cmd.status().unwrap().success());
            let mut buf = [0u8; 8];
            let n = std::io::Read::read(&mut rx, &mut buf).unwrap();
            moves.push(String::from_utf8_lossy(&buf[..n]).into_owned());
        }
        assert_eq!(moves, ["0", "0"]);
    }

    #[test]
    fn spawn_returns_while_the_command_runs() {
        if !userns() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let cfg = SandboxConfig {
            mounts: vec![Mount::Bind {
                path: tmp.path().to_owned(),
                writable: false,
                hardened: false,
            }],
            pid_namespace: true,
            cwd: None,
        };
        let start = Instant::now();
        let mut child = spawn(Command::new("sleep").arg("2"), &cfg).unwrap();
        assert!(start.elapsed() < Duration::from_millis(1500));
        assert!(child.wait().unwrap().success());
        let mut missing = Command::new("/nonexistent/program");
        let e = spawn(&mut missing, &cfg).unwrap_err();
        assert_data_eq!(
            e.to_string(),
            str![
                "cannot start /nonexistent/program in the sandbox: No such file or directory (os error 2)"
            ]
        );
        let mut fails = Command::new("false");
        assert_eq!(spawn(&mut fails, &cfg).unwrap().wait().unwrap().code(), Some(1));
    }

    #[test]
    fn home_sandbox_has_fresh_temporary_directories() {
        if !userns() {
            return;
        }
        // Outside /tmp, which the sandbox replaces.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let tmp = tempfile::tempdir_in(target).unwrap();
        let home = tmp.path().to_owned();
        let rw = home.join("build");
        std::fs::create_dir_all(&rw).unwrap();
        let mut cfg = SandboxConfig::home(&home, &rw);
        cfg.cwd = Some(rw.clone());
        let marker = format!("/tmp/certify-sandbox-{}", std::process::id());
        let run = |args: &[&OsStr]| {
            let mut cmd = Command::new("touch");
            cmd.args(args).stderr(Stdio::null());
            spawn(&mut cmd, &cfg).unwrap().wait().unwrap().success()
        };
        assert!(run(&[OsStr::new(&marker), OsStr::new("out")]));
        assert!(!Path::new(&marker).exists());
        assert!(rw.join("out").exists());
        assert!(!run(&[home.join("x").as_os_str()]));
        assert!(!home.join("x").exists());
    }

    #[test]
    fn a_sandboxed_command_cannot_remount() {
        if !userns() {
            return;
        }
        // Outside /tmp, which the sandbox replaces.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let tmp = tempfile::tempdir_in(target).unwrap();
        let home = tmp.path().to_owned();
        let rw = home.join("build");
        std::fs::create_dir_all(&rw).unwrap();
        let mut cfg = SandboxConfig::home(&home, &rw);
        cfg.cwd = Some(rw.clone());
        // The read-only home remounted writable, by the command and from a namespace of its own;
        // the build directory remounted read-only and written.
        let h = home.display();
        let script = format!(
            "mount -o remount,bind,rw '{h}' 2>/dev/null; touch '{h}/x' 2>/dev/null
            unshare -r -m sh -c \"mount -o remount,bind,rw '{h}' && touch '{h}/y'\" 2>/dev/null
            umount '{h}/build' 2>/dev/null; mount -o remount,bind,ro '{h}/build' 2>/dev/null
            id -u > out"
        );
        let status = Command::new("sh").args(["-c", &script]).output_sandboxed(&cfg);
        assert_eq!(status, "");
        assert!(!home.join("x").exists() && !home.join("y").exists());
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        assert_eq!(util::read_to_string(&rw.join("out")).unwrap().trim(), uid.to_string());
    }

    trait OutputSandboxed {
        fn output_sandboxed(&mut self, cfg: &SandboxConfig) -> String;
    }

    impl OutputSandboxed for Command {
        fn output_sandboxed(&mut self, cfg: &SandboxConfig) -> String {
            self.stdout(Stdio::piped());
            let child = spawn(self, cfg).unwrap();
            let out = child.wait_with_output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        }
    }

    /// The run's inputs are copied to [RUN_MOUNT] and its out directory mounted there from its
    /// handle: with the directory moved before the sandbox starts and a link to another directory
    /// put where it was, out still takes the command's writes, the copy takes none, and the link's
    /// target gets nothing. A writable directory replaced since it was opened, by a link elsewhere
    /// or by another directory, is never mounted: the sandbox does not start.
    #[test]
    fn a_sealed_run_writes_only_its_held_outputs() {
        if !userns() {
            return;
        }
        // Outside /tmp, which the sandbox replaces.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let tmp = tempfile::tempdir_in(target).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let held = util::private_run_dir(&root, Path::new("runs"), "r").unwrap();
        let (shown, outside) = (held.shown().to_path_buf(), root.join("outside"));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::rename(&shown, root.join("moved")).unwrap();
        std::os::unix::fs::symlink(&outside, &shown).unwrap();
        held.mkdir(RUN_OUT).unwrap();
        std::fs::write(root.join("moved/request"), "kept\n").unwrap();
        let files = vec![(PathBuf::from("request"), b"kept\n".to_vec())];
        let outs = held.open_dir(RUN_OUT).unwrap();
        let cfg = SandboxConfig::home(&root, &outside).with_run_sealed(
            held.fd(),
            files.clone(),
            &[(RUN_OUT, outs.fd())],
        );
        // Only out/ is writable: the request and the directory itself are read-only.
        let m = RUN_MOUNT;
        let script = format!(
            "echo in > {m}/out/x; (echo changed > {m}/request) 2>/dev/null || echo request kept
            (touch {m}/y) 2>/dev/null || echo no new file; cat {m}/request"
        );
        let status = Command::new("sh").args(["-c", &script]).output_sandboxed(&cfg);
        assert_eq!(status, "request kept\nno new file\nkept\n");
        assert_eq!(util::read_to_string(&root.join("moved/out/x")).unwrap(), "in\n");
        assert_eq!(util::read_to_string(&root.join("moved/request")).unwrap(), "kept\n");
        assert!(!root.join("moved/y").exists());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        held.mkdir(RUN_REPLAY).unwrap();
        let replay = held.open_dir(RUN_REPLAY).unwrap();
        let writable = [(RUN_OUT, outs.fd()), (RUN_REPLAY, replay.fd())];
        let cfg = SandboxConfig::home(&root, &outside).with_run_sealed(held.fd(), files, &writable);
        let in_replay = root.join("moved").join(RUN_REPLAY);
        std::fs::rename(&in_replay, root.join("old-replay")).unwrap();
        std::os::unix::fs::symlink(&outside, &in_replay).unwrap();
        let script = format!("echo in > {RUN_MOUNT}/{RUN_REPLAY}/x");
        let refused = |cfg: &SandboxConfig| {
            let e = spawn(Command::new("sh").args(["-c", &script]), cfg).unwrap_err().to_string();
            e.replace(&root.display().to_string(), "<tmp>")
        };
        let linked = refused(&cfg);
        std::fs::remove_file(&in_replay).unwrap();
        std::fs::create_dir(&in_replay).unwrap();
        let other = refused(&cfg);
        assert_data_eq!(
            format!("{linked}\n{other}"),
            str![[r#"
cannot start sh in the sandbox: Not a directory (os error 20)
cannot start sh in the sandbox: Invalid cross-device link (os error 18)
"#]]
        );
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(&in_replay).unwrap().count(), 0);
    }

    /// What a command reads at [RUN_MOUNT] is the sealed copy of the bytes the caller read, never
    /// the run's files: with the run's directory outside the sandbox's home, a command that changes
    /// the request by the directory's new path, after it moved once the sandbox was planned, or
    /// through a hard link made before, reads the copy unchanged there; the copy takes no write
    /// and no remount, and only out, mounted from its handle, takes the command's writes.
    #[test]
    fn a_step_reads_a_sealed_copy_of_its_inputs() {
        if !userns() {
            return;
        }
        // Outside /tmp, which the sandbox replaces, and outside the sandbox's home.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let tmp = tempfile::tempdir_in(target).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(home.join("rw")).unwrap();
        let held = util::private_run_dir(&root, Path::new("runs"), "r").unwrap();
        held.mkdir(RUN_OUT).unwrap();
        let outs = held.open_dir(RUN_OUT).unwrap();
        let shown = held.shown().to_path_buf();
        util::write(&shown.join("request.json"), "kept\n").unwrap();
        std::fs::hard_link(shown.join("request.json"), root.join("link.json")).unwrap();
        let files = vec![
            (PathBuf::from("request.json"), b"kept\n".to_vec()),
            (PathBuf::from("gen/C/stages.json"), b"stages\n".to_vec()),
        ];
        let cfg = SandboxConfig::home(&home, home.join("rw")).with_run_sealed(
            held.fd(),
            files,
            &[(RUN_OUT, outs.fd())],
        );
        let moved = root.join("moved");
        std::fs::rename(&shown, &moved).unwrap();
        let m = RUN_MOUNT;
        let script = format!(
            "for p in \"$0/request.json\" \"$1\"; do
              echo changed > \"$p\" && echo \"$p: $(cat {m}/request.json)\"; echo kept > \"$p\"
            done
            cat {m}/gen/C/stages.json
            (echo x > {m}/request.json) 2>/dev/null || echo sealed
            (: > {m}/new) 2>/dev/null || echo no new file
            mount -o remount,rw {m} 2>/dev/null || echo no remount
            unshare -r -m sh -c 'mount -o remount,rw {m} && echo x > {m}/request.json' 2>/dev/null \
              || echo no remount in a namespace
            echo by-mount > {m}/out/y && cat \"$0/out/y\""
        );
        let out = Command::new("sh")
            .args(["-c", &script])
            .arg(&moved)
            .arg(root.join("link.json"))
            .output_sandboxed(&cfg)
            .replace(root.to_str().unwrap(), "<tmp>");
        assert_data_eq!(
            out,
            str![[r#"
<tmp>/moved/request.json: kept
<tmp>/link.json: kept
stages
sealed
no new file
no remount
no remount in a namespace
by-mount

"#]]
        );
        assert_eq!(util::read_to_string(&moved.join("request.json")).unwrap(), "kept\n");
    }

    /// A held directory or a sealed copy goes only in a new directory of a fresh tmpfs mounted
    /// before it, one per sandbox, from an open directory, and a copy holds only plain relative
    /// paths outside its writable directories, each once.
    #[test]
    fn a_held_mount_needs_a_fresh_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(tmp.path()).unwrap();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let file = std::fs::File::open(manifest).unwrap();
        let fd = dir.as_raw_fd();
        let base = || SandboxConfig {
            mounts: vec![Mount::Tmpfs("/tmp".into())],
            pid_namespace: false,
            cwd: None,
        };
        let file_fd = format!("descriptor {}", file.as_raw_fd());
        let refusal = |cfg: SandboxConfig| match Plan::new(&cfg, &Command::new("true")) {
            Ok(_) => "ok".to_string(),
            Err(e) => e.to_string().replace(&file_fd, "descriptor <file>"),
        };
        let sealed = |files: &[&str], writable: &[(&str, RawFd)]| {
            let files = files.iter().map(|f| (PathBuf::from(f), Vec::new())).collect();
            base().with_run_sealed(fd, files, writable)
        };
        let mut no_fresh = base();
        no_fresh.mounts.clear();
        let mut elsewhere = base();
        elsewhere.mounts.push(Mount::Held { fd, at: "/var/certify-run".into() });
        let mut not_dir = base();
        not_dir.mounts.push(Mount::Held { fd: file.as_raw_fd(), at: RUN_MOUNT.into() });
        let out = [
            refusal(base().with_run(fd)),
            refusal(no_fresh.with_run(fd)),
            refusal(elsewhere),
            refusal(base().with_run(fd).with_run_sealed(fd, Vec::new(), &[])),
            refusal(not_dir),
            refusal(sealed(
                &["request.json", "gen/C/stages.json", "gen/C/S0.json"],
                &[(RUN_OUT, fd)],
            )),
            refusal(sealed(&[], &[("out/x", fd)])),
            refusal(sealed(&[], &[(RUN_OUT, file.as_raw_fd())])),
            refusal(sealed(&["../x"], &[])),
            refusal(sealed(&["/etc/x"], &[])),
            refusal(sealed(&["out/x"], &[(RUN_OUT, fd)])),
            refusal(sealed(&["a", "a"], &[])),
            refusal(sealed(&["a", "a/b"], &[])),
        ];
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
ok
/tmp/certify-run is not a new directory of a fresh temporary directory the sandbox mounts before it
/var/certify-run is not a new directory of a fresh temporary directory the sandbox mounts before it
a sandbox mounts at most one held directory
descriptor <file> is not an open directory to mount at /tmp/certify-run
ok
out/x is not a plain name of a directory in /tmp/certify-run
descriptor <file> is not an open directory to mount at /tmp/certify-run/out
../x of the copy at /tmp/certify-run is not a plain relative path
/etc/x of the copy at /tmp/certify-run is not a plain relative path
out/x of the copy at /tmp/certify-run is in a writable directory
a of the copy at /tmp/certify-run is given twice
a of the copy at /tmp/certify-run is a file and a directory
"#]]
        );
    }
}
