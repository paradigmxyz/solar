//! One step of a run in its own memory-capped cgroup and its own sandbox, as a process wrapper:
//! `solar-certify step [--rw DIR] [--cgroup-parent CG --memory-mb N --unit U --admission FILE]
//! -- CMD...`. The driver puts it in front of every lake build, so that each Lean process a build
//! starts may write only the package's build directory (`tools/certify/sandbox.sh`) and, when the
//! caller has a delegated cgroup subtree, runs in a child cgroup capped at its memory without swap
//! (`tools/certify/box_admit.sh`), whose admission it writes as a schema document.

use crate::{Error, Result, util};
use solar_certify_schema::Body;
use std::path::{Path, PathBuf};

#[cfg(any(not(target_os = "linux"), test))]
use crate::resources::Roots;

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

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::run;

/// Refuse certification steps on a host without Linux process isolation.
#[cfg(not(target_os = "linux"))]
pub fn run(_step: &Step, _roots: &Roots, _argv: &[String]) -> Result<i32> {
    Err(crate::linux_required())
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
        };
        assert_data_eq!(
            step.args().join(" "),
            str![
                "step --rw /l/.lake/build --cgroup-parent /user.slice/run --memory-mb 3000 --unit build-x.Proofs --admission /r/admission/build-x.Proofs.json --"
            ]
        );
        let bare = Step { unit: "u".into(), ..Default::default() };
        assert_data_eq!(bare.args().join(" "), str!["step --unit u --"]);
        assert!(cgroup_name("a/b c").ends_with("-a_b_c"));
    }

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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
