//! Linux worker admission, process supervision and cleanup.

use super::{Step, cgroup_name};
use crate::{
    Error, Result,
    resources::{Roots, StepCgroup},
    sandbox::{self, SandboxConfig},
    util,
};
use solar_certify_schema::Body;
use std::process::Command;

/// Runs `argv` as the step describes and returns its exit status (128 + the signal when a
/// signal ended it, as a shell reports it). However the step ends, its cgroup is released
/// ([`StepCgroup::release`]): whatever is left in it is killed and it is removed, and a cgroup
/// that cannot be removed fails the step. A TERM, INT or HUP to this process (one it does not
/// ignore) kills the command and everything in its cgroup, releases the cgroup and then ends this
/// process with that signal, as `admit.sh replay`'s traps do.
pub fn run(step: &Step, roots: &Roots, argv: &[String]) -> Result<i32> {
    let (program, rest) =
        argv.split_first().ok_or_else(|| Error::refused("step: no command to run"))?;
    let mut cmd = Command::new(program);
    cmd.args(rest);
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
        Some(rw) => sandbox::spawn(cmd, &SandboxConfig::home_from_env(rw)?)?,
        None => cmd.spawn().map_err(|e| Error::refused(format!("cannot start {program}: {e}")))?,
    };
    let admission = match (cgroup, &step.admission) {
        (Some(cg), Some(_)) => Some(cg.admission(roots, &step.unit, child.id())),
        _ => None,
    };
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
