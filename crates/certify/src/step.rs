//! One step of a run in its own memory-capped cgroup and its own sandbox, as a process wrapper:
//! `solar-certify step [--rw DIR] [--cgroup-parent CG --memory-mb N --unit U --admission FILE]
//! -- CMD...`. The driver puts it in front of every lake build, so that each Lean process a build
//! starts may write only the package's build directory (`tools/certify/sandbox.sh`) and, when the
//! caller has a delegated cgroup subtree, runs in a child cgroup capped at its memory without swap
//! (`tools/certify/box_admit.sh`), whose admission it writes as a schema document. With
//! `--run-fd N --request REL --request-sha256 HEX --output NAME=FD...`, the step sees the inputs
//! of the run's request `REL`, below the run's private directory open at the descriptor `N` it
//! inherits, read through that descriptor and checked against `HEX`
//! ([`crate::run::request_inputs`]), as a sealed copy at [`sandbox::RUN_MOUNT`]
//! ([`sandbox::Mount::Sealed`]), with each output directory `NAME` mounted there from the
//! descriptor `FD` it inherits, never by its name. When the wrapper itself refuses, it exits with
//! [`REFUSED`], never with the status of a command that ran and failed.

use crate::{
    Error, Result,
    resources::{Roots, StepCgroup},
    run,
    sandbox::{self, RUN_OUTPUTS, SandboxConfig},
    util::{self, HeldDir},
};
use solar_certify_schema::{Body, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The exit status of a step the wrapper refused to start, or could not see through: an input that
/// is not the run's, a descriptor that is not a directory, a sandbox that did not start. It is not
/// a failure of the command, whose own status the wrapper passes on.
pub const REFUSED: i32 = 125;

/// What a step runs in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The one writable directory of the read-only home; no sandbox when unset.
    pub rw: Option<PathBuf>,
    /// The delegated cgroup to make the step's child cgroup in; the caller's own when unset.
    pub cgroup_parent: Option<String>,
    /// The child cgroup's memory cap, in MB.
    pub memory_mb: u64,
    /// What the step is (`build-NAME.Proofs`...), the child cgroup's name and the admission's
    /// unit.
    pub unit: String,
    /// Where the admission document goes.
    pub admission: Option<PathBuf>,
    /// The descriptor of the run's private directory, inherited from the driver, whose request's
    /// inputs the step sees at [`sandbox::RUN_MOUNT`]; needs [`Self::rw`] and [`Self::request`].
    pub run_fd: Option<i32>,
    /// The request, below the run's directory, and its SHA-256.
    pub request: Option<(PathBuf, Sha256)>,
    /// The directories of the run's directory the step writes, each with the descriptor,
    /// inherited from the driver, it is open at.
    pub outputs: Vec<(String, i32)>,
    /// The directory the command starts in; the caller's when unset. Only a step run in this
    /// process ([`run()`]) has one: `solar-certify step` takes no such flag.
    pub cwd: Option<PathBuf>,
    /// The only variables the command gets, when set; the caller's otherwise. Only a step run in
    /// this process ([`run()`]) has them: `solar-certify step` takes no such flag.
    pub env: Option<Vec<(String, String)>>,
    /// The descriptor of the executable the command runs ([`crate::util::HeldExe`]), when set:
    /// the process executes `/proc/self/fd/N`, the program word only its `argv[0]`, and inherits
    /// the descriptor so that a script's interpreter can read the script through it. Only a step
    /// run in this process ([`run()`]) has one: `solar-certify step` takes no such flag.
    pub exec_fd: Option<i32>,
    /// The descriptor of the driver's store ([`crate::store::Store`]), held by this process, which
    /// the sandbox mounts read-only at [`sandbox::STORE_MOUNT`]; needs [`Self::rw`], and no
    /// [`Self::run_fd`]. Only a step run in this process ([`run()`]) has one: `solar-certify step`
    /// takes no such flag.
    pub store_fd: Option<i32>,
}

impl Step {
    /// The argument words of `solar-certify step` for this step, after the program.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["step".to_string()];
        if let Some(rw) = &self.rw {
            args.extend(["--rw".into(), rw.display().to_string()]);
        }
        if let Some(parent) = &self.cgroup_parent {
            args.extend([
                "--cgroup-parent".into(),
                parent.clone(),
                "--memory-mb".into(),
                self.memory_mb.to_string(),
            ]);
        }
        args.extend(["--unit".into(), self.unit.clone()]);
        if let Some(a) = &self.admission {
            args.extend(["--admission".into(), a.display().to_string()]);
        }
        if let Some(fd) = self.run_fd {
            args.extend(["--run-fd".into(), fd.to_string()]);
        }
        args.extend(run_args(self.request.as_ref(), &self.outputs));
        args.push("--".into());
        args
    }
}

/// The words of the run's request and output directories for `solar-certify step` ([`Step`]).
pub fn run_args(request: Option<&(PathBuf, Sha256)>, outputs: &[(String, i32)]) -> Vec<String> {
    let mut args = Vec::new();
    if let Some((rel, sha256)) = request {
        let (rel, sha256) = (rel.display().to_string(), sha256.to_string());
        args.extend(["--request".into(), rel, "--request-sha256".into(), sha256]);
    }
    for (name, fd) in outputs {
        args.extend(["--output".into(), format!("{name}={fd}")]);
    }
    args
}

/// `prefix`, a command line that runs the step wrapper, with `words` put in front of the `--` that
/// ends the wrapper's own arguments; `prefix` as it is when it has none.
pub fn with_args(prefix: &[String], words: &[String]) -> Vec<String> {
    let mut out = prefix.to_vec();
    if let Some(at) = out.iter().rposition(|w| w == "--") {
        out.splice(at..at, words.iter().cloned());
    }
    out
}

/// A cgroup name made of `unit`: letters, digits, `-`, `_` and `.` kept, anything else `_`.
pub fn cgroup_name(unit: &str) -> String {
    let name: String = unit
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' })
        .collect();
    format!("certify-{}-{}", std::process::id(), name.trim_start_matches('.'))
}

/// Runs `argv` as the step describes and returns its exit status (128 + the signal when a
/// signal ended it, as a shell reports it). However the step ends, its cgroup is released
/// ([`StepCgroup::release`]): whatever is left in it is killed and it is removed, and a cgroup
/// that cannot be removed fails the step. A TERM, INT or HUP to this process (one it does not
/// ignore) kills the command and everything in its cgroup, releases the cgroup and then ends this
/// process with that signal, as `admit.sh replay`'s traps do.
pub fn run(step: &Step, roots: &Roots, argv: &[String]) -> Result<i32> {
    let (program, rest) =
        argv.split_first().ok_or_else(|| Error::refused("step: no command to run"))?;
    // NOTE: an admitted step starts as `solar-certify hold`, which waits in the cgroup until the
    // admission is read, so a command that ends at once cannot leave before it is admitted.
    let hold = step.cgroup_parent.is_some() && step.admission.is_some();
    let mut cmd = if hold {
        let exe = std::env::current_exe().map_err(|e| Error::io("finding the driver", e))?;
        let mut cmd = Command::new(exe);
        cmd.arg("hold");
        if let Some(fd) = step.exec_fd {
            cmd.args(["--exec-fd".to_string(), fd.to_string()]);
        }
        cmd.arg("--").args(argv).stdin(Stdio::piped());
        cmd
    } else {
        let mut cmd = command(step.exec_fd, program);
        cmd.args(rest);
        cmd
    };
    if let Some(fd) = step.exec_fd {
        inherit(&mut cmd, fd);
    }
    // The directory and the variables are set on the process the step starts, which a held
    // command inherits, never by a program named on the command line. In the sandbox the
    // directory is entered once the sandbox is set up (run_in), so the step's other paths keep
    // resolving from the caller's directory.
    if let Some(cwd) = &step.cwd
        && step.rw.is_none()
    {
        cmd.current_dir(cwd);
    }
    if let Some(env) = &step.env {
        cmd.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    }
    if step.store_fd.is_some() {
        if step.rw.is_none() {
            return Err(Error::refused("step: the store is mounted only in a sandbox (--rw)"));
        }
        if step.run_fd.is_some() {
            return Err(Error::refused("step: a sandbox mounts the store or the run, not both"));
        }
    }
    if let Some(fd) = step.run_fd {
        if step.rw.is_none() {
            return Err(Error::refused("step: --run-fd mounts the run only in a sandbox (--rw)"));
        }
        if step.request.is_none() {
            return Err(Error::refused(
                "step: --run-fd mounts the run only with the request whose inputs it copies (--request)",
            ));
        }
        // The command gets the directory at RUN_MOUNT, never a descriptor itself.
        for (flag, fd) in std::iter::once(("--run-fd", fd))
            .chain(step.outputs.iter().map(|(_, fd)| ("--output", *fd)))
        {
            // SAFETY: fcntl on a descriptor.
            if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
                return Err(Error::refused(format!(
                    "step: {flag} {fd} is not an open descriptor: {}",
                    std::io::Error::last_os_error()
                )));
            }
        }
        cmd.env(sandbox::RUN_MOUNT_VAR, "1");
    }
    // NOTE: the signals are blocked before the cgroup exists, so one that comes once it does is
    // waited for rather than ending this process with the cgroup left behind; the command starts
    // with an empty mask, which std::process gives every child.
    let signals = Signals::block();
    let cgroup = match &step.cgroup_parent {
        Some(parent) => {
            let bytes = step.memory_mb.saturating_mul(1024 * 1024);
            let cg = roots.create_step(parent, &cgroup_name(&step.unit), bytes)?;
            // The cgroup move comes before the sandbox's hook, with the caller's credentials.
            cg.attach(&mut cmd);
            Some(cg)
        }
        None => None,
    };
    let ran = run_in(step, roots, &mut cmd, program, cgroup.as_ref(), &signals);
    let released = cgroup.map_or(Ok(()), StepCgroup::release);
    match ran {
        Ok(Ran::Signal(sig)) => {
            if let Err(e) = released {
                eprintln!("certify: warning: {e}");
            }
            Ok(signals.raise(sig))
        }
        Ok(Ran::Exited(code)) => {
            drop(signals);
            released?;
            Ok(code)
        }
        Err(e) => Err(e),
    }
}

/// How a step's command ended.
enum Ran {
    /// It exited, with this status (128 + the signal when a signal ended it).
    Exited(i32),
    /// This process got this signal, and the command was killed.
    Signal(libc::c_int),
}

/// Starts the command in the step's sandbox and waits for it, or for a signal that ends the step,
/// then writes the admission.
fn run_in(
    step: &Step,
    roots: &Roots,
    cmd: &mut Command,
    program: &str,
    cgroup: Option<&StepCgroup>,
    signals: &Signals,
) -> Result<Ran> {
    let mut child = match &step.rw {
        Some(rw) => {
            let mut cfg = SandboxConfig::home_from_env(rw)?;
            cfg.cwd = step.cwd.clone();
            // The request's inputs, read through the run's descriptor and checked, as a sealed
            // copy; a build's Lean writes its per-module reports in the run's out directory, the
            // one the driver holds, mounted from the descriptor it passed.
            if let (Some(fd), Some((request, sha256))) = (step.run_fd, &step.request) {
                let files = run::request_inputs(&HeldDir::inherited(fd)?, request, sha256)?;
                let mut writable = Vec::with_capacity(step.outputs.len());
                for (name, wfd) in &step.outputs {
                    let Some(name) = RUN_OUTPUTS.iter().find(|o| **o == name.as_str()) else {
                        return Err(Error::refused(format!(
                            "step: --output {name} is not one of the run's {}",
                            RUN_OUTPUTS.join(" or ")
                        )));
                    };
                    writable.push((*name, *wfd));
                }
                cfg = cfg.with_run_sealed(fd, files, &writable);
            }
            match (step.store_fd, step.exec_fd) {
                // The program is the store's entry where the sandbox mounts it, opened there
                // and checked to be the held executable before it runs.
                (Some(store), Some(exe)) => {
                    cfg = cfg.with_store(store);
                    sandbox::spawn_held(cmd, &cfg, Path::new(program), exe)?
                }
                (Some(store), None) => sandbox::spawn(cmd, &cfg.with_store(store))?,
                (None, _) => sandbox::spawn(cmd, &cfg)?,
            }
        }
        None => util::retry_busy(|| cmd.spawn())
            .map_err(|e| Error::refused(format!("cannot start {program}: {e}")))?,
    };
    let admission = match (cgroup, &step.admission) {
        (Some(cg), Some(_)) => Some(cg.admission(roots, &step.unit, child.id())),
        _ => None,
    };
    if let Some(mut stdin) = child.stdin.take() {
        // NOTE: the held command runs only once admitted; otherwise its stdin closes empty.
        if matches!(admission, Some(Ok(_))) {
            let _ = stdin.write_all(b"1");
        }
    }
    let status = loop {
        if let Some(status) =
            child.try_wait().map_err(|e| Error::io(format!("waiting for {program}"), e))?
        {
            break status;
        }
        if let Some(sig) = signals.wait() {
            // Everything in the step, and the command itself when it has no cgroup.
            if let Some(cg) = cgroup {
                let _ = std::fs::write(cg.dir().join("cgroup.kill"), "1");
            }
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Ran::Signal(sig));
        }
    };
    if let (Some(admission), Some(path)) = (admission, &step.admission) {
        let mut admission = admission?;
        if let Some(cg) = cgroup {
            admission.memory_peak = cg.memory_peak();
        }
        util::write(path, admission.try_write()?)?;
    }
    use std::os::unix::process::ExitStatusExt;
    Ok(Ran::Exited(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))))
}

/// The signals that end a step early, as `admit.sh replay` traps them.
const ENDING: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// The calling thread's signal mask while a step runs: the ending signals it does not ignore, and
/// SIGCHLD, blocked so that it waits for either. Dropping it puts the mask it replaced back.
struct Signals {
    set: libc::sigset_t,
    old: libc::sigset_t,
}

impl Signals {
    fn block() -> Self {
        // SAFETY: sigset_t is plain data, and these calls only read and write the sets given.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for sig in ENDING {
                let mut act: libc::sigaction = std::mem::zeroed();
                // NOTE: a signal ignored on entry stays ignored, as a shell cannot trap it.
                if libc::sigaction(sig, std::ptr::null(), &mut act) == 0
                    && act.sa_sigaction == libc::SIG_IGN
                {
                    continue;
                }
                libc::sigaddset(&mut set, sig);
            }
            libc::sigaddset(&mut set, libc::SIGCHLD);
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            Self { set, old }
        }
    }

    /// Waits up to 100 ms for one of the signals; the ending signal that came, if any.
    fn wait(&self) -> Option<libc::c_int> {
        let timeout = libc::timespec { tv_sec: 0, tv_nsec: 100_000_000 };
        // SAFETY: the set and the timeout are valid, and no siginfo is asked for.
        let sig = unsafe { libc::sigtimedwait(&self.set, std::ptr::null_mut(), &timeout) };
        (sig > 0 && sig != libc::SIGCHLD).then_some(sig)
    }

    /// Ends this process with `sig`, its default action restored and the mask put back; returns
    /// 128 + `sig` only if that did not end it.
    fn raise(self, sig: libc::c_int) -> i32 {
        // SAFETY: restoring a signal's default action.
        unsafe { libc::signal(sig, libc::SIG_DFL) };
        drop(self);
        // SAFETY: signalling the calling thread.
        unsafe { libc::raise(sig) };
        128 + sig
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        // SAFETY: putting back the mask this replaced.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &self.old, std::ptr::null_mut()) };
    }
}

/// `hold`: waits for one byte on stdin, then runs `argv` in this process, through the inherited
/// descriptor `exec_fd` when it is given ([`Step::exec_fd`]); without the byte it runs nothing
/// and returns 125.
pub fn hold(exec_fd: Option<i32>, argv: &[String]) -> Result<i32> {
    let (program, rest) =
        argv.split_first().ok_or_else(|| Error::refused("hold: no command to run"))?;
    let mut byte = [0u8; 1];
    if !matches!(std::io::stdin().read(&mut byte), Ok(1)) {
        return Ok(125);
    }
    use std::os::unix::process::CommandExt;
    let e = command(exec_fd, program).args(rest).stdin(Stdio::null()).exec();
    Err(Error::refused(format!("cannot start {program}: {e}")))
}

/// The command that runs `program`: by its path, or, with `exec_fd`, the executable open at that
/// descriptor, with `program` only its `argv[0]`.
fn command(exec_fd: Option<i32>, program: &str) -> Command {
    use std::os::unix::process::CommandExt;
    match exec_fd {
        Some(fd) => {
            let mut cmd = Command::new(format!("/proc/self/fd/{fd}"));
            cmd.arg0(program);
            cmd
        }
        None => Command::new(program),
    }
}

/// Makes the process `cmd` starts inherit the descriptor `fd` across its executions.
fn inherit(cmd: &mut Command, fd: i32) {
    use std::os::unix::process::CommandExt;
    // NOTE: only the started process clears close-on-exec, so no other child gets the descriptor;
    // a script's interpreter reopens `/proc/self/fd/N` and needs it open.
    // SAFETY: fcntl is async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The admissions the steps of a run wrote into `dir`, by file name.
pub fn admissions(dir: &Path) -> Result<Vec<solar_certify_schema::run::Admission>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| {
            solar_certify_schema::run::Admission::read(&util::read_to_string(p)?)
                .map_err(|e| Error::refused(format!("{}: {e}", p.display())))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    #[test]
    fn arguments() {
        let step = Step {
            rw: Some("/l/.lake/build".into()),
            cgroup_parent: Some("/user.slice/run".into()),
            memory_mb: 3000,
            unit: "build-x.Proofs".into(),
            admission: Some("/r/admission/build-x.Proofs.json".into()),
            run_fd: Some(7),
            request: Some(("certify_request.json".into(), Sha256([0xab; 32]))),
            outputs: vec![("out".into(), 8), ("replay".into(), 9)],
            ..Default::default()
        };
        assert_data_eq!(
            step.args().join(" "),
            str![
                "step --rw /l/.lake/build --cgroup-parent /user.slice/run --memory-mb 3000 --unit build-x.Proofs --admission /r/admission/build-x.Proofs.json --run-fd 7 --request certify_request.json --request-sha256 abababababababababababababababababababababababababababababababab --output out=8 --output replay=9 --"
            ]
        );
        let words = ["--request".to_string(), "r.json".into()];
        let wrapped = with_args(&["x".into(), "step".into(), "--".into()], &words);
        assert_data_eq!(wrapped.join(" "), str!["x step --request r.json --"]);
        assert_data_eq!(with_args(&[], &words).join(" "), str![""]);
        let bare = Step { unit: "u".into(), ..Default::default() };
        assert_data_eq!(bare.args().join(" "), str!["step --unit u --"]);
        assert!(cgroup_name("a/b c").ends_with("-a_b_c"));
    }

    #[test]
    fn plain_step_reports_exit() {
        let roots = Roots::system();
        let step = Step { unit: "t".into(), ..Default::default() };
        assert_eq!(run(&step, &roots, &["true".into()]).unwrap(), 0);
        assert_eq!(run(&step, &roots, &["false".into()]).unwrap(), 1);
        assert_data_eq!(
            run(&step, &roots, &[]).unwrap_err().to_string(),
            str!["step: no command to run"]
        );
    }

    #[test]
    fn a_step_puts_the_signal_mask_back() {
        let blocked = || {
            // SAFETY: reading the calling thread's mask.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut set);
                [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGCHLD]
                    .map(|sig| libc::sigismember(&set, sig) == 1)
            }
        };
        let before = blocked();
        let step = Step { unit: "t".into(), ..Default::default() };
        assert_eq!(run(&step, &Roots::system(), &["true".into()]).unwrap(), 0);
        assert!(run(&step, &Roots::system(), &["/nonexistent".into()]).is_err());
        assert_eq!(blocked(), before);
    }

    #[test]
    fn a_held_executable_runs_through_its_descriptor() {
        use std::os::fd::AsRawFd;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let roots = Roots::system();
        // A binary, named by its argv[0] alone.
        let sh = std::fs::File::open("/bin/sh").unwrap();
        let step = Step { unit: "t".into(), exec_fd: Some(sh.as_raw_fd()), ..Default::default() };
        let script = format!("tr '\\0' '\\n' < /proc/$$/cmdline | head -1 > {}", out.display());
        let argv = ["shown".to_string(), "-c".into(), script];
        assert_eq!(run(&step, &roots, &argv).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "shown\n");
        // A script, whose interpreter reads it through the descriptor; its path then holds
        // another.
        let path = dir.path().join("script");
        util::write_executable(&path, format!("#!/bin/sh\necho held > {}\n", out.display()), 0o755);
        let held = std::fs::File::open(&path).unwrap();
        util::write_executable(&path, format!("#!/bin/sh\necho path > {}\n", out.display()), 0o755);
        let step = Step { exec_fd: Some(held.as_raw_fd()), ..step };
        assert_eq!(run(&step, &roots, &[path.display().to_string()]).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "held\n");
    }

    #[test]
    fn no_admissions() {
        let dir = tempfile::tempdir().unwrap();
        assert!(admissions(&dir.path().join("missing")).unwrap().is_empty());
    }
}
