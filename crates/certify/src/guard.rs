//! What surrounds Lean in a run: the clean build (`CERTIFY_CLEAN_BUILD`), the guarded proof (each
//! build module through [`crate::step`], the package's build snapshotted before and checked after,
//! as `tools/certify/guard_build.py` did), and the negative controls: each mutant of the run's
//! stages ([`write_mutants`]) goes through Lean in its own directory, guarded as the run's builds
//! are, and passes when a report of its parts or its final check refuses it with the class the
//! mutant table expects, wherever it does ([`run_controls`], [`Control::passed`]).

use crate::{
    Error, Result,
    lake::{self, Lean, Proved},
    negatives::{self, EditError, Mutation, Table},
    run,
    sandbox::BuildSnapshot,
    util,
};
use solar_certify_schema::{
    Body, Sha256,
    lean::{LeanReport, TheoremStatus},
    manifest::{StageEntry, StageKind, StageManifest},
    request::CertifyRequest,
    stage::Stage,
};
use std::{
    collections::BTreeSet,
    fs::File,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

/// The caveat of a run with `--no-negatives`, in `scripts/certify`'s words.
pub const NEGATIVES_SKIPPED: &str = "negative tests skipped";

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

    /// Makes the mutant's request at `request`, with the SHA-256 `digest`, the one the next
    /// steps are about, and returns the path they take it at ([lake::LakeLean::enter_control]).
    fn enter_control(&mut self, request: &Path, _digest: Sha256) -> Result<PathBuf> {
        Ok(request.to_path_buf())
    }

    /// Puts back the run's own steps after a negative control.
    fn leave_controls(&mut self) {}

    /// The Lean project whose run modules' sources give the library modules they import
    /// ([lake::library_imports]); none reads none.
    fn project(&self) -> Option<&Path> {
        None
    }

    /// Builds the library modules `modules` unguarded ([lake::LakeLean::build_library]).
    fn build_library(&mut self, _modules: &[String]) -> Result<()> {
        Ok(())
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

    fn enter_control(&mut self, request: &Path, digest: Sha256) -> Result<PathBuf> {
        Self::enter_control(self, request, digest)
    }

    fn leave_controls(&mut self) {
        Self::leave_controls(self)
    }

    fn project(&self) -> Option<&Path> {
        Some(&self.project)
    }

    fn build_library(&mut self, modules: &[String]) -> Result<()> {
        Self::build_library(self, modules)
    }
}

impl StepLean for lake::ScriptedLean {
    fn set_build_prefix(&mut self, _prefix: Vec<String>) {}

    fn project(&self) -> Option<&Path> {
        self.project.as_deref()
    }

    fn build_library(&mut self, modules: &[String]) -> Result<()> {
        Self::build_library(self, modules)
    }
}

/// Builds the library modules the modules of `list` import outside the run
/// ([lake::library_imports]) before the guard snapshots the package's build: they are the pinned
/// checkout's, never the run's, so they build unguarded as the certify executable does, and the
/// guard still allows the guarded builds to change only the modules of `list`.
fn build_imports(lean: &mut dyn StepLean, list: &[String]) -> Result<()> {
    let Some(project) = lean.project() else { return Ok(()) };
    let imports: Vec<String> = lake::library_imports(project, list)?.into_iter().collect();
    if imports.is_empty() {
        return Ok(());
    }
    lean.build_library(&imports)
}

/// [`lake::prove`] with the build guarded: once the module list is known and the library modules
/// it imports are built ([lake::LakeLean::build_library]), the package's build under `lib` is
/// snapshotted, and checked once the builds end, allowing changes only to the modules the list
/// names; each module builds under `prefix(unit)` (the step wrapper).
pub fn prove_guarded(
    lean: &mut dyn StepLean,
    request: &Path,
    lib: &Path,
    prefix: &dyn Fn(&str) -> Vec<String>,
    published: &run::Published,
) -> Result<Proved> {
    let modules = lean.modules(request)?;
    let built = lake::module_list(&modules)?;
    build_imports(lean, &built)?;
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
    /// The classes the reports of its parts and its final check gave the theorems they refused,
    /// none when Lean wrote no report.
    pub got: Option<Vec<String>>,
}

impl Control {
    /// Whether some report refused the mutant with the expected class, wherever it did.
    pub fn passed(&self) -> bool {
        self.got.as_ref().is_some_and(|g| g.contains(&self.expected))
    }

    /// The line the run records.
    pub fn line(&self) -> String {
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

/// Where the part `module` of the request at `path` (`request`) writes its report:
/// `<module>.report.json` beside the request's report.
pub fn part_report_path(path: &Path, request: &CertifyRequest, module: &str) -> PathBuf {
    let report = path.parent().unwrap_or(Path::new("")).join(&request.report);
    report.parent().unwrap_or(Path::new("")).join(format!("{module}.report.json"))
}

/// Where the final check of the request at `path` writes its report: `out/check_final.json`
/// beside it.
pub fn final_report_path(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new("")).join("out/check_final.json")
}

/// The classes of the refusals in the reports at `paths`, each read through `lean`
/// ([StepLean::read_report]), in order and each class once; none when none of them was written.
pub fn control_classes(lean: &dyn StepLean, paths: &[PathBuf]) -> Option<Vec<String>> {
    let reports: Vec<LeanReport> =
        paths.iter().filter_map(|p| LeanReport::read(&lean.read_report(p).ok()?).ok()).collect();
    if reports.is_empty() {
        return None;
    }
    let mut classes: Vec<String> = Vec::new();
    for c in reports.iter().flat_map(refused_classes) {
        if !classes.contains(&c) {
            classes.push(c);
        }
    }
    Some(classes)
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

/// One mutant a run wrote: its request, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    /// The request's path.
    pub path: PathBuf,
    /// The request.
    pub request: CertifyRequest,
    /// The SHA-256 of the request the driver wrote at `path`, which it must still have before
    /// each step that reads it.
    pub sha256: Sha256,
}

/// The mutants of a run, and the mutations it skips.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mutants {
    /// Each mutant, in the order of [`Mutation::ALL`].
    pub written: Vec<Mutant>,
    /// The mutations without a site, in the same order: an EVM IR mutation without one in the
    /// final EVM IR, a MIR mutation without one in the lowered MIR stages it is tried on
    /// ([`mutation_stages`]). No control runs for them.
    pub skipped: Vec<Mutation>,
}

impl Mutants {
    /// The line the run records for each skipped mutation.
    pub fn skipped_lines(&self) -> Vec<String> {
        self.skipped
            .iter()
            .map(|m| {
                let why = if m.edits_last_mir() {
                    "no site in the last lowered MIR"
                } else if m.is_mir() {
                    "no lowered MIR stage after the first has a site for it"
                } else {
                    "no site in the final EVM IR"
                };
                format!("negative {}: skipped ({why})", m.id())
            })
            .collect()
    }
}

/// The mutants of a run: each mutation applied to the first of its stages ([`mutation_stages`])
/// of `manifest`, the run's stage manifest, that it has a site in, edited, each in its own
/// directory under the run's directory `dir` ([`negatives::write_mutant`]), with its request
/// written there as `negatives/<id>/certify_request.json`, and the mutations without such a
/// site. A mutation without a site in its stages is skipped, never applied to another stage.
/// The stages are read from `stages_dir`. The mutants an earlier run left (`negatives/`) are
/// removed first, so no stale mutant's request or report is read as this run's. Refuses a run
/// for which no mutation has a site, which would run no control, and, before writing any mutant,
/// one two of whose mutation ids Lean names alike ([`negatives::check_module_ids`]).
pub fn write_mutants(
    dir: &Path,
    stages_dir: &Path,
    manifest: &StageManifest,
    base: &CertifyRequest,
    table: &Table,
) -> Result<Mutants> {
    let read = |file: &str| -> Result<Stage> {
        let path = stages_dir.join(file);
        Stage::read(&util::read_to_string(&path)?)
            .map_err(|e| Error::refused(format!("{}: {e}", path.display())))
    };
    let negatives_dir = dir.join(negatives::NEGATIVES_DIR);
    match std::fs::remove_dir_all(&negatives_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(format!("removing {}", negatives_dir.display()), e)),
    }
    let mut mutants = Mutants::default();
    let mut planned = Vec::new();
    for &mutation in Mutation::ALL {
        let mut written = false;
        for entry in mutation_stages(manifest, mutation) {
            let stage = read(&entry.file)?;
            let input = match (&entry.previous, mutation.needs_input()) {
                (Some(prev), true) => Some(read(prev)?),
                _ => None,
            };
            match mutation.apply(&stage, input.as_ref()) {
                Ok(edited) => {
                    planned.push((mutation, entry.file.clone(), edited));
                    written = true;
                    break;
                }
                Err(
                    EditError::NoSite(_) | EditError::WrongKind { .. } | EditError::NeedsInput(_),
                ) => {}
            }
        }
        if !written {
            mutants.skipped.push(mutation);
        }
    }
    // NOTE: at least one control: which mutations have a site depends on the contract's code, so
    // a run may skip some of them, but a run that skips every one tested nothing.
    if planned.is_empty() {
        return Err(Error::refused(format!(
            "no mutation has a site in the run's {} stages: no negative control can run",
            manifest.stages.len()
        )));
    }
    // NOTE: Lean writes a control's modules under `Certified/NAME/Negative/<id'>/`; two ids of
    // one name would build into each other's modules, so none is written.
    negatives::check_module_ids(planned.iter().map(|(m, _, _)| m.id()))?;
    for (mutation, file, edited) in planned {
        let request = negatives::write_mutant(dir, base, mutation, &file, &edited, table)?;
        let path = negatives::mutant_request(dir, mutation);
        let text = request.clone().write();
        util::write(&path, &text)?;
        let sha256 = util::sha256(text.as_bytes());
        mutants.written.push(Mutant { path, request, sha256 });
    }
    Ok(mutants)
}

/// The stages of `manifest` a mutation may edit, in the order [`write_mutants`] tries them, as
/// the stage its Lean entry names ([`Mutation::lean_id`]) says: for an EVM IR mutation the final
/// EVM IR (`<last>`, the last stage that is not lowered MIR), for a mutation of the last MIR
/// (`<last-mir>`) the last lowered MIR stage, and for any other MIR mutation (`<mir>`) every
/// lowered MIR stage after the first (whose pass input is not a stage), in order.
pub fn mutation_stages(manifest: &StageManifest, mutation: Mutation) -> Vec<&StageEntry> {
    let stages = &manifest.stages;
    // NOTE: a mutation with one stage is skipped when that stage has no site, rather than moved
    // to an earlier stage Lean's entry does not name.
    match (mutation.is_mir(), mutation.edits_last_mir()) {
        (false, _) => stages.iter().rfind(|e| e.kind != StageKind::Mir).into_iter().collect(),
        (true, true) => stages.iter().rfind(|e| e.kind == StageKind::Mir).into_iter().collect(),
        (true, false) => stages.iter().filter(|e| e.kind == StageKind::Mir).skip(1).collect(),
    }
}

/// Removes the modules an earlier run's negative controls left in the solidity-lean checkout
/// `project`, `Certified/<name>/Negative/` ([`negatives::NEGATIVE_MODULES_DIR`]), by name: a
/// link there is removed, never followed, and a link at `Certified` or `Certified/<name>` is
/// refused, since the path would lead outside the checkout.
pub fn remove_negative_modules(project: &Path, name: &str) -> Result<()> {
    let certified = project.join(lake::RUN_LIBRARY);
    let run = certified.join(name);
    let modules = run.join(negatives::NEGATIVE_MODULES_DIR);
    for dir in [&certified, &run] {
        match std::fs::symlink_metadata(dir) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(Error::refused(format!(
                    "{} is a link: the negative controls' modules are removed only inside the checkout",
                    dir.display()
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Error::io(format!("reading {}", dir.display()), e)),
        }
    }
    let removed = match std::fs::symlink_metadata(&modules) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&modules),
        Ok(_) => std::fs::remove_file(&modules),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => Err(e),
    };
    removed.map_err(|e| Error::io(format!("removing {}", modules.display()), e))
}

/// The negative controls' verdict on a run: at least one control ran, every mutant has its
/// control's verdict, in order, and each refused its mutant with the expected class. Returns the
/// first reason it fails.
pub fn controls_verdict(
    mutants: &Mutants,
    controls: &[Control],
) -> std::result::Result<(), String> {
    if mutants.written.is_empty() || controls.is_empty() {
        return Err("no negative control ran".to_string());
    }
    for (i, Mutant { request, .. }) in mutants.written.iter().enumerate() {
        let id = request.negative.as_ref().map_or("?", |n| n.id.as_str());
        match controls.get(i) {
            Some(c) if c.id == id => {
                if !c.passed() {
                    return Err(c.line());
                }
            }
            _ => return Err(format!("negative {id}: its control gave no verdict")),
        }
    }
    if controls.len() != mutants.written.len() {
        return Err(format!(
            "{} verdicts for {} negative controls",
            controls.len(),
            mutants.written.len()
        ));
    }
    Ok(())
}

/// Runs each mutant through Lean in its own directory ([StepLean::enter_control]): its modules,
/// then their builds, whose failure is expected, and the final check when every module built,
/// and reads the classes from the reports its parts and the final check wrote
/// ([`control_classes`]), never from the modules step's own report, which only plans. Each
/// control's builds are guarded as the run's are ([`prove_guarded`]): the library modules its
/// modules import are built first, unguarded ([lake::library_imports]; one that does not build
/// fails the controls as the driver's failure), then the package's build under `lib` is
/// snapshotted before them and checked after, allowing changes only to the modules of the
/// control's own module list. A control whose builds changed any other olean, or whose step
/// wrapper refused to start a build, fails the controls as the driver's failure, never as a
/// control that passed or failed. After each control's builds the frozen checker is checked
/// unchanged ([`StepLean::check_frozen`]); a change is the driver's failure. The run's own steps
/// are put back after each control ([StepLean::leave_controls]), however it ends.
pub fn run_controls(
    lean: &mut dyn StepLean,
    mutants: &[Mutant],
    lib: &Path,
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> Result<Vec<Control>> {
    let mut controls = Vec::with_capacity(mutants.len());
    for Mutant { path, request, sha256 } in mutants {
        let negative = request
            .negative
            .clone()
            .ok_or_else(|| Error::Other(format!("{} is no negative control", path.display())))?;
        let got = match lean.enter_control(path, *sha256) {
            Ok(held) => run_control(lean, &held, request, lib, &negative.id, prefix),
            Err(e) => Err(e),
        };
        lean.leave_controls();
        controls.push(Control { id: negative.id, expected: negative.expected_class, got: got? });
    }
    Ok(controls)
}

/// One negative control: the mutant's request at `path` (`request`) through Lean. Returns the
/// classes its reports gave, none when Lean wrote none; or the guard's failure.
fn run_control(
    lean: &mut dyn StepLean,
    path: &Path,
    request: &CertifyRequest,
    lib: &Path,
    id: &str,
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> Result<Option<Vec<String>>> {
    let Ok(modules) = lean.modules(path) else { return Ok(None) };
    let Ok(list) = lake::module_list(&modules) else { return Ok(None) };
    build_imports(lean, &list).map_err(|e| Error::Other(format!("negative {id}: {e}")))?;
    util::create_dir(lib)?;
    let snapshot = BuildSnapshot::take(lib)?;
    let mut built = true;
    let mut failure = None;
    for module in &list {
        lean.set_build_prefix(prefix(&format!("negative-{id}-{module}")));
        match lean.build(std::slice::from_ref(module)) {
            Ok(()) => {}
            // A module that does not check is what a control expects.
            Err(Error::NotChecked(_)) => {
                built = false;
                break;
            }
            Err(e) => {
                failure = Some(Error::Other(format!("negative {id}: {e}")));
                break;
            }
        }
    }
    lean.set_build_prefix(Vec::new());
    let allowed: BTreeSet<String> = list.iter().cloned().collect();
    snapshot.check(&allowed).map_err(|e| {
        Error::Other(format!(
            "negative {id}: a sandboxed build of the control changed oleans of modules outside its own (removed, rebuilt from source next run): {e}"
        ))
    })?;
    if let Some(e) = failure {
        return Err(e);
    }
    if built {
        // Every part accepted the mutant: the final check may still refuse it.
        let _ = lean.check_final(path);
    }
    lean.check_frozen().map_err(|e| {
        Error::Other(format!(
            "negative {id}: the control's builds changed what the checker was frozen with: {e}"
        ))
    })?;
    let reports: Vec<PathBuf> = list
        .iter()
        .map(|m| part_report_path(path, request, m))
        .chain([final_report_path(path)])
        .collect();
    Ok(control_classes(lean, &reports))
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::{Body, lean::LeanReport};

    fn fixture<T: Body>(name: &str) -> T {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures")
            .join(name);
        T::read(&std::fs::read_to_string(path).unwrap()).unwrap()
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

    fn control(id: &str, expected: &str, got: Option<&[&str]>) -> Control {
        Control {
            id: id.into(),
            expected: expected.into(),
            got: got.map(|g| g.iter().map(|c| c.to_string()).collect()),
        }
    }

    /// The call value control expects the class of its entry in solidity-lean's pinned table,
    /// `stage_check`: a mutant refused as `stage_check` passes and one refused only as
    /// `mismatch`, the class the driver's own table used to give, does not.
    #[test]
    fn controls_expect_the_lean_class() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/negatives/table.json");
        let table = Table::from_lean(&std::fs::read_to_string(path).unwrap()).unwrap();
        let negative = table.negative(Mutation::NoCallvalueCheck).unwrap();
        let refused = |got: &[&str]| control(&negative.id, &negative.expected_class, Some(got));
        assert!(refused(&["stage_check"]).passed());
        assert!(!refused(&["mismatch"]).passed());
        assert_data_eq!(
            refused(&["mismatch"]).line(),
            str!["negative evm-no-callvalue-check: refused as mismatch (expected stage_check)"]
        );
    }

    /// A control passes when the expected class is among those refused, wherever it was.
    #[test]
    fn control_lines() {
        let lines: Vec<String> = [
            control("evm-add-sub", "stage_check", Some(&["budget", "stage_check"])),
            control("evm-add-sub", "stage_check", Some(&[])),
            control("evm-add-sub", "stage_check", Some(&["budget"])),
            control("evm-add-sub", "stage_check", None),
        ]
        .iter()
        .map(|c| format!("{}: {}", c.passed(), c.line()))
        .collect();
        assert_data_eq!(
            lines.join(
                "
"
            ),
            str![[r#"
true: negative evm-add-sub: refused as stage_check
false: negative evm-add-sub: NOT refused (expected stage_check)
false: negative evm-add-sub: refused as budget (expected stage_check)
false: negative evm-add-sub: Lean wrote no report (expected stage_check)
"#]]
        );
    }

    /// The verdict needs a passing control for every mutant, in order.
    #[test]
    fn controls_verdicts() {
        let base: CertifyRequest = fixture("certify_request.json");
        let mutant = |id: &str| {
            let mut request = base.clone();
            request.negative = Some(solar_certify_schema::request::Negative {
                id: id.into(),
                expected_class: "stage_check".into(),
            });
            Mutant { path: PathBuf::from(id), request, sha256: util::sha256(id.as_bytes()) }
        };
        let mutants = Mutants { written: vec![mutant("a"), mutant("b")], skipped: Vec::new() };
        let pass = |id: &str| control(id, "stage_check", Some(&["stage_check"]));
        let cases = [
            vec![pass("a"), pass("b")],
            vec![pass("a")],
            vec![pass("b"), pass("a")],
            vec![pass("a"), control("b", "stage_check", Some(&[]))],
            vec![pass("a"), pass("b"), pass("c")],
            vec![],
        ];
        let lines: Vec<String> =
            cases.iter().map(|c| format!("{:?}", controls_verdict(&mutants, c))).collect();
        assert_data_eq!(
            lines.join(
                "
"
            ),
            str![[r#"
Ok(())
Err("negative b: its control gave no verdict")
Err("negative a: its control gave no verdict")
Err("negative b: NOT refused (expected stage_check)")
Err("3 verdicts for 2 negative controls")
Err("no negative control ran")
"#]]
        );
    }

    #[test]
    fn skipped_mutations() {
        let skipped = vec![Mutation::AddSub, Mutation::MirPhi, Mutation::MirSwapResults];
        let mutants = Mutants { written: Vec::new(), skipped };
        assert_data_eq!(
            mutants.skipped_lines().join(
                "
"
            ),
            str![[r#"
negative evm-add-sub: skipped (no site in the final EVM IR)
negative mir-wrote-phi: skipped (no lowered MIR stage after the first has a site for it)
negative mir-swap-results: skipped (no site in the last lowered MIR)
"#]]
        );
    }

    /// A part's report is beside the request's report; the final check's in `out` beside the
    /// request.
    #[test]
    fn control_report_paths() {
        let mut request: CertifyRequest = fixture("certify_request.json");
        request.report = "out/lean_report.json".into();
        let path = Path::new("/run/negatives/evm-add-sub/certify_request.json");
        assert_data_eq!(
            format!(
                "{}
{}",
                part_report_path(path, &request, "Certified.r.Negative.evm_add_sub.Proofs")
                    .display(),
                final_report_path(path).display()
            ),
            str![[r#"
/run/negatives/evm-add-sub/out/Certified.r.Negative.evm_add_sub.Proofs.report.json
/run/negatives/evm-add-sub/out/check_final.json
"#]]
        );
    }

    /// An earlier run's control modules go, by name; a linked `Certified` or run library is
    /// refused and what it points at stays.
    #[test]
    fn negative_modules_are_removed_in_the_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lean");
        let modules = root.join("Certified/r/Negative/evm_add_sub");
        std::fs::create_dir_all(&modules).unwrap();
        util::write(&modules.join("Proofs.lean"), "-- mutant\n").unwrap();
        util::write(&root.join("Certified/r/Proofs.lean"), "-- run\n").unwrap();
        remove_negative_modules(&root, "r").unwrap();
        let mut out = vec![format!(
            "removed: {}, run kept: {}",
            !root.join("Certified/r/Negative").exists(),
            root.join("Certified/r/Proofs.lean").exists()
        )];
        out.push(format!("missing: {:?}", remove_negative_modules(&root, "s").map_err(|_| ())));
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(outside.join("Negative")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Certified/l")).unwrap();
        out.push(
            remove_negative_modules(&root, "l")
                .unwrap_err()
                .to_string()
                .replace(dir.path().to_str().unwrap(), "<tmp>"),
        );
        out.push(format!("outside kept: {}", outside.join("Negative").exists()));
        assert_data_eq!(
            out.join(
                "
"
            ),
            str![[r#"
removed: true, run kept: true
missing: Ok(())
<tmp>/lean/Certified/l is a link: the negative controls' modules are removed only inside the checkout
outside kept: true
"#]]
        );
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

    /// A run module that imports a library module outside the certify executable's closure: the
    /// library modules build before the snapshot, so the guard allows the run's builds; when they
    /// do not (no project to read the imports from), the run's builds write their oleans and the
    /// guard refuses them.
    #[test]
    fn guarded_prove_builds_the_library_imports_first() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("lean");
        let lib = project.join(".lake/build/lib/lean");
        for (path, text) in [
            ("Lib/Base.lean", "-- The library's base.\n"),
            ("Lib/Extra.lean", "import Lib.Base\n"),
            ("Certified/r/Gen.lean", "import Lib.Base\n"),
            ("Certified/r/Proofs.lean", "/- The proof. -/\nimport r.Gen\nimport Lib.Extra\n"),
        ] {
            util::write(&project.join(path), text).unwrap();
        }
        let mut modules: LeanReport = fixture("lean_report.json");
        modules.probes.insert("modules".into(), serde_json::json!(["r.Gen", "r.Proofs"]));
        let prefix = |unit: &str| vec!["step".to_string(), unit.to_string()];
        let published = run::Published::of_run("entry_f4f02513");
        let mut out = Vec::new();
        for reads in [true, false] {
            let _ = std::fs::remove_dir_all(&lib);
            let mut lean = lake::ScriptedLean {
                modules: Some(modules.clone()),
                replay: Some(fixture("replay_receipt.json")),
                check_final: Some(fixture("lean_report.json")),
                sources: Some(project.clone()),
                lib: Some(lib.clone()),
                project: reads.then(|| project.clone()),
                ..Default::default()
            };
            let proved = prove_guarded(&mut lean, Path::new("req.json"), &lib, &prefix, &published);
            let shown = match proved {
                Ok(p) => format!("built {:?}", p.built),
                Err(e) => e.to_string(),
            };
            out.push(format!("{}\n{}", lean.calls.join("\n"), shown));
        }
        assert_data_eq!(
            out.join("\n\n").replace(dir.path().to_str().unwrap(), "<tmp>"),
            str![[r#"
modules req.json
library Lib.Base Lib.Extra
build r.Gen
build r.Proofs
replay req.json
the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504

modules req.json
build r.Gen
build r.Proofs
a sandboxed step changed oleans of modules it may not build (removed, rebuilt from source next run): guard_build: changed outside the modules this step may build: <tmp>/lean/.lake/build/lib/lean/Lib/Base.olean
guard_build: changed outside the modules this step may build: <tmp>/lean/.lake/build/lib/lean/Lib/Extra.olean
"#]]
        );
    }

    /// Each mutation is tried on the stages its Lean entry names: the two `<last-mir>-*` controls
    /// on the last lowered MIR stage only, never an earlier one, the other MIR controls on every
    /// lowered MIR stage after the first in order, and the EVM IR controls on the final EVM IR.
    #[test]
    fn mutations_edit_the_stage_lean_names() {
        let mut manifest: StageManifest = fixture("stage_manifest.json");
        let entry = manifest.stages[0].clone();
        let stage = |file: &str, kind| StageEntry { file: file.into(), kind, ..entry.clone() };
        manifest.stages = vec![
            stage("Stage0.json", StageKind::Mir),
            stage("Mir1.json", StageKind::Mir),
            stage("Mir2.json", StageKind::Mir),
            stage("Sched.json", StageKind::Sched),
            stage("Evm0.json", StageKind::Evm),
            stage("Evm1.json", StageKind::Evm),
        ];
        let lines: Vec<_> = Mutation::ALL
            .iter()
            .map(|&m| {
                let files: Vec<_> =
                    mutation_stages(&manifest, m).iter().map(|e| e.file.as_str()).collect();
                format!("{} ({}): {}", m.id(), m.lean_id(), files.join(" "))
            })
            .filter(|l| l.contains("mir-") || l.starts_with("evm-no-callvalue-check "))
            .collect();
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
evm-no-callvalue-check (<last>-no-callvalue-check): Evm1.json
mir-wrote (<mir>-wrote): Mir1.json Mir2.json
mir-wrote-cast (<mir>-wrote-cast): Mir1.json Mir2.json
mir-wrote-phi (<mir>-wrote-phi): Mir1.json Mir2.json
mir-wrote-op (<mir>-wrote-op): Mir1.json Mir2.json
mir-swap-results (<last-mir>-swap-results): Mir2.json
mir-unbound-result (<last-mir>-unbound-result): Mir2.json
"#]]
        );
        for &m in Mutation::ALL {
            assert_eq!(m.edits_last_mir(), m.lean_id().starts_with("<last-mir>-"), "{}", m.id());
        }
    }
}
