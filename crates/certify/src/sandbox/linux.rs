//! Linux namespace and mount isolation for certification.

use super::{Mount, SandboxConfig};
use crate::{Error, Result};
use nix::{
    errno::Errno,
    mount::{MsFlags, mount},
    sched::{CloneFlags, unshare},
    sys::wait::{WaitStatus, waitpid},
    unistd::{ForkResult, fork},
};
use std::{
    ffi::{CStr, CString},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Child, Command},
};

/// A mount, ready to be made after the fork without allocating.
#[derive(Debug)]
enum Prepared {
    Bind { path: CString, remount: MsFlags },
    Tmpfs { path: CString },
    ReadOnlyTree { path: CString },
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
}

/// A path as a C string.
fn c_path(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::Other(format!("{} holds a NUL byte", path.display())))
}

/// The flags of the mount `path` is on that a remount in a user namespace must keep: the kernel
/// refuses to clear them there.
fn locked_flags(path: &CStr) -> Result<MsFlags> {
    // Linux statvfs reports this flag on musl too, where libc does not export its name.
    const ST_RELATIME: libc::c_ulong = 4096;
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
        (ST_RELATIME, MsFlags::MS_RELATIME),
    ] {
        if f & st_flag != 0 {
            out |= ms;
        }
    }
    if f & (libc::ST_NOATIME | ST_RELATIME) == 0 {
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
                Mount::ReadOnlyTree(path) => {
                    mounts.push(Prepared::ReadOnlyTree { path: c_path(path)? });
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
            Prepared::ReadOnlyTree { path } => {
                let p = path.as_c_str();
                // A plain bind is rejected if the directory contains a locked submount.
                mount(
                    Some(p),
                    p,
                    None::<&CStr>,
                    MsFlags::MS_BIND | MsFlags::MS_REC,
                    None::<&CStr>,
                )?;
                let attr = libc::mount_attr {
                    attr_set: libc::MOUNT_ATTR_RDONLY,
                    attr_clr: 0,
                    propagation: 0,
                    userns_fd: 0,
                };
                // SAFETY: the kernel reads the initialized attributes and C string.
                let status = unsafe {
                    libc::syscall(
                        libc::SYS_mount_setattr,
                        libc::AT_FDCWD,
                        p.as_ptr(),
                        libc::AT_RECURSIVE,
                        &raw const attr,
                        std::mem::size_of_val(&attr),
                    )
                };
                if status != 0 {
                    return Err(last_error());
                }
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
    spawn_command(cmd)
}

/// Run a differential check without access to network or host Unix sockets.
pub(crate) fn spawn_offline(cmd: &mut Command, cfg: &SandboxConfig) -> Result<Child> {
    check_userns()?;
    sandboxed(cmd, cfg)?;
    // SAFETY: this hook only makes syscalls and runs after the namespace setup.
    unsafe { cmd.pre_exec(disable_sockets) };
    spawn_command(cmd)
}

fn spawn_command(cmd: &mut Command) -> Result<Child> {
    cmd.spawn().map_err(|e| {
        Error::refused(format!(
            "cannot start {} in the sandbox: {e}",
            cmd.get_program().to_string_lossy()
        ))
    })
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn disable_sockets() -> io::Result<()> {
    use libc::{
        BPF_ABS, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, SECCOMP_RET_ALLOW,
        SECCOMP_RET_ERRNO, SECCOMP_RET_KILL_PROCESS, seccomp_data, sock_filter,
    };

    // Linux UAPI audit architectures for the native syscall ABI.
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    const DENY: u32 = SECCOMP_RET_ERRNO | libc::EPERM as u32;
    let stmt = |code: u32, k| sock_filter { code: code as u16, jt: 0, jf: 0, k };
    let skip_on_match = |code: u32, k| sock_filter { code: code as u16, jt: 1, jf: 0, k };
    let mut filter = [
        stmt(BPF_LD | BPF_W | BPF_ABS, std::mem::offset_of!(seccomp_data, arch) as u32),
        skip_on_match(BPF_JMP | BPF_JEQ | BPF_K, ARCH),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        stmt(BPF_LD | BPF_W | BPF_ABS, std::mem::offset_of!(seccomp_data, nr) as u32),
        // x32 uses the same audit architecture with bit 30 set in the syscall number.
        sock_filter { code: (BPF_JMP | BPF_JGE | BPF_K) as u16, jt: 0, jf: 1, k: 1 << 30 },
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        sock_filter {
            code: (BPF_JMP | BPF_JEQ | BPF_K) as u16,
            jt: 0,
            jf: 1,
            k: libc::SYS_socket as u32,
        },
        stmt(BPF_RET | BPF_K, DENY),
        sock_filter {
            code: (BPF_JMP | BPF_JEQ | BPF_K) as u16,
            jt: 0,
            jf: 1,
            k: libc::SYS_io_uring_setup as u32,
        },
        stmt(BPF_RET | BPF_K, DENY),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };
    // SAFETY: the kernel copies the filter during prctl. Nonstandard descriptors,
    // including the spawn error pipe, stay open until exec closes them.
    unsafe {
        if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) != 0
            || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) != 0
        {
            return Err(last_error());
        }
    }
    Ok(())
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn disable_sockets() -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP))
}

#[cfg(all(test, any(target_arch = "aarch64", target_arch = "x86_64")))]
mod tests {
    use super::*;

    #[test]
    fn offline_filter_refuses_unix_sockets() {
        // SAFETY: the child performs only async-signal-safe syscalls before exiting.
        match unsafe { fork() }.unwrap() {
            ForkResult::Child => unsafe {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || disable_sockets().is_err()
                {
                    libc::_exit(1);
                }
                let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                let blocked = fd == -1 && Errno::last_raw() == libc::EPERM;
                libc::_exit(if blocked { 0 } else { 2 });
            },
            ForkResult::Parent { child } => {
                assert_eq!(waitpid(child, None).unwrap(), WaitStatus::Exited(child, 0));
            }
        }
    }
}
