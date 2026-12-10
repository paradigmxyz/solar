//! The binding gate's tests: every check and control against committed exports of the
//! exporter's solar (`tests/fixtures/bind/exports`), with a fake Lean.

use super::{testing::*, *};
use snapbox::{assert_data_eq, file, str};
use solar_certify_schema::{
    binding::{AllowedPatch, Base, ExpectedCompiler},
    manifest::SourceFile,
};
use std::process::Command;

/// The commit and binary the committed exports record.
const COMMIT: &str = "8756afb9f8ddaaf6ceca2209b6e7bafcbe021c98";
const BINARY: &str = "c0d964b4ff8084e04e31351dedf7d6bad5a6c73e612d9cd1f1799e33286371de";
const SOURCES: [&str; 3] = ["Counter.sol", "Input.mir", "Unsupported.sol"];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bind")
}

fn sha(s: &str) -> Sha256 {
    s.parse().unwrap()
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=certify", "-c", "user.email=certify@localhost"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A scratch directory with the sources, a checkout of a base and one patch, and an inventory.
struct Scratch {
    tmp: tempfile::TempDir,
    base: String,
    patch: String,
}

impl Scratch {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        for s in SOURCES {
            std::fs::create_dir_all(tmp.path().join("inputs")).unwrap();
            std::fs::copy(fixtures().join(s), tmp.path().join("inputs").join(s)).unwrap();
        }
        let checkout = tmp.path().join("checkout");
        std::fs::create_dir(&checkout).unwrap();
        git(&checkout, &["init", "-q"]);
        git(&checkout, &["commit", "-q", "--allow-empty", "-m", "base"]);
        let base = git(&checkout, &["rev-parse", "HEAD"]);
        git(&checkout, &["commit", "-q", "--allow-empty", "-m", "patch"]);
        let patch = git(&checkout, &["rev-parse", "HEAD"]);
        Self { tmp, base, patch }
    }

    fn root(&self) -> &Path {
        self.tmp.path()
    }

    fn checkout(&self) -> PathBuf {
        self.root().join("checkout")
    }

    fn inventory(&self) -> BindingInventory {
        let job = |id: &str, source: &str, input, contract: &str, options: &[&str], expect| {
            let sha = util::sha256_file(&fixtures().join(source)).unwrap();
            let mut job = Job {
                id: id.into(),
                source: source.into(),
                source_sha256: sha,
                input,
                contract: contract.into(),
                options: strings(options),
                expect,
                source_closure_sha256: None,
                sources: vec![SourceFile { path: source.into(), sha256: sha }],
            };
            job.source_closure_sha256 = job_closure(&job).ok();
            job
        };
        let pair = |id: &str, job: &str, pass: &str, previous: &str, file: &str| Pair {
            id: id.into(),
            job: job.into(),
            pass: pass.into(),
            pass_run: 0,
            previous: previous.into(),
            file: file.into(),
            module: format!("Bind.{id}"),
            theorem: format!("Bind.{id}.binds"),
        };
        BindingInventory {
            bases: vec![Base { repository: "paradigmxyz/solar".into(), commit: self.base.clone() }],
            allowed_patches: vec![AllowedPatch {
                repository: "paradigmxyz/solar".into(),
                commit: self.patch.clone(),
                title: "patch".into(),
            }],
            compiler: ExpectedCompiler { commit: COMMIT.into(), binary_sha256: sha(BINARY) },
            checker: fake_checker(COMMIT),
            jobs: vec![
                job(
                    "counter",
                    "Counter.sol",
                    InputKind::Sol,
                    "Counter",
                    &["-Ogas", "--evm-version", "osaka"],
                    Expect::Compiles,
                ),
                job("input", "Input.mir", InputKind::Mir, "Input", &[], Expect::Compiles),
                job(
                    "unsupported",
                    "Unsupported.sol",
                    InputKind::Sol,
                    "LeanStagesLibrary",
                    &[],
                    Expect::Fails,
                ),
            ],
            pairs: vec![
                pair("counter-schedule", "counter", "stack-schedule", "Stage0.json", "Sched.json"),
                pair("counter-evm1", "counter", "cfg-simplify-early", "Sched.json", "Evm1.json"),
                pair("input-prepare", "input", "backend-prepare", "Stage0.json", "Mir1.json"),
            ],
        }
    }

    fn write(&self, inventory: BindingInventory) -> PathBuf {
        let path = self.root().join("inputs/inventory.json");
        util::write(&path, inventory.write()).unwrap();
        path
    }

    fn options(&self, inventory: BindingInventory) -> Options {
        let inventory = self.write(inventory);
        Options {
            inventory_sha256: util::sha256_file(&inventory).unwrap(),
            inventory,
            report: self.root().join("report.json"),
            checkout: self.checkout(),
            work: self.root().join("work"),
            runs: 2,
            jobs: 1,
            control: None,
            unadmitted: None,
        }
    }

    /// Runs the gate on `inventory` with the committed exports, `edit` applied to each, and the
    /// fake Lean with `lean` applied to each report.
    fn run(
        &self,
        inventory: BindingInventory,
        edit: impl Fn(&Job, &Path) + Send + Sync + 'static,
        lean: Option<ReportEdit>,
    ) -> Bound {
        let compile = compiler(edit);
        let fake = lean.map(|edit| FakeLean { edit, ..FakeLean::new() });
        let bound = bind(
            &self.options(inventory),
            &compile,
            fake.as_ref().map(|l| l as &dyn PairLean),
            &|| Ok(Vec::new()),
        )
        .unwrap();
        let written =
            BindingReport::read(&util::read_to_string(&self.root().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(written, bound.report);
        assert_eq!(bound.report.ok, bound.why.is_empty());
        assert_eq!(bound.report.exit, i32::from(!bound.report.ok));
        bound
    }

    fn run_plain(&self, inventory: BindingInventory) -> Bound {
        self.run(inventory, |_, _| {}, Some(FakeLean::new().edit))
    }
}

fn compiler(edit: impl Fn(&Job, &Path) + Send + Sync + 'static) -> FixtureCompiler {
    FixtureCompiler {
        exports: fixtures().join("exports"),
        sha256: sha(BINARY),
        edit: Box::new(edit),
        units: Mutex::default(),
    }
}

/// Edits a job's `stages.json`.
fn edit_manifest(dir: &Path, edit: impl FnOnce(&mut StageManifest)) {
    let path = dir.join("stages.json");
    let mut manifest = StageManifest::read(&util::read_to_string(&path).unwrap()).unwrap();
    edit(&mut manifest);
    util::write(&path, manifest.write()).unwrap();
}

fn job_why<'a>(bound: &'a Bound, job: &str) -> &'a [String] {
    &bound.report.jobs.iter().find(|j| j.job == job).unwrap().why
}

fn pair_why<'a>(bound: &'a Bound, pair: &str) -> &'a [String] {
    &bound.report.pairs.iter().find(|p| p.pair == pair).unwrap().why
}

fn assert_refused(bound: &Bound, why: &[String], marker: &str) {
    assert!(!bound.report.ok, "the gate passed");
    assert_eq!(bound.report.exit, 1);
    assert!(why.iter().any(|w| w.contains(marker)), "no {marker:?} in {why:#?}");
}

#[test]
fn passes_and_refuses_every_control() {
    let s = Scratch::new();
    let bound = s.run_plain(s.inventory());
    assert!(bound.why.is_empty(), "{:#?}", bound.why);
    assert_eq!(bound.report.controls.len(), Control::ALL.len());
    for c in &bound.report.controls {
        assert!(c.refused, "{} was not refused: {:#?}", c.control, c.why);
    }
    for p in &bound.report.pairs {
        assert!(p.fresh_imports);
        assert_eq!(p.imports.len(), 2);
    }
    let unsupported = &bound.report.jobs[2];
    assert!(unsupported.exit != 0 && unsupported.leftovers.is_empty());
    // NOTE: the scratch directory and the generated commits differ between runs.
    let root = s.root().canonicalize().unwrap().display().to_string();
    let mut text = bound.report.clone().write();
    // NOTE: a Lean report names the files it read by their paths in the scratch directory.
    for p in &bound.report.pairs {
        text = text.replace(&p.lean_report_sha256.unwrap().to_string(), "[LEAN_REPORT]");
    }
    let text = text
        .replace(&root, "[ROOT]")
        .replace(s.root().to_str().unwrap(), "[ROOT]")
        .replace(&s.base, "[BASE]")
        .replace(&s.patch, "[PATCH]")
        .replace(&bound.report.inventory_sha256.to_string(), "[INVENTORY]");
    assert_data_eq!(text, file!["../../tests/fixtures/bind/report.json"]);
}

#[test]
fn chain_digests() {
    assert_data_eq!(
        options_sha256(&strings(&["-Ogas", "--evm-version", "osaka"])).to_string(),
        str!["e8dcb59d1d2c9325d924f23afb16523ebcef2750f7fa447cf67b494f81a9038c"]
    );
    assert_eq!(options_sha256(&[]), util::sha256(b""));
    let s = Scratch::new();
    let bound = s.run_plain(s.inventory());
    let chain = bound.report.jobs[0].chain.as_ref().unwrap();
    assert_eq!(chain.compiler_commit, COMMIT);
    assert_eq!(chain.compiler_sha256, sha(BINARY));
    assert!(chain.compiler_tree_clean);
    assert_eq!(chain.options_sha256, options_sha256(&s.inventory().jobs[0].options));
    let files: Vec<&str> = chain.stages.iter().map(|d| d.file.as_str()).collect();
    assert_eq!(files, ["Stage0.json", "Sched.json", "Evm1.json", "Evm2.json"]);
    let manifest = fixtures().join("exports/counter/gen/Counter/stages.json");
    assert_eq!(chain.stage_manifest_sha256, util::sha256_file(&manifest).unwrap());
    // The chain's closure is the one the export observed.
    assert_eq!(chain.sources, s.inventory().jobs[0].sources);
    assert_eq!(chain.source_closure_sha256, s.inventory().jobs[0].source_closure_sha256);
}

/// A declared input that disagrees with the source's own kind is refused, whichever way.
#[test]
fn refuses_a_declared_input_the_source_contradicts() {
    let s = Scratch::new();
    let inventory = s.inventory();
    for (index, export) in [(0, "counter/gen/Counter"), (1, "input/gen/Input")] {
        let mut job = inventory.jobs[index].clone();
        job.input = match job.input {
            InputKind::Sol => InputKind::Mir,
            InputKind::Mir => InputKind::Sol,
        };
        let dir = fixtures().join("exports").join(export);
        let why = check_export(&job, &fixtures(), &dir, &inventory, sha(BINARY)).err().unwrap();
        assert!(why.iter().any(|w| w.contains("but its source")), "{why:#?}");
        assert!(!why.iter().any(|w| w.starts_with("Stage0 mislabelled")), "{why:#?}");
    }
    let mut job = inventory.jobs[0].clone();
    job.input = InputKind::Mir;
    assert!(
        validate(&BindingInventory { jobs: vec![job], ..inventory }, &fixtures())
            .iter()
            .any(|w| w.contains("is not a .mir file"))
    );
}

#[test]
fn names() {
    for name in [
        "Stage0.json",
        "Mir3.lean",
        "Sched.json",
        "Evm12.json",
        "stages.json",
        "manifest.json",
        "Manifest.lean",
        "Bytecode.lean",
        "Schedule.json",
        "stage_schedule.json",
        ".staging",
        ".pending",
    ] {
        assert!(is_bindable(name), "{name}");
    }
    for name in ["gen", "Counter", "notes.txt", "Mir3.txt", "stage.bin"] {
        assert!(!is_bindable(name), "{name}");
    }
    for name in ["Stage0.json", "Sched.json", "Mir1.json", "Evm22.json"] {
        assert!(is_stage_document(name), "{name}");
    }
    for name in ["Stage1.json", "Mir.json", "Evm1.lean", "stages.json", "Mirx.json"] {
        assert!(!is_stage_document(name), "{name}");
    }
}

/// Each edit of a compiled export, and the reason the gate must give.
#[test]
fn refuses_each_export_edit() {
    type Edit = Box<dyn Fn(&Path) + Send + Sync>;
    let cases: Vec<(&str, &str, Edit, &str)> = vec![
        (
            "counter",
            "extra document",
            Box::new(|d| util::write(&d.join("Mir7.json"), "{}").unwrap()),
            "extra stage document Mir7.json",
        ),
        (
            "counter",
            "missing document",
            Box::new(|d| std::fs::remove_file(d.join("Evm2.json")).unwrap()),
            "missing stage document Evm2.json",
        ),
        (
            "counter",
            "unexpected file",
            Box::new(|d| util::write(&d.join("notes.txt"), "").unwrap()),
            "unexpected file notes.txt",
        ),
        (
            "counter",
            "pending directory",
            Box::new(|d| util::create_dir(&d.join(".pending")).unwrap()),
            "unexpected directory .pending",
        ),
        (
            "counter",
            "edited document",
            Box::new(|d| {
                let mut b = util::read(&d.join("Sched.json")).unwrap();
                b.push(b'\n');
                util::write(&d.join("Sched.json"), b).unwrap();
            }),
            "Sched.json has SHA-256",
        ),
        (
            "counter",
            "edited Lean file",
            Box::new(|d| util::write(&d.join("Evm1.lean"), "-- other").unwrap()),
            "Evm1.lean (SHA-256",
        ),
        (
            "counter",
            "missing Lean file",
            Box::new(|d| std::fs::remove_file(d.join("Evm1.lean")).unwrap()),
            "missing Lean file Evm1.lean",
        ),
        (
            "counter",
            "broken chain",
            Box::new(|d| edit_manifest(d, |m| m.stages[2].previous = Some("Stage0.json".into()))),
            "Evm1.json follows Some(\"Stage0.json\"), not Sched.json",
        ),
        (
            "counter",
            "Stage0 with a previous stage",
            Box::new(|d| edit_manifest(d, |m| m.stages[0].previous = Some("Sched.json".into()))),
            "Stage0 mislabelled",
        ),
        (
            "counter",
            "Solidity Stage0 as input",
            Box::new(|d| edit_manifest(d, |m| m.stages[0].pass = "input".into())),
            "Stage0 mislabelled: a Solidity input",
        ),
        (
            "input",
            "MIR Stage0 not input",
            Box::new(|d| edit_manifest(d, |m| m.stages[0].pass = "lower-evm-shaped".into())),
            "Stage0 mislabelled: a MIR input",
        ),
        (
            "counter",
            "other commit",
            Box::new(|d| edit_manifest(d, |m| m.compiler.commit = Some("1".repeat(40)))),
            "compiler commit",
        ),
        (
            "counter",
            "no commit",
            Box::new(|d| edit_manifest(d, |m| m.compiler.commit = None)),
            "compiler commit None",
        ),
        (
            "counter",
            "other binary",
            Box::new(|d| edit_manifest(d, |m| m.compiler.binary_sha256 = sha(&"2".repeat(64)))),
            "is not the binary that ran",
        ),
        (
            "counter",
            "dirty tree",
            Box::new(|d| edit_manifest(d, |m| m.compiler.tree_clean = false)),
            "clean tree",
        ),
        (
            "counter",
            "bytecode digest",
            Box::new(|d| edit_manifest(d, |m| m.bytecode.sha256 = sha(&"3".repeat(64)))),
            "bytecode's SHA-256",
        ),
        (
            "counter",
            "other source",
            Box::new(|d| edit_manifest(d, |m| m.sources[0].sha256 = sha(&"4".repeat(64)))),
            "which the job's closure does not list",
        ),
        (
            "counter",
            "duplicate stage",
            Box::new(|d| {
                edit_manifest(d, |m| {
                    let s = m.stages[1].clone();
                    m.stages.push(s)
                })
            }),
            "lists a stage document twice",
        ),
        (
            "counter",
            "no stage manifest",
            Box::new(|d| std::fs::remove_file(d.join("stages.json")).unwrap()),
            "no stages.json",
        ),
    ];
    for (job, what, edit, marker) in cases {
        let s = Scratch::new();
        let target = job.to_string();
        let bound = s.run(
            s.inventory(),
            move |j, d| {
                if j.id == target {
                    edit(d)
                }
            },
            Some(FakeLean::new().edit),
        );
        let why = job_why(&bound, job);
        assert!(why.iter().any(|w| w.contains(marker)), "{what}: no {marker:?} in {why:#?}");
        assert!(!bound.report.ok && bound.report.exit == 1, "{what}");
        // A pair of a refused job fails too: it has no checked export.
        for p in bound
            .report
            .pairs
            .iter()
            .filter(|p| s.inventory().pairs.iter().any(|q| q.id == p.pair && q.job == job))
        {
            assert_eq!(p.outcome, Outcome::Fail, "{what}: {}", p.pair);
        }
    }
}

#[test]
fn refuses_a_changed_source() {
    let s = Scratch::new();
    let inventory = s.inventory();
    util::write(&s.root().join("inputs/Counter.sol"), "contract Other {}").unwrap();
    let bound = s.run_plain(inventory);
    assert_refused(&bound, job_why(&bound, "counter"), "closure file Counter.sol has SHA-256");
    assert_eq!(bound.report.jobs[0].exit, -1, "the source is checked before the compile");
}

/// A source changed after the job copied and hashed its closure has no effect: every run
/// compiles the copy.
#[test]
fn compiles_the_hashed_copy_of_a_source() {
    let s = Scratch::new();
    let original = s.root().join("inputs/Counter.sol");
    let changed = original.clone();
    let bound = s.run(
        s.inventory(),
        move |_, _| util::write(&changed, "contract Other {}").unwrap(),
        Some(FakeLean::new().edit),
    );
    assert_eq!(util::read_to_string(&original).unwrap(), "contract Other {}");
    let job = bound.report.jobs.iter().find(|j| j.job == "counter").unwrap();
    assert!(job.why.is_empty(), "{:?}", job.why);
    assert_eq!(job.chain.as_ref().unwrap().source_sha256, s.inventory().jobs[0].source_sha256);
}

/// The binary a run executes is its read-only snapshot, so a binary swapped after it was hashed
/// is never run.
#[test]
fn runs_the_snapshot_of_a_swapped_binary() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    let binary = s.root().join("solar-built");
    util::write(&binary, "first").unwrap();
    let runner = StepRunner {
        cgroup_parent: None,
        memory_mb: 0,
        admission_dir: s.root().join("admission"),
        sandbox: false,
        roots: Roots::system(),
    };
    let store = Store::new(&s.root().join("work.store")).unwrap();
    let solar = Solar::snapshot(&binary, &store, runner.clone()).unwrap();
    util::write(&binary, "swapped").unwrap();
    assert_eq!(solar.exe.path(), store.root().join("solar"));
    assert_eq!(util::read(solar.exe.path()).unwrap(), b"first");
    assert_eq!(solar.sha256, util::sha256(b"first"));
    assert_eq!(std::fs::metadata(solar.exe.path()).unwrap().permissions().mode() & 0o777, 0o555);
    assert_eq!(std::fs::metadata(store.root()).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(Solar::snapshot(&binary, &store, runner).is_err(), "the entry must be new");
}

#[test]
fn refuses_an_executable_changed_during_a_run() {
    let path = Path::new("/wp/.lake/build/bin/wpgate");
    let (a, b) = (util::sha256(b"a"), util::sha256(b"b"));
    assert!(executable_unchanged(path, Some(a), Some(a)).is_ok());
    assert!(executable_unchanged(path, None, Some(a)).is_ok());
    assert!(executable_unchanged(path, Some(a), Some(b)).is_err());
    assert!(executable_unchanged(path, Some(a), None).is_err());
}

#[test]
fn refuses_a_failing_job_that_compiles() {
    let s = Scratch::new();
    let mut inventory = s.inventory();
    inventory.jobs[1].expect = Expect::Fails;
    inventory.pairs.retain(|p| p.job != "input");
    let bound = s.run_plain(inventory);
    let why = job_why(&bound, "input");
    assert_refused(&bound, why, "expected to fail");
    assert_refused(
        &bound,
        why,
        "left bindable files: gen/Input/Bytecode.lean, gen/Input/Evm1.json",
    );
}

#[test]
fn refuses_a_failing_compile_that_leaves_files() {
    let s = Scratch::new();
    let compile = FixtureCompiler {
        exports: s.root().join("none"),
        sha256: sha(BINARY),
        edit: Box::new(|_, _| {}),
        units: Mutex::default(),
    };
    let inventory = s.inventory();
    let job = &inventory.jobs[2];
    let dir = s.root().join("inputs");
    for leftover in [
        "gen/.staging/LeanStagesLibrary/Stage0.lean",
        "gen/LeanStagesLibrary/.pending/x",
        "gen/LeanStagesLibrary/stages.json",
        "Manifest.json",
    ] {
        struct Leave(&'static str);
        impl Hooks for Leave {
            fn after_compile(&self, _: &Job, out: &Path, exit: i32) -> Result<i32> {
                util::write(&out.join(self.0), "")?;
                Ok(exit)
            }
        }
        let hooks = Leave(leftover);
        let work = s.root().join(format!("work-{}", leftover.len()));
        let gate = Gate {
            compile: &compile,
            lean: None,
            hooks: &hooks,
            control: "main",
            runs: 1,
            jobs: 1,
            caught: Mutex::default(),
        };
        let checked = gate
            .check(
                &BindingInventory { jobs: vec![job.clone()], pairs: vec![], ..inventory.clone() },
                &dir,
                &work,
            )
            .unwrap();
        assert_eq!(checked.jobs[0].outcome, Outcome::Fail, "{leftover}");
        assert!(checked.jobs[0].why[0].contains("left bindable files"), "{leftover}");
    }
}

#[test]
fn refuses_each_pair_edit() {
    type PairEdit = Box<dyn Fn(&mut Pair)>;
    let cases: Vec<(&str, PairEdit, &str)> = vec![
        (
            "other pass",
            Box::new(|p| p.pass = "dce".into()),
            "is pass `stack-schedule` run 0, the pair says `dce` run 0",
        ),
        ("other run", Box::new(|p| p.pass_run = 1), "the pair says `stack-schedule` run 1"),
        (
            "not adjacent",
            Box::new(|p| p.file = "Evm1.json".into()),
            "Evm1.json follows Some(\"Sched.json\"), not Stage0.json",
        ),
        (
            "unknown stage",
            Box::new(|p| p.file = "Mir5.json".into()),
            "Mir5.json is not a stage of job `counter`",
        ),
    ];
    for (what, edit, marker) in cases {
        let s = Scratch::new();
        let mut inventory = s.inventory();
        edit(&mut inventory.pairs[0]);
        let bound = s.run_plain(inventory);
        assert_refused(&bound, pair_why(&bound, "counter-schedule"), marker);
        let _ = what;
    }
}

#[test]
fn refuses_each_lean_answer() {
    let cases: Vec<(&str, ReportEdit, &str)> = vec![
        (
            "failed",
            Box::new(|_, r| {
                r.theorems[0].status = TheoremStatus::Failed;
                Some(())
            }),
            "is Failed",
        ),
        (
            "refused",
            Box::new(|_, r| {
                r.theorems[0].status = TheoremStatus::Refused;
                Some(())
            }),
            "is Refused",
        ),
        (
            "axiom",
            Box::new(|_, r| {
                r.theorems[0].axioms.push("sorryAx".into());
                Some(())
            }),
            "rests on axiom sorryAx",
        ),
        (
            "no theorem",
            Box::new(|_, r| {
                r.theorems.clear();
                Some(())
            }),
            "has no theorem",
        ),
        (
            "other module",
            Box::new(|_, r| {
                r.module = "Other".into();
                Some(())
            }),
            "of module Other",
        ),
        (
            "no imports",
            Box::new(|_, r| {
                r.probes.clear();
                Some(())
            }),
            "no imports probe",
        ),
        (
            "bad imports",
            Box::new(|_, r| {
                r.probes.insert("imports".into(), serde_json::json!(3));
                Some(())
            }),
            "imports probe:",
        ),
        (
            "import digest",
            Box::new(|_, r| {
                r.probes.get_mut("imports").unwrap()[0]["sha256"] =
                    serde_json::json!("6".repeat(64));
                Some(())
            }),
            "differs from the export",
        ),
        (
            "one import",
            Box::new(|_, r| {
                r.probes.get_mut("imports").unwrap().as_array_mut().unwrap().pop();
                Some(())
            }),
            "Lean did not import",
        ),
        (
            "outside import",
            Box::new(|q, r| {
                let other = q.report.with_file_name("Other.lean");
                util::write(&other, "x").unwrap();
                r.probes.get_mut("imports").unwrap().as_array_mut().unwrap().push(serde_json::json!({
                "path": other.display().to_string(), "sha256": util::sha256(b"x").to_string(),
            }));
                Some(())
            }),
            "imported Other.lean is not one of the export's Lean files",
        ),
        ("no report", Box::new(|_, _| None), "Lean wrote no lean_report"),
    ];
    for (what, edit, marker) in cases {
        let s = Scratch::new();
        let bound = s.run(s.inventory(), |_, _| {}, Some(edit));
        for p in &bound.report.pairs {
            assert!(p.why.iter().any(|w| w.contains(marker)), "{what}: {}: {:#?}", p.pair, p.why);
        }
        assert!(!bound.report.ok, "{what}");
    }
}

#[test]
fn refuses_without_lean() {
    let s = Scratch::new();
    let bound = s.run(s.inventory(), |_, _| {}, None);
    assert_refused(&bound, pair_why(&bound, "counter-evm1"), "no Lean check (--wp-dir) to run");
}

#[test]
fn refuses_each_inventory_edit() {
    type InventoryEdit = Box<dyn Fn(&mut BindingInventory)>;
    let cases: Vec<(&str, InventoryEdit, &str)> = vec![
        (
            "duplicate job",
            Box::new(|i| {
                let j = i.jobs[0].clone();
                i.jobs.push(j)
            }),
            "job id `counter` is not unique",
        ),
        (
            "duplicate pair",
            Box::new(|i| {
                let p = i.pairs[0].clone();
                i.pairs.push(p)
            }),
            "pair id `counter-schedule` is not unique",
        ),
        (
            "unknown job",
            Box::new(|i| i.pairs[0].job = "nobody".into()),
            "names unknown job `nobody`",
        ),
        ("failing job", Box::new(|i| i.pairs[0].job = "unsupported".into()), "which must fail"),
        (
            "escaping source",
            Box::new(|i| i.jobs[0].source = "../inputs/Counter.sol".into()),
            "escapes the inventory's directory",
        ),
        (
            "absolute source",
            Box::new(|i| i.jobs[0].source = "/etc/Counter.sol".into()),
            "escapes the inventory's directory",
        ),
        ("missing source", Box::new(|i| i.jobs[0].source = "Gone.sol".into()), "does not exist"),
        ("input kind", Box::new(|i| i.jobs[1].input = InputKind::Sol), "is not a .sol file"),
        ("bad contract", Box::new(|i| i.jobs[0].contract = "a b".into()), "is not an identifier"),
        ("bad id", Box::new(|i| i.jobs[0].id = "../x".into()), "is not a plain name"),
        ("bad commit", Box::new(|i| i.compiler.commit = "abc".into()), "`abc` is not a commit"),
        (
            "not a stage",
            Box::new(|i| i.pairs[0].file = "stages.json".into()),
            "is not a stage document",
        ),
        ("no base", Box::new(|i| i.bases.clear()), "names no base"),
    ];
    for (what, edit, marker) in cases {
        let s = Scratch::new();
        let mut inventory = s.inventory();
        edit(&mut inventory);
        let bound = s.run_plain(inventory);
        assert_refused(&bound, &bound.report.why, marker);
        assert!(bound.report.jobs.is_empty() && bound.report.controls.is_empty(), "{what}");
    }
    let s = Scratch::new();
    let path = s.root().join("inputs/inventory.json");
    util::write(&path, "{}").unwrap();
    let compile = compiler(|_, _| {});
    let opts = Options {
        inventory: path,
        inventory_sha256: util::sha256(b"not json"),
        ..s.options(s.inventory())
    };
    util::write(&opts.inventory, "not json").unwrap();
    let bound = bind(&opts, &compile, None, &|| Ok(Vec::new())).unwrap();
    assert!(
        !bound.report.ok && bound.report.why[0].starts_with("the inventory:"),
        "{:?}",
        bound.why
    );
    assert_eq!(bound.report.why, bound.why);
    assert_eq!(bound.report.inventory_sha256, util::sha256(b"not json"));
}

#[test]
fn checks_the_bases() {
    let s = Scratch::new();
    assert!(check_bases(&s.checkout(), &s.inventory()).is_empty());
    // A commit beyond the allowed patches.
    git(&s.checkout(), &["commit", "-q", "--allow-empty", "-m", "extra"]);
    let why = check_bases(&s.checkout(), &s.inventory());
    assert!(why[0].contains("is not a base plus exactly the allowed patches"), "{why:?}");
    let bound = s.run_plain(s.inventory());
    assert_refused(&bound, &bound.report.why, "is not a base plus exactly");
    // A patch missing, and patches out of order.
    let s = Scratch::new();
    let mut inventory = s.inventory();
    inventory.allowed_patches.clear();
    assert!(!check_bases(&s.checkout(), &inventory).is_empty());
    let mut inventory = s.inventory();
    let first = inventory.allowed_patches[0].clone();
    inventory.allowed_patches.insert(0, AllowedPatch { commit: s.base.clone(), ..first });
    assert!(!check_bases(&s.checkout(), &inventory).is_empty());
    // A base that is not an ancestor.
    let mut inventory = s.inventory();
    inventory.bases[0].commit = "7".repeat(40);
    let why = check_bases(&s.checkout(), &inventory);
    assert!(why[1].contains("HEAD's stored history is"), "{why:?}");
}

#[test]
fn refuses_rewritten_history() {
    // HEAD is the patch, a hidden commit and a listed one; a replacement or graft that makes the
    // listed commit's parent the patch hides the middle commit from `git rev-list`.
    let hidden_history = || {
        let s = Scratch::new();
        let checkout = s.checkout();
        git(&checkout, &["commit", "-q", "--allow-empty", "-m", "hidden"]);
        git(&checkout, &["commit", "-q", "--allow-empty", "-m", "listed"]);
        let listed = git(&checkout, &["rev-parse", "HEAD"]);
        let mut inventory = s.inventory();
        let patch = inventory.allowed_patches[0].clone();
        inventory.allowed_patches.push(AllowedPatch { commit: listed.clone(), ..patch });
        assert!(!check_bases(&checkout, &inventory).is_empty());
        (s, inventory, listed)
    };
    let (s, inventory, listed) = hidden_history();
    let checkout = s.checkout();
    git(&checkout, &["replace", "--graft", &listed, &s.patch]);
    let shown = git(&checkout, &["rev-list", "--reverse", &format!("{}..HEAD", s.base)]);
    assert_eq!(shown, format!("{}\n{listed}", s.patch));
    let why = check_bases(&checkout, &inventory);
    assert!(why.iter().any(|w| w.contains("replacement refs")), "{why:?}");
    let bound = s.run_plain(inventory);
    assert_refused(&bound, &bound.report.why, "replacement refs");

    let (s, inventory, listed) = hidden_history();
    let checkout = s.checkout();
    util::write(&checkout.join(".git/info/grafts"), format!("{listed} {}\n", s.patch)).unwrap();
    let why = check_bases(&checkout, &inventory);
    assert!(why.iter().any(|w| w.contains("grafts file")), "{why:?}");

    // A merge in the patches is refused even when its first parent chain matches.
    let s = Scratch::new();
    let checkout = s.checkout();
    git(&checkout, &["checkout", "-q", "-b", "side", &s.base]);
    git(&checkout, &["commit", "-q", "--allow-empty", "-m", "side"]);
    git(&checkout, &["checkout", "-q", "-"]);
    git(&checkout, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let merge = git(&checkout, &["rev-parse", "HEAD"]);
    let mut inventory = s.inventory();
    let patch = inventory.allowed_patches[0].clone();
    inventory.allowed_patches.push(AllowedPatch { commit: merge, ..patch });
    let why = check_bases(&checkout, &inventory);
    assert!(why.iter().any(|w| w.contains("has 2 parents, not one")), "{why:?}");
}

/// Stores the object of the commit `with` as the commit `id`: its loose object file replaces
/// `id`'s.
fn store_as(checkout: &Path, id: &str, with: &str) {
    let object = |c: &str| checkout.join(".git/objects").join(&c[..2]).join(&c[2..]);
    std::fs::remove_file(object(id)).unwrap();
    std::fs::copy(object(with), object(id)).unwrap();
}

#[test]
fn refuses_commit_objects_stored_under_other_ids() {
    // HEAD is the patch, a hidden commit and two listed ones; the first listed commit's object is
    // replaced by one that makes its parent the patch.
    let s = Scratch::new();
    let checkout = s.checkout();
    git(&checkout, &["commit", "-q", "--allow-empty", "-m", "hidden"]);
    git(&checkout, &["commit", "-q", "--allow-empty", "-m", "listed"]);
    let listed = git(&checkout, &["rev-parse", "HEAD"]);
    git(&checkout, &["commit", "-q", "--allow-empty", "-m", "top"]);
    let top = git(&checkout, &["rev-parse", "HEAD"]);
    let mut inventory = s.inventory();
    let patch = inventory.allowed_patches[0].clone();
    inventory.allowed_patches.push(AllowedPatch { commit: listed.clone(), ..patch.clone() });
    inventory.allowed_patches.push(AllowedPatch { commit: top, ..patch });
    assert!(!check_bases(&checkout, &inventory).is_empty());
    let tree = git(&checkout, &["rev-parse", "HEAD^{tree}"]);
    let forged = git(&checkout, &["commit-tree", &tree, "-p", &s.patch, "-m", "listed"]);
    store_as(&checkout, &listed, &forged);
    assert_eq!(
        git(&checkout, &["cat-file", "-p", &listed]),
        git(&checkout, &["cat-file", "-p", &forged])
    );
    let why = check_bases(&checkout, &inventory);
    let hashes = format!("the object stored as commit {listed} hashes to {forged}");
    assert!(why.iter().any(|w| w.contains(&hashes)), "{why:?}");
    let bound = s.run_plain(inventory);
    assert_refused(&bound, &bound.report.why, &hashes);

    // The base's own object, replaced by another commit's.
    let s = Scratch::new();
    let checkout = s.checkout();
    let tree = git(&checkout, &["rev-parse", "HEAD^{tree}"]);
    let other = git(&checkout, &["commit-tree", &tree, "-m", "another base"]);
    store_as(&checkout, &s.base, &other);
    let why = check_bases(&checkout, &s.inventory());
    let hashes = format!("the object stored as commit {} hashes to {other}", s.base);
    assert!(why.iter().any(|w| w.contains(&hashes)), "{why:?}");
}

#[test]
fn reports_omissions() {
    let s = Scratch::new();
    let inventory = s.inventory();
    let checked = Checked::default();
    let why = checked.failures(&inventory);
    assert!(why.iter().any(|w| w == "pair `counter-evm1` omitted: it has no result"), "{why:?}");
    assert!(why.iter().any(|w| w == "job `counter` omitted: it has no result"), "{why:?}");
}

#[test]
fn refuses_a_reused_run_directory() {
    let s = Scratch::new();
    util::create_dir(&s.root().join("work")).unwrap();
    let bound = s.run_plain(s.inventory());
    assert_refused(&bound, &bound.report.why, "already exists");
}

#[test]
fn reports_admission_failures() {
    let s = Scratch::new();
    let opts = s.options(s.inventory());
    let compile = compiler(|_, _| {});
    let bound = bind(&opts, &compile, None, &|| Err(Error::refused("no cgroup"))).unwrap();
    assert!(!bound.report.ok, "{:?}", bound.why);
    assert!(
        bound.report.why.iter().any(|w| w.starts_with("admission: ")),
        "{:?}",
        bound.report.why
    );
    assert!(bound.why.starts_with(&bound.report.why), "{:?}", bound.why);
}

#[test]
fn control_inventories() {
    let s = Scratch::new();
    let inventory = s.inventory();
    for control in Control::ALL {
        let edited = control.inventory(&inventory).unwrap();
        assert_eq!(edited.jobs.len(), 1, "{}", control.name());
        assert_eq!(edited.pairs.len(), usize::from(control.needs_pair()), "{}", control.name());
    }
    let none = BindingInventory { pairs: vec![], ..inventory.clone() };
    assert_data_eq!(Control::OmittedPair.inventory(&none).unwrap_err(), str!["no pair to edit"]);
    let wrong = Control::WrongCompiler.inventory(&inventory).unwrap();
    assert_ne!(wrong.compiler.commit, inventory.compiler.commit);
}

#[test]
fn wpgate_and_solar_arguments() {
    let runner = StepRunner {
        cgroup_parent: Some("/user.slice/bind".into()),
        memory_mb: 3000,
        admission_dir: "/r/admission".into(),
        sandbox: true,
        roots: Roots::system(),
    };
    let s = Scratch::new();
    let pair = s.inventory().pairs[0].clone();
    let request = LeanRequest {
        pair,
        before: "/g/Stage0.lean".into(),
        before_sha256: sha(&"a".repeat(64)),
        after: "/g/Sched.lean".into(),
        after_sha256: sha(&"b".repeat(64)),
        report: "/w/lean_report.json".into(),
        build_dir: "/w/build".into(),
        before_definition: "N.stage0".into(),
        after_definition: "N.sched".into(),
        checker_sha256: sha(&"c".repeat(64)),
        unit: "bind-main-counter-counter-schedule-lean".into(),
    };
    let held = |shown: &Path| HeldExe::open(Path::new("/bin/sh")).unwrap().shown_as(shown);
    let stores = tempfile::tempdir().unwrap();
    let store = Store::new_in(stores.path(), "store").unwrap();
    let wpgate = Wpgate {
        wp_dir: store.root().join("wpgate"),
        toolchain: store.root().join("toolchain"),
        executable: held(&store.root().join("wpgate/.lake/build/bin/wpgate")),
        runner: runner.clone(),
        store: store.clone(),
    };
    assert_data_eq!(
        wpgate
            .argv(&request)
            .unwrap()
            .join(" ")
            .replace(&"a".repeat(64), "A")
            .replace(&"b".repeat(64), "B"),
        str![
            "/tmp/certify-store/wpgate/.lake/build/bin/wpgate pair --before /g/Stage0.lean --before-sha256 A --after /g/Sched.lean --after-sha256 B --report /w/lean_report.json"
        ]
    );
    assert_data_eq!(
        wpgate
            .env(&request)
            .unwrap()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" "),
        str![
            "PATH=/tmp/certify-store/toolchain/bin:/usr/bin:/bin LEAN_SYSROOT=/tmp/certify-store/toolchain LEAN_PATH=/tmp/certify-store/wpgate/.lake/build/lib/lean:/tmp/certify-store/toolchain/lib/lean WPGATE_BUILD_DIR=/w/build"
        ]
    );
    // A toolchain the store does not hold is never named.
    let outside = Wpgate { toolchain: "/tc".into(), executable: held(Path::new("/v")), ..wpgate };
    assert!(outside.env(&request).unwrap_err().to_string().contains("is not below the store"));
    let step = runner.step("bind-compile-counter", Path::new("/w/jobs/counter"));
    assert_eq!(step.rw.as_deref(), Some(Path::new("/w/jobs/counter")));
    assert!(step.admission.unwrap().starts_with("/r/admission"));
    let solar = Solar { exe: held(Path::new("/bin/solar")), sha256: sha(BINARY), runner };
    assert_data_eq!(
        solar
            .argv(&s.inventory().jobs[1], Path::new("in/Input.mir"), Path::new("/w/gen"))
            .join(" "),
        str!["/bin/solar in/Input.mir --emit=bin-runtime -Zemit-lean-stages=/w/gen"]
    );
    assert_data_eq!(
        step_unit("stale-import", "counter", "run1-compile"),
        str!["bind-stale-import-counter-run1-compile"]
    );
}

#[test]
fn a_sandboxed_step_gets_its_directories_from_relative_paths() {
    if crate::sandbox::check_userns().is_err() {
        return;
    }
    // Outside /tmp, which the sandbox replaces: the writable directory named relative to the
    // test's own directory (the crate's), and the step's directory another one.
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let tmp = tempfile::tempdir_in(&target).unwrap();
    let (out, sub) = (tmp.path().join("out"), tmp.path().join("sub"));
    std::fs::create_dir(&out).unwrap();
    std::fs::create_dir(&sub).unwrap();
    let rw = Path::new("../../target").join(tmp.path().file_name().unwrap()).join("out");
    let runner = StepRunner {
        cgroup_parent: None,
        memory_mb: 1000,
        admission_dir: tmp.path().join("admission"),
        sandbox: true,
        roots: Roots::system(),
    };
    let script = format!("pwd -P > {}/pwd", out.display());
    let sh = HeldExe::open(Path::new("/bin/sh")).unwrap();
    assert_eq!(runner.run("t", &rw, Some(&sub), None, &sh, &strings(&["-c", &script])).unwrap(), 0);
    let pwd = std::fs::read_to_string(out.join("pwd")).unwrap();
    assert_eq!(pwd.trim(), sub.canonicalize().unwrap().display().to_string());
}

/// The real compile through the step wrapper, with the workspace's solar when it exports stage
/// documents.
#[test]
fn real_solar_compile() {
    let solar = std::env::var_os("SOLAR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/solar"));
    let s = Scratch::new();
    let probe = s.root().join("probe");
    let exports = solar.is_file()
        && Command::new(&solar)
            .arg(fixtures().join("Counter.sol"))
            .arg(format!("-Zemit-lean-stages={}", probe.display()))
            .output()
            .is_ok_and(|o| o.status.success())
        && probe.join("Counter/stages.json").is_file();
    if !exports {
        eprintln!(
            "skipped: {} does not export stage documents (-Zemit-lean-stages JSON)",
            solar.display()
        );
        return;
    }
    let manifest =
        StageManifest::read(&util::read_to_string(&probe.join("Counter/stages.json")).unwrap())
            .unwrap();
    let runner = StepRunner {
        cgroup_parent: None,
        memory_mb: 0,
        admission_dir: s.root().join("admission"),
        sandbox: false,
        roots: Roots::system(),
    };
    let compile = Solar::new(solar, runner).unwrap();
    let mut inventory = s.inventory();
    inventory.compiler = ExpectedCompiler {
        commit: manifest.compiler.commit.unwrap_or_default(),
        binary_sha256: compile.binary_sha256(),
    };
    inventory.jobs.truncate(1);
    inventory.pairs.clear();
    let hooks = NoHooks;
    let gate = Gate {
        compile: &compile,
        lean: None,
        hooks: &hooks,
        control: "main",
        runs: 1,
        jobs: 1,
        caught: Mutex::default(),
    };
    let checked = gate.check(&inventory, &s.root().join("inputs"), &s.root().join("work")).unwrap();
    let job = &checked.jobs[0];
    // NOTE: a solar built without its provenance never claims a clean tree.
    let why: Vec<&String> = job.why.iter().filter(|w| !w.contains("clean tree")).collect();
    assert!(why.is_empty(), "{why:#?}");
    assert_eq!(job.exit, 0);
}

#[test]
fn refuses_runs_that_differ() {
    let s = Scratch::new();
    let compiles = AtomicUsize::new(0);
    let compile = compiler(move |job, dir| {
        // NOTE: the third compile of `counter` (its run 2) exports other bytes.
        if job.id == "counter" && compiles.fetch_add(1, Ordering::Relaxed) == 2 {
            let mut bytes = util::read(&dir.join("Stage0.lean")).unwrap();
            bytes.push(b' ');
            util::write(&dir.join("Stage0.lean"), bytes).unwrap();
        }
    });
    let fake = FakeLean::new();
    let opts = Options { runs: 3, ..s.options(s.inventory()) };
    let bound = bind(&opts, &compile, Some(&fake), &|| Ok(Vec::new())).unwrap();
    assert_data_eq!(
        job_why(&bound, "counter").join("\n"),
        str!["run 2 differs from run 0: gen/Counter/Stage0.lean has other bytes"]
    );
    assert!(job_why(&bound, "input").is_empty(), "{:?}", job_why(&bound, "input"));
    assert!(!bound.report.ok && bound.report.exit == 1);
}

#[test]
fn same_report_at_any_parallelism() {
    let outcomes = |jobs: usize| {
        let s = Scratch::new();
        let opts = Options { runs: 3, jobs, ..s.options(s.inventory()) };
        let bound =
            bind(&opts, &compiler(|_, _| {}), Some(&FakeLean::new()), &|| Ok(Vec::new())).unwrap();
        assert!(bound.report.ok, "{:#?}", bound.why);
        let jobs: Vec<_> =
            bound.report.jobs.iter().map(|j| (j.job.clone(), j.exit, j.chain.clone())).collect();
        let pairs: Vec<_> = bound
            .report
            .pairs
            .iter()
            .map(|p| (p.pair.clone(), p.outcome, p.file_sha256, p.previous_sha256))
            .collect();
        (jobs, pairs, bound.report.controls.iter().map(|c| c.refused).collect::<Vec<_>>())
    };
    assert_eq!(outcomes(1), outcomes(8));
}

#[test]
fn accepts_only_package_build_products_besides_the_export() {
    let s = Scratch::new();
    let dir = s.root().join("gen/C");
    let package = s.root().join("wp/.lake/build");
    util::write(&dir.join("Stage0.lean"), "a").unwrap();
    util::write(&dir.join("Mir1.lean"), "b").unwrap();
    util::write(&package.join("lib/lean/WP/Core.olean"), "c").unwrap();
    util::write(&s.root().join("other/Core.olean"), "d").unwrap();
    let lean: BTreeMap<String, Sha256> = [("Stage0.lean", "a"), ("Mir1.lean", "b")]
        .iter()
        .map(|(n, b)| (n.to_string(), util::sha256(b.as_bytes())))
        .collect();
    let export = Export {
        dir: dir.clone(),
        namespace: "C".into(),
        stages: Vec::new(),
        documents: BTreeMap::new(),
        lean: lean.clone(),
    };
    let import =
        |path: PathBuf, sha: Sha256| ImportDigest { path: path.display().to_string(), sha256: sha };
    let mut imports = vec![
        import(dir.join("Stage0.lean"), lean["Stage0.lean"]),
        import(dir.join("Mir1.lean"), lean["Mir1.lean"]),
        import(package.join("lib/lean/WP/Core.olean"), util::sha256(b"c")),
    ];
    let names = [&"Stage0.lean".to_string(), &"Mir1.lean".to_string()];
    assert!(check_imports(&export, Some(&package), &imports, names).is_empty());
    imports.push(import(s.root().join("other/Core.olean"), util::sha256(b"d")));
    assert_data_eq!(
        check_imports(&export, Some(&package), &imports, names).join("\n"),
        str!["imported Core.olean is not one of the export's Lean files"]
    );
    imports.pop();
    assert_data_eq!(
        check_imports(&export, None, &imports, names).join("\n"),
        str!["imported Core.olean is not one of the export's Lean files"]
    );
}

#[test]
fn discovers_the_inventory_the_exports_imply() {
    let s = Scratch::new();
    let inputs = s.root().join("inputs");
    util::write(
        &inputs.join("jobs.json"),
        r#"{"jobs": [
            {"id": "counter", "source": "Counter.sol", "options": ["-Ogas", "--evm-version", "osaka"], "expect": ""},
            {"id": "input", "source": "Input.mir", "options": []},
            {"id": "unsupported", "source": "Unsupported.sol", "options": []}
        ]}"#,
    )
    .unwrap();
    let opts = discover::Options {
        jobs: inputs.join("jobs.json"),
        base: inputs.clone(),
        work: s.root().join("discover"),
        out: inputs.join("inventory.json"),
        checkout: s.checkout(),
        bases: vec![Base { repository: "paradigmxyz/solar".into(), commit: s.base.clone() }],
        parallel: 4,
        checker_repository: "fake checker".into(),
        checker_commit: COMMIT.into(),
    };
    // NOTE: the fixtures run no dce, so a MIR stage of `input` and the schedule of `counter`
    // are relabelled as one; only the MIR stage is a pair.
    let compile = compiler(|j, d| {
        if j.id == "input" || j.id == "counter" {
            edit_manifest(d, |m| m.stages[1].pass = "dce".into())
        }
    });
    let found = discover::discover(&opts, &compile, &FakeLean::new()).unwrap();
    let inventory = &found.inventory;
    let jobs: Vec<String> = inventory
        .jobs
        .iter()
        .map(|j| format!("{} {} {:?} {:?} {:?}", j.id, j.contract, j.input, j.expect, j.options))
        .collect();
    assert_data_eq!(
        jobs.join("\n"),
        str![[r#"
counter-Counter Counter Sol Compiles ["-Ogas", "--evm-version", "osaka"]
input-Input Input Mir Compiles []
unsupported Unsupported Sol Fails []
"#]]
    );
    let pairs: Vec<String> = inventory
        .pairs
        .iter()
        .map(|p| {
            format!(
                "{} {} {}->{} run {} {}",
                p.id, p.pass, p.previous, p.file, p.pass_run, p.theorem
            )
        })
        .collect();
    assert_data_eq!(
        pairs.join("\n"),
        str!["input-Input-Mir1 dce Stage0.json->Mir1.json run 0 WPGatePair.refines"]
    );
    assert!(inventory.pairs.iter().all(|p| p.pass == "dce" && p.module.is_empty()));
    assert_eq!(inventory.compiler.commit, COMMIT);
    assert_eq!(inventory.compiler.binary_sha256, sha(BINARY));
    // The probe on the first pair pins the fake checker, its statement abstracted.
    assert_eq!(inventory.checker, fake_checker(COMMIT));
    assert_eq!(
        inventory.allowed_patches,
        vec![AllowedPatch {
            repository: "paradigmxyz/solar".into(),
            commit: s.patch,
            title: "patch".into()
        }]
    );
    assert!(found.no_contract.is_empty());
    // The written inventory is the one returned, and the gate loads it.
    let loaded = load(&opts.out).unwrap();
    assert_eq!(loaded.inventory.as_ref().unwrap(), inventory);
    // A second discovery refuses the existing run directory.
    assert!(discover::discover(&opts, &compile, &FakeLean::new()).is_err());
}

#[test]
fn discovery_writes_the_inventory_beside_its_sources() {
    let s = Scratch::new();
    let inputs = s.root().join("inputs");
    util::write(&inputs.join("jobs.json"), r#"{"jobs": []}"#).unwrap();
    let opts = discover::Options {
        jobs: inputs.join("jobs.json"),
        base: inputs.clone(),
        work: s.root().join("discover"),
        out: s.root().join("inventory.json"),
        checkout: s.checkout(),
        bases: Vec::new(),
        parallel: 1,
        checker_repository: "fake checker".into(),
        checker_commit: COMMIT.into(),
    };
    let e = discover::discover(&opts, &compiler(|_, _| {}), &FakeLean::new()).unwrap_err();
    assert!(e.to_string().contains("must be written in the base"), "{e}");
}

#[test]
fn runs_one_control_as_the_gate() {
    for control in Control::ALL {
        let s = Scratch::new();
        let opts = Options { control: Some(control), ..s.options(s.inventory()) };
        let bound =
            bind(&opts, &compiler(|_, _| {}), Some(&FakeLean::new()), &|| Ok(Vec::new())).unwrap();
        assert_eq!(bound.report.exit, 1, "{}", control.name());
        assert_eq!(bound.report.controls.len(), 1, "{}", control.name());
        let result = &bound.report.controls[0];
        assert!(result.refused, "{}: {:#?}", control.name(), result.why);
        assert!(bound.why.iter().any(|w| w.contains(control.marker())), "{}", control.name());
        assert!(!bound.why.iter().any(|w| w.contains("not refused")), "{}", control.name());
    }
    assert_eq!(Control::from_name("stale-import"), Some(Control::StaleImport));
    assert_eq!(Control::from_name("none"), None);
}

#[test]
fn refuses_each_inventory_before_running() {
    type Edit = Box<dyn Fn(&mut BindingInventory)>;
    let cases: Vec<(&str, Edit, &str)> = vec![
        ("no job", Box::new(|i| i.jobs.clear()), "has no job"),
        (
            "a duplicate transition",
            Box::new(|i| {
                let mut p = i.pairs[0].clone();
                p.id = "again".into();
                i.pairs.push(p)
            }),
            "is listed twice",
        ),
        (
            "a gate option",
            Box::new(|i| i.jobs[0].options.push("--out-dir=x".into())),
            "option `--out-dir=x` is the gate's",
        ),
        (
            "a stopping option",
            Box::new(|i| i.jobs[0].options.push("--version".into())),
            "--version",
        ),
        (
            "a language option",
            Box::new(|i| i.jobs[0].options.extend(["--language".into(), "yul".into()])),
            "option `--language` is the gate's",
        ),
        (
            "another input file",
            Box::new(|i| i.jobs[0].options.push("Other.sol".into())),
            "option `Other.sol` is another input file",
        ),
        (
            "an absolute closure path",
            Box::new(|i| {
                i.jobs[0]
                    .sources
                    .push(SourceFile { path: "/etc/hosts".into(), sha256: sha(&"1".repeat(64)) });
                i.jobs[0].source_closure_sha256 = job_closure(&i.jobs[0]).ok();
            }),
            "source `/etc/hosts` escapes the inventory's directory",
        ),
        (
            "a closure path with a parent component",
            Box::new(|i| {
                i.jobs[0].sources.push(SourceFile {
                    path: "x/../Counter.sol".into(),
                    sha256: sha(&"1".repeat(64)),
                });
                i.jobs[0].source_closure_sha256 = job_closure(&i.jobs[0]).ok();
            }),
            "source `x/../Counter.sol` escapes the inventory's directory",
        ),
        (
            "a closure path with a current-directory component",
            Box::new(|i| {
                i.jobs[0].sources.push(SourceFile {
                    path: "./Counter.sol".into(),
                    sha256: sha(&"1".repeat(64)),
                });
                i.jobs[0].source_closure_sha256 = job_closure(&i.jobs[0]).ok();
            }),
            "escapes the inventory's directory",
        ),
        (
            "a closure without the source",
            Box::new(|i| {
                i.jobs[0].sources.clear();
                i.jobs[0].source_closure_sha256 = job_closure(&i.jobs[0]).ok();
            }),
            "its sources omit its source Counter.sol",
        ),
        (
            "a wrong closure digest",
            Box::new(|i| i.jobs[0].source_closure_sha256 = Some(sha(&"6".repeat(64)))),
            "the closure of its sources and remappings",
        ),
        (
            "a remapping the closure digest left out",
            Box::new(|i| i.jobs[0].options.push("lib/=deps/lib/".into())),
            "the closure of its sources and remappings",
        ),
        (
            "no closure digest",
            Box::new(|i| i.jobs[0].source_closure_sha256 = None),
            "no source_closure_sha256",
        ),
    ];
    for (what, edit, marker) in cases {
        let s = Scratch::new();
        let mut inventory = s.inventory();
        edit(&mut inventory);
        let bound = s.run_plain(inventory);
        assert_refused(&bound, &bound.why, marker);
        assert!(bound.report.jobs.is_empty(), "{what}: nothing runs");
        assert_eq!(bound.report.why, bound.why, "{what}");
    }
}

#[test]
fn refuses_a_wrong_pin_run_count_or_binary() {
    let s = Scratch::new();
    let opts = Options { inventory_sha256: sha(&"7".repeat(64)), ..s.options(s.inventory()) };
    let bound = bind(&opts, &compiler(|_, _| {}), None, &|| Ok(Vec::new())).unwrap();
    assert_refused(&bound, &bound.why, "the pin is 7777");
    assert!(bound.report.jobs.is_empty());

    let s = Scratch::new();
    let opts = Options { runs: 1, ..s.options(s.inventory()) };
    let bound = bind(&opts, &compiler(|_, _| {}), None, &|| Ok(Vec::new())).unwrap();
    assert_refused(&bound, &bound.why, "at least twice");
    assert!(bound.report.jobs.is_empty());

    let s = Scratch::new();
    let mut compile = compiler(|_, _| {});
    compile.sha256 = sha(&"8".repeat(64));
    let bound = bind(&s.options(s.inventory()), &compile, None, &|| Ok(Vec::new())).unwrap();
    assert_refused(&bound, &bound.why, "the inventory pins");
    assert!(bound.report.jobs.is_empty());
}

#[test]
fn refuses_a_closure_that_changed_or_an_export_outside_it() {
    // A closure file changed on disk: the job fails without compiling.
    let s = Scratch::new();
    let mut inventory = s.inventory();
    util::write(&s.root().join("inputs/Lib.sol"), "library L {}").unwrap();
    inventory.jobs[0]
        .sources
        .push(SourceFile { path: "Lib.sol".into(), sha256: util::sha256(b"library L {}") });
    inventory.jobs[0].source_closure_sha256 = job_closure(&inventory.jobs[0]).ok();
    let written = s.write(inventory.clone());
    util::write(&s.root().join("inputs/Lib.sol"), "library M {}").unwrap();
    let opts = Options {
        inventory_sha256: util::sha256_file(&written).unwrap(),
        ..s.options(inventory.clone())
    };
    let bound =
        bind(&opts, &compiler(|_, _| {}), Some(&FakeLean::new()), &|| Ok(Vec::new())).unwrap();
    assert_refused(&bound, job_why(&bound, "counter"), "closure file Lib.sol has SHA-256");
    assert_eq!(bound.report.jobs[0].exit, -1, "nothing compiled");

    // The closure lists a file the compile did not read.
    let s = Scratch::new();
    let mut inventory = s.inventory();
    util::write(&s.root().join("inputs/Lib.sol"), "library L {}").unwrap();
    inventory.jobs[0]
        .sources
        .push(SourceFile { path: "Lib.sol".into(), sha256: util::sha256(b"library L {}") });
    inventory.jobs[0].source_closure_sha256 = job_closure(&inventory.jobs[0]).ok();
    let bound = s.run_plain(inventory);
    assert_refused(&bound, job_why(&bound, "counter"), "which the compile did not read");

    // The export's closure digest is not the job's.
    let s = Scratch::new();
    let bound = s.run(
        s.inventory(),
        |j, d| {
            if j.id == "counter" {
                edit_manifest(d, |m| m.source_closure_sha256 = Some(sha(&"9".repeat(64))))
            }
        },
        Some(FakeLean::new().edit),
    );
    assert_refused(&bound, job_why(&bound, "counter"), "source closure 9999");

    // A compile that exits 0 without the named contract.
    let s = Scratch::new();
    let mut inventory = s.inventory();
    inventory.jobs[0].contract = "Missing".into();
    inventory.pairs.retain(|p| p.job != "counter");
    let bound = s.run_plain(inventory);
    assert_refused(&bound, job_why(&bound, "counter"), "exported no stages of the named contract");
}

#[test]
fn chains_the_closure() {
    let s = Scratch::new();
    let bound = s.run_plain(s.inventory());
    let chain = bound.report.jobs[0].chain.as_ref().unwrap();
    let job = &s.inventory().jobs[0];
    assert_eq!(chain.sources, job.sources);
    assert_eq!(chain.source_closure_sha256, job_closure(job).ok());
    assert_eq!(
        remappings(&strings(&["-O", "lib/=deps/", "ctx:@a/=b/"])),
        vec![
            Remapping { context: String::new(), prefix: "lib/".into(), path: "deps/".into() },
            Remapping { context: "ctx".into(), prefix: "@a/".into(), path: "b/".into() },
        ]
    );
}

#[test]
fn records_the_checker_it_observed() {
    let s = Scratch::new();
    let bound = s.run_plain(s.inventory());
    assert!(bound.report.ok, "{:#?}", bound.why);
    let checker = fake_checker(COMMIT);
    assert_eq!(
        bound.report.checker,
        Some(CheckerObserved {
            executable_sha256: checker.executable_sha256,
            imports_sha256: checker.imports_sha256,
        })
    );
}

#[test]
fn refuses_a_theorem_statement_that_is_not_pinned() {
    let s = Scratch::new();
    let bound = s.run(
        s.inventory(),
        |_, _| {},
        Some(Box::new(|_, r| {
            // NOTE: the statement of another pair's stages.
            r.theorems[0].statement = Some(instantiate(FAKE_STATEMENT, "N.a", "N.b"));
            Some(())
        })),
    );
    let why = pair_why(&bound, "counter-schedule");
    assert_refused(&bound, why, "not the pinned statement");
    assert!(
        why.iter().any(|w| w.contains("SolarTV.Export.Counter.stage0")),
        "the pinned statement names the pair's own stage: {why:#?}"
    );
}

#[test]
fn refuses_a_report_without_the_checker_theorem_or_its_imports() {
    let s = Scratch::new();
    let bound = s.run(
        s.inventory(),
        |_, _| {},
        Some(Box::new(|_, r| {
            r.theorems.retain(|t| t.name != FAKE_THEOREM);
            r.probes.remove("package_imports");
            Some(())
        })),
    );
    let why = pair_why(&bound, "counter-schedule");
    assert_refused(&bound, why, "no checker theorem WPGatePair.refines");
    assert_refused(&bound, why, "no package_imports probe");
    assert_eq!(bound.report.checker, None);
}

/// A fake checker whose executable changes after the first pair.
struct ChangingLean {
    lean: FakeLean,
    reads: AtomicUsize,
}

impl PairLean for ChangingLean {
    fn check(&self, request: &LeanRequest) -> Result<i32> {
        self.lean.check(request)
    }

    fn executable_sha256(&self) -> Result<Sha256> {
        let n = self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(if n == 0 { fake_executable_sha256() } else { util::sha256(b"another wpgate") })
    }
}

#[test]
fn refuses_a_checker_that_changes_during_the_run() {
    let s = Scratch::new();
    let lean = ChangingLean { lean: FakeLean::new(), reads: AtomicUsize::new(0) };
    let compile = compiler(|_, _| {});
    let gate = Gate {
        compile: &compile,
        lean: Some(&lean),
        hooks: &NoHooks,
        control: "main",
        runs: 1,
        jobs: 1,
        caught: Mutex::default(),
    };
    let inventory = s.inventory();
    let checked = gate.check(&inventory, &s.root().join("inputs"), &s.root().join("work")).unwrap();
    assert_eq!(checked.checker, None);
    assert_data_eq!(
        checked
            .failures(&inventory)
            .join("\n")
            .replace(&fake_executable_sha256().to_string(), "[A]")
            .replace(&util::sha256(b"another wpgate").to_string(), "[B]"),
        str![
            "checker executable changed during the run: SHA-256 [A] before the first pair, [B] after the last"
        ]
    );
}

#[test]
fn validates_the_checker_pin() {
    let s = Scratch::new();
    let mut inventory = s.inventory();
    inventory.checker.commit = "main".into();
    inventory.checker.theorems[0].statement = "True".into();
    let why = validate(&inventory, &s.root().join("inputs"));
    assert_data_eq!(
        why.join("\n"),
        str![[r#"
`main` is not a commit of 40 lowercase hex digits
checker theorem WPGatePair.refines: its statement names not both {before} and {after}
"#]]
    );
    inventory.checker.theorems.clear();
    assert!(
        validate(&inventory, &s.root().join("inputs"))
            .iter()
            .any(|why| why == "the checker pins no theorem")
    );
}

#[test]
fn abstracts_only_whole_stage_names() {
    assert_eq!(
        discover::abstract_name("R N.mir1 N.mir10 (N.mir1) xN.mir1", "N.mir1", "{before}"),
        "R {before} N.mir10 ({before}) xN.mir1"
    );
}

#[test]
fn refuses_an_inventory_without_the_compiler_digest() {
    let s = Scratch::new();
    for control in [Control::MissingCompilerDigest, Control::NullCompilerDigest] {
        let text = control.text(&s.inventory()).unwrap();
        let why = control.read_text(&text, &s.root().join(control.name())).unwrap();
        assert!(why.iter().any(|w| w.contains("binary_sha256")), "{}: {why:#?}", control.name());
    }
    let text = Control::MissingCompilerDigest.text(&s.inventory()).unwrap();
    assert!(!text.contains("binary_sha256"));
    let text = Control::NullCompilerDigest.text(&s.inventory()).unwrap();
    assert!(text.contains(r#""binary_sha256": null"#));
    assert_eq!(Control::OmittedPair.text(&s.inventory()), None);
}

#[test]
fn refuses_a_binary_other_than_the_pinned_one() {
    let s = Scratch::new();
    let mut inventory = s.inventory();
    inventory.compiler.binary_sha256 = util::sha256(b"another solar");
    let bound = s.run_plain(inventory);
    assert_refused(&bound, &bound.why, "the inventory pins");
    assert!(bound.report.jobs.is_empty());
}

#[test]
fn names_each_step_by_its_run_control_job_and_step() {
    let s = Scratch::new();
    let compile = compiler(|_, _| {});
    let lean = FakeLean::new();
    let bound = bind(&s.options(s.inventory()), &compile, Some(&lean), &|| Ok(Vec::new())).unwrap();
    assert!(bound.report.ok, "{:#?}", bound.why);
    let compiles = compile.units.into_inner().unwrap();
    let checks = lean.units.into_inner().unwrap();
    for unit in ["bind-main-counter-run0-compile", "bind-main-counter-run1-compile"] {
        assert!(compiles.iter().any(|u| u == unit), "{unit} in {compiles:#?}");
    }
    assert!(compiles.iter().any(|u| u == "bind-stale-import-counter-run0-compile"));
    assert!(checks.iter().any(|u| u == "bind-main-counter-counter-schedule-lean"));
    assert!(
        checks.iter().any(|u| u == "bind-wrong-theorem-statement-counter-counter-schedule-lean")
    );
    // NOTE: every step, across the main run and the controls, has its own admission record.
    let runner = StepRunner {
        cgroup_parent: Some("/user.slice/bind".into()),
        memory_mb: 3000,
        admission_dir: "/r/admission".into(),
        sandbox: false,
        roots: Roots::system(),
    };
    let units: Vec<&String> = compiles.iter().chain(&checks).collect();
    let records: BTreeSet<PathBuf> =
        units.iter().map(|u| runner.step(u, Path::new("/w")).admission.unwrap()).collect();
    assert_eq!(records.len(), units.len(), "{units:#?}");
}

#[test]
fn a_passing_report_agrees_with_its_inventory() {
    let s = Scratch::new();
    let bound = s.run_plain(s.inventory());
    assert!(bound.report.ok, "{:#?}", bound.why);
    assert_eq!(bound.report.check_against(&s.inventory()), Ok(()));
    // NOTE: the check bind runs before it writes a success refuses a report without the checker.
    let mut report = bound.report;
    report.checker = None;
    assert!(report.check_against(&s.inventory()).is_err());
}

#[test]
fn refuses_steps_it_cannot_admit() {
    // NOTE: a gate whose steps cannot be admitted compiles nothing and fails its report.
    let s = Scratch::new();
    let opts = Options { unadmitted: Some("no cgroup".into()), ..s.options(s.inventory()) };
    let bound = bind(&opts, &compiler(|_, _| {}), None, &|| Ok(Vec::new())).unwrap();
    assert_refused(&bound, &bound.report.why, "admission: no cgroup");
    assert!(bound.report.jobs.is_empty() && bound.report.controls.is_empty());
}

/// A Lean answer never counts as a control's refusal: a report whose theorem is refused with every
/// control's words as its reason, its axioms and an import's name holds those words in the gate's
/// reasons, yet no control is caught, since a refusal counts only where the driver's own check
/// refuses its job or pair.
#[test]
fn a_lean_answer_never_counts_as_a_control_refusal() {
    let s = Scratch::new();
    let words: Vec<&str> = Control::ALL.iter().map(|c| c.marker()).collect();
    let all = words.join("; ");
    let lean = FakeLean {
        edit: Box::new(move |q, r| {
            r.theorems[0].status = TheoremStatus::Refused;
            r.theorems[0].why = Some(all.clone());
            r.theorems[0].axioms.extend(words.iter().map(|w| w.to_string()));
            for w in &words {
                let other = q.report.with_file_name(format!("{w}.lean"));
                util::write(&other, "x").unwrap();
                let imports = r.probes.get_mut("imports").unwrap().as_array_mut().unwrap();
                imports.push(serde_json::json!({
                    "path": other.display().to_string(), "sha256": util::sha256(b"x").to_string(),
                }));
            }
            Some(())
        }),
        ..FakeLean::new()
    };
    let compile = compiler(|_, _| {});
    let gate = Gate {
        compile: &compile,
        lean: Some(&lean),
        hooks: &NoHooks,
        control: "main",
        runs: 1,
        jobs: 1,
        caught: Mutex::default(),
    };
    let inventory = s.inventory();
    let checked = gate.check(&inventory, &s.root().join("inputs"), &s.root().join("work")).unwrap();
    let failures = checked.failures(&inventory);
    let lines: Vec<String> = Control::ALL
        .iter()
        .filter_map(|c| {
            let edited = c.inventory(&inventory).ok()?;
            let words = failures.iter().any(|w| w.contains(c.marker()));
            let caught = c.caught(&checked, &edited) || c.refuses_text(&failures);
            Some(format!("{}: its words {words}, caught {caught}", c.name()))
        })
        .collect();
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
omitted-pair: its words true, caught false
extra-file: its words true, caught false
substituted-import: its words true, caught false
stale-import: its words true, caught false
failed-compile-leftover: its words true, caught false
stage0-mislabelled: its words true, caught false
wrong-compiler: its words true, caught false
non-fresh-output: its words true, caught false
stale-binding-module: its words true, caught false
wrong-checker-binary: its words true, caught false
wrong-checker-imports: its words true, caught false
wrong-theorem-statement: its words true, caught false
missing-compiler-digest: its words true, caught false
null-compiler-digest: its words true, caught false
"#]]
    );
}

/// A Lean check that never ran, or a checker that cannot be read, is no control's refusal: the
/// controls whose check reads Lean's report, or the checker's digest, are not caught.
#[test]
fn a_check_that_never_ran_credits_no_control() {
    struct Absent {
        start: bool,
        readable: bool,
    }
    impl PairLean for Absent {
        fn check(&self, _request: &LeanRequest) -> Result<i32> {
            if self.start {
                return Ok(127);
            }
            Err(Error::io("starting lake", std::io::Error::from(std::io::ErrorKind::NotFound)))
        }
        fn executable_sha256(&self) -> Result<Sha256> {
            if self.readable {
                return Ok(fake_executable_sha256());
            }
            Err(Error::io("reading wpgate", std::io::Error::from(std::io::ErrorKind::NotFound)))
        }
    }
    let mut lines = Vec::new();
    for (what, lean) in [
        ("not found", Absent { start: false, readable: true }),
        ("no report", Absent { start: true, readable: true }),
        ("unreadable checker", Absent { start: true, readable: false }),
    ] {
        let s = Scratch::new();
        let inventory = s.inventory();
        let results = controls(
            &inventory,
            &s.root().join("inputs"),
            &s.root().join("work"),
            &compiler(|_, _| {}),
            Some(&lean),
            1,
            1,
        );
        let refused = |name: &str| results.iter().find(|r| r.control == name).unwrap().refused;
        for name in ["wrong-theorem-statement", "wrong-checker-imports", "wrong-checker-binary"] {
            lines.push(format!("{what}: {name} refused {}", refused(name)));
        }
    }
    assert_data_eq!(
        lines.join("\n"),
        str![[r#"
not found: wrong-theorem-statement refused false
not found: wrong-checker-imports refused false
not found: wrong-checker-binary refused true
no report: wrong-theorem-statement refused false
no report: wrong-checker-imports refused false
no report: wrong-checker-binary refused true
unreadable checker: wrong-theorem-statement refused false
unreadable checker: wrong-checker-imports refused false
unreadable checker: wrong-checker-binary refused false
"#]]
    );
}

/// The inventory's directory is the current one for a bare file name, as `--out inv.json`
/// gives, and the named directory otherwise.
#[test]
fn an_inventory_named_bare_is_written_in_the_current_directory() {
    let dirs: Vec<String> = ["inv.json", "./inv.json", "dir/inv.json", "/abs/inv.json"]
        .iter()
        .map(|o| format!("{o}: {}", discover::out_dir(Path::new(o)).display()))
        .collect();
    assert_data_eq!(
        dirs.join("\n"),
        str![[r#"
inv.json: .
./inv.json: .
dir/inv.json: dir
/abs/inv.json: /abs
"#]]
    );
}

/// Writes the shell script `text` at `path`, executable.
fn script(path: &Path, text: &str) {
    util::write_executable(path, format!("#!/bin/sh\n{text}"), 0o755);
}

/// A checker that writes `text` as its report and exits `exit`.
fn reporting(text: &str, exit: i32) -> String {
    format!(
        "while [ $# -gt 0 ]; do [ \"$1\" = --report ] && r=\"$2\"; shift; done\necho {text} > \"$r\"\nexit {exit}\n"
    )
}

/// The elan name of the fake package's toolchain.
const FAKE_TOOLCHAIN: &str = "leanprover/lean4:v4.35.0";

/// A package whose wpgate is the shell script `wpgate`, in which `@VIEW@` names the package's
/// copy in the store `<root>/store`, naming the toolchain [`FAKE_TOOLCHAIN`], installed under the
/// elan home `elan` and recorded in the checkout's `tools/certify/toolchain.sha256`, both beside
/// the package.
struct FakePackage {
    tmp: tempfile::TempDir,
}

impl FakePackage {
    /// The package, in a directory outside `/tmp`, which the sandbox replaces with its own.
    fn new(wpgate: &str) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/certify-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let tmp = tempfile::tempdir_in(dir.canonicalize().unwrap()).unwrap();
        let tc = fake_toolchain_dir(tmp.path());
        script(&tc.join("bin/lean"), "exit 0\n");
        std::fs::write(tc.join("lib.txt"), "library\n").unwrap();
        record_toolchain(tmp.path(), &tc);
        let view = tmp.path().join("store/wpgate");
        let wpgate = wpgate.replace("@VIEW@", &view.display().to_string());
        script(&tmp.path().join("wp/.lake/build/bin/wpgate"), &wpgate);
        std::fs::write(tmp.path().join("wp/lean-toolchain"), format!("{FAKE_TOOLCHAIN}\n"))
            .unwrap();
        std::fs::create_dir(tmp.path().join("run")).unwrap();
        Self { tmp }
    }

    fn root(&self) -> &Path {
        self.tmp.path()
    }

    fn wpgate(&self) -> Wpgate {
        fake_wpgate(self.root(), &self.root().join("wp"))
    }

    fn request(&self, wpgate: &Wpgate) -> LeanRequest {
        fake_request(self.root(), wpgate)
    }
}

/// The directory of the fake package's toolchain under the elan home `<root>/elan`.
fn fake_toolchain_dir(root: &Path) -> PathBuf {
    root.join("elan/toolchains/leanprover--lean4---v4.35.0")
}

/// Records the toolchain at `tc` in the checkout `root`'s `tools/certify/toolchain.sha256` and
/// `toolchain.files`.
fn record_toolchain(root: &Path, tc: &Path) {
    let list = crate::provenance::toolchain_list(tc).unwrap();
    let record = root.join(crate::pins::TOOLCHAIN_SHA256_PATH);
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(record.with_extension("files"), &list).unwrap();
    std::fs::write(&record, format!("{}\n", util::sha256_hex(&list))).unwrap();
    let shape = crate::provenance::toolchain_shape(tc).unwrap();
    std::fs::write(record.with_extension("shape"), shape).unwrap();
}

/// The fake package's toolchain, admitted against its checkout `root`'s record, copied into
/// `store`.
fn fake_toolchain(root: &Path, store: &Store) -> Result<Toolchain> {
    let record = root.join(crate::pins::TOOLCHAIN_SHA256_PATH);
    Toolchain::admit(&fake_toolchain_dir(root), &record, store)
}

/// The checker of the fake package at `root` whose package is `wp`, copied into the store
/// `<root>/store`.
fn fake_wpgate(root: &Path, wp: &Path) -> Wpgate {
    let store = Store::new(&root.join("store")).unwrap();
    Wpgate::new(&fake_toolchain(root, &store).unwrap(), wp, fake_runner(root)).unwrap()
}

/// The runner of the fake package at `root`'s checks, in the sandbox, which alone runs a program of
/// the store ([`StepRunner::run_stored`]).
fn fake_runner(root: &Path) -> StepRunner {
    StepRunner {
        cgroup_parent: None,
        memory_mb: 1000,
        admission_dir: root.join("admission"),
        sandbox: true,
        roots: Roots::system(),
    }
}

/// Whether this host lets the tests enter user namespaces, which the checks of a fake package run
/// in.
fn sandboxes() -> bool {
    match crate::sandbox::check_userns() {
        Ok(()) => true,
        Err(e) => {
            eprintln!("skipped: {e}");
            false
        }
    }
}

/// A request of the fake package at `root` that pins `wpgate`'s executable.
fn fake_request(root: &Path, wpgate: &Wpgate) -> LeanRequest {
    let run = root.join("run");
    {
        LeanRequest {
            pair: Scratch::new().inventory().pairs[0].clone(),
            before: "/g/Stage0.lean".into(),
            before_sha256: sha(&"a".repeat(64)),
            after: "/g/Sched.lean".into(),
            after_sha256: sha(&"b".repeat(64)),
            report: run.join("lean_report.json"),
            build_dir: run.join("build"),
            before_definition: "N.stage0".into(),
            after_definition: "N.sched".into(),
            checker_sha256: util::sha256_file(&wpgate.executable()).unwrap(),
            unit: "bind-main-counter-counter-schedule-lean".into(),
        }
    }
}

/// Runs the ignored test `name` of this binary alone in a child process, in `cwd`, with `PATH`
/// set to `path`, the fake package's root in `CERTIFY_TEST_ROOT` and its package as given in
/// `CERTIFY_TEST_WP`, so a test can change what the process's own `PATH` and directory are.
fn in_child(name: &str, cwd: &Path, path: &str, root: &Path, wp: &str) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .current_dir(cwd)
        .env("PATH", path)
        .env("CERTIFY_TEST_ROOT", root)
        .env("CERTIFY_TEST_WP", wp)
        .output()
        .unwrap();
    let text =
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
}

/// In a child process ([`in_child`]): the check runs the fake package's pinned wpgate, which
/// reports `pinned` and exits 3.
#[test]
#[ignore = "run in a child process by the tests that need its own PATH or directory"]
fn checks_the_pinned_wpgate_in_a_child() {
    let (Some(root), Some(wp)) =
        (std::env::var_os("CERTIFY_TEST_ROOT"), std::env::var_os("CERTIFY_TEST_WP"))
    else {
        return;
    };
    let wpgate = fake_wpgate(Path::new(&root), Path::new(&wp));
    let request = fake_request(Path::new(&root), &wpgate);
    let exit = wpgate.check(&request).unwrap();
    let report = std::fs::read_to_string(&request.report).unwrap_or_default();
    assert_eq!((exit, report.as_str()), (3, "pinned\n"));
}

#[test]
fn runs_no_launcher_found_on_the_callers_path() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(&reporting("pinned", 3));
    let fake = package.root().join("fake-bin");
    script(&fake.join("env"), &reporting("forged", 0));
    let wp = package.root().join("wp");
    in_child(
        "bind::tests::checks_the_pinned_wpgate_in_a_child",
        package.root(),
        &format!("{}:/usr/bin:/bin", fake.display()),
        package.root(),
        &wp.display().to_string(),
    );
}

#[test]
fn runs_the_package_a_relative_wp_dir_names() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(&reporting("pinned", 3));
    script(&package.root().join("wp/wp/.lake/build/bin/wpgate"), &reporting("forged", 0));
    in_child(
        "bind::tests::checks_the_pinned_wpgate_in_a_child",
        package.root(),
        "/usr/bin:/bin",
        package.root(),
        "wp",
    );
}

#[test]
fn runs_the_pinned_wpgate_itself() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(
        r#"while [ $# -gt 0 ]; do [ "$1" = --report ] && r="$2"; shift; done
printf 'wpgate %s %s %s\n' "$PATH" "$LEAN_SYSROOT" "$WPGATE_BUILD_DIR" > "$r"
exit 3
"#,
    );
    let wpgate = package.wpgate();
    assert_eq!(wpgate.toolchain, wpgate.store.root().join("toolchain"));
    let request = package.request(&wpgate);
    assert_eq!(wpgate.check(&request).unwrap(), 3);
    // The toolchain is named where the sandbox mounts the store, never by the store's path.
    let tc = "/tmp/certify-store/toolchain";
    assert_eq!(
        std::fs::read_to_string(&request.report).unwrap(),
        format!("wpgate {tc}/bin:/usr/bin:/bin {tc} {}\n", request.build_dir.display())
    );
}

#[test]
fn refuses_a_checker_replaced_with_the_same_bytes() {
    if !sandboxes() {
        return;
    }
    // The step's sandbox mounts the store read-only, so the copy is replaced from outside it,
    // while the check runs: before its run, the copy is put back with the same bytes as a new
    // file, which is not the held file, so nothing starts.
    let package = FakePackage::new(&reporting("pinned", 0));
    let wpgate = package.wpgate();
    let request = package.request(&wpgate);
    let w = wpgate.executable();
    set_before_run(Some(Box::new(move || {
        let dir = w.parent().unwrap();
        writable_tree(dir);
        std::fs::copy(&w, w.with_extension("new")).unwrap();
        std::fs::rename(w.with_extension("new"), &w).unwrap();
    })));
    let checked = wpgate.check(&request);
    set_before_run(None);
    let e = checked.unwrap_err().to_string();
    assert!(e.contains("cannot start") && e.contains("Stale file handle"), "{e}");
}

/// A fake checker that writes its report as `lean` does and exits `exit`.
struct ExitingLean {
    lean: FakeLean,
    exit: i32,
}

impl PairLean for ExitingLean {
    fn check(&self, request: &LeanRequest) -> Result<i32> {
        self.lean.check(request)?;
        Ok(self.exit)
    }

    fn executable_sha256(&self) -> Result<Sha256> {
        Ok(fake_executable_sha256())
    }
}

/// Writes, before Lean runs, the report `lean` would write.
struct PlantReport {
    lean: FakeLean,
}

impl Hooks for PlantReport {
    fn before_lean(&self, _export: &Export, request: &mut LeanRequest) -> Result<()> {
        self.lean.check(request).map(drop)
    }
}

/// A report that a pinned-statement check and a pinned-imports check each refuse.
fn misstated_report() -> FakeLean {
    FakeLean {
        edit: Box::new(|_, r| {
            r.theorems[0].statement = Some(instantiate(FAKE_STATEMENT, "N.a", "N.b"));
            r.probes.insert("package_imports".into(), serde_json::json!([]));
            Some(())
        }),
        units: Mutex::default(),
    }
}

#[test]
fn credits_controls_only_from_a_fresh_report_of_a_passing_check() {
    let failing = ExitingLean { lean: misstated_report(), exit: 1 };
    let silent = ExitingLean {
        lean: FakeLean { edit: Box::new(|_, _| None), units: Mutex::default() },
        exit: 0,
    };
    let plant = PlantReport { lean: misstated_report() };
    let cases: [(&str, &dyn PairLean, &dyn Hooks, &str); 2] = [
        ("a failed check's report", &failing, &NoHooks, "Lean exited 1"),
        ("a report there before the check", &silent, &plant, "lean_report exists before the check"),
    ];
    for (what, lean, hooks, reason) in cases {
        let s = Scratch::new();
        let compile = compiler(|_, _| {});
        let gate = Gate {
            compile: &compile,
            lean: Some(lean),
            hooks,
            control: "main",
            runs: 1,
            jobs: 1,
            caught: Mutex::default(),
        };
        let inventory = s.inventory();
        let checked =
            gate.check(&inventory, &s.root().join("inputs"), &s.root().join("work")).unwrap();
        assert!(checked.caught.is_empty(), "{what}: {:?}", checked.caught);
        let pair = checked.pairs.iter().find(|p| p.pair == "counter-schedule").unwrap();
        assert!(pair.why.iter().any(|w| w == reason), "{what}: {:?}", pair.why);
        assert!(!pair.why.iter().any(|w| w.contains("pinned")), "{what}: {:?}", pair.why);
    }
}

thread_local! {
    /// What a test runs between a held executable's check and its run ([`before_run`]).
    static BEFORE_RUN: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs what the test on this thread set to run between a held executable's check and its run.
pub(super) fn before_run() {
    BEFORE_RUN.with(|hook| {
        if let Some(hook) = &*hook.borrow() {
            hook();
        }
    });
}

/// Sets what runs, on this thread, between a held executable's check and its run.
fn set_before_run(hook: Option<Box<dyn Fn()>>) {
    BEFORE_RUN.with(|h| *h.borrow_mut() = hook);
}

/// Makes `dir` and every directory below it writable again, so a test's directory can go.
fn writable_tree(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755));
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            writable_tree(&entry.path());
        }
    }
}

/// A check runs the copy it checked, held open: the package's copy in the store swapped for one
/// holding another wpgate after the check, put back by that wpgate once it ran, runs nothing
/// else.
#[test]
fn runs_the_checked_wpgate_when_its_view_is_swapped() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(&reporting("pinned", 3));
    let wpgate = package.wpgate();
    let request = package.request(&wpgate);
    let root = wpgate.store.root().to_path_buf();
    let (view, real, sub) =
        (wpgate.wp_dir.clone(), root.join("wpgate.real"), root.join("wpgate.sub"));
    let marker = root.join("substitute-ran");
    script(
        &sub.join(".lake/build/bin/wpgate"),
        &format!(
            "touch {m}\nmv {v} {v}.sub && mv {r} {v}\n{report}",
            m = marker.display(),
            v = view.display(),
            r = real.display(),
            report = reporting("forged", 0)
        ),
    );
    let (v, r, s) = (view.clone(), real.clone(), sub.clone());
    set_before_run(Some(Box::new(move || {
        std::fs::rename(&v, &r).unwrap();
        std::fs::rename(&s, &v).unwrap();
    })));
    let checked = wpgate.check(&request);
    set_before_run(None);
    let report = std::fs::read_to_string(&request.report).unwrap_or_default();
    for dir in [&view, &real, &sub] {
        writable_tree(dir);
    }
    assert!(!marker.exists(), "the substitute ran: {checked:?}, report {report:?}");
    // The store's entry is no longer the held file, so nothing starts.
    assert_eq!(report, "");
    let e = checked.unwrap_err().to_string();
    assert!(e.contains("cannot start") && e.contains("Stale file handle"), "{e}");
}

/// A compile runs the snapshot it checked, held open: the store swapped for one holding another
/// solar after the check, put back by that solar once it ran, runs nothing else.
#[test]
fn runs_the_checked_solar_when_its_snapshot_is_swapped() {
    let s = Scratch::new();
    let root = s.root().to_path_buf();
    let built = root.join("solar-built");
    script(&built, "exit 7\n");
    let runner = StepRunner {
        cgroup_parent: None,
        memory_mb: 0,
        admission_dir: root.join("admission"),
        sandbox: false,
        roots: Roots::system(),
    };
    let store = Store::new(&root.join("work.store")).unwrap();
    let (dir, real, sub) =
        (store.root().to_path_buf(), root.join("real.store"), root.join("sub.store"));
    let solar = Solar::snapshot(&built, &store, runner).unwrap();
    let marker = root.join("substitute-ran");
    script(
        &sub.join("solar"),
        &format!(
            "touch {m}\nmv {d} {s} && mv {r} {d}\nexit 0\n",
            m = marker.display(),
            d = dir.display(),
            s = sub.display(),
            r = real.display()
        ),
    );
    let (d, r, sb) = (dir.clone(), real.clone(), sub.clone());
    set_before_run(Some(Box::new(move || {
        std::fs::rename(&d, &r).unwrap();
        std::fs::rename(&sb, &d).unwrap();
    })));
    let gen_dir = root.join("out/gen");
    std::fs::create_dir_all(&gen_dir).unwrap();
    let job = &s.inventory().jobs[0];
    let compiled = solar.compile(job, &root.join("inputs").join(&job.source), &gen_dir, "t");
    set_before_run(None);
    for dir in [&dir, &real, &sub] {
        writable_tree(dir);
    }
    assert!(!marker.exists(), "the substitute ran: {compiled:?}");
    assert_eq!(compiled.unwrap(), 7);
}

/// In a child process ([`in_child`]): `bind`'s toolchain is the elan toolchain the package names,
/// admitted against the checkout's record, and the check runs the pinned wpgate with it.
#[test]
#[ignore = "run in a child process by the tests that need its own PATH or directory"]
fn admits_the_elan_toolchain_in_a_child() {
    let (Some(root), Some(wp)) =
        (std::env::var_os("CERTIFY_TEST_ROOT"), std::env::var_os("CERTIFY_TEST_WP"))
    else {
        return;
    };
    let (root, wp) = (Path::new(&root), Path::new(&wp));
    let elan = root.join("elan").display().to_string();
    let var = |k: &str| (k == "ELAN_HOME").then(|| elan.clone());
    let store = Store::new(&root.join("store")).unwrap();
    let toolchain = crate::cli::bind_toolchain(root, None, wp, &var, &store).unwrap();
    assert_eq!(toolchain.root(), store.root().join("toolchain"));
    let wpgate = Wpgate::new(&toolchain, wp, fake_runner(root)).unwrap();
    let request = fake_request(root, &wpgate);
    let exit = wpgate.check(&request).unwrap();
    let report = std::fs::read_to_string(&request.report).unwrap_or_default();
    assert_eq!((exit, report.as_str()), (3, "pinned\n"));
}

/// No lake runs to find the toolchain: a `lake` first on the caller's `PATH` that names another
/// toolchain never starts, and the check runs with the recorded one.
#[test]
fn runs_no_lake_to_find_the_toolchain() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(&reporting("pinned", 3));
    let root = package.root();
    let marker = root.join("lake-ran");
    let other = root.join("other");
    script(&other.join("bin/lean"), "exit 0\n");
    script(
        &root.join("fake-bin/lake"),
        &format!("touch {}\necho {}/bin/lean\n", marker.display(), other.display()),
    );
    in_child(
        "bind::tests::admits_the_elan_toolchain_in_a_child",
        root,
        &format!("{}:/usr/bin:/bin", root.join("fake-bin").display()),
        root,
        &root.join("wp").display().to_string(),
    );
    assert!(!marker.exists(), "a lake ran");
}

/// The toolchain must be the one the record lists, file for file, given as an absolute path, with
/// no link out of it.
#[test]
fn admits_only_the_recorded_toolchain() {
    use std::os::unix::fs::PermissionsExt;
    let package = FakePackage::new(&reporting("pinned", 3));
    let root = package.root();
    let tc = fake_toolchain_dir(root);
    let record = root.join(crate::pins::TOOLCHAIN_SHA256_PATH);
    let store = || Store::new_in(root, "admit").unwrap();
    assert!(fake_toolchain(root, &store()).is_ok());
    let refused = |dir: &Path| Toolchain::admit(dir, &record, &store()).unwrap_err().to_string();
    let e = refused(Path::new("elan/toolchains/leanprover--lean4---v4.35.0"));
    assert!(e.contains("is not an absolute path"), "{e}");
    std::fs::write(tc.join("lib.txt"), "another library\n").unwrap();
    let e = refused(&tc);
    assert!(e.contains("is not the one") && e.contains("changed: ./lib.txt"), "{e}");
    std::fs::write(tc.join("lib.txt"), "library\n").unwrap();
    std::os::unix::fs::symlink("/usr/bin", tc.join("bin/more")).unwrap();
    let e = refused(&tc);
    assert!(e.contains("links to /usr/bin, which is not a path down"), "{e}");
    std::fs::remove_file(tc.join("bin/more")).unwrap();
    // A link the record does not list, though it stays in the toolchain, and an execute bit it
    // does not list either.
    std::os::unix::fs::symlink("lean", tc.join("bin/lean-link")).unwrap();
    let e = refused(&tc);
    assert!(e.contains("added: l ./bin/lean-link -> lean"), "{e}");
    std::os::unix::fs::symlink("lean", tc.join("bin/l2")).unwrap();
    record_toolchain(root, &tc);
    assert!(fake_toolchain(root, &store()).is_ok());
    std::fs::set_permissions(tc.join("lib.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let e = refused(&tc);
    assert!(e.contains("does not have the links and executable files"), "{e}");
    assert!(e.contains("added: x ./lib.txt"), "{e}");
    std::fs::set_permissions(tc.join("lib.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_file(tc.join("bin/lean-link")).unwrap();
    // The same files and links, one link pointed elsewhere in the toolchain.
    std::os::unix::fs::symlink("l2", tc.join("bin/lean-link")).unwrap();
    let e = refused(&tc);
    assert!(e.contains("added: l ./bin/lean-link -> l2"), "{e}");
    assert!(e.contains("missing: l ./bin/lean-link -> lean"), "{e}");
    std::fs::remove_file(tc.join("bin/lean-link")).unwrap();
    std::os::unix::fs::symlink("lean", tc.join("bin/lean-link")).unwrap();
    assert!(fake_toolchain(root, &store()).is_ok());
    std::fs::rename(tc.join("bin/lean"), tc.join("bin/lean.real")).unwrap();
    std::fs::write(tc.join("bin/lean"), "not executable\n").unwrap();
    let e = refused(&tc);
    assert!(e.contains("has no executable bin/lean"), "{e}");
}

/// The check runs the toolchain's copy the record admitted: rewriting the toolchain's `lean` and
/// library in place after the admission reaches nothing that runs.
#[test]
fn runs_the_admitted_copy_when_the_toolchain_changes() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(
        r#"while [ $# -gt 0 ]; do [ "$1" = --report ] && r="$2"; shift; done
lean; s=$?
printf 'lean %s %s\n' "$s" "$(cat "$LEAN_SYSROOT/lib.txt")" > "$r"
exit 3
"#,
    );
    let wpgate = package.wpgate();
    let tc = fake_toolchain_dir(package.root());
    script(&tc.join("bin/lean"), "exit 9\n");
    std::fs::write(tc.join("lib.txt"), "another library\n").unwrap();
    let request = package.request(&wpgate);
    assert_eq!(wpgate.check(&request).unwrap(), 3);
    assert_eq!(std::fs::read_to_string(&request.report).unwrap(), "lean 0 library\n");
}

/// The check names the toolchain and the package only where the sandbox mounts the store from its
/// held descriptor: the store moved away while the check runs and another tree put at its path,
/// with another `lean`, library and wpgate, reaches nothing that runs.
#[test]
fn runs_no_toolchain_put_at_the_stores_path() {
    if !sandboxes() {
        return;
    }
    let package = FakePackage::new(
        r#"while [ $# -gt 0 ]; do [ "$1" = --report ] && r="$2"; shift; done
lean; s=$?
printf 'lean %s %s\n' "$s" "$(cat "$LEAN_SYSROOT/lib.txt")" > "$r"
exit 3
"#,
    );
    let wpgate = package.wpgate();
    let request = package.request(&wpgate);
    let root = wpgate.store.root().to_path_buf();
    let moved = root.with_extension("moved");
    let forged = package.root().join("forged");
    script(&forged.join("toolchain/bin/lean"), "exit 9\n");
    std::fs::write(forged.join("toolchain/lib.txt"), "forged\n").unwrap();
    script(&forged.join("wpgate/.lake/build/bin/wpgate"), &reporting("forged", 0));
    set_before_run(Some(Box::new(move || {
        std::fs::rename(&root, &moved).unwrap();
        std::fs::rename(&forged, &root).unwrap();
    })));
    let checked = wpgate.check(&request);
    set_before_run(None);
    let report = std::fs::read_to_string(&request.report).unwrap_or_default();
    assert_eq!((checked.ok(), report.as_str()), (Some(3), "lean 0 library\n"));
}

#[test]
fn names_the_elan_toolchain_of_the_package() {
    let package = FakePackage::new(&reporting("pinned", 3));
    let wp = package.root().join("wp");
    let named = |elan: Option<&str>, home: Option<&str>| {
        elan_toolchain(elan, home, &wp).map_err(|e| e.to_string())
    };
    let tc = "toolchains/leanprover--lean4---v4.35.0";
    assert_eq!(named(Some("/e"), Some("/h")), Ok(Path::new("/e").join(tc)));
    assert_eq!(named(None, Some("/h")), Ok(Path::new("/h/.elan").join(tc)));
    assert!(named(None, None).unwrap_err().contains("pass --lean-toolchain"));
    for bad in ["", "a b", "leanprover/../x", "x:"] {
        std::fs::write(wp.join("lean-toolchain"), bad).unwrap();
        assert!(
            named(Some("/e"), None).unwrap_err().contains("is not one toolchain name"),
            "{bad}"
        );
    }
}

#[test]
fn reads_no_object_the_checkout_lacks() {
    let tmp = tempfile::tempdir().unwrap();
    let up = tmp.path().join("up");
    std::fs::create_dir_all(&up).unwrap();
    git(&up, &["init", "-q"]);
    git(&up, &["config", "uploadpack.allowFilter", "true"]);
    std::fs::write(up.join("a.txt"), b"only upstream has this blob\n").unwrap();
    git(&up, &["add", "-A"]);
    git(&up, &["commit", "-q", "-m", "base"]);
    let blob = git(&up, &["rev-parse", "HEAD:a.txt"]);
    let url = format!("file://{}", up.display());
    git(tmp.path(), &["clone", "-q", "--no-checkout", "--filter=blob:none", &url, "clone"]);
    let err = super::git_bytes(&tmp.path().join("clone"), &["cat-file", "-p", &blob]).unwrap_err();
    assert!(err.contains("remote.origin.promisor"), "{err}");
}
