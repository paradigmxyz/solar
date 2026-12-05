//! What surrounds Lean in a run: the clean build (`CERTIFY_CLEAN_BUILD`), the guarded proof (each
//! build module through [`crate::step`], the package's build snapshotted before and checked after,
//! as `tools/certify/guard_build.py` did), and the negative controls (`tools/certify/negative.sh`):
//! for each mutation, an edited copy of a stage document with a request that carries the expected
//! class, and Lean's report checked for a refusal of that class.

use crate::{
    Error, Result,
    lake::{self, Lean, Proved},
    negatives::{EditError, Mutation, Table},
    run::{self, Export},
    sandbox::BuildSnapshot,
    util,
};
use solar_certify_schema::{
    Body,
    lean::{LeanReport, TheoremStatus},
    manifest::StageKind,
    request::CertifyRequest,
    stage::Stage,
};
use std::{
    collections::BTreeSet,
    fs::File,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

/// Where the Lean side keeps the negative controls' expected classes, in the pinned checkout.
pub const NEGATIVES_TABLE: &str = "Certify/Negative/negatives-table.json";

/// The caveat of a run with `--no-negatives`, in `scripts/certify`'s words.
pub const NEGATIVES_SKIPPED: &str = "negative tests skipped";

/// The caveat of a run whose checkout has no expected-class table.
pub fn no_table_caveat() -> String {
    format!(
        "negatives: no expected-class table at {NEGATIVES_TABLE} in the solidity-lean checkout; no negative controls ran"
    )
}

/// What a clean build removes from the checkout's `.lake`, by name: lake's build and configuration
/// cache, and the driver's caches (the frozen checker, the sysroot, the toolchain's receipts).
/// Anything else there, such as a run's log, stays.
pub const CLEAN_BUILD_CACHES: [&str; 5] =
    ["build", "config", "certify-tool", "certify-sysroot", "certify-toolchain"];

/// `CERTIFY_CLEAN_BUILD=1`: removes every build directory of the checkout and its path
/// dependencies (outside `.lake/packages`, whose git-pinned packages stay trusted by directory)
/// and the caches [CLEAN_BUILD_CACHES] names in its `.lake`, so every module of the package is
/// compiled again from its source. A link among them is removed, not followed. The caches are
/// removed through a handle on `.lake` opened without following a link, and a `.lake` that is a
/// link is refused before anything is removed.
pub fn clean_build(lean_dir: &Path) -> Result<()> {
    fn walk(dir: &Path, skip: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
        let entries = std::fs::read_dir(dir)
            .map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
            let path = entry.path();
            let ty = entry.file_type().map_err(|e| Error::io("reading a file type", e))?;
            if !ty.is_dir() || path == skip {
                continue;
            }
            if path.ends_with(".lake/build") {
                found.push(path);
            } else {
                walk(&path, skip, found)?;
            }
        }
        Ok(())
    }
    let lake = lean_dir.join(".lake");
    let held = open_lake(&lake)?;
    // The package's own .lake goes by its handle below: the walk never enters it (nor, with it,
    // .lake/packages).
    let mut doomed = Vec::new();
    walk(lean_dir, &lake, &mut doomed).map_err(|e| {
        Error::refused(format!(
            "cannot remove the build directories of {}: {e}",
            lean_dir.display()
        ))
    })?;
    // The caches by name below the handle, as `rm -rf` does: a link there is removed, never
    // followed.
    let below = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    doomed.extend(CLEAN_BUILD_CACHES.iter().map(|c| below.join(c)));
    for path in doomed {
        let removed = match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        match removed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let shown = match path.strip_prefix(&below) {
                    Ok(rel) => lake.join(rel),
                    Err(_) => path.clone(),
                };
                return Err(Error::refused(format!("cannot remove {}: {e}", shown.display())));
            }
        }
    }
    match std::fs::create_dir(below.join("build")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(Error::io(format!("creating {}", lake.join("build").display()), e)),
    }
}

/// The checkout's `.lake`, made where missing and opened as a directory without following a
/// link: a `.lake` that is a link, or no directory, is refused.
fn open_lake(lake: &Path) -> Result<File> {
    let open = || {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(lake)
    };
    let opened = match open() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match std::fs::create_dir(lake) {
            Ok(()) => open(),
            Err(c) if c.kind() == std::io::ErrorKind::AlreadyExists => open(),
            Err(c) => Err(c),
        },
        other => other,
    };
    // Linux answers O_NOFOLLOW on a link with ELOOP, or with ENOTDIR beside O_DIRECTORY.
    opened.map_err(|e| match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR)
            if std::fs::symlink_metadata(lake).is_ok_and(|m| m.is_symlink()) =>
        {
            Error::refused(format!(
                "{} is a symbolic link: a clean build never removes what it points at",
                lake.display()
            ))
        }
        Some(libc::ELOOP | libc::ENOTDIR) => {
            Error::refused(format!("{} is not a directory", lake.display()))
        }
        _ => Error::io(format!("opening {}", lake.display()), e),
    })
}

/// A [`Lean`] whose builds can run each module under its own command prefix.
pub trait StepLean: Lean {
    /// Sets the prefix of the next builds.
    fn set_build_prefix(&mut self, prefix: Vec<String>);

    /// Refuses when what the checker runs changed since it was frozen (the builds are over).
    fn check_frozen(&mut self) -> Result<()> {
        Ok(())
    }

    /// The report a step wrote at `path`.
    fn read_report(&self, path: &Path) -> Result<String> {
        util::read_to_string(path)
    }
}

impl StepLean for lake::LakeLean {
    fn set_build_prefix(&mut self, prefix: Vec<String>) {
        self.build_prefix = prefix;
    }

    fn check_frozen(&mut self) -> Result<()> {
        Self::check_frozen(self)
    }

    fn read_report(&self, path: &Path) -> Result<String> {
        Self::read_report(self, path)
    }
}

impl StepLean for lake::ScriptedLean {
    fn set_build_prefix(&mut self, _prefix: Vec<String>) {}
}

/// [`lake::prove`] with the build guarded: the package's build under `lib` is snapshotted after
/// the module list is known and checked once the builds end, allowing changes only to the modules
/// the list names; each module builds under `prefix(unit)` (the step wrapper).
pub fn prove_guarded(
    lean: &mut dyn StepLean,
    request: &Path,
    lib: &Path,
    prefix: &dyn Fn(&str) -> Vec<String>,
    published: &run::Published,
) -> Result<Proved> {
    let modules = lean.modules(request)?;
    let built = lake::module_list(&modules)?;
    util::create_dir(lib)?;
    let snapshot = BuildSnapshot::take(lib)?;
    let mut status = Ok(());
    for module in &built {
        lean.set_build_prefix(prefix(&format!("build-{module}")));
        status = lean.build(std::slice::from_ref(module));
        if status.is_err() {
            break;
        }
    }
    lean.set_build_prefix(Vec::new());
    let allowed: BTreeSet<String> = built.iter().cloned().collect();
    snapshot.check(&allowed).map_err(|e| {
        Error::refused(format!(
            "a sandboxed step changed oleans of modules it may not build (removed, rebuilt from source next run): {e}"
        ))
    })?;
    status?;
    // The checker, the toolchain and the driver are as they were frozen before the builds.
    lean.check_frozen()?;
    let replay = lean.replay(request)?;
    lake::check_receipt(&replay, published)?;
    let check_final = lean.check_final(request)?;
    lake::check_final_report(&check_final)?;
    Ok(Proved { modules, built, replay, check_final })
}

/// What one negative control showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    /// The mutation's id.
    pub id: String,
    /// The class expected.
    pub expected: String,
    /// The classes Lean's report gave the refused theorems, or none when it wrote no report.
    pub got: Option<Vec<String>>,
    /// Why the mutant's evidence was not taken: a build stopped by anything but its proof
    /// failing to check, such as a request that changed or a step that refused to start. A
    /// control with one fails, whatever a report says.
    pub error: Option<String>,
}

impl Control {
    /// Whether Lean refused the mutant with the expected class.
    pub fn passed(&self) -> bool {
        self.error.is_none() && self.got.as_ref().is_some_and(|g| g.contains(&self.expected))
    }

    /// The line the run records.
    pub fn line(&self) -> String {
        if let Some(e) = &self.error {
            return format!("negative {}: not credited (expected {}): {e}", self.id, self.expected);
        }
        match &self.got {
            Some(_) if self.passed() => {
                format!("negative {}: refused as {}", self.id, self.expected)
            }
            Some(g) if g.is_empty() => {
                format!("negative {}: NOT refused (expected {})", self.id, self.expected)
            }
            Some(g) => format!(
                "negative {}: refused as {} (expected {})",
                self.id,
                g.join(", "),
                self.expected
            ),
            None => {
                format!("negative {}: Lean wrote no report (expected {})", self.id, self.expected)
            }
        }
    }
}

/// The classes of the theorems a report did not accept.
pub fn refused_classes(report: &LeanReport) -> Vec<String> {
    let mut classes: Vec<String> = report
        .theorems
        .iter()
        .filter(|t| t.status != TheoremStatus::Checked)
        .map(|t| t.class.clone().unwrap_or_else(|| "unclassified".into()))
        .collect();
    classes.dedup();
    classes
}

/// The mutants of a run: for each mutation, the first stage (in the manifest's order) it has a
/// site in, edited, with its request written beside the run's request in `dir` as
/// `certify_request.<id>.json`. Returns each mutant's request path and its request.
pub fn write_mutants(
    dir: &Path,
    stages_dir: &Path,
    export: &Export,
    base: &CertifyRequest,
    table: &Table,
) -> Result<Vec<(PathBuf, CertifyRequest)>> {
    let read = |file: &str| -> Result<Stage> {
        let path = stages_dir.join(file);
        Stage::read(&util::read_to_string(&path)?)
            .map_err(|e| Error::refused(format!("{}: {e}", path.display())))
    };
    let mut mutants = Vec::new();
    for &mutation in Mutation::ALL {
        for entry in &export.manifest.stages {
            if mutation.is_mir() != (entry.kind == StageKind::Mir) {
                continue;
            }
            let stage = read(&entry.file)?;
            let input = match (&entry.previous, mutation.needs_input()) {
                (Some(prev), true) => Some(read(prev)?),
                _ => None,
            };
            match mutation.apply(&stage, input.as_ref()) {
                Ok(edited) => {
                    let request = crate::negatives::write_mutant(
                        dir,
                        base,
                        mutation,
                        &entry.file,
                        &edited,
                        table,
                    )?;
                    let path = dir.join(format!("certify_request.{}.json", mutation.id()));
                    util::write(&path, request.clone().write())?;
                    mutants.push((path, request));
                    break;
                }
                Err(
                    EditError::NoSite(_) | EditError::WrongKind { .. } | EditError::NeedsInput(_),
                ) => {}
            }
        }
    }
    Ok(mutants)
}

/// Runs each mutant through Lean (its modules, then their builds, whose failure to check is
/// expected) and reads the classes from the report it names, through the output directory its
/// steps hold ([StepLean::read_report]). A build stopped by anything but its proof failing to
/// check ([Error::NotChecked]) fails the control without reading a report.
pub fn run_controls(
    lean: &mut dyn StepLean,
    mutants: &[(PathBuf, CertifyRequest)],
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> Vec<Control> {
    mutants
        .iter()
        .map(|(path, request)| {
            let negative = request.negative.clone().expect("a mutant carries its control");
            let report_path = path.parent().unwrap_or(Path::new("")).join(&request.report);
            let mut error = None;
            let got = (|| -> Option<Vec<String>> {
                let modules = lean.modules(path).ok()?;
                if let Ok(list) = lake::module_list(&modules) {
                    for module in &list {
                        lean.set_build_prefix(prefix(&format!(
                            "negative-{}-{module}",
                            negative.id
                        )));
                        match lean.build(std::slice::from_ref(module)) {
                            Ok(()) => {}
                            Err(Error::NotChecked(_)) => break,
                            Err(e) => {
                                error = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    lean.set_build_prefix(Vec::new());
                }
                if error.is_some() {
                    return None;
                }
                let text = lean.read_report(&report_path).ok()?;
                LeanReport::read(&text).ok().map(|r| refused_classes(&r))
            })();
            Control { id: negative.id, expected: negative.expected_class, got, error }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    fn fixture<T: Body>(name: &str) -> T {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures")
            .join(name);
        T::read(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn control_lines() {
        let c = |got: Option<&[&str]>| Control {
            id: "evm-add-sub".into(),
            expected: "mismatch".into(),
            got: got.map(|g| g.iter().map(|s| s.to_string()).collect()),
            error: None,
        };
        let stopped =
            Control { error: Some("the request changed".into()), ..c(Some(&["mismatch"])) };
        let lines = [
            c(Some(&["mismatch"])).line(),
            c(Some(&[])).line(),
            c(Some(&["timeout"])).line(),
            c(None).line(),
            stopped.line(),
        ];
        assert!(c(Some(&["mismatch"])).passed() && !c(Some(&["timeout"])).passed());
        assert!(!stopped.passed());
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
negative evm-add-sub: refused as mismatch
negative evm-add-sub: NOT refused (expected mismatch)
negative evm-add-sub: refused as timeout (expected mismatch)
negative evm-add-sub: Lean wrote no report (expected mismatch)
negative evm-add-sub: not credited (expected mismatch): the request changed
"#]]
        );
        let mut report: LeanReport = fixture("lean_report.json");
        report.theorems[0].status = TheoremStatus::Failed;
        report.theorems[0].class = Some("mismatch".into());
        assert_eq!(refused_classes(&report), ["mismatch"]);
    }

    /// A control is credited from its report only after builds that ran and failed to check: a
    /// build stopped by anything else, a request that changed or a step that refused to start,
    /// fails it, whatever report there is to read.
    #[test]
    fn a_control_is_credited_only_after_its_builds_check() {
        use crate::lake::ScriptedLean;
        use solar_certify_schema::{lean::ReplayReceipt, request::Negative};
        struct Stand(fn(&str) -> Result<()>);
        impl Lean for Stand {
            fn modules(&mut self, request: &Path) -> Result<LeanReport> {
                let mut s = ScriptedLean {
                    modules: Some(fixture::<LeanReport>("lean_report.json")),
                    ..Default::default()
                };
                let mut r = s.modules(request)?;
                r.probes.insert("modules".into(), serde_json::json!(["Certified.m.A"]));
                Ok(r)
            }
            fn build(&mut self, modules: &[String]) -> Result<()> {
                (self.0)(&modules[0])
            }
            fn replay(&mut self, _: &Path) -> Result<ReplayReceipt> {
                unreachable!("a control never replays")
            }
            fn check_final(&mut self, _: &Path) -> Result<LeanReport> {
                unreachable!("a control is never checked at the end")
            }
        }
        impl StepLean for Stand {
            fn set_build_prefix(&mut self, _: Vec<String>) {}
            fn read_report(&self, _: &Path) -> Result<String> {
                let mut r: LeanReport = fixture("lean_report.json");
                r.theorems[0].status = TheoremStatus::Failed;
                r.theorems[0].class = Some("mismatch".into());
                Ok(r.write())
            }
        }
        let mut request: CertifyRequest = fixture("certify_request.json");
        request.negative =
            Some(Negative { id: "evm-add-sub".into(), expected_class: "mismatch".into() });
        let mutants = [(PathBuf::from("/run/certify_request.evm-add-sub.json"), request)];
        let builds: [fn(&str) -> Result<()>; 3] = [
            |m: &str| Err(Error::NotChecked(format!("{m} does not check (exit status 1)"))),
            |_: &str| {
                Err(Error::refused(
                    "/run/certify_request.evm-add-sub.json is not the file the run wrote: its contents changed",
                ))
            },
            |m: &str| {
                Err(Error::refused(format!(
                    "{m} was not built: its step refused to start it (exit status 125)"
                )))
            },
        ];
        let lines = builds.map(|build| {
            let c = run_controls(&mut Stand(build), &mutants, &|_| Vec::new());
            format!("{} {}", c[0].passed(), c[0].line())
        });
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
true negative evm-add-sub: refused as mismatch
false negative evm-add-sub: not credited (expected mismatch): /run/certify_request.evm-add-sub.json is not the file the run wrote: its contents changed
false negative evm-add-sub: not credited (expected mismatch): Certified.m.A was not built: its step refused to start it (exit status 125)
"#]]
        );
    }

    /// A clean build removes the builds and the caches it names, and keeps everything else in
    /// .lake: a run's log, and a run's request staged there.
    #[test]
    fn clean_build_removes_builds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in [
            ".lake/build/lib",
            ".lake/config",
            ".lake/certify-guard",
            ".lake/certify-tool",
            ".lake/certify-sysroot/bin",
            ".lake/certify-toolchain",
            ".lake/certify-runs/r.0",
            ".lake/packages/mathlib/.lake/build",
            "vendor/evm/.lake/build",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join(".lake/certify-x.log"), "").unwrap();
        std::fs::write(root.join(".lake/certify-runs/r.0/certify_request.json"), "{}").unwrap();
        clean_build(root).unwrap();
        let mut left: Vec<String> = Vec::new();
        for d in [
            ".lake/build",
            ".lake/build/lib",
            ".lake/config",
            ".lake/certify-guard",
            ".lake/certify-tool",
            ".lake/certify-sysroot",
            ".lake/certify-toolchain",
            ".lake/certify-x.log",
            ".lake/certify-runs/r.0/certify_request.json",
            ".lake/packages/mathlib/.lake/build",
            "vendor/evm/.lake/build",
        ] {
            left.push(format!("{d}: {}", root.join(d).exists()));
        }
        assert_data_eq!(
            left.join("\n"),
            str![[r#"
.lake/build: true
.lake/build/lib: false
.lake/config: false
.lake/certify-guard: true
.lake/certify-tool: false
.lake/certify-sysroot: false
.lake/certify-toolchain: false
.lake/certify-x.log: true
.lake/certify-runs/r.0/certify_request.json: true
.lake/packages/mathlib/.lake/build: true
vendor/evm/.lake/build: false
"#]]
        );
    }

    /// A `.lake` that is a link is refused before anything is removed: what it points at stays.
    #[test]
    fn clean_build_refuses_a_linked_lake() {
        let dir = tempfile::tempdir().unwrap();
        let (root, outside) = (dir.path().join("lean"), dir.path().join("outside"));
        for d in ["build/lib", "config", "certify-tool"] {
            std::fs::create_dir_all(outside.join(d)).unwrap();
            std::fs::write(outside.join(d).join("canary"), "kept").unwrap();
        }
        std::fs::create_dir_all(root.join("vendor/evm/.lake/build")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".lake")).unwrap();
        let e = clean_build(&root).unwrap_err().to_string();
        let mut out = vec![e.replace(dir.path().to_str().unwrap(), "<tmp>")];
        for d in ["build/lib", "config", "certify-tool"] {
            out.push(format!("{d}/canary: {}", outside.join(d).join("canary").exists()));
        }
        out.push(format!("vendor build: {}", root.join("vendor/evm/.lake/build").exists()));
        // A .lake that is a file is no directory.
        std::fs::remove_file(root.join(".lake")).unwrap();
        std::fs::write(root.join(".lake"), "").unwrap();
        out.push(
            clean_build(&root)
                .unwrap_err()
                .to_string()
                .replace(dir.path().to_str().unwrap(), "<tmp>"),
        );
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
<tmp>/lean/.lake is a symbolic link: a clean build never removes what it points at
build/lib/canary: true
config/canary: true
certify-tool/canary: true
vendor build: true
<tmp>/lean/.lake is not a directory
"#]]
        );
    }

    #[test]
    fn clean_build_unlinks_a_linked_build() {
        // rm -rf of the package's .lake/build removes a link there, never what it points at.
        let dir = tempfile::tempdir().unwrap();
        let (root, cache) = (dir.path().join("lean"), dir.path().join("cache"));
        std::fs::create_dir_all(cache.join("lib/lean")).unwrap();
        std::fs::write(cache.join("lib/lean/Cached.olean"), "cached").unwrap();
        std::fs::create_dir_all(root.join(".lake")).unwrap();
        std::os::unix::fs::symlink(&cache, root.join(".lake/build")).unwrap();
        std::os::unix::fs::symlink(&cache, root.join(".lake/certify-tool")).unwrap();
        clean_build(&root).unwrap();
        let build = root.join(".lake/build");
        let meta = std::fs::symlink_metadata(&build).unwrap();
        assert!(meta.is_dir() && !meta.file_type().is_symlink());
        assert_eq!(std::fs::read_dir(&build).unwrap().count(), 0);
        assert!(std::fs::symlink_metadata(root.join(".lake/certify-tool")).is_err());
        assert!(cache.join("lib/lean/Cached.olean").is_file());
    }

    #[test]
    fn guarded_prove_checks_the_build() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        let mut modules: LeanReport = fixture("lean_report.json");
        modules.probes.insert("modules".into(), serde_json::json!(["Certified.x.Proofs"]));
        let mut lean = lake::ScriptedLean {
            modules: Some(modules),
            replay: Some(fixture("replay_receipt.json")),
            check_final: Some(fixture("lean_report.json")),
            ..Default::default()
        };
        let prefix = |unit: &str| vec!["step".to_string(), unit.to_string()];
        let published = run::Published::of_run("entry_f4f02513");
        let proved = prove_guarded(&mut lean, Path::new("req.json"), &lib, &prefix, &published);
        assert_data_eq!(
            format!("{:?}\n{}", proved.map(|p| p.built), lean.calls.join("\n")),
            str![[r#"
Err(Refused { message: "the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504", exit: 1 })
modules req.json
build Certified.x.Proofs
replay req.json
"#]]
        );
    }
}
