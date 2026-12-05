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
    Body, Sha256,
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

    /// Removes the report at `path`, so that only a step that runs next can have written one
    /// there; one already missing is left so.
    fn clear_report(&mut self, path: &Path) -> Result<()> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::io(format!("removing {}", path.display()), e)),
        }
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

    fn clear_report(&mut self, path: &Path) -> Result<()> {
        Self::clear_report(self, path)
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

/// The probe of the report a negative control's build writes that binds it to the mutant's
/// request: the SHA-256 of the request the part read, in hexadecimal.
pub const REQUEST_PROBE: &str = "request_sha256";

/// What a negative control's mutant got from its proof check: the module whose build ran and
/// failed to check, and each theorem the report that build wrote refuses, with its class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The module whose build failed to check.
    pub module: String,
    /// Each theorem the module's report refuses with a class: its name and the class.
    pub theorems: Vec<(String, String)>,
}

impl Refusal {
    /// The refusal in `report`, the report the build of `module` wrote for the request
    /// whose SHA-256 is `request`. Refused unless the report is of `module`, its
    /// [REQUEST_PROBE] is `request`, and it refuses at least one named theorem with a
    /// class; a failure with no class, such as an exception the part did not catch, refuses
    /// nothing.
    pub fn of(
        report: &LeanReport,
        module: &str,
        request: &Sha256,
    ) -> std::result::Result<Self, String> {
        if report.module != module {
            return Err(format!("the report {module}'s build wrote is of {}", report.module));
        }
        let want = request.to_string();
        if report.probes.get(REQUEST_PROBE).and_then(|p| p.as_str()) != Some(want.as_str()) {
            return Err(format!(
                "{module}'s report is not of the mutant's request: its {REQUEST_PROBE} probe is not {want}"
            ));
        }
        let theorems: Vec<(String, String)> = report
            .theorems
            .iter()
            .filter(|t| t.status != TheoremStatus::Checked && !t.name.is_empty())
            .filter_map(|t| {
                let class = t.class.as_ref().filter(|c| !c.trim().is_empty())?;
                Some((t.name.clone(), class.clone()))
            })
            .collect();
        if theorems.is_empty() {
            return Err(format!("{module}'s report refuses no theorem with a class"));
        }
        Ok(Self { module: module.to_string(), theorems })
    }
}

/// What one negative control showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    /// The mutation's id.
    pub id: String,
    /// The class expected.
    pub expected: String,
    /// The refusal the run credits the mutant with ([run_controls]), or why it credits none. A
    /// control without one fails.
    pub refusal: std::result::Result<Refusal, String>,
}

impl Control {
    /// Whether the proof check refused the mutant with the expected class.
    pub fn passed(&self) -> bool {
        self.matched().is_some()
    }

    /// The first theorem refused with the expected class.
    fn matched(&self) -> Option<&(String, String)> {
        self.refusal.as_ref().ok()?.theorems.iter().find(|(_, c)| *c == self.expected)
    }

    /// The line the run records.
    pub fn line(&self) -> String {
        let (id, expected) = (&self.id, &self.expected);
        match (&self.refusal, self.matched()) {
            (Err(e), _) => format!("negative {id}: not credited (expected {expected}): {e}"),
            (Ok(r), Some((theorem, _))) => {
                format!("negative {id}: refused as {expected}: {theorem} in {}", r.module)
            }
            (Ok(r), None) => {
                let mut classes: Vec<&str> = r.theorems.iter().map(|(_, c)| c.as_str()).collect();
                classes.dedup();
                format!(
                    "negative {id}: refused as {} (expected {expected}) in {}",
                    classes.join(", "),
                    r.module
                )
            }
        }
    }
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

/// Runs each mutant through Lean, its modules and then their builds in order, and credits it only
/// with a refusal from its proof check ([Refusal::of]): the report of the first module whose
/// build ran and failed to check ([Error::NotChecked]), at the place Lean's `#certify` writes
/// it ([module_report]), removed before that build ([StepLean::clear_report]) so that only the
/// build itself can have written it, read through the output directory its steps hold
/// ([StepLean::read_report]) and bound to the mutant's request by its SHA-256. A module list that
/// does not hold up ([lake::module_list]), a build stopped by anything else (a request that
/// changed, a step that refused to start), a failed build that wrote no report of its own (a Lean
/// that never started) and builds that all check fail the control; no other report is read.
pub fn run_controls(
    lean: &mut dyn StepLean,
    mutants: &[(PathBuf, CertifyRequest)],
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> Vec<Control> {
    mutants
        .iter()
        .map(|(path, request)| {
            let negative = request.negative.clone().expect("a mutant carries its control");
            let sha256 = util::sha256(request.clone().write().as_bytes());
            let unit = |module: &str| prefix(&format!("negative-{}-{module}", negative.id));
            let refusal = control(lean, path, request, &sha256, &unit);
            lean.set_build_prefix(Vec::new());
            Control { id: negative.id, expected: negative.expected_class, refusal }
        })
        .collect()
}

/// The refusal one mutant, the request `request` at `path` whose SHA-256 is
/// `sha256`, gets ([run_controls]), each module built under `prefix(module)`.
fn control(
    lean: &mut dyn StepLean,
    path: &Path,
    request: &CertifyRequest,
    sha256: &Sha256,
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> std::result::Result<Refusal, String> {
    let modules = lean.modules(path).map_err(|e| e.to_string())?;
    let list = lake::module_list(&modules).map_err(|e| e.to_string())?;
    for module in &list {
        let at = module_report(path, request, module);
        lean.clear_report(&at).map_err(|e| e.to_string())?;
        lean.set_build_prefix(prefix(module));
        match lean.build(std::slice::from_ref(module)) {
            Ok(()) => {}
            Err(Error::NotChecked(why)) => {
                let text = lean
                    .read_report(&at)
                    .map_err(|e| format!("{why}, and its build wrote no report: {e}"))?;
                let report = LeanReport::read(&text).map_err(|e| {
                    format!("{why}, and its build wrote no report: {}: {e}", at.display())
                })?;
                return Refusal::of(&report, module, sha256);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("every module of the mutant checks ({}): nothing refused it", list.join(", ")))
}

/// Where the build of `module` for the request `request` at `path` writes its
/// report, as Lean's `#certify` names it: `<module>.report.json` in the directory of
/// the request's report.
pub fn module_report(path: &Path, request: &CertifyRequest, module: &str) -> PathBuf {
    let report = path.parent().unwrap_or(Path::new("")).join(&request.report);
    report.parent().unwrap_or(Path::new("")).join(format!("{module}.report.json"))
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
        let c = |refusal: std::result::Result<&[&str], &str>| Control {
            id: "evm-add-sub".into(),
            expected: "mismatch".into(),
            refusal: refusal
                .map(|classes| Refusal {
                    module: "Certified.m.A".into(),
                    theorems: classes
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (format!("Certified.m.A.t{i}"), c.to_string()))
                        .collect(),
                })
                .map_err(str::to_string),
        };
        let controls = [
            c(Ok(&["timeout", "mismatch"])),
            c(Ok(&["timeout"])),
            c(Err("every module of the mutant checks (Certified.m.A): nothing refused it")),
        ];
        let lines: Vec<String> =
            controls.iter().map(|c| format!("{} {}", c.passed(), c.line())).collect();
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
true negative evm-add-sub: refused as mismatch: Certified.m.A.t1 in Certified.m.A
false negative evm-add-sub: refused as timeout (expected mismatch) in Certified.m.A
false negative evm-add-sub: not credited (expected mismatch): every module of the mutant checks (Certified.m.A): nothing refused it
"#]]
        );
    }

    /// A control is credited only with a refusal its own proof check wrote: the report of the
    /// module whose build ran and failed to check, written by that build for the mutant's request
    /// and refusing a theorem with the expected class. A module list that does not hold up, builds
    /// that all check, a stale report, a report of another request or module, a failure without a
    /// class and a build stopped by anything else (a request that changed, a step that refused to
    /// start) all fail it, whatever report there is to read.
    #[test]
    fn a_control_is_credited_only_on_its_proof_refusal() {
        use crate::lake::ScriptedLean;
        use solar_certify_schema::{lean::ReplayReceipt, request::Negative};
        use std::collections::BTreeMap;

        /// A build: given the module and the mutant's digest, the report it writes and its end.
        type Build = fn(&str, &str) -> (Option<String>, Result<()>);
        struct Stand {
            list: serde_json::Value,
            build: Build,
            reports: BTreeMap<PathBuf, String>,
        }
        impl Lean for Stand {
            fn modules(&mut self, request: &Path) -> Result<LeanReport> {
                let mut s = ScriptedLean {
                    modules: Some(fixture::<LeanReport>("lean_report.json")),
                    ..Default::default()
                };
                let mut r = s.modules(request)?;
                r.probes.insert("modules".into(), self.list.clone());
                Ok(r)
            }
            fn build(&mut self, modules: &[String]) -> Result<()> {
                let digest = util::sha256(mutant().write().as_bytes()).to_string();
                let (report, end) = (self.build)(&modules[0], &digest);
                if let Some(report) = report {
                    let at = module_report(Path::new(PATH), &mutant(), &modules[0]);
                    self.reports.insert(at, report);
                }
                end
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
            fn read_report(&self, path: &Path) -> Result<String> {
                self.reports
                    .get(path)
                    .cloned()
                    .ok_or_else(|| Error::refused(format!("{} is missing", path.display())))
            }
            fn clear_report(&mut self, path: &Path) -> Result<()> {
                self.reports.remove(path);
                Ok(())
            }
        }
        const PATH: &str = "/run/certify_request.evm-add-sub.json";
        fn mutant() -> CertifyRequest {
            let mut request: CertifyRequest = fixture("certify_request.json");
            request.negative =
                Some(Negative { id: "evm-add-sub".into(), expected_class: "mismatch".into() });
            request
        }
        fn report(module: &str, digest: &str, class: Option<&str>) -> Option<String> {
            let mut r: LeanReport = fixture("lean_report.json");
            r.module = module.into();
            r.theorems[0].name = format!("{module}.t");
            r.theorems[0].status = TheoremStatus::Failed;
            r.theorems[0].class = class.map(Into::into);
            r.probes.insert(REQUEST_PROBE.into(), serde_json::json!(digest));
            Some(r.write())
        }
        fn not_checked(m: &str) -> Result<()> {
            Err(Error::NotChecked(format!("{m} does not check (exit status 1)")))
        }
        let ab = serde_json::json!(["Certified.m.A", "Certified.m.B"]);
        let stale = |module: &str, class: &str| {
            let digest = util::sha256(mutant().write().as_bytes()).to_string();
            let at = module_report(Path::new(PATH), &mutant(), module);
            BTreeMap::from([
                (at, report(module, &digest, Some(class)).unwrap()),
                (PathBuf::from("/run/report.json"), report(module, &digest, Some(class)).unwrap()),
            ])
        };
        let cases: Vec<(&str, serde_json::Value, Build, BTreeMap<PathBuf, String>)> = vec![
            (
                "credited",
                ab.clone(),
                |m, d| match m {
                    "Certified.m.A" => (None, Ok(())),
                    _ => (report(m, d, Some("mismatch")), not_checked(m)),
                },
                BTreeMap::new(),
            ),
            (
                "wrong class",
                ab.clone(),
                |m, d| (report(m, d, Some("timeout")), not_checked(m)),
                BTreeMap::new(),
            ),
            (
                "invalid list",
                serde_json::json!(["Certified.m.A", "../B"]),
                |m, d| (report(m, d, Some("mismatch")), not_checked(m)),
                stale("Certified.m.A", "mismatch"),
            ),
            (
                "no modules",
                serde_json::json!([]),
                |_, _| (None, Ok(())),
                stale("Certified.m.A", "mismatch"),
            ),
            (
                "all check",
                ab.clone(),
                |m, d| (report(m, d, Some("mismatch")), Ok(())),
                stale("Certified.m.A", "mismatch"),
            ),
            (
                "no fresh report",
                ab.clone(),
                |m, _| (None, not_checked(m)),
                stale("Certified.m.A", "mismatch"),
            ),
            (
                "another request",
                ab.clone(),
                |m, _| (report(m, &"0".repeat(64), Some("mismatch")), not_checked(m)),
                BTreeMap::new(),
            ),
            (
                "another module",
                ab.clone(),
                |m, d| {
                    let r = report("Certified.m.Z", d, Some("mismatch"));
                    (r, not_checked(m))
                },
                BTreeMap::new(),
            ),
            ("no class", ab.clone(), |m, d| (report(m, d, None), not_checked(m)), BTreeMap::new()),
            (
                "request changed",
                ab.clone(),
                |m, d| {
                    let r = report(m, d, Some("mismatch"));
                    (
                        r,
                        Err(Error::refused(format!(
                            "{PATH} is not the file the run wrote: its contents changed"
                        ))),
                    )
                },
                BTreeMap::new(),
            ),
            (
                "step refused",
                ab,
                |m, d| {
                    let why = format!(
                        "{m} was not built: its step refused to start it (exit status 125)"
                    );
                    (report(m, d, Some("mismatch")), Err(Error::refused(why)))
                },
                BTreeMap::new(),
            ),
        ];
        let lines: Vec<String> = cases
            .into_iter()
            .map(|(name, list, build, reports)| {
                let mut stand = Stand { list, build, reports };
                let c =
                    run_controls(&mut stand, &[(PathBuf::from(PATH), mutant())], &|_| Vec::new());
                format!("{name}: {} {}", c[0].passed(), c[0].line())
            })
            .collect();
        let digest = util::sha256(mutant().write().as_bytes()).to_string();
        assert_data_eq!(
            lines.join("\n").replace(&digest, "<digest>"),
            str![[r#"
credited: true negative evm-add-sub: refused as mismatch: Certified.m.B.t in Certified.m.B
wrong class: false negative evm-add-sub: refused as timeout (expected mismatch) in Certified.m.A
invalid list: false negative evm-add-sub: not credited (expected mismatch): the module list of entry_f4f02513.Final holds '../B', not a module name
no modules: false negative evm-add-sub: not credited (expected mismatch): the module list of entry_f4f02513.Final is empty: nothing to build
all check: false negative evm-add-sub: not credited (expected mismatch): every module of the mutant checks (Certified.m.A, Certified.m.B): nothing refused it
no fresh report: false negative evm-add-sub: not credited (expected mismatch): Certified.m.A does not check (exit status 1), and its build wrote no report: /run/Certified.m.A.report.json is missing
another request: false negative evm-add-sub: not credited (expected mismatch): Certified.m.A's report is not of the mutant's request: its request_sha256 probe is not <digest>
another module: false negative evm-add-sub: not credited (expected mismatch): the report Certified.m.A's build wrote is of Certified.m.Z
no class: false negative evm-add-sub: not credited (expected mismatch): Certified.m.A's report refuses no theorem with a class
request changed: false negative evm-add-sub: not credited (expected mismatch): /run/certify_request.evm-add-sub.json is not the file the run wrote: its contents changed
step refused: false negative evm-add-sub: not credited (expected mismatch): Certified.m.A was not built: its step refused to start it (exit status 125)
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
