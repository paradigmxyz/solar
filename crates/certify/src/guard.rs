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
    path::{Path, PathBuf},
};

/// Where the Lean side keeps the negative controls' expected classes, in the pinned checkout.
pub const NEGATIVES_TABLE: &str = "Certify/Negative/table.json";

/// The caveat of a run with `--no-negatives`, in `scripts/certify`'s words.
pub const NEGATIVES_SKIPPED: &str = "negative tests skipped";

/// The caveat of a run whose checkout has no expected-class table.
pub fn no_table_caveat() -> String {
    format!(
        "negatives: no expected-class table at {NEGATIVES_TABLE} in the solidity-lean checkout; no negative controls ran"
    )
}

/// `CERTIFY_CLEAN_BUILD=1`: removes every build directory of the checkout and its path
/// dependencies (outside `.lake/packages`, whose git-pinned packages stay trusted by directory),
/// lake's configuration cache and the driver's own files in `.lake` but the runs' directories
/// ([`crate::run::RUNS_DIR`], the run's own export and request among them), so every module of the
/// package is compiled again from its source. A link among them is removed, not followed.
pub fn clean_build(lean_dir: &Path) -> Result<()> {
    fn walk(dir: &Path, packages: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
        let entries = std::fs::read_dir(dir)
            .map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
            let path = entry.path();
            let ty = entry.file_type().map_err(|e| Error::io("reading a file type", e))?;
            if !ty.is_dir() || path == packages {
                continue;
            }
            if path.ends_with(".lake/build") {
                found.push(path);
            } else {
                walk(&path, packages, found)?;
            }
        }
        Ok(())
    }
    let lake = lean_dir.join(".lake");
    let mut doomed = Vec::new();
    walk(lean_dir, &lake.join("packages"), &mut doomed).map_err(|e| {
        Error::refused(format!(
            "cannot remove the build directories of {}: {e}",
            lean_dir.display()
        ))
    })?;
    // The package's own build and lake's configuration cache by name, as `rm -rf` does: a link
    // there (which the walk does not enter) is removed, never followed.
    doomed.extend([lake.join("build"), lake.join("config")]);
    let runs = lean_dir.join(crate::run::RUNS_DIR);
    if let Ok(entries) = std::fs::read_dir(&lake) {
        doomed.extend(entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| {
            *p != runs && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("certify"))
        }));
    }
    for path in doomed {
        let removed = match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        match removed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::refused(format!("cannot remove {}: {e}", path.display()))),
        }
    }
    util::create_dir(&lake.join("build"))
}

/// A [`Lean`] whose builds can run each module under its own command prefix.
pub trait StepLean: Lean {
    /// Sets the prefix of the next builds.
    fn set_build_prefix(&mut self, prefix: Vec<String>);

    /// Refuses when what the checker runs changed since it was frozen (the builds are over).
    fn check_frozen(&mut self) -> Result<()> {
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
    let check_final = lean.check_final(request, &modules)?;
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
}

impl Control {
    /// Whether Lean refused the mutant with the expected class.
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

/// The modules a `modules` report plans, in order: the `module` of each entry of its `plan`
/// probe (`[{module, path, part}]`), each of which writes `<module>.report.json` in the run's
/// directory.
pub fn planned_modules(report: &LeanReport) -> Result<Vec<String>> {
    let refuse = |why: &str| Error::refused(format!("the plan of {} {why}", report.module));
    let plan = report
        .probes
        .get("plan")
        .ok_or_else(|| refuse("is missing (no plan probe)"))?
        .as_array()
        .ok_or_else(|| refuse("is not a list"))?;
    plan.iter()
        .map(|entry| {
            let module = entry.get("module").and_then(|m| m.as_str()).unwrap_or_default();
            if !lake::is_module_name(module) {
                return Err(refuse(&format!("holds {entry}, not a part with a module name")));
            }
            Ok(module.to_string())
        })
        .collect()
}

/// Where the part `module` writes its report: `<module>.report.json` in the run's directory
/// `dir`.
pub fn part_report(dir: &Path, module: &str) -> PathBuf {
    dir.join(format!("{module}.report.json"))
}

/// Where the final check writes its report: `check_final.json` in the run's directory `dir`.
pub fn check_final_report(dir: &Path) -> PathBuf {
    dir.join("check_final.json")
}

/// The classes of the refusals a control's Lean steps wrote in the run's directory `dir`: each
/// planned module's report, then the final check's, in order and each class once; none when none
/// of them wrote a report.
pub fn control_classes(dir: &Path, plan: &[String]) -> Option<Vec<String>> {
    let reports: Vec<LeanReport> = plan
        .iter()
        .map(|m| part_report(dir, m))
        .chain([check_final_report(dir)])
        .filter_map(|p| LeanReport::read(&util::read_to_string(&p).ok()?).ok())
        .collect();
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

/// Runs each mutant through Lean (its modules, then their builds, whose failure is expected, and
/// the final check when every module built) and reads the classes from the reports its parts and
/// the final check wrote ([`control_classes`]), never from the modules step's own report, which
/// only plans. The reports an earlier run or control left there are removed first.
pub fn run_controls(
    lean: &mut dyn StepLean,
    mutants: &[(PathBuf, CertifyRequest)],
    prefix: &dyn Fn(&str) -> Vec<String>,
) -> Vec<Control> {
    mutants
        .iter()
        .map(|(path, request)| {
            let negative = request.negative.clone().expect("a mutant carries its control");
            let dir = path.parent().unwrap_or(Path::new(""));
            let got = (|| -> Option<Vec<String>> {
                let modules = lean.modules(path).ok()?;
                let plan = planned_modules(&modules).ok()?;
                for stale in
                    plan.iter().map(|m| part_report(dir, m)).chain([check_final_report(dir)])
                {
                    if stale.exists() {
                        std::fs::remove_file(&stale).ok()?;
                    }
                }
                let mut built = false;
                if let Ok(list) = lake::module_list(&modules) {
                    built = true;
                    for module in &list {
                        lean.set_build_prefix(prefix(&format!(
                            "negative-{}-{module}",
                            negative.id
                        )));
                        if lean.build(std::slice::from_ref(module)).is_err() {
                            built = false;
                            break;
                        }
                    }
                    lean.set_build_prefix(Vec::new());
                }
                if built {
                    // Every part accepted the mutant: the final check may still refuse it.
                    let _ = lean.check_final(path, &modules);
                }
                control_classes(dir, &plan)
            })();
            Control { id: negative.id, expected: negative.expected_class, got }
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
        };
        let lines = [
            c(Some(&["mismatch"])).line(),
            c(Some(&[])).line(),
            c(Some(&["timeout"])).line(),
            c(None).line(),
        ];
        assert!(c(Some(&["mismatch"])).passed() && !c(Some(&["timeout"])).passed());
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
negative evm-add-sub: refused as mismatch
negative evm-add-sub: NOT refused (expected mismatch)
negative evm-add-sub: refused as timeout (expected mismatch)
negative evm-add-sub: Lean wrote no report (expected mismatch)
"#]]
        );
        let mut report: LeanReport = fixture("lean_report.json");
        report.theorems[0].status = TheoremStatus::Failed;
        report.theorems[0].class = Some("mismatch".into());
        assert_eq!(refused_classes(&report), ["mismatch"]);
    }

    #[test]
    fn controls_read_the_parts_reports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("certify_request.evm-add-sub.json");
        let mut request: CertifyRequest = fixture("certify_request.json");
        request.negative = Some(solar_certify_schema::request::Negative {
            id: "evm-add-sub".into(),
            expected_class: "mismatch".into(),
        });
        let report = |module: &str, class: Option<&str>| {
            let mut r: LeanReport = fixture("lean_report.json");
            r.module = module.into();
            r.theorems.truncate(1);
            if let Some(class) = class {
                r.theorems[0].status = TheoremStatus::Refused;
                r.theorems[0].class = Some(class.into());
            } else {
                r.theorems[0].status = TheoremStatus::Checked;
            }
            r
        };
        // The modules step plans two parts; its own report holds no refusal.
        let mut modules = report("x", None);
        modules.theorems.clear();
        modules.probes.insert("modules".into(), serde_json::json!(["x.Source", "x.Shape"]));
        modules.probes.insert(
            "plan".into(),
            serde_json::json!([
                {"module": "x.Source", "path": "Certified/x/Source.lean", "part": "source"},
                {"module": "x.Shape", "path": "Certified/x/Shape.lean", "part": "shape"},
            ]),
        );
        let mut lean = lake::ScriptedLean {
            modules: Some(modules),
            failing_module: Some("x.Shape".into()),
            check_final: Some(report("x.Final", Some("statement"))),
            report_dir: Some(dir.path().to_path_buf()),
            ..Default::default()
        };
        lean.parts.insert("x.Source".into(), report("x.Source", None));
        lean.parts.insert("x.Shape".into(), report("x.Shape", Some("mismatch")));
        // A report an earlier run left is not this control's.
        util::write(
            &part_report(dir.path(), "x.Source"),
            report("x.Source", Some("stale")).write(),
        )
        .unwrap();
        let mutants = vec![(path, request)];
        let prefix = |_: &str| Vec::new();
        let refused = run_controls(&mut lean, &mutants, &prefix);
        // The parts accept the mutant, so the final check's refusal is the one read.
        lean.failing_module = None;
        lean.parts.insert("x.Shape".into(), report("x.Shape", None));
        let late = run_controls(&mut lean, &mutants, &prefix);
        assert_data_eq!(
            format!("{}\n{}\n{}", refused[0].line(), late[0].line(), lean.calls.join("\n")),
            str![[r#"
negative evm-add-sub: refused as mismatch
negative evm-add-sub: refused as statement (expected mismatch)
modules [..]/certify_request.evm-add-sub.json
build x.Source
build x.Shape
modules [..]/certify_request.evm-add-sub.json
build x.Source
build x.Shape
check-final [..]/certify_request.evm-add-sub.json
"#]]
        );
    }

    #[test]
    fn clean_build_removes_builds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in [
            ".lake/build/lib",
            ".lake/config",
            ".lake/certify-guard",
            ".lake/certify-runs/x_00000000",
            ".lake/packages/mathlib/.lake/build",
            "vendor/evm/.lake/build",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join(".lake/certify-x.log"), "").unwrap();
        clean_build(root).unwrap();
        let mut left: Vec<String> = Vec::new();
        for d in [
            ".lake/build",
            ".lake/build/lib",
            ".lake/config",
            ".lake/certify-guard",
            ".lake/certify-x.log",
            ".lake/certify-runs/x_00000000",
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
.lake/certify-guard: false
.lake/certify-x.log: false
.lake/certify-runs/x_00000000: true
.lake/packages/mathlib/.lake/build: true
vendor/evm/.lake/build: false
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
        std::os::unix::fs::symlink(&cache, root.join(".lake/certify-link")).unwrap();
        clean_build(&root).unwrap();
        let build = root.join(".lake/build");
        let meta = std::fs::symlink_metadata(&build).unwrap();
        assert!(meta.is_dir() && !meta.file_type().is_symlink());
        assert_eq!(std::fs::read_dir(&build).unwrap().count(), 0);
        assert!(std::fs::symlink_metadata(root.join(".lake/certify-link")).is_err());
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
