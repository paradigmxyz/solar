//! What surrounds Lean in a run: the clean build (`CERTIFY_CLEAN_BUILD`), the guarded proof (each
//! build module through [`crate::step`], the library modules the run imports first, each verified
//! against its pin ([`RunImports`]), the package's build snapshotted before and checked after, as
//! `tools/certify/guard_build.py` did), and the negative controls: each mutant of the run's stages
//! ([`write_mutants`]) goes through Lean in its own directory, guarded as the run's builds are,
//! leaving the positive run's artifacts as they were ([`Positive`]), and passes when a report of
//! its parts or its final check refuses it with the class the mutant table expects, wherever it
//! does ([`run_controls`], [`Control::passed`]).

use crate::{
    Error, Result,
    lake::{self, Lean, Proved},
    negatives::{self, EditError, Mutation, Table},
    run,
    sandbox::{self, BuildSnapshot},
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
    collections::{BTreeMap, BTreeSet},
    fs::File,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

/// The caveat of a run with `--no-negatives`, in `scripts/certify`'s words.
pub const NEGATIVES_SKIPPED: &str = "negative tests skipped";

/// The library modules a run may import ([`RunImports`]), relative to the workspace root.
pub const RUN_IMPORTS_PATH: &str = "tools/certify/run_imports.json";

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
}

impl StepLean for lake::ScriptedLean {
    fn set_build_prefix(&mut self, prefix: Vec<String>) {
        if !prefix.is_empty() {
            self.calls.push(format!("prefix {}", prefix.join(" ")));
        }
    }

    fn project(&self) -> Option<&Path> {
        self.project.as_deref()
    }
}

/// The library modules outside the run that its modules may import, directly or through one
/// another, and the modules those build through, each with the SHA-256 of its source (in the
/// package or a `srcDir` of its lakefile) at the solidity-lean pin `pin`
/// ([RUN_IMPORTS_PATH]). The guarded proof
/// builds the ones the run imports through the step wrapper, as it builds the run's own modules,
/// and refuses before any build an import the list does not name or a listed source that is not
/// the pin's ([Self::verify]).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunImports {
    /// The solidity-lean commit the digests are of.
    pub pin: String,
    /// Each module's source's SHA-256 (lowercase hex), by module.
    pub modules: BTreeMap<String, String>,
}

impl RunImports {
    /// Reads the list at `path`, refused unless it is for the pin `pin` and every module is a name
    /// of plain components and every digest a SHA-256.
    pub fn read(path: &Path, pin: &str) -> Result<Self> {
        let text = util::read_to_string(path)?;
        let imports: Self = serde_json::from_str(&text)
            .map_err(|e| Error::refused(format!("{}: {e}", path.display())))?;
        if imports.pin != pin {
            return Err(Error::refused(format!(
                "{} is for solidity-lean {}, not the pin {pin}",
                path.display(),
                imports.pin
            )));
        }
        for (module, digest) in &imports.modules {
            let plain = |c: &str| {
                !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            };
            if !module.split('.').all(plain) {
                return Err(Error::refused(format!(
                    "{}: {module} is not a module name",
                    path.display()
                )));
            }
            if digest.len() != 64 || !digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(Error::refused(format!(
                    "{}: the digest of {module} is not a SHA-256",
                    path.display()
                )));
            }
        }
        Ok(imports)
    }

    /// Refuses an import of `imports` the list does not name, then a listed module whose source in
    /// `project` (opened without following a link, in the package or a `srcDir` of its lakefile)
    /// is missing or has another SHA-256 than the list's, then a module of
    /// `project` (one with a source there) that the listed ones reached from `imports` import but
    /// that the list does not name and that has no olean under `lib`: building it would change
    /// the oleans of a module the step may not build.
    pub fn verify(&self, project: &Path, lib: &Path, imports: &BTreeSet<String>) -> Result<()> {
        let unlisted: Vec<&str> =
            imports.iter().filter(|m| !self.modules.contains_key(*m)).map(String::as_str).collect();
        if !unlisted.is_empty() {
            return Err(Error::refused(format!(
                "the run imports modules {RUN_IMPORTS_PATH} does not list: {}",
                unlisted.join(" ")
            )));
        }
        let dirs = lake::source_dirs(project)?;
        let mut sources = BTreeMap::new();
        for (module, digest) in &self.modules {
            let Some((path, text)) = lake::library_source(&dirs, module)? else {
                return Err(Error::refused(format!(
                    "{module}, which the run may import, has no source in {}",
                    project.display()
                )));
            };
            let got = util::sha256_hex(text.as_bytes());
            if got != *digest {
                return Err(Error::refused(format!(
                    "the source of {module} at {} is not the pin's: its SHA-256 is {got}, {RUN_IMPORTS_PATH} lists {digest}",
                    path.display()
                )));
            }
            sources.insert(module.as_str(), text);
        }
        let mut seen: BTreeSet<&str> = imports.iter().map(String::as_str).collect();
        let mut todo: Vec<&str> = seen.iter().copied().collect();
        let mut unbuilt = BTreeSet::new();
        while let Some(module) = todo.pop() {
            for import in lake::header_imports(&sources[module]) {
                if let Some((listed, _)) = self.modules.get_key_value(&import) {
                    if seen.insert(listed) {
                        todo.push(listed);
                    }
                } else if lake::library_source(&dirs, &import)?.is_some()
                    && !lib.join(format!("{}.olean", import.replace('.', "/"))).is_file()
                {
                    unbuilt.insert(import);
                }
            }
        }
        if !unbuilt.is_empty() {
            return Err(Error::refused(format!(
                "the run's imports build through modules {RUN_IMPORTS_PATH} does not list and the package has not built: {}",
                unbuilt.into_iter().collect::<Vec<_>>().join(" ")
            )));
        }
        Ok(())
    }
}

/// The positive run's artifacts: the files under the package's build directory of the modules
/// its guarded builds could change, the run's and the library modules it may import, as its
/// proof left them ([prove_guarded]), and the library modules it imports. A negative control
/// must leave every one of them byte-identical ([run_controls]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Positive {
    /// The artifacts, by path, with their SHA-256.
    pub snapshot: BuildSnapshot,
    /// The library modules the run imports, which a control may import too.
    pub imports: BTreeSet<String>,
}

impl Positive {
    /// The files under `lib` of the modules `modules`, with the run's library imports `imports`.
    pub fn take(lib: &Path, modules: &BTreeSet<String>, imports: BTreeSet<String>) -> Result<Self> {
        let mut snapshot = BuildSnapshot::take(lib)?;
        snapshot.files.retain(|p, _| modules.contains(&sandbox::module_of(lib, Path::new(p))));
        Ok(Self { snapshot, imports })
    }

    /// Refuses, as the driver's failure in `what`, when an artifact changed or is gone.
    pub fn check(&self, what: &str) -> Result<()> {
        let changed = self.snapshot.changed()?;
        if changed.is_empty() {
            return Ok(());
        }
        let mut named: Vec<String> = changed.iter().take(20).cloned().collect();
        if changed.len() > named.len() {
            named.push(format!("and {} more", changed.len() - named.len()));
        }
        Err(Error::Other(format!("{what}, a positive-run artifact changed: {}", named.join(" "))))
    }
}

/// [`lake::prove`] with the build guarded: once the module list is known, the library modules
/// outside the run that its modules import ([lake::library_imports]) must all be listed in
/// `imports`, and every listed source the pin's ([RunImports::verify]); the package's build under
/// `lib` is then snapshotted, those library modules built, then the list's modules, each under
/// `prefix(unit)` (the step wrapper), and the build checked once the builds end, allowing changes
/// only to the modules the list or `imports` names. Returns the proof and the positive run's
/// artifacts ([Positive]).
pub fn prove_guarded(
    lean: &mut dyn StepLean,
    request: &Path,
    lib: &Path,
    prefix: &dyn Fn(&str) -> Vec<String>,
    published: &run::Published,
    imports: &RunImports,
) -> Result<(Proved, Positive)> {
    let modules = lean.modules(request)?;
    let built = lake::module_list(&modules)?;
    let deps = match lean.project() {
        Some(project) => lake::library_imports(project, &built)?,
        None => BTreeSet::new(),
    };
    if let (Some(project), false) = (lean.project(), deps.is_empty()) {
        imports.verify(project, lib, &deps)?;
    }
    util::create_dir(lib)?;
    let snapshot = BuildSnapshot::take(lib)?;
    let mut status = Ok(());
    for module in &deps {
        lean.set_build_prefix(prefix(&format!("build-import-{module}")));
        status = lean.build(std::slice::from_ref(module)).map_err(|e| match e {
            Error::NotChecked(m) => {
                Error::refused(format!("a library module the run imports does not build: {m}"))
            }
            e => e,
        });
        if status.is_err() {
            break;
        }
    }
    for module in &built {
        if status.is_err() {
            break;
        }
        lean.set_build_prefix(prefix(&format!("build-{module}")));
        status = lean.build(std::slice::from_ref(module));
        if status.is_err() {
            break;
        }
    }
    lean.set_build_prefix(Vec::new());
    let mut allowed: BTreeSet<String> = built.iter().cloned().collect();
    if !deps.is_empty() {
        allowed.extend(imports.modules.keys().cloned());
    }
    snapshot.check(&allowed).map_err(|e| {
        Error::refused(format!(
            "a sandboxed step changed oleans of modules it may not build (removed, rebuilt from source next run): {e}"
        ))
    })?;
    status?;
    // The checker, the toolchain and the driver are as they were frozen before the builds.
    lean.check_frozen()?;
    let positive = Positive::take(lib, &allowed, deps)?;
    let replay = lean.replay(request)?;
    lake::check_receipt(&replay, published)?;
    let check_final = lean.check_final(request)?;
    lake::check_final_report(&check_final)?;
    Ok((Proved { modules, built, replay, check_final }, positive))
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
/// control's builds are guarded as the run's are ([`prove_guarded`]), but build no library
/// module: a control that imports one the positive run did not import fails the controls as the
/// driver's failure. The package's build under `lib` is snapshotted before the control's builds
/// and checked after, allowing changes only to the modules of the control's own module list. A
/// control whose builds changed any other olean, or whose step wrapper refused to start a build,
/// fails the controls as the driver's failure, never as a control that passed or failed. After
/// each control's builds the frozen checker is checked unchanged ([`StepLean::check_frozen`]); a
/// change is the driver's failure. The positive run's artifacts are checked byte-identical before
/// and after each control ([Positive::check]); a change is the driver's failure. The run's own
/// steps are put back after each control ([StepLean::leave_controls]), however it ends.
pub fn run_controls(
    lean: &mut dyn StepLean,
    mutants: &[Mutant],
    lib: &Path,
    prefix: &dyn Fn(&str) -> Vec<String>,
    positive: &Positive,
) -> Result<Vec<Control>> {
    let mut controls = Vec::with_capacity(mutants.len());
    for Mutant { path, request, sha256 } in mutants {
        let negative = request
            .negative
            .clone()
            .ok_or_else(|| Error::Other(format!("{} is no negative control", path.display())))?;
        positive.check(&format!("negative {}: before the control", negative.id))?;
        let got = match lean.enter_control(path, *sha256) {
            Ok(held) => run_control(lean, &held, request, lib, &negative.id, prefix, positive),
            Err(e) => Err(e),
        };
        lean.leave_controls();
        positive.check(&format!("negative {}: after the control", negative.id))?;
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
    positive: &Positive,
) -> Result<Option<Vec<String>>> {
    let Ok(modules) = lean.modules(path) else { return Ok(None) };
    let Ok(list) = lake::module_list(&modules) else { return Ok(None) };
    if let Some(project) = lean.project() {
        let imports = lake::library_imports(project, &list)
            .map_err(|e| Error::Other(format!("negative {id}: {e}")))?;
        let foreign: Vec<&str> =
            imports.difference(&positive.imports).map(String::as_str).collect();
        if !foreign.is_empty() {
            return Err(Error::Other(format!(
                "negative {id}: the control imports library modules the positive run does not: {}",
                foreign.join(" ")
            )));
        }
    }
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
        let proved = prove_guarded(
            &mut lean,
            Path::new("req.json"),
            &lib,
            &prefix,
            &published,
            &RunImports::default(),
        );
        assert_data_eq!(
            format!("{:?}\n{}", proved.map(|p| p.0.built), lean.calls.join("\n")),
            str![[r#"
Err(Refused { message: "the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504", exit: 1 })
modules req.json
prefix step build-Certified.x.Proofs
build Certified.x.Proofs
replay req.json
"#]]
        );
    }

    /// A project whose run modules import library modules outside the run: `Lib.Base` directly,
    /// and `Lib.Extra`, which imports `Lib.Deep`, through `r.Proofs`.
    fn import_project(root: &Path) -> (PathBuf, LeanReport, RunImports) {
        let project = root.join("lean");
        let mut digests = BTreeMap::new();
        for (path, text) in [
            ("Lib/Base.lean", "-- The library's base.\n"),
            ("Lib/Deep.lean", "-- Deeper.\n"),
            ("Lib/Extra.lean", "import Lib.Deep\n"),
            ("Certified/r/Gen.lean", "import Lib.Base\n"),
            ("Certified/r/Proofs.lean", "/- The proof. -/\nimport r.Gen\nimport Lib.Extra\n"),
        ] {
            util::write(&project.join(path), text).unwrap();
            if let Some(m) = path.strip_prefix("Lib/") {
                let module = format!("Lib.{}", m.trim_end_matches(".lean"));
                digests.insert(module, util::sha256_hex(text.as_bytes()));
            }
        }
        let mut modules: LeanReport = fixture("lean_report.json");
        modules.probes.insert("modules".into(), serde_json::json!(["r.Gen", "r.Proofs"]));
        (project, modules, RunImports { pin: "p".into(), modules: digests })
    }

    /// A run module that imports library modules outside the certify executable's closure: each
    /// listed one builds after the snapshot, through the step wrapper as the run's modules do, and
    /// the guard allows them. An import the list does not name, a listed source that is not the
    /// pin's, and a library module built through a listed one but neither listed nor built yet are
    /// refused before any build; one built before the step is not rebuilt and passes; and without
    /// a project to read the imports from, the run's builds write their oleans and the guard
    /// refuses them.
    #[test]
    fn guarded_prove_builds_the_pinned_imports_in_the_step() {
        let dir = tempfile::tempdir().unwrap();
        let (project, modules, listed) = import_project(dir.path());
        let lib = project.join(".lake/build/lib/lean");
        let prefix = |unit: &str| vec!["step".to_string(), unit.to_string()];
        let published = run::Published::of_run("entry_f4f02513");
        let mut unlisted = listed.clone();
        unlisted.modules.remove("Lib.Extra");
        let mut moved = listed.clone();
        moved.modules.insert("Lib.Deep".into(), util::sha256_hex(b"-- Elsewhere.\n"));
        let mut shallow = listed.clone();
        shallow.modules.remove("Lib.Deep");
        let mut out = Vec::new();
        for (case, imports, reads) in [
            ("listed", &listed, true),
            ("unexpected import", &unlisted, true),
            ("unverified pin", &moved, true),
            ("unlisted dependency", &shallow, true),
            ("unlisted dependency built before", &shallow, true),
            ("no project", &listed, false),
        ] {
            let _ = std::fs::remove_dir_all(&lib);
            if case == "unlisted dependency built before" {
                util::write(&lib.join("Lib/Deep.olean"), "Lib.Deep").unwrap();
            }
            let mut lean = lake::ScriptedLean {
                modules: Some(modules.clone()),
                replay: Some(fixture("replay_receipt.json")),
                check_final: Some(fixture("lean_report.json")),
                sources: Some(project.clone()),
                lib: Some(lib.clone()),
                project: reads.then(|| project.clone()),
                ..Default::default()
            };
            let proved =
                prove_guarded(&mut lean, Path::new("req.json"), &lib, &prefix, &published, imports);
            let shown = match proved {
                Ok((p, _)) => format!("built {:?}", p.built),
                Err(e) => e.to_string(),
            };
            out.push(format!("{case}:\n{}\n{}", lean.calls.join("\n"), shown));
        }
        assert_data_eq!(
            out.join("\n\n").replace(dir.path().to_str().unwrap(), "<tmp>"),
            str![[r#"
listed:
modules req.json
prefix step build-import-Lib.Base
build Lib.Base
prefix step build-import-Lib.Extra
build Lib.Extra
prefix step build-r.Gen
build r.Gen
prefix step build-r.Proofs
build r.Proofs
replay req.json
the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504

unexpected import:
modules req.json
the run imports modules tools/certify/run_imports.json does not list: Lib.Extra

unverified pin:
modules req.json
the source of Lib.Deep at <tmp>/lean/Lib/Deep.lean is not the pin's: its SHA-256 is 385a8a7aadd1de356f822b649a10da088e7b34912b81feb3ebc689be1da810fc, tools/certify/run_imports.json lists 00bacb1ef3e2f52c71077099ac816eca770d9de20b8c3d62f0fe5b3744268e0e

unlisted dependency:
modules req.json
the run's imports build through modules tools/certify/run_imports.json does not list and the package has not built: Lib.Deep

unlisted dependency built before:
modules req.json
prefix step build-import-Lib.Base
build Lib.Base
prefix step build-import-Lib.Extra
build Lib.Extra
prefix step build-r.Gen
build r.Gen
prefix step build-r.Proofs
build r.Proofs
replay req.json
the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504

no project:
modules req.json
prefix step build-r.Gen
build r.Gen
prefix step build-r.Proofs
build r.Proofs
a sandboxed step changed oleans of modules it may not build (removed, rebuilt from source next run): guard_build: changed outside the modules this step may build: <tmp>/lean/.lake/build/lib/lean/Lib/Base.olean
guard_build: changed outside the modules this step may build: <tmp>/lean/.lake/build/lib/lean/Lib/Deep.olean
guard_build: changed outside the modules this step may build: <tmp>/lean/.lake/build/lib/lean/Lib/Extra.olean
"#]]
        );
    }

    /// The positive run's artifacts are checked before and after each control: a control during
    /// which one changes outside its guarded builds (here, its final check) fails the controls as
    /// the driver's failure; one that leaves them passes. A control importing a library module the
    /// positive run did not is refused before it builds anything.
    #[test]
    fn controls_keep_the_positive_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _, _) = import_project(dir.path());
        util::write(&project.join("Certified/r/neg/Proofs.lean"), "import r.Gen\n").unwrap();
        util::write(&project.join("Certified/r/neg2/Proofs.lean"), "import Lib.Deep\n").unwrap();
        let lib = project.join(".lake/build/lib/lean");
        let gen_olean = lib.join("r/Gen.olean");
        util::write(&gen_olean, "r.Gen").unwrap();
        let positive = Positive::take(
            &lib,
            &["r.Gen".to_string()].into_iter().collect(),
            ["Lib.Base".to_string()].into_iter().collect(),
        )
        .unwrap();
        let request: CertifyRequest = fixture("certify_request.json");
        let mutant = Mutant { path: PathBuf::from("neg.json"), request, sha256: Sha256([0; 32]) };
        let prefix = |unit: &str| vec!["step".to_string(), unit.to_string()];
        let mut out = Vec::new();
        for (case, control, rewrite) in [
            ("unchanged", "r.neg.Proofs", None),
            ("rewritten", "r.neg.Proofs", Some("check-final neg.json")),
            ("foreign import", "r.neg2.Proofs", None),
        ] {
            util::write(&gen_olean, "r.Gen").unwrap();
            let mut modules: LeanReport = fixture("lean_report.json");
            modules.probes.insert("modules".into(), serde_json::json!([control]));
            let mut lean = lake::ScriptedLean {
                modules: Some(modules),
                check_final: Some(fixture("lean_report.json")),
                sources: Some(project.clone()),
                lib: Some(lib.clone()),
                project: Some(project.clone()),
                rewrites: rewrite.map(|c| (c.to_string(), gen_olean.clone())).into_iter().collect(),
                ..Default::default()
            };
            let got =
                run_controls(&mut lean, std::slice::from_ref(&mutant), &lib, &prefix, &positive);
            let shown = match got {
                Ok(c) => c.iter().map(Control::line).collect::<Vec<_>>().join("\n"),
                Err(e) => e.to_string(),
            };
            out.push(format!("{case}:\n{}\n{}", lean.calls.join("\n"), shown));
        }
        assert_data_eq!(
            out.join("\n\n").replace(dir.path().to_str().unwrap(), "<tmp>"),
            str![[r#"
unchanged:
modules neg.json
prefix step negative-stage-opcode-r.neg.Proofs
build r.neg.Proofs
check-final neg.json
negative stage-opcode: Lean wrote no report (expected stage mismatch)

rewritten:
modules neg.json
prefix step negative-stage-opcode-r.neg.Proofs
build r.neg.Proofs
check-final neg.json
negative stage-opcode: after the control, a positive-run artifact changed: <tmp>/lean/.lake/build/lib/lean/r/Gen.olean

foreign import:
modules neg.json
negative stage-opcode: the control imports library modules the positive run does not: Lib.Deep
"#]]
        );
    }

    /// Library modules under a `srcDir` of the lakefile are the package's: a listed module at the
    /// package's root importing one (`Lib.Base` importing `Tv.Hoare` under `tv`) is refused while
    /// the list does not name it and the package has not built it, a listed one's own imports are
    /// walked (`Tv.Hoare` importing `Tv.Step`), its source must be the pin's, and a module two
    /// source directories have is refused. With all of them listed the run builds.
    #[test]
    fn guarded_prove_reads_imports_under_src_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("lean");
        let mut digests = BTreeMap::new();
        for (path, module, text) in [
            ("lakefile.lean", None, "lean_lib SolarTV where\n  srcDir := \"tv\"\n"),
            ("Lib/Base.lean", Some("Lib.Base"), "import Tv.Hoare\n"),
            ("tv/Tv/Hoare.lean", Some("Tv.Hoare"), "import Tv.Step\n"),
            ("tv/Tv/Step.lean", Some("Tv.Step"), "-- A step.\n"),
            ("Certified/r/Gen.lean", None, "import Lib.Base\n"),
            ("Certified/r/Proofs.lean", None, "import r.Gen\n"),
        ] {
            util::write(&project.join(path), text).unwrap();
            if let Some(module) = module {
                digests.insert(module.to_string(), util::sha256_hex(text.as_bytes()));
            }
        }
        let listed = RunImports { pin: "p".into(), modules: digests };
        let mut modules: LeanReport = fixture("lean_report.json");
        modules.probes.insert("modules".into(), serde_json::json!(["r.Gen", "r.Proofs"]));
        let lib = project.join(".lake/build/lib/lean");
        let prefix = |unit: &str| vec!["step".to_string(), unit.to_string()];
        let published = run::Published::of_run("entry_f4f02513");
        let mut root_only = listed.clone();
        root_only.modules.retain(|m, _| m == "Lib.Base");
        let mut no_step = listed.clone();
        no_step.modules.remove("Tv.Step");
        let mut moved = listed.clone();
        moved.modules.insert("Tv.Hoare".into(), util::sha256_hex(b"-- Elsewhere.\n"));
        let mut out = Vec::new();
        for (case, imports) in [
            ("listed", &listed),
            ("unlisted srcDir module", &root_only),
            ("unlisted srcDir module built before", &root_only),
            ("listed srcDir module's imports", &no_step),
            ("unverified srcDir pin", &moved),
            ("module in two source directories", &listed),
        ] {
            let _ = std::fs::remove_dir_all(&lib);
            if case == "unlisted srcDir module built before" {
                util::write(&lib.join("Tv/Hoare.olean"), "Tv.Hoare").unwrap();
            }
            if case == "module in two source directories" {
                util::write(&project.join("Tv/Step.lean"), "-- Another step.\n").unwrap();
            }
            let mut lean = lake::ScriptedLean {
                modules: Some(modules.clone()),
                replay: Some(fixture("replay_receipt.json")),
                check_final: Some(fixture("lean_report.json")),
                sources: Some(project.clone()),
                lib: Some(lib.clone()),
                project: Some(project.clone()),
                ..Default::default()
            };
            let proved =
                prove_guarded(&mut lean, Path::new("req.json"), &lib, &prefix, &published, imports);
            let shown = match proved {
                Ok((p, _)) => format!("built {:?}", p.built),
                Err(e) => e.to_string(),
            };
            out.push(format!("{case}:\n{}\n{}", lean.calls.join("\n"), shown));
        }
        assert_data_eq!(
            out.join("\n\n").replace(dir.path().to_str().unwrap(), "<tmp>"),
            str![[r#"
listed:
modules req.json
prefix step build-import-Lib.Base
build Lib.Base
prefix step build-r.Gen
build r.Gen
prefix step build-r.Proofs
build r.Proofs
replay req.json
the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504

unlisted srcDir module:
modules req.json
the run's imports build through modules tools/certify/run_imports.json does not list and the package has not built: Tv.Hoare

unlisted srcDir module built before:
modules req.json
prefix step build-import-Lib.Base
build Lib.Base
prefix step build-r.Gen
build r.Gen
prefix step build-r.Proofs
build r.Proofs
replay req.json
the kernel replay of the closure of Certified.entry_f4f02513.Final.final is not accounted for: the replay lists 2 constants of a closure of 36504

listed srcDir module's imports:
modules req.json
the run's imports build through modules tools/certify/run_imports.json does not list and the package has not built: Tv.Step

unverified srcDir pin:
modules req.json
the source of Tv.Hoare at <tmp>/lean/tv/Tv/Hoare.lean is not the pin's: its SHA-256 is b29f3a018f4bde681c43033cca407562dc231c204a1218dcade4a4677be1abd3, tools/certify/run_imports.json lists 00bacb1ef3e2f52c71077099ac816eca770d9de20b8c3d62f0fe5b3744268e0e

module in two source directories:
modules req.json
Tv.Step has sources at both <tmp>/lean/Tv/Step.lean and <tmp>/lean/tv/Tv/Step.lean
"#]]
        );
    }

    /// The workspace's run imports are for the solidity-lean pin and well formed; another pin, or a
    /// digest that is not a SHA-256, is refused.
    #[test]
    fn run_imports_are_for_the_pin() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pin = crate::pins::parse_rev(
            &util::read_to_string(&root.join(crate::pins::REV_PATH)).unwrap(),
        )
        .unwrap();
        let path = root.join(RUN_IMPORTS_PATH);
        let imports = RunImports::read(&path, &pin).unwrap();
        assert!(imports.modules.contains_key("Certify.Data.Lowering"));
        let other = RunImports::read(&path, "0000").unwrap_err().to_string();
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("run_imports.json");
        util::write(&bad, r#"{"pin": "p", "modules": {"Lib.Base": "00"}}"#).unwrap();
        let digest = RunImports::read(&bad, "p").unwrap_err().to_string();
        util::write(&bad, r#"{"pin": "p", "modules": {"Lib/Base": "00"}}"#).unwrap();
        let name = RunImports::read(&bad, "p").unwrap_err().to_string();
        assert_data_eq!(
            format!("{other}\n{digest}\n{name}")
                .replace(dir.path().to_str().unwrap(), "<tmp>")
                .replace(root.to_str().unwrap(), "<root>")
                .replace(&pin, "<pin>"),
            str![[r#"
<root>/tools/certify/run_imports.json is for solidity-lean <pin>, not the pin 0000
<tmp>/run_imports.json: the digest of Lib.Base is not a SHA-256
<tmp>/run_imports.json: Lib/Base is not a module name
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
