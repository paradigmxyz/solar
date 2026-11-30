//! `solar-certify bind discover`: the binding inventory a set of compiles implies.
//!
//! It compiles each job of a jobs file once, each into a new directory, and writes the
//! `binding_inventory` those exports imply: one job per exported contract of a source that compiled
//! (expected to compile), one job per source that failed (expected to fail, with its observed
//! exit), and one pair per MIR stage whose pass is `dce`, bound by `WPGatePair.refines`. The bases
//! are the ones given, and the allowed patches are the checkout's commits between the base and
//! `HEAD`.
//!
//! The inventory is written in the directory the sources are relative to, so the gate reads it
//! with the same paths; it is checked as the gate loads it before it is written.

use super::{Compile, is_id, job_closure, parallel, read_doc, source_path, validate};
use crate::{Error, Result, util};
use solar_certify_schema::{
    Body,
    binding::{
        AllowedPatch, Base, BindingInventory, Checker, Expect, ExpectedCompiler, InputKind, Job,
        Pair,
    },
    manifest::{SourceFile, StageKind, StageManifest},
};
use std::path::{Path, PathBuf};

/// The pass whose transitions are bound.
pub const PASS: &str = "dce";
/// The theorem that binds a pair.
pub const THEOREM: &str = "WPGatePair.refines";

/// One entry of a jobs file: `{"jobs": [{"id", "source", "options"}]}`; other fields are ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobSpec {
    /// Its id.
    pub id: String,
    /// The source, relative to the base directory.
    pub source: String,
    /// solar's options.
    pub options: Vec<String>,
}

/// Reads a jobs file.
pub fn read_jobs(path: &Path) -> Result<Vec<JobSpec>> {
    let text = util::read_to_string(path)?;
    let bad = |why: String| Error::refused(format!("{}: {why}", path.display()));
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| bad(format!("not JSON: {e}")))?;
    let Some(jobs) = value.get("jobs").and_then(|j| j.as_array()) else {
        return Err(bad("no `jobs` array".to_string()));
    };
    let mut specs = Vec::new();
    for (i, job) in jobs.iter().enumerate() {
        let field = |name: &str| {
            job.get(name)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| bad(format!("job {i} has no string `{name}`")))
        };
        let options = job
            .get("options")
            .and_then(|o| o.as_array())
            .and_then(|o| o.iter().map(|w| w.as_str().map(str::to_string)).collect())
            .ok_or_else(|| bad(format!("job {i} has no string array `options`")))?;
        specs.push(JobSpec { id: field("id")?, source: field("source")?, options });
    }
    Ok(specs)
}

/// Where discovery reads and writes.
#[derive(Clone, Debug)]
pub struct Options {
    /// The jobs file.
    pub jobs: PathBuf,
    /// The directory the sources are relative to; the inventory is written in it.
    pub base: PathBuf,
    /// The run's directory, which must not exist.
    pub work: PathBuf,
    /// The inventory to write.
    pub out: PathBuf,
    /// The checkout whose commits over the base are the allowed patches.
    pub checkout: PathBuf,
    /// The bases.
    pub bases: Vec<Base>,
    /// How many compiles run at a time.
    pub parallel: usize,
}

/// What discovery found besides the inventory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovered {
    /// The inventory written.
    pub inventory: BindingInventory,
    /// Sources that compiled without exporting a contract, which the inventory cannot hold.
    pub no_contract: Vec<String>,
}

/// What one compile exported.
struct Compiled {
    exit: i32,
    contracts: Vec<(String, StageManifest)>,
}

/// The input kind of a source, by its extension.
pub fn input_kind(source: &str) -> InputKind {
    if source.ends_with(".mir") { InputKind::Mir } else { InputKind::Sol }
}

/// A contract name for a job whose compile failed: the source's file stem as an identifier.
pub fn failed_contract(source: &str) -> String {
    let stem = Path::new(source).file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    let mut name: String =
        stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        name.insert(0, '_');
    }
    name
}

fn compile_one(
    compile: &dyn Compile,
    spec: &JobSpec,
    source: &Path,
    dir: &Path,
) -> Result<Compiled> {
    util::create_dir(dir)?;
    let source_sha256 = util::sha256_file(source)?;
    let job = Job {
        id: spec.id.clone(),
        source: spec.source.clone(),
        source_sha256,
        input: input_kind(&spec.source),
        contract: failed_contract(&spec.source),
        options: spec.options.clone(),
        expect: Expect::Compiles,
        source_closure_sha256: None,
        sources: vec![SourceFile { path: spec.source.clone(), sha256: source_sha256 }],
    };
    let gen_dir = dir.join("gen");
    let exit = compile.compile(&job, source, &gen_dir)?;
    let mut contracts = Vec::new();
    if exit == 0
        && let Ok(entries) = std::fs::read_dir(&gen_dir)
    {
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().join("stages.json").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let bytes = util::read(&gen_dir.join(&name).join("stages.json"))?;
            let manifest: StageManifest = read_doc(&bytes)
                .map_err(|e| Error::refused(format!("{}: {name}/stages.json: {e}", spec.id)))?;
            contracts.push((name, manifest));
        }
    }
    Ok(Compiled { exit, contracts })
}

/// The sources an export read, relative to `base`, sorted by path.
fn relative_sources(base: &Path, sources: &[SourceFile]) -> Result<Vec<SourceFile>> {
    let mut out = Vec::new();
    for s in sources {
        let path = Path::new(&s.path);
        let path = if path.is_absolute() { path.to_path_buf() } else { base.join(path) };
        let real = path.canonicalize().unwrap_or(path);
        let rel = real
            .strip_prefix(base)
            .map_err(|_| Error::refused(format!("the compile read {} outside the base", s.path)))?;
        out.push(SourceFile { path: rel.display().to_string(), sha256: s.sha256 });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The checkout's commits over `base`, oldest first, with their titles.
fn patches(checkout: &Path, base: &Base) -> Result<Vec<AllowedPatch>> {
    let range = format!("{}..HEAD", base.commit);
    let list = super::git(checkout, &["rev-list", "--reverse", &range]).map_err(Error::refused)?;
    list.lines()
        .filter(|l| !l.is_empty())
        .map(|commit| {
            let title = super::git(checkout, &["log", "-1", "--format=%s", commit])
                .map_err(Error::refused)?;
            Ok(AllowedPatch {
                repository: base.repository.clone(),
                commit: commit.to_string(),
                title,
            })
        })
        .collect()
}

/// Compiles every job once and writes the inventory the exports imply.
pub fn discover(opts: &Options, compile: &dyn Compile) -> Result<Discovered> {
    let specs = read_jobs(&opts.jobs)?;
    let out_dir = opts.out.parent().map(Path::to_path_buf).unwrap_or_default();
    let (Ok(out_dir), Ok(base)) = (out_dir.canonicalize(), opts.base.canonicalize()) else {
        return Err(Error::refused("the inventory's directory and the base must exist"));
    };
    if out_dir != base {
        return Err(Error::refused(format!(
            "the inventory must be written in the base {}, since its sources are relative to it",
            base.display()
        )));
    }
    if opts.work.exists() {
        return Err(Error::refused(format!("{} already exists", opts.work.display())));
    }
    util::create_dir(&opts.work)?;
    for spec in &specs {
        if !is_id(&spec.id) {
            return Err(Error::refused(format!("job id `{}` is not a plain name", spec.id)));
        }
    }
    let compiled = parallel(&specs, opts.parallel, |spec| {
        let source = source_path(&base, &spec.source).map_err(Error::refused)?;
        compile_one(compile, spec, &source, &opts.work.join(&spec.id))
    });

    let mut jobs = Vec::new();
    let mut pairs = Vec::new();
    let mut no_contract = Vec::new();
    let mut commit: Option<String> = None;
    for (spec, compiled) in specs.iter().zip(compiled) {
        let compiled = compiled?;
        let source_sha256 = util::sha256_file(&base.join(&spec.source))?;
        let job = |id: String, contract: String, expect: Expect, sources: Vec<SourceFile>| {
            let mut job = Job {
                id,
                source: spec.source.clone(),
                source_sha256,
                input: input_kind(&spec.source),
                contract,
                options: spec.options.clone(),
                expect,
                source_closure_sha256: None,
                sources,
            };
            job.source_closure_sha256 = job_closure(&job).ok();
            job
        };
        let top = vec![SourceFile { path: spec.source.clone(), sha256: source_sha256 }];
        if compiled.exit != 0 {
            jobs.push(job(spec.id.clone(), failed_contract(&spec.source), Expect::Fails, top));
            continue;
        }
        if compiled.contracts.is_empty() {
            no_contract.push(spec.id.clone());
            continue;
        }
        for (contract, manifest) in compiled.contracts {
            let id = format!("{}-{contract}", spec.id);
            let this = manifest.compiler.commit.clone().unwrap_or_default();
            match &commit {
                None => commit = Some(this),
                Some(c) if *c != this => {
                    return Err(Error::refused(format!(
                        "{id} names compiler commit {this}, an earlier export {c}"
                    )));
                }
                Some(_) => {}
            }
            // NOTE: only MIR stages: the theorem binds MIR dce, not the EVM IR pass of that name.
            for stage in
                manifest.stages.iter().filter(|s| s.pass == PASS && s.kind == StageKind::Mir)
            {
                let Some(previous) = stage.previous.clone() else { continue };
                let stem = stage.file.trim_end_matches(".json");
                pairs.push(Pair {
                    id: format!("{id}-{stem}"),
                    job: id.clone(),
                    pass: PASS.to_string(),
                    pass_run: stage.pass_run,
                    previous,
                    file: stage.file.clone(),
                    module: String::new(),
                    theorem: THEOREM.to_string(),
                });
            }
            let sources = relative_sources(&base, &manifest.sources)?;
            jobs.push(job(id, contract, Expect::Compiles, sources));
        }
    }
    let Some(commit) = commit else {
        return Err(Error::refused("no job compiled, so no compiler commit is known"));
    };
    let mut allowed_patches = Vec::new();
    for base in &opts.bases {
        allowed_patches.extend(patches(&opts.checkout, base)?);
    }
    let inventory = BindingInventory {
        bases: opts.bases.clone(),
        allowed_patches,
        compiler: ExpectedCompiler { commit, binary_sha256: compile.binary_sha256() },
        // NOTE: the checker is not probed, so this pin matches no checker.
        checker: Checker {
            repository: String::new(),
            commit: String::new(),
            executable_sha256: util::sha256(b""),
            imports_sha256: util::sha256(b""),
            theorems: Vec::new(),
        },
        jobs,
        pairs,
    };
    let why = validate(&inventory, &base);
    if !why.is_empty() {
        return Err(Error::refused(format!("the discovered inventory: {}", why.join("; "))));
    }
    util::write(&opts.out, inventory.clone().write())?;
    Ok(Discovered { inventory, no_contract })
}
