//! One step of a run in its own memory-capped cgroup and its own sandbox, as a process wrapper:
//! `solar-certify step [--rw DIR]... [--cgroup-parent CG --memory-mb N --unit U --admission FILE]
//! -- CMD...`. The driver puts it in front of every lake build, so that each Lean process a build
//! starts may write only the package's build directory and the run's directory, where each part
//! writes its report (`tools/certify/sandbox.sh`), and, when the
//! caller has a delegated cgroup subtree, runs in a child cgroup capped at its memory without swap
//! (`tools/certify/box_admit.sh`), whose admission it writes as a schema document.

use crate::{
    Error, Result,
    resources::{Roots, StepCgroup},
    sandbox::{self, SandboxConfig},
    util,
};
use solar_certify_schema::Body;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What a step runs in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The writable directories of the read-only home; no sandbox when there is none.
    pub rw: Vec<PathBuf>,
    /// The delegated cgroup to make the step's child cgroup in; the caller's own when unset.
    pub cgroup_parent: Option<String>,
    /// The child cgroup's memory cap, in MB.
    pub memory_mb: u64,
    /// What the step is (`build-NAME.Proofs`...), the child cgroup's name and the admission's
    /// unit.
    pub unit: String,
    /// Where the admission document goes.
    pub admission: Option<PathBuf>,
}

impl Step {
    /// The argument words of `solar-certify step` for this step, after the program.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["step".to_string()];
        for rw in &self.rw {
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
        args.push("--".into());
        args
    }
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
        cmd.arg("hold").arg("--").args(argv).stdin(Stdio::piped());
        cmd
    } else {
        let mut cmd = Command::new(program);
        cmd.args(rest);
        cmd
    };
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
    let mut child = if step.rw.is_empty() {
        cmd.spawn().map_err(|e| Error::refused(format!("cannot start {program}: {e}")))?
    } else {
        sandbox::spawn(cmd, &SandboxConfig::home_from_env(&step.rw)?)?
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
        util::write(path, admission.write())?;
    }
    use std::os::unix::process::ExitStatusExt;
    Ok(Ran::Exited(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))))
}

/// The signals that end a step early, as `admit.sh replay` traps them.
const ENDING: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// The calling thread's signal mask while a step runs: the ending signals it does not ignore, and
/// SIGCHLD, blocked so that it waits for either. Dropping it puts the mask it replaced back.
pub(crate) struct Signals {
    set: libc::sigset_t,
    old: libc::sigset_t,
}

impl Signals {
    pub(crate) fn block() -> Self {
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
    pub(crate) fn wait(&self) -> Option<libc::c_int> {
        let timeout = libc::timespec { tv_sec: 0, tv_nsec: 100_000_000 };
        // SAFETY: the set and the timeout are valid, and no siginfo is asked for.
        let sig = unsafe { libc::sigtimedwait(&self.set, std::ptr::null_mut(), &timeout) };
        (sig > 0 && sig != libc::SIGCHLD).then_some(sig)
    }

    /// Ends this process with `sig`, its default action restored, the mask put back and `sig`
    /// unblocked, even when it came blocked; returns 128 + `sig` only if that did not end it.
    pub(crate) fn raise(self, sig: libc::c_int) -> i32 {
        // SAFETY: restoring a signal's default action.
        unsafe { libc::signal(sig, libc::SIG_DFL) };
        drop(self);
        // SAFETY: sigset_t is plain data; unblocking one signal and signalling the calling thread.
        unsafe {
            let mut only: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut only);
            libc::sigaddset(&mut only, sig);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &only, std::ptr::null_mut());
            libc::raise(sig);
        }
        128 + sig
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        // SAFETY: putting back the mask this replaced.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &self.old, std::ptr::null_mut()) };
    }
}

/// `hold`: waits for one byte on stdin, then runs `argv` in this process; without the byte it
/// runs nothing and returns 125.
pub fn hold(argv: &[String]) -> Result<i32> {
    let (program, rest) =
        argv.split_first().ok_or_else(|| Error::refused("hold: no command to run"))?;
    let mut byte = [0u8; 1];
    if !matches!(std::io::stdin().read(&mut byte), Ok(1)) {
        return Ok(125);
    }
    use std::os::unix::process::CommandExt;
    let e = Command::new(program).args(rest).stdin(Stdio::null()).exec();
    Err(Error::refused(format!("cannot start {program}: {e}")))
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
            rw: vec!["/l/.lake/build".into(), "/l/Certified/x".into()],
            cgroup_parent: Some("/user.slice/run".into()),
            memory_mb: 3000,
            unit: "build-x.Proofs".into(),
            admission: Some("/r/admission/build-x.Proofs.json".into()),
        };
        assert_data_eq!(
            step.args().join(" "),
            str![
                "step --rw /l/.lake/build --rw /l/Certified/x --cgroup-parent /user.slice/run --memory-mb 3000 --unit build-x.Proofs --admission /r/admission/build-x.Proofs.json --"
            ]
        );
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
    fn no_admissions() {
        let dir = tempfile::tempdir().unwrap();
        assert!(admissions(&dir.path().join("missing")).unwrap().is_empty());
    }
}
