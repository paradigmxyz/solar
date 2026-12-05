//! Process isolation for steps that may run code of an untrusted Lean module, and the check of
//! the package build directory around them.
//!
//! [`sandboxed`] makes a [`Command`] enter, before it executes, new user and mount namespaces (and
//! optionally a PID namespace it is killed with), mapped to the caller's uid and gid, where the
//! mounts of a [`SandboxConfig`] are made in order: read-only and writable bind mounts and fresh
//! temporary directories; the command then executes as the caller's uid in a further user
//! namespace, with no capability to change those mounts (`drop_privileges`).
//! A run's private directory, held open by the driver, is mounted at the fixed path
//! [`RUN_MOUNT`] ([`Mount::Held`]) from its open handle, never by its name, so a process outside
//! the sandbox that renames the directory or links another in its place cannot redirect what a
//! step writes there. The same mount covers every other path that names the directory in the
//! sandbox ([`run_aliases`]), its own among them, so a step finds it read-only by any name.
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
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

/// The temporary directories every sandbox gets fresh, when they exist.
pub const TEMP_DIRS: [&str; 4] = ["/tmp", "/dev/shm", "/var/tmp", "/run/user"];

/// Where a step sees the run's private directory ([`Mount::Held`]): in the sandbox's own fresh
/// `/tmp`, which no process outside it can rename or replace.
pub const RUN_MOUNT: &str = "/tmp/certify-run";

/// Set for a build's lake by the step wrapper when [`RUN_MOUNT`] holds the run's directory, so
/// that the further sandbox of each Lean process it starts ([`lean_iso`]) mounts it again over
/// its own fresh `/tmp`.
pub const RUN_MOUNT_VAR: &str = "CERTIFY_RUN_MOUNT";

/// The run directory's subdirectory a step writes its answers to: the one part of the run's
/// directory, with [`RUN_REPLAY`], that a step may write ([`SandboxConfig::with_run_writing`]).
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
    /// of a fresh tmpfs mounted before it, with each directory of `writable` in it mounted
    /// writable again: from the descriptor, never by a name, so whatever the directory is named,
    /// or whatever another name now holds, the command sees the open directory there, and each
    /// writable directory is opened below it without following a symbolic link and must be the
    /// directory open at its own descriptor. Once every mount is made, the same mount covers
    /// each other path that still names the directory ([`run_aliases`]); one that cannot be
    /// covered refuses the sandbox. A sandbox mounts at most one.
    Held {
        /// The open directory, inherited by the process that enters the sandbox.
        fd: RawFd,
        /// Where the command sees it.
        at: PathBuf,
        /// The directories in it, each one plain name with the descriptor the caller opened it
        /// at, that stay writable.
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
        self.mounts.push(Mount::Held { fd, at: PathBuf::from(RUN_MOUNT), writable: Vec::new() });
        self
    }

    /// [`Self::with_run`] with the directories `writable` of the run's directory, such as
    /// [`RUN_OUTPUTS`], each with the descriptor it is open at ([`open_outputs`]), mounted
    /// writable again.
    pub fn with_run_writing(mut self, fd: RawFd, writable: &[(&str, RawFd)]) -> Self {
        let writable = writable.iter().map(|(w, fd)| (w.to_string(), *fd)).collect();
        self.mounts.push(Mount::Held { fd, at: PathBuf::from(RUN_MOUNT), writable });
        self
    }
}

/// The directories [`RUN_OUTPUTS`] of the run's directory open at `fd`, each opened below it
/// without following a symbolic link, for [`SandboxConfig::with_run_writing`]; a link or anything
/// but a directory there is refused.
pub fn open_outputs(fd: RawFd) -> Result<Vec<(&'static str, OwnedFd)>> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY | libc::O_CLOEXEC;
    RUN_OUTPUTS
        .iter()
        .map(|name| {
            let c = c_path(Path::new(name))?;
            // SAFETY: openat on a valid C string; the descriptor is owned below.
            let d = unsafe { libc::openat(fd, c.as_ptr(), flags) };
            if d < 0 {
                return Err(Error::refused(format!(
                    "{name} of the run's directory cannot be opened as a directory without following a link: {}",
                    io::Error::last_os_error()
                )));
            }
            // SAFETY: d is a descriptor this function opened and nothing else owns.
            Ok((*name, unsafe { OwnedFd::from_raw_fd(d) }))
        })
        .collect()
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
        rw_remount: MsFlags,
        /// Each writable directory with the device and inode it must have.
        writable: Vec<(CString, Id)>,
        /// The held directory's device and inode.
        id: Id,
        /// The other paths that name it ([`run_aliases`]).
        aliases: Vec<CString>,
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
    /// The directory of the [`Mount::Held`], entered before the namespaces so that the new mount
    /// namespace gives it back as the current directory, which is then mounted.
    held: Option<RawFd>,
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
                Mount::Held { fd, at, writable } => {
                    if held.replace(*fd).is_some() {
                        return Err(Error::refused("a sandbox mounts at most one held directory"));
                    }
                    if !at.parent().is_some_and(|p| fresh.contains(&p)) || at.file_name().is_none()
                    {
                        return Err(Error::refused(format!(
                            "{} is not a new directory of a fresh temporary directory the sandbox mounts before it",
                            at.display()
                        )));
                    }
                    let Some(id) = dir_id(*fd) else {
                        return Err(Error::refused(format!(
                            "descriptor {fd} is not an open directory to mount at {}",
                            at.display()
                        )));
                    };
                    let open = c_path(Path::new(&format!("/proc/self/fd/{fd}")))?;
                    let rw_remount = MsFlags::MS_BIND
                        | MsFlags::MS_REMOUNT
                        | MsFlags::MS_NOSUID
                        | MsFlags::MS_NODEV
                        | locked_flags(&open)?;
                    let remount = rw_remount | MsFlags::MS_RDONLY;
                    let writable = writable
                        .iter()
                        .map(|(w, wfd)| {
                            let mut parts = Path::new(w).components();
                            let (Some(std::path::Component::Normal(_)), None) =
                                (parts.next(), parts.next())
                            else {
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
                            Ok((c_path(Path::new(w))?, id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let aliases = run_aliases(*fd)?
                        .iter()
                        .filter(|a| a.as_path() != at.as_path())
                        .map(|a| c_path(a))
                        .collect::<Result<Vec<_>>>()?;
                    mounts.push(Prepared::Held {
                        at: c_path(at)?,
                        remount,
                        rw_remount,
                        writable,
                        id,
                        aliases,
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
            Prepared::Held { at, remount, rw_remount, writable, .. } => {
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
                for (name, id) in writable {
                    // open p/name nofollow, the directory id; bind it onto itself; remount the
                    // new mount writable
                    bind_writable(p, name, *id, *rw_remount)?;
                }
            }
        }
    }
    // Once every other mount is made, so that a path a fresh directory hides is left alone.
    for m in &plan.mounts {
        if let Prepared::Held { at, remount, id, aliases, .. } = m {
            cover_aliases(at, aliases, *id, *remount)?;
        }
    }
    // Entered again so that it resolves through the new mounts.
    // SAFETY: chdir on a valid C string.
    if unsafe { libc::chdir(plan.cwd.as_ptr()) } != 0 {
        return Err(last_error());
    }
    drop_privileges(&plan.inner_uid_map, &plan.inner_gid_map)
}

/// Binds the directory `name` of the read-only mount at `at` onto itself and remounts the new
/// mount with `remount` (writable). Opened by descriptor without following a symbolic link, so
/// a link put there binds nothing outside the mount, and refused (`EXDEV`) unless it is the
/// directory `id`, the one the caller opened. Async-signal-safe.
fn bind_writable(at: &CStr, name: &CStr, id: Id, remount: MsFlags) -> io::Result<()> {
    let dir = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY | libc::O_CLOEXEC;
    // SAFETY: open and openat on valid C strings; each descriptor is closed below.
    let top = unsafe { libc::open(at.as_ptr(), dir) };
    if top < 0 {
        return Err(last_error());
    }
    let bound = (|| {
        // fchdir name; mount . . bind
        enter_below(top, name, id)?;
        mount(Some(c"."), c".", None::<&CStr>, MsFlags::MS_BIND, None::<&CStr>)?;
        // fchdir name again, now the new mount; mount . . remount
        enter_below(top, name, id)?;
        mount(Some(c"."), c".", None::<&CStr>, remount, None::<&CStr>)?;
        Ok(())
    })();
    // SAFETY: close on a descriptor this function opened.
    unsafe { libc::close(top) };
    bound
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

/// Mounts the held directory at `at`, with the writable directories in it, over each path of
/// `aliases` that still names the directory `id`, and remounts it there with `remount`
/// (read-only), so that the command finds the run's directory read-only by its own path and by
/// any other it can name. A path that no longer names it (under a fresh temporary directory, or
/// below another mount) or cannot be reached is left alone: the command cannot name the directory
/// by it either. A mount that fails refuses the sandbox. Async-signal-safe.
fn cover_aliases(at: &CStr, aliases: &[CString], id: Id, remount: MsFlags) -> io::Result<()> {
    let dir = libc::O_DIRECTORY | libc::O_RDONLY | libc::O_CLOEXEC;
    for alias in aliases {
        // SAFETY: open on a valid C string; enter_open closes the descriptor.
        let fd = unsafe { libc::open(alias.as_ptr(), dir) };
        if fd < 0 {
            let e = last_error();
            match e.raw_os_error() {
                Some(libc::ENOENT | libc::ENOTDIR | libc::EACCES | libc::ELOOP) => continue,
                _ => return Err(e),
            }
        }
        match enter_open(fd, id) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => continue,
            Err(e) => return Err(e),
        }
        // mount at . bind,rec
        let bind = MsFlags::MS_BIND | MsFlags::MS_REC;
        mount(Some(at), c".", None::<&CStr>, bind, None::<&CStr>)?;
        // enter the alias again, now the new mount; mount . . remount,ro
        // SAFETY: open on a valid C string; enter_open closes the descriptor.
        let fd = unsafe { libc::open(alias.as_ptr(), dir) };
        if fd < 0 {
            return Err(last_error());
        }
        enter_open(fd, id)?;
        mount(Some(c"."), c".", None::<&CStr>, remount, None::<&CStr>)?;
    }
    Ok(())
}

/// Every path, in this process's mount namespace, by which the directory open at `fd` can be
/// named: its own and, for each mount of the same filesystem whose root holds it, the path to it
/// below that mount. Read from `/proc/self/fdinfo` (the directory's mount) and
/// `/proc/self/mountinfo`; refuses when they cannot be read, or when a mount shows a part of the
/// directory other than its [`RUN_OUTPUTS`] elsewhere, which no mount over the directory covers.
pub fn run_aliases(fd: RawFd) -> Result<Vec<PathBuf>> {
    let refuse = |why: String| {
        Error::refused(format!(
            "the run's directory cannot be made read-only by every path a step can name: {why}"
        ))
    };
    let path = std::fs::read_link(format!("/proc/self/fd/{fd}"))
        .map_err(|e| refuse(format!("its path cannot be read ({e})")))?;
    let fdinfo = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))
        .map_err(|e| refuse(format!("its mount cannot be read ({e})")))?;
    let mnt_id = fdinfo
        .lines()
        .find_map(|l| l.strip_prefix("mnt_id:"))
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| refuse("its mount is not known".into()))?;
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo")
        .map_err(|e| refuse(format!("the mounts cannot be read ({e})")))?;
    aliases(&mountinfo, mnt_id, &path).map_err(refuse)
}

/// One mount of `/proc/self/mountinfo`.
struct MountLine {
    id: u64,
    dev: String,
    root: PathBuf,
    at: PathBuf,
}

/// The mounts of `mountinfo`, the text of `/proc/self/mountinfo`.
fn mount_lines(mountinfo: &str) -> std::result::Result<Vec<MountLine>, String> {
    mountinfo
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            match (f.first().and_then(|id| id.parse().ok()), f.get(2), f.get(3), f.get(4)) {
                (Some(id), Some(dev), Some(root), Some(at)) => Ok(MountLine {
                    id,
                    dev: dev.to_string(),
                    root: unescape(root),
                    at: unescape(at),
                }),
                _ => Err(format!("a mount line cannot be read: {l}")),
            }
        })
        .collect()
}

/// A path of `/proc/self/mountinfo` with its `\ooo` escapes (a blank, a tab, a newline, a
/// backslash) decoded.
fn unescape(field: &str) -> PathBuf {
    let b = field.as_bytes();
    let octal = |c: &u8| (b'0'..=b'7').contains(c);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.len() >= i + 4 && b[i + 1..i + 4].iter().all(octal) {
            out.push(b[i + 1..i + 4].iter().fold(0u8, |n, c| n.wrapping_mul(8) + (c - b'0')));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

/// The paths that name `path`, a directory of the mount `mnt_id`, in `mountinfo`
/// ([`run_aliases`]): `path` and, for each mount of the same device whose root holds the
/// directory, the path below it. A mount whose root is inside the directory but outside its
/// [`RUN_OUTPUTS`] is refused.
fn aliases(mountinfo: &str, mnt_id: u64, path: &Path) -> std::result::Result<Vec<PathBuf>, String> {
    let lines = mount_lines(mountinfo)?;
    let own = lines
        .iter()
        .find(|m| m.id == mnt_id)
        .ok_or_else(|| format!("its mount {mnt_id} is not in the mount table"))?;
    let rel = path
        .strip_prefix(&own.at)
        .map_err(|_| format!("{} is not below its mount {}", path.display(), own.at.display()))?;
    let in_fs = own.root.join(rel);
    let mut out = vec![path.to_path_buf()];
    for m in lines.iter().filter(|m| m.dev == own.dev) {
        if let Ok(rest) = in_fs.strip_prefix(&m.root) {
            out.push(if rest.as_os_str().is_empty() { m.at.clone() } else { m.at.join(rest) });
        } else if let Ok(below) = m.root.strip_prefix(&in_fs) {
            let first = below.components().next().map(|c| c.as_os_str());
            if !first.is_some_and(|f| RUN_OUTPUTS.iter().any(|o| OsStr::new(o) == f)) {
                return Err(format!("{} shows {} from inside it", m.at.display(), below.display()));
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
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

    /// The run's directory is mounted at [RUN_MOUNT] from its open handle: moved before the
    /// sandbox starts, a link to another directory put where it was, it still takes the command's
    /// writes, and the link's target gets none.
    #[test]
    fn a_held_directory_is_mounted_from_its_handle() {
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
        std::fs::write(
            root.join("moved/request"),
            "kept
",
        )
        .unwrap();
        let outs = held.open_dir(RUN_OUT).unwrap();
        let cfg = SandboxConfig::home(&root, &outside)
            .with_run_writing(held.fd(), &[(RUN_OUT, outs.fd())]);
        // Only out/ is writable: the request and the directory itself are read-only.
        let script = format!(
            "echo in > {RUN_MOUNT}/out/x; echo changed > {RUN_MOUNT}/request || echo request kept;              touch {RUN_MOUNT}/y || echo no new file"
        );
        let status = Command::new("sh").args(["-c", &script]).output_sandboxed(&cfg);
        assert!(status.contains("request kept") && status.contains("no new file"), "{status}");
        assert_eq!(
            util::read_to_string(&root.join("moved/out/x")).unwrap(),
            "in
"
        );
        assert_eq!(
            util::read_to_string(&root.join("moved/request")).unwrap(),
            "kept
"
        );
        assert!(!root.join("moved/y").exists());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        // A writable directory replaced since it was opened, by a link elsewhere or by another
        // directory, is never mounted: the sandbox does not start.
        held.mkdir(RUN_REPLAY).unwrap();
        let replay = held.open_dir(RUN_REPLAY).unwrap();
        let writable = [(RUN_OUT, outs.fd()), (RUN_REPLAY, replay.fd())];
        let cfg = SandboxConfig::home(&root, &outside).with_run_writing(held.fd(), &writable);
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

    /// The run's directory outside the sandbox's home is read-only by its own path too, not only
    /// at [RUN_MOUNT]: a command that edits the request by that path and puts it back fails to,
    /// and its writable directories take writes by either path.
    #[test]
    fn a_held_directory_is_read_only_by_its_own_path() {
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
        let cfg = SandboxConfig::home(&home, home.join("rw"))
            .with_run_writing(held.fd(), &[(RUN_OUT, outs.fd())]);
        let script = format!(
            "d=\"$0\"
            if (echo changed > \"$d/request.json\") 2>/dev/null; then
              echo \"edited: $(cat {RUN_MOUNT}/request.json)\"; echo kept > \"$d/request.json\"
            fi
            (: > \"$d/beside\") 2>/dev/null && echo beside
            echo by-name > \"$d/out/x\" && echo by-mount > {RUN_MOUNT}/out/y && echo outputs written"
        );
        let out = Command::new("sh").args(["-c", &script]).arg(&shown).output_sandboxed(&cfg);
        assert_eq!(out, "outputs written\n");
        assert_eq!(util::read_to_string(&shown.join("request.json")).unwrap(), "kept\n");
        assert!(!shown.join("beside").exists());
        assert_eq!(util::read_to_string(&shown.join("out/x")).unwrap(), "by-name\n");
        assert_eq!(util::read_to_string(&shown.join("out/y")).unwrap(), "by-mount\n");
    }

    /// Every path that names a directory, from the mount table: its own, and the one below each
    /// mount of the same device whose root holds it; a mount that shows a part of it other than its
    /// outputs elsewhere is refused.
    #[test]
    fn aliases_from_the_mount_table() {
        let table = "22 1 8:1 / / rw - ext4 /dev/sda1 rw
30 22 8:1 /home /srv/my\\040home rw - ext4 /dev/sda1 rw
31 22 8:1 /home/u/w/runs/r.1/out /mnt/out rw - ext4 /dev/sda1 rw
32 22 8:2 / /data rw - ext4 /dev/sdb1 rw
33 22 8:1 /home/u/w /work rw - ext4 /dev/sda1 rw
34 22 8:1 /opt /opt rw - ext4 /dev/sda1 rw
";
        let run = Path::new("/home/u/w/runs/r.1");
        let show = |r: std::result::Result<Vec<PathBuf>, String>| match r {
            Ok(paths) => {
                paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" ")
            }
            Err(e) => e,
        };
        let out = [
            show(aliases(table, 22, run)),
            show(aliases(table, 33, Path::new("/work/runs/r.1"))),
            show(aliases(
                &format!("{table}35 22 8:1 /home/u/w/runs/r.1/request.json /r rw\n"),
                22,
                run,
            )),
            show(aliases(table, 99, run)),
            show(aliases(table, 32, run)),
        ];
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
/home/u/w/runs/r.1 /srv/my home/u/w/runs/r.1 /work/runs/r.1
/home/u/w/runs/r.1 /srv/my home/u/w/runs/r.1 /work/runs/r.1
/r shows request.json from inside it
its mount 99 is not in the mount table
/home/u/w/runs/r.1 is not below its mount /data
"#]]
        );
    }

    /// A held directory goes only in a new directory of a fresh tmpfs mounted before it, one per
    /// sandbox, from an open directory.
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
        let mut no_fresh = base();
        no_fresh.mounts.clear();
        let mut elsewhere = base();
        elsewhere.mounts.push(Mount::Held {
            fd,
            at: "/var/certify-run".into(),
            writable: Vec::new(),
        });
        let mut not_dir = base();
        not_dir.mounts.push(Mount::Held {
            fd: file.as_raw_fd(),
            at: RUN_MOUNT.into(),
            writable: Vec::new(),
        });
        let out = [
            refusal(base().with_run(fd)),
            refusal(no_fresh.with_run(fd)),
            refusal(elsewhere),
            refusal(base().with_run(fd).with_run(fd)),
            refusal(not_dir),
            refusal(base().with_run_writing(fd, &[("out/x", fd)])),
            refusal(base().with_run_writing(fd, &[(RUN_OUT, file.as_raw_fd())])),
        ];
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
ok
/tmp/certify-run is not a new directory of a fresh temporary directory the sandbox mounts before it
/var/certify-run is not a new directory of a fresh temporary directory the sandbox mounts before it
a sandbox mounts at most one held directory
descriptor <file> is not an open directory to mount at /tmp/certify-run
out/x is not a plain name of a directory in /tmp/certify-run
descriptor <file> is not an open directory to mount at /tmp/certify-run/out
"#]]
        );
    }
}
