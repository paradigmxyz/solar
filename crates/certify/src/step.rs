//! One step of a run in its own memory-capped cgroup and its own sandbox, as a process wrapper:
//! `solar-certify step [--rw DIR] [--cgroup-parent CG --memory-mb N --unit U --admission FILE]
//! -- CMD...`. The driver puts it in front of every lake build, so that each Lean process a build
//! starts may write only the package's build directory (`tools/certify/sandbox.sh`) and, when the
//! caller has a delegated cgroup subtree, runs in a child cgroup capped at its memory without swap
//! (`tools/certify/box_admit.sh`), whose admission it writes as a schema document.

use crate::{
    Error, Result,
    resources::Roots,
    sandbox::{self, SandboxConfig},
    util,
};
use solar_certify_schema::Body;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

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

/// Runs `argv` as the step describes and returns its exit status (128 + the signal when a
/// signal ended it, as a shell reports it).
pub fn run(step: &Step, roots: &Roots, argv: &[String]) -> Result<i32> {
    let (program, rest) =
        argv.split_first().ok_or_else(|| Error::refused("step: no command to run"))?;
    let mut cmd = Command::new(program);
    cmd.args(rest);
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
    let mut child = match &step.rw {
        Some(rw) => sandbox::spawn(&mut cmd, &SandboxConfig::home_from_env(rw)?)?,
        None => cmd.spawn().map_err(|e| Error::refused(format!("cannot start {program}: {e}")))?,
    };
    let admission = match (&cgroup, &step.admission) {
        (Some(cg), Some(_)) => Some(cg.admission(roots, &step.unit, child.id())),
        _ => None,
    };
    let status = child.wait().map_err(|e| Error::io(format!("waiting for {program}"), e))?;
    if let (Some(admission), Some(path)) = (admission, &step.admission) {
        let mut admission = admission?;
        if let Some(cg) = &cgroup {
            admission.memory_peak = cg.memory_peak();
        }
        util::write(path, admission.write())?;
    }
    if let Some(cg) = cgroup {
        cg.remove()?;
    }
    use std::os::unix::process::ExitStatusExt;
    Ok(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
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
    fn no_admissions() {
        let dir = tempfile::tempdir().unwrap();
        assert!(admissions(&dir.path().join("missing")).unwrap().is_empty());
    }
}
