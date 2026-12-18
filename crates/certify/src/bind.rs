//! `solar-certify bind INVENTORY --report REPORT [--wp-dir DIR] [--solar PATH]`: the binding gate.
//!
//! It compiles every job of a `binding_inventory` into a new output directory, checks each export
//! exactly (every stage document `stages.json` lists and nothing else, their digests, the chain of
//! stages, the compiler and the bytecode), asks Lean to check every pair's binding theorem
//! against the exported Lean files, runs the refusing controls, and writes a `binding_report`.
//!
//! The gate fails closed: an inventory entry without a result, a failed check, a stale or
//! substituted import, a failed compile that left bindable files, or an error anywhere makes the
//! report fail and the command exit non-zero. Lean is read only through the `lean_report` it
//! writes.

use crate::{
    Error, Result,
    resources::Roots,
    run,
    step::{self, Step},
    store::{self, Store},
    util::{self, HeldExe},
};
use solar_certify_schema::{
    Body, Sha256,
    binding::{
        BindingInventory, BindingReport, Checker, CheckerObserved, ControlResult, DigestChain,
        Expect, ImportDigest, InputKind, Job, JobResult, Outcome, Pair, PairResult, StageDigest,
    },
    lean::{LeanReport, TheoremStatus},
    manifest::{Remapping, SourceFile, StageEntry, StageManifest, closure_sha256},
    run::Admission,
    stage::Stage,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

pub mod discover;

/// The axioms a binding theorem may rest on.
pub const ALLOWED_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];

/// The name prefixes of files a compile may export; a failed compile must leave none.
const BINDABLE_PREFIXES: &[&str] = &[
    "Stage",
    "Mir",
    "Sched",
    "Evm",
    "stages",
    "stage_schedule",
    "manifest",
    "Manifest",
    "Bytecode",
];

/// The hidden directories the exporter writes before it publishes.
const STAGING_DIRS: &[&str] = &[".staging", ".pending"];

/// The files of a contract's export besides the stage documents and their Lean siblings.
const EXPORT_FILES: &[&str] = &[
    "stages.json",
    "manifest.json",
    "stage_schedule.json",
    "Schedule.json",
    "Manifest.lean",
    "Bytecode.lean",
];

/// Whether `name` is a file a compile exports, or a directory it stages them in.
pub fn is_bindable(name: &str) -> bool {
    if STAGING_DIRS.contains(&name) {
        return true;
    }
    let document = name.ends_with(".json") || name.ends_with(".lean");
    document && BINDABLE_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Whether `name` names a stage document: `Stage0.json`, `Sched.json`, `Mir<N>.json` or
/// `Evm<N>.json`.
pub fn is_stage_document(name: &str) -> bool {
    let numbered = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(".json"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    matches!(name, "Stage0.json" | "Sched.json") || numbered("Mir") || numbered("Evm")
}

/// The Lean file of the same stage as a stage document.
pub fn lean_sibling(document: &str) -> String {
    format!("{}.lean", document.strip_suffix(".json").unwrap_or(document))
}

/// The SHA-256 of a job's options, one per line, each line ending in a newline.
pub fn options_sha256(options: &[String]) -> Sha256 {
    let mut text = String::new();
    for o in options {
        text.push_str(o);
        text.push('\n');
    }
    util::sha256(text.as_bytes())
}

/// Whether an option is one the gate owns or one that stops solar before it compiles.
///
/// The gate also owns the input language: it takes it from the job's `input`, so `--language`
/// would let the options compile the source as another kind than the inventory declares.
pub fn is_gate_option(option: &str) -> bool {
    matches!(option, "--version" | "--help" | "-h" | "-V" | "-" | "-o")
        || (option.starts_with("-o") && !option.starts_with("--"))
        || [
            "--emit",
            "--out-dir",
            "--language",
            "--standard-json",
            "-Zemit-lean-stages",
            "-Zlean-stages-namespace",
        ]
        .iter()
        .any(|p| option.starts_with(p))
}

/// The options solar reads its value from the next argument for, when given without `=`.
const VALUED_OPTIONS: &[&str] = &[
    "--base-path",
    "--include-path",
    "-I",
    "--allow-paths",
    "--threads",
    "--jobs",
    "-j",
    "--evm-version",
    "--stop-after",
    "--optimize",
    "-O",
    "--optimize-runs",
    "--revert-strings",
    "--libraries",
    "--color",
    "--error-format",
    "--error-format-human",
    "--diagnostic-width",
    "--allow",
    "-Z",
];

/// The arguments of a job's options that solar would read as more input files: every argument
/// that is neither an option, a remapping nor the value of the option before it.
///
/// NOTE: an unknown option that takes a separate value makes its value count as an input file,
/// so such a job is refused rather than compiled with a file the closure may not hold.
pub fn extra_inputs(options: &[String]) -> Vec<&str> {
    let mut extra = Vec::new();
    let mut value_next = false;
    for option in options {
        if std::mem::take(&mut value_next) {
            continue;
        }
        if option.starts_with('-') {
            value_next = VALUED_OPTIONS.contains(&option.as_str());
        } else if !option.contains('=') {
            extra.push(option.as_str());
        }
    }
    extra
}

/// The import remappings a job's options give: every `[context:]prefix=path` argument.
pub fn remappings(options: &[String]) -> Vec<Remapping> {
    options
        .iter()
        .filter(|o| !o.starts_with('-'))
        .filter_map(|o| {
            let (lhs, path) = o.split_once('=')?;
            let (context, prefix) = lhs.split_once(':').unwrap_or(("", lhs));
            Some(Remapping { context: context.into(), prefix: prefix.into(), path: path.into() })
        })
        .collect()
}

/// Refuses a run during which the executable it ran changed (it existed before and is now
/// different or gone).
pub fn executable_unchanged(
    path: &Path,
    before: Option<Sha256>,
    after: Option<Sha256>,
) -> Result<()> {
    match (before, after) {
        (Some(b), a) if a != Some(b) => Err(Error::refused(format!(
            "{} changed during the run: SHA-256 {b} before, {} after",
            path.display(),
            a.map_or("none".to_string(), |a| a.to_string())
        ))),
        _ => Ok(()),
    }
}

/// Copies a job's closure from the inventory's directory `dir` into the new directory `input`,
/// reading each file once and hashing the bytes it writes; returns the files whose copies are not
/// the inventory's.
pub fn snapshot_closure(job: &Job, dir: &Path, input: &Path) -> Result<Vec<String>> {
    let mut why = Vec::new();
    for s in &job.sources {
        let from = match source_path(dir, &s.path) {
            Ok(p) => p,
            Err(e) => {
                why.push(e);
                continue;
            }
        };
        let Ok(bytes) = util::read(&from) else {
            why.push(format!("closure file {} cannot be read", s.path));
            continue;
        };
        let to = input.join(&s.path);
        if let Some(parent) = to.parent() {
            util::create_dir(parent)?;
        }
        util::write(&to, &bytes)?;
        let sha = util::sha256_file(&to)?;
        if sha != s.sha256 || sha != util::sha256(&bytes) {
            why.push(format!(
                "closure file {} has SHA-256 {sha}, the inventory says {}",
                s.path, s.sha256
            ));
        }
    }
    Ok(why)
}

/// The input kind of a source, by its extension.
pub fn input_kind(source: &str) -> Option<InputKind> {
    match Path::new(source).extension()?.to_str()? {
        "sol" => Some(InputKind::Sol),
        "mir" => Some(InputKind::Mir),
        _ => None,
    }
}

/// The closure digest a job's sources and options imply, or why they have none (a path listed
/// twice).
pub fn job_closure(job: &Job) -> std::result::Result<Sha256, String> {
    closure_sha256(&job.sources, &remappings(&job.options))
}

fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// The source a job names, inside the inventory's directory.
fn source_path(dir: &Path, source: &str) -> std::result::Result<PathBuf, String> {
    let rel = Path::new(source);
    if source.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("source `{source}` escapes the inventory's directory"));
    }
    let path = dir.join(rel);
    let (Ok(real), Ok(root)) = (path.canonicalize(), dir.canonicalize()) else {
        return Err(format!("source `{source}` does not exist"));
    };
    if !real.starts_with(&root) {
        return Err(format!("source `{source}` escapes the inventory's directory"));
    }
    if !real.is_file() {
        return Err(format!("source `{source}` is not a file"));
    }
    Ok(path)
}

/// The inventory's own errors: duplicate ids, pairs of unknown or failing jobs, sources outside
/// its directory, malformed commits and names.
pub fn validate(inventory: &BindingInventory, dir: &Path) -> Vec<String> {
    let mut why = Vec::new();
    if inventory.bases.is_empty() {
        why.push("the inventory names no base".to_string());
    }
    if inventory.jobs.is_empty() {
        why.push("the inventory has no job".to_string());
    }
    for c in inventory
        .bases
        .iter()
        .map(|b| &b.commit)
        .chain(inventory.allowed_patches.iter().map(|p| &p.commit))
        .chain([&inventory.compiler.commit, &inventory.checker.commit])
    {
        if !is_commit(c) {
            why.push(format!("`{c}` is not a commit of 40 lowercase hex digits"));
        }
    }
    if inventory.checker.theorems.is_empty() {
        why.push("the checker pins no theorem".to_string());
    }
    for t in &inventory.checker.theorems {
        if !t.statement.contains("{before}") || !t.statement.contains("{after}") {
            why.push(format!(
                "checker theorem {}: its statement names not both {{before}} and {{after}}",
                t.name
            ));
        }
    }
    let mut jobs = BTreeMap::new();
    for job in &inventory.jobs {
        if !is_id(&job.id) {
            why.push(format!("job id `{}` is not a plain name", job.id));
        }
        if jobs.insert(job.id.as_str(), job).is_some() {
            why.push(format!("job id `{}` is not unique", job.id));
        }
        if run::check_contract(&job.contract).is_err() {
            why.push(format!("job `{}`: contract `{}` is not an identifier", job.id, job.contract));
        }
        let extension = match job.input {
            InputKind::Sol => ".sol",
            InputKind::Mir => ".mir",
        };
        if !job.source.ends_with(extension) {
            why.push(format!(
                "job `{}`: source `{}` is not a {extension} file",
                job.id, job.source
            ));
        }
        if let Err(e) = source_path(dir, &job.source) {
            why.push(format!("job `{}`: {e}", job.id));
        }
        for option in job.options.iter().filter(|o| is_gate_option(o)) {
            why.push(format!(
                "job `{}`: option `{option}` is the gate's or stops the compile",
                job.id
            ));
        }
        for input in extra_inputs(&job.options) {
            why.push(format!(
                "job `{}`: option `{input}` is another input file; a job compiles its source only",
                job.id
            ));
        }
        match job.sources.iter().find(|s| s.path == job.source) {
            None => {
                why.push(format!("job `{}`: its sources omit its source {}", job.id, job.source))
            }
            Some(s) if s.sha256 != job.source_sha256 => why.push(format!(
                "job `{}`: its sources give {} SHA-256 {}, not {}",
                job.id, job.source, s.sha256, job.source_sha256
            )),
            Some(_) => {}
        }
        let mut paths = BTreeSet::new();
        for s in &job.sources {
            if !paths.insert(s.path.as_str()) {
                why.push(format!("job `{}`: source {} is listed twice", job.id, s.path));
            }
            if let Err(e) = source_path(dir, &s.path) {
                why.push(format!("job `{}`: {e}", job.id));
            }
        }
        if job.expect == Expect::Fails && job.sources.len() != 1 {
            why.push(format!("job `{}`: a job that must fail lists its source only", job.id));
        }
        match job.source_closure_sha256 {
            None => why.push(format!("job `{}`: no source_closure_sha256", job.id)),
            Some(pin) => match job_closure(job) {
                Err(e) => why.push(format!("job `{}`: its closure has no digest: {e}", job.id)),
                Ok(closure) if closure != pin => why.push(format!(
                    "job `{}`: source_closure_sha256 {pin} is not {closure}, the closure of its sources and remappings",
                    job.id
                )),
                Ok(_) => {}
            },
        }
    }
    let mut transitions = BTreeSet::new();
    for pair in &inventory.pairs {
        if !transitions.insert((&pair.job, &pair.previous, &pair.file)) {
            why.push(format!(
                "pair `{}`: transition {} -> {} of job `{}` is listed twice",
                pair.id, pair.previous, pair.file, pair.job
            ));
        }
    }
    let mut pairs = BTreeSet::new();
    for pair in &inventory.pairs {
        if !is_id(&pair.id) {
            why.push(format!("pair id `{}` is not a plain name", pair.id));
        }
        if !pairs.insert(pair.id.as_str()) {
            why.push(format!("pair id `{}` is not unique", pair.id));
        }
        match jobs.get(pair.job.as_str()) {
            None => why.push(format!("pair `{}` names unknown job `{}`", pair.id, pair.job)),
            Some(job) if job.expect != Expect::Compiles => {
                why.push(format!("pair `{}` names job `{}`, which must fail", pair.id, pair.job))
            }
            Some(_) => {}
        }
        for file in [&pair.previous, &pair.file] {
            if !is_stage_document(file) {
                why.push(format!("pair `{}`: `{file}` is not a stage document", pair.id));
            }
        }
    }
    why
}

/// Refuses an inventory without the compiler's digest by name, before the strict reader, whose
/// error for a `null` would not name the field. Text that is not JSON is left to the reader.
fn compiler_digest_present(text: &str) -> std::result::Result<(), Vec<String>> {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(text) else { return Ok(()) };
    let Some(compiler) = doc.pointer("/body/compiler").and_then(|c| c.as_object()) else {
        return Ok(());
    };
    let why = match compiler.get("binary_sha256") {
        None => "is missing",
        Some(serde_json::Value::Null) => "is null",
        Some(_) => return Ok(()),
    };
    Err(vec![format!(
        "the inventory's compiler.binary_sha256 {why}: the gate runs only a pinned compiler"
    )])
}

/// An inventory read once: its bytes' digest and, when it parses and is valid, its body.
#[derive(Debug)]
pub struct Loaded {
    /// The SHA-256 of the bytes read.
    pub sha256: Sha256,
    /// The inventory, or why it is refused.
    pub inventory: std::result::Result<BindingInventory, Vec<String>>,
    /// The directory its sources are relative to.
    pub dir: PathBuf,
}

/// Reads an inventory: its bytes are read once, digested and parsed from the same buffer.
pub fn load(path: &Path) -> Result<Loaded> {
    let bytes = util::read(path)?;
    let sha256 = util::sha256(&bytes);
    let dir = path.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let dir = if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir };
    let inventory = std::str::from_utf8(&bytes)
        .map_err(|e| vec![format!("the inventory is not UTF-8: {e}")])
        .and_then(|text| {
            compiler_digest_present(text)?;
            BindingInventory::read(text).map_err(|e| vec![format!("the inventory: {e}")])
        })
        .and_then(|inv| {
            let why = validate(&inv, &dir);
            if why.is_empty() { Ok(inv) } else { Err(why) }
        });
    Ok(Loaded { sha256, inventory, dir })
}

/// Runs git in `dir` on the repository found there alone; returns its output, trimmed.
fn git(dir: &Path, args: &[&str]) -> std::result::Result<String, String> {
    git_bytes(dir, args).map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

/// Runs git in `dir` on the repository found there and its local objects alone
/// ([`crate::pins::git`]); returns its output as it wrote it.
fn git_bytes(dir: &Path, args: &[&str]) -> std::result::Result<Vec<u8>, String> {
    let out = crate::pins::git(dir, args).map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// Why the checkout's history may not be the history its objects store: replacement refs, a
/// grafts file or a shallow clone each make git report parents a commit does not have.
fn rewritten_history(checkout: &Path) -> Vec<String> {
    let mut why = Vec::new();
    match git(checkout, &["for-each-ref", "--format=%(refname)", "refs/replace/"]) {
        Ok(refs) if refs.is_empty() => {}
        Ok(refs) => why.push(format!(
            "the solar checkout has replacement refs [{}]",
            refs.lines().collect::<Vec<_>>().join(", ")
        )),
        Err(e) => why.push(format!("the solar checkout: {e}")),
    }
    match git(checkout, &["rev-parse", "--git-path", "info/grafts"]) {
        Ok(grafts) => {
            let grafts = checkout.join(grafts);
            if std::fs::symlink_metadata(&grafts).is_ok() {
                why.push(format!("the solar checkout has a grafts file {}", grafts.display()));
            }
        }
        Err(e) => why.push(format!("the solar checkout: {e}")),
    }
    match git(checkout, &["rev-parse", "--is-shallow-repository"]) {
        Ok(shallow) if shallow == "false" => {}
        Ok(_) => why.push("the solar checkout is a shallow clone".to_string()),
        Err(e) => why.push(format!("the solar checkout: {e}")),
    }
    why
}

/// The bytes of the commit object stored as `id` (`git cat-file commit`), whatever a replacement
/// or graft says, once they are checked to be that commit: the SHA-1 of `commit <size>\0` and the
/// bytes, or their SHA-256 for a 64-digit ID, must be `id`, so an object stored under another
/// commit's ID is refused rather than read as that commit.
fn verified_commit(checkout: &Path, id: &str) -> std::result::Result<Vec<u8>, String> {
    use sha2::Digest;
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    if !matches!(id.len(), 40 | 64) || !id.chars().all(hex) {
        return Err(format!("{id} is not a full commit ID"));
    }
    let body = git_bytes(checkout, &["cat-file", "commit", id])?;
    let mut object = format!("commit {}\0", body.len()).into_bytes();
    object.extend_from_slice(&body);
    let digest = if id.len() == 40 {
        alloy_primitives::hex::encode(sha1::Sha1::digest(&object))
    } else {
        alloy_primitives::hex::encode(sha2::Sha256::digest(&object))
    };
    if digest != id {
        return Err(format!("the object stored as commit {id} hashes to {digest}"));
    }
    Ok(body)
}

/// The parents a commit object's header lists.
fn commit_parents(body: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(body)
        .lines()
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.strip_prefix("parent "))
        .map(str::to_string)
        .collect()
}

/// Checks that the checkout's `HEAD` is one of the bases plus exactly the allowed patches of its
/// repository, in order, reading each commit's parent from its stored object: from `HEAD`, each
/// allowed patch, last first, has that one parent, and the first's is the base. Every object
/// read, the base's included, must hash to the ID it is stored as (`verified_commit`). A
/// checkout with replacement refs, grafts or a shallow history is refused. Returns why not.
pub fn check_bases(checkout: &Path, inventory: &BindingInventory) -> Vec<String> {
    let head = match git(checkout, &["rev-parse", "--verify", "HEAD^{commit}"]) {
        Ok(h) => h,
        Err(e) => return vec![format!("the solar checkout: {e}")],
    };
    let rewritten = rewritten_history(checkout);
    if !rewritten.is_empty() {
        return rewritten;
    }
    let mut tried = Vec::new();
    'bases: for base in &inventory.bases {
        let patches: Vec<&str> = inventory
            .allowed_patches
            .iter()
            .filter(|p| p.repository == base.repository)
            .map(|p| p.commit.as_str())
            .collect();
        // The commits above the base, newest first, as their stored objects chain them.
        let mut above = Vec::new();
        let mut at = head.clone();
        while at != base.commit && above.len() < patches.len() {
            let parents = match verified_commit(checkout, &at) {
                Ok(body) => commit_parents(&body),
                Err(e) => {
                    tried.push(format!("over base {}: {e}", base.commit));
                    continue 'bases;
                }
            };
            let [parent] = parents.as_slice() else {
                tried.push(format!(
                    "over base {} commit {at} has {} parents, not one",
                    base.commit,
                    parents.len()
                ));
                continue 'bases;
            };
            above.push(at);
            at = parent.clone();
        }
        above.reverse();
        if at == base.commit && above == patches {
            match verified_commit(checkout, &at) {
                Ok(_) => return Vec::new(),
                Err(e) => {
                    tried.push(format!("over base {}: {e}", base.commit));
                    continue;
                }
            }
        }
        tried.push(format!(
            "over base {} HEAD's stored history is [{}] above {at}, the allowed patches are [{}]",
            base.commit,
            above.join(", "),
            patches.join(", ")
        ));
    }
    let mut why = vec![format!("HEAD {head} is not a base plus exactly the allowed patches")];
    why.extend(tried);
    why
}

/// Runs the gate's commands through the step wrapper: a memory-capped child cgroup of a delegated
/// parent, when there is one, whose admission is written as a document, and the read-only-home
/// sandbox with one writable directory.
#[derive(Clone, Debug)]
pub struct StepRunner {
    /// The delegated cgroup to make each step's cgroup in.
    pub cgroup_parent: Option<String>,
    /// Each step's memory cap, in MB.
    pub memory_mb: u64,
    /// Where the admissions go.
    pub admission_dir: PathBuf,
    /// Whether to run in the sandbox.
    pub sandbox: bool,
    /// The cgroup and process roots.
    pub roots: Roots,
}

impl StepRunner {
    /// The step that runs `unit`, writable only in `rw`.
    pub fn step(&self, unit: &str, rw: &Path) -> Step {
        Step {
            rw: self.sandbox.then(|| rw.to_path_buf()),
            cgroup_parent: self.cgroup_parent.clone(),
            memory_mb: self.memory_mb,
            unit: unit.to_string(),
            admission: self
                .cgroup_parent
                .as_ref()
                .map(|_| self.admission_dir.join(format!("{}.json", step::cgroup_name(unit)))),
            ..Default::default()
        }
    }

    /// Runs the held executable `exe` with the arguments `args` in `cwd`, writable only in
    /// `rw`: with only the variables `env` gives when it is set, and the caller's otherwise.
    /// Returns its exit status.
    ///
    /// NOTE: the process executes the file `exe` holds open, never a path, and the step wrapper
    /// itself sets the directory and the variables on it, so no other program starts the command
    /// and no change at `exe`'s path or its parents reaches it.
    pub fn run(
        &self,
        unit: &str,
        rw: &Path,
        cwd: Option<&Path>,
        env: Option<&[(&str, String)]>,
        exe: &HeldExe,
        args: &[String],
    ) -> Result<i32> {
        let mut argv = vec![exe.path().display().to_string()];
        argv.extend(args.iter().cloned());
        // NOTE: both directories absolute, since the sandbox mounts the writable one over its
        // read-only home and enters the step's directory only once it is set up.
        let absolute = |p: &Path| {
            std::path::absolute(p)
                .map_err(|e| Error::io(format!("resolving the step directory {}", p.display()), e))
        };
        let mut step = self.step(unit, &absolute(rw)?);
        step.cwd = cwd.map(absolute).transpose()?;
        step.env = env.map(|env| env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect());
        step.exec_fd = Some(exe.fd());
        step::run(&step, &self.roots, &argv)
    }

    /// Runs the held executable `exe`, an entry of `store`, with the arguments `args`, in the
    /// store's directory `cwd` (relative to it), writable only in `rw`, with only the variables
    /// `env` gives: in the sandbox, which mounts the store from the descriptor it is held open at
    /// ([`crate::sandbox::STORE_MOUNT`]), so every path below the store that the command is given,
    /// or finds from its own path, resolves through that descriptor. Without the sandbox it runs
    /// nothing. Returns its exit status.
    ///
    /// NOTE: the process opens the entry by its path in the mount, checks that it is the file
    /// `exe` holds open and executes that file ([`crate::sandbox::spawn_held`]), so its own path
    /// (`/proc/self/exe`) is the mount's.
    #[allow(clippy::too_many_arguments)]
    pub fn run_stored(
        &self,
        unit: &str,
        rw: &Path,
        store: &Store,
        cwd: &Path,
        env: &[(&str, String)],
        exe: &HeldExe,
        args: &[String],
    ) -> Result<i32> {
        if !self.sandbox {
            return Err(Error::refused(format!(
                "{} runs from the store only through its held descriptor, which only the sandbox \
                 mounts",
                exe.path().display()
            )));
        }
        let mounted = |rel: &Path| -> Result<PathBuf> {
            let rel = store.relative(&store.root().join(rel))?;
            Ok(Path::new(crate::sandbox::STORE_MOUNT).join(rel))
        };
        let mut argv = vec![mounted(&store.relative(exe.path())?)?.display().to_string()];
        argv.extend(args.iter().cloned());
        let rw = std::path::absolute(rw)
            .map_err(|e| Error::io(format!("resolving the step directory {}", rw.display()), e))?;
        let mut step = self.step(unit, &rw);
        step.cwd = Some(mounted(cwd)?);
        step.env = Some(env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect());
        step.store_fd = Some(store.fd());
        step.exec_fd = Some(exe.fd());
        step::run(&step, &self.roots, &argv)
    }

    /// The admissions the steps wrote.
    pub fn admissions(&self) -> Result<Vec<Admission>> {
        step::admissions(&self.admission_dir)
    }
}

/// The name of one step of a binding run, which names its cgroup and admission record:
/// `bind-<control>-<job>-<step>`, where the control is `main` for the inventory's own run and the
/// step is `run<N>-compile` for a compile and `<pair>-lean` for a pair's Lean check, so no run
/// or control overwrites another's record.
pub fn step_unit(control: &str, job: &str, step: &str) -> String {
    format!("bind-{control}-{job}-{step}")
}

/// The compiler the gate runs.
pub trait Compile: Sync {
    /// Compiles `source` with the job's options, exporting into `gen_dir`, as the step `unit`
    /// ([`step_unit`]); returns the exit status.
    fn compile(&self, job: &Job, source: &Path, gen_dir: &Path, unit: &str) -> Result<i32>;
    /// The SHA-256 of the binary that compiles.
    fn binary_sha256(&self) -> Sha256;
}

/// solar, run through the step wrapper.
#[derive(Debug)]
pub struct Solar {
    /// The binary, held open: every compile runs the file opened.
    pub exe: HeldExe,
    /// Its SHA-256, taken once before any compile.
    pub sha256: Sha256,
    /// How it runs.
    pub runner: StepRunner,
}

impl Solar {
    /// The binary at `path`, opened and digested once.
    pub fn new(path: PathBuf, runner: StepRunner) -> Result<Self> {
        let exe = HeldExe::open(&path)?;
        let sha256 = exe.sha256()?;
        Ok(Self { exe, sha256, runner })
    }

    /// A read-only copy of the binary at `path` in `store` (its entry `solar`), read once and
    /// digested through the copy held open: every compile runs the copy, so changing the binary
    /// at `path` afterwards changes nothing.
    pub fn snapshot(path: &Path, store: &Store, runner: StepRunner) -> Result<Self> {
        let exe = store.file(path, "solar")?;
        let sha256 = exe.sha256()?;
        Ok(Self { exe, sha256, runner })
    }

    /// The argument words of a job's compile (the source as given, so a `.mir` input stays one).
    pub fn argv(&self, job: &Job, source: &Path, gen_dir: &Path) -> Vec<String> {
        let mut argv = vec![self.exe.path().display().to_string()];
        argv.extend(job.options.iter().cloned());
        argv.push(source.display().to_string());
        // NOTE: the gate owns the emit options, so a MIR input compiles as a Solidity one does.
        argv.push("--emit=bin-runtime".into());
        argv.push(format!("-Zemit-lean-stages={}", gen_dir.display()));
        argv
    }
}

impl Compile for Solar {
    fn compile(&self, job: &Job, source: &Path, gen_dir: &Path, unit: &str) -> Result<i32> {
        let out = gen_dir.parent().unwrap_or(gen_dir);
        // NOTE: the compile runs in the inventory's directory with the job's relative source, so
        // stages.json records the source paths the job's closure lists.
        let depth = Path::new(&job.source).components().count();
        let root = source.ancestors().nth(depth).unwrap_or(out);
        let argv = self.argv(job, Path::new(&job.source), gen_dir);
        // The open binary is hashed again right before it runs, and must be unchanged, not even
        // written and put back, once it has run.
        let identity = self.exe.identity()?;
        let now = self.exe.sha256()?;
        if now != self.sha256 {
            return Err(Error::refused(format!(
                "solar binary {} changed: SHA-256 {now}, was {}",
                self.exe.path().display(),
                self.sha256
            )));
        }
        #[cfg(test)]
        tests::before_run();
        let exit = self.runner.run(unit, out, Some(root), None, &self.exe, &argv[1..])?;
        if self.exe.identity()? != identity || self.exe.sha256()? != self.sha256 {
            return Err(Error::refused(format!(
                "solar binary {} was rewritten during the compile",
                self.exe.path().display()
            )));
        }
        Ok(exit)
    }

    fn binary_sha256(&self) -> Sha256 {
        self.sha256
    }
}

/// What the gate asks Lean for one pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeanRequest {
    /// The pair.
    pub pair: Pair,
    /// The input stage's Lean file.
    pub before: PathBuf,
    /// Its SHA-256 as the export's check recorded it.
    pub before_sha256: Sha256,
    /// The output stage's Lean file.
    pub after: PathBuf,
    /// Its SHA-256 as the export's check recorded it.
    pub after_sha256: Sha256,
    /// Where Lean writes its `lean_report`.
    pub report: PathBuf,
    /// The build directory of this run alone, new and empty.
    pub build_dir: PathBuf,
    /// The input stage's definition (`namespace.definition`).
    pub before_definition: String,
    /// The output stage's definition.
    pub after_definition: String,
    /// The SHA-256 the inventory pins the checker executable to.
    pub checker_sha256: Sha256,
    /// The step that runs the check ([`step_unit`]).
    pub unit: String,
}

/// The Lean check of a pair's binding theorem; it answers only through the report it writes.
pub trait PairLean: Sync {
    /// Runs the check; returns its exit status.
    fn check(&self, request: &LeanRequest) -> Result<i32>;
    /// The SHA-256 of the checker executable as it is now.
    fn executable_sha256(&self) -> Result<Sha256>;
    /// The directory whose build products (`.olean` files) the check may import besides the
    /// export's Lean files.
    fn package_build(&self) -> Option<PathBuf> {
        None
    }
}

/// The binding package's own build of wpgate, run in the sandbox from a read-only copy of the
/// package in a store ([`package_view`]), every path of the store named where the sandbox mounts
/// it from its held descriptor ([`StepRunner::run_stored`]), as `<copy>/.lake/build/bin/wpgate pair
/// --before F --before-sha256 H --after F --after-sha256 H --report PATH` in the copy, with only
/// the copied toolchain's `bin` and the system's on `PATH`, that toolchain as `LEAN_SYSROOT`, the
/// copy's and the toolchain's libraries as `LEAN_PATH` and the run's own build directory in
/// `WPGATE_BUILD_DIR`.
#[derive(Debug)]
pub struct Wpgate {
    /// The read-only copy of the binding package in the store, a realpath: wpgate reads the
    /// package's sources and libraries there.
    pub wp_dir: PathBuf,
    /// The store's copy of the admitted Lean toolchain ([`Toolchain::admit`]): wpgate reads its
    /// library through `bin/lean` there.
    pub toolchain: PathBuf,
    /// The copy's wpgate, held open: every check runs the file opened.
    pub executable: HeldExe,
    /// How it runs.
    pub runner: StepRunner,
    /// The store the copies are in, kept as long as the checker.
    pub store: Store,
}

impl Wpgate {
    /// The checker of the package at `wp_dir`, with the admitted `toolchain`, run from a copy of
    /// the package made in the toolchain's store.
    ///
    /// NOTE: nothing runs to find the toolchain: the caller names it and the record admits its
    /// copy before any program starts; every check runs the copy of the package's executable
    /// ([`Self::check`]) with the package's files and the toolchain read from copies that no
    /// change to the originals reaches.
    pub fn new(toolchain: &Toolchain, wp_dir: &Path, runner: StepRunner) -> Result<Self> {
        let wp_dir = std::fs::canonicalize(wp_dir)
            .map_err(|e| Error::io(format!("resolving the package {}", wp_dir.display()), e))?;
        let store = toolchain.store().clone();
        let (view, executable) = package_view(&wp_dir, &store)?;
        let toolchain = toolchain.root().to_path_buf();
        Ok(Self { wp_dir: view, toolchain, executable, runner, store })
    }

    /// The path of the checker executable every check runs: the view's copy of the package's
    /// wpgate.
    pub fn executable(&self) -> PathBuf {
        self.executable.path().to_path_buf()
    }

    /// The argument words of a request: the program is the view's wpgate where the sandbox mounts
    /// the store ([`crate::sandbox::STORE_MOUNT`]).
    pub fn argv(&self, request: &LeanRequest) -> Result<Vec<String>> {
        Ok(vec![
            self.mounted(&self.executable())?.display().to_string(),
            "pair".into(),
            "--before".into(),
            request.before.display().to_string(),
            "--before-sha256".into(),
            request.before_sha256.to_string(),
            "--after".into(),
            request.after.display().to_string(),
            "--after-sha256".into(),
            request.after_sha256.to_string(),
            "--report".into(),
            request.report.display().to_string(),
        ])
    }

    /// The variables a check runs with: the toolchain first on `PATH` and as `LEAN_SYSROOT`, the
    /// package's and the toolchain's libraries as `LEAN_PATH`, and the run's build directory;
    /// the toolchain and the package named where the sandbox mounts the store, never by the
    /// store's own path.
    pub fn env(&self, request: &LeanRequest) -> Result<Vec<(&'static str, String)>> {
        let tc = self.mounted(&self.toolchain)?;
        let tc = tc.display();
        let lib = self.mounted(&self.wp_dir)?.join(".lake/build/lib/lean");
        Ok(vec![
            ("PATH", format!("{tc}/bin:/usr/bin:/bin")),
            ("LEAN_SYSROOT", tc.to_string()),
            ("LEAN_PATH", format!("{}:{tc}/lib/lean", lib.display())),
            ("WPGATE_BUILD_DIR", request.build_dir.display().to_string()),
        ])
    }

    /// Where the sandbox mounts `path`, a path below the store.
    fn mounted(&self, path: &Path) -> Result<PathBuf> {
        Ok(Path::new(crate::sandbox::STORE_MOUNT).join(self.store.relative(path)?))
    }

    /// Checks that the store's entry at the executable's path is the file held open, reached
    /// from the store's held descriptor.
    fn executable_in_store(&self) -> Result<()> {
        let executable = self.executable();
        let rel = self.store.relative(&executable)?;
        let held = self.executable.identity()?;
        if self.store.entry_id(&rel)? != (held[0] as u64, held[1] as u64) {
            return Err(Error::refused(format!(
                "{} is no longer the checker executable held open",
                executable.display()
            )));
        }
        Ok(())
    }
}

impl PairLean for Wpgate {
    fn package_build(&self) -> Option<PathBuf> {
        Some(self.wp_dir.join(".lake").join("build"))
    }

    fn executable_sha256(&self) -> Result<Sha256> {
        self.executable.sha256()
    }

    fn check(&self, request: &LeanRequest) -> Result<i32> {
        let run_dir = request.build_dir.parent().unwrap_or(&request.build_dir);
        // NOTE: the open copy must be the pinned executable before the run, by digest, and the
        // same file, unchanged, after it; the store's entry, reached from the store's held
        // descriptor, must be that file before and after, since wpgate runs and finds its package
        // from its path in the store's mount.
        let executable = self.executable();
        let held = self.executable.identity()?;
        self.executable_in_store()?;
        let before = self.executable.sha256().ok();
        if before != Some(request.checker_sha256) {
            return Err(Error::refused(format!(
                "checker executable {} has SHA-256 {}, the inventory pins {}",
                executable.display(),
                before.map_or("none".to_string(), |b| b.to_string()),
                request.checker_sha256
            )));
        }
        #[cfg(test)]
        tests::before_run();
        let exit = self.runner.run_stored(
            &request.unit,
            run_dir,
            &self.store,
            &self.store.relative(&self.wp_dir)?,
            &self.env(request)?,
            &self.executable,
            &self.argv(request)?[1..],
        )?;
        let after = self.executable.sha256().ok();
        executable_unchanged(&executable, before, after)?;
        if self.executable.identity()? != held || self.executable_in_store().is_err() {
            return Err(Error::refused(format!(
                "{} was replaced or rewritten during the run",
                executable.display()
            )));
        }
        Ok(exit)
    }
}

/// Makes a read-only copy of the package at `wp_dir`, a realpath, as the entry `wpgate` of
/// `store` and returns the copy's path and its wpgate, held open: every entry of the package but
/// `.lake` and `.git`, the package's `.lake/build/lib` when it has one, and in
/// `.lake/build/bin` only `wpgate`, the bytes of the package's `.lake/build/bin/wpgate` read
/// once.
///
/// NOTE: wpgate finds its package from its own path (`IO.appPath`), whose fourth parent is the
/// copy where the sandbox mounts the store ([`StepRunner::run_stored`]), and reads the package's
/// sources, libraries and toolchain file there; every symbolic
/// link in the copy resolves inside it ([`store::links_inside`]), so nothing the check reads is
/// a file of the package that can change after the copy.
pub fn package_view(wp_dir: &Path, store: &Store) -> Result<(PathBuf, HeldExe)> {
    let view = store.dir("wpgate")?;
    let entries = std::fs::read_dir(wp_dir)
        .map_err(|e| Error::io(format!("listing {}", wp_dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("listing {}", wp_dir.display()), e))?;
        let name = entry.file_name();
        if name != ".lake" && name != ".git" {
            store::copy_entry(&entry.path(), &view.join(&name))?;
        }
    }
    let build = view.join(".lake/build");
    store::make_dir(&view.join(".lake"))?;
    store::make_dir(&build)?;
    let lib = wp_dir.join(".lake/build/lib");
    if std::fs::symlink_metadata(&lib).is_ok() {
        store::copy_tree(&lib, &build.join("lib"))?;
    }
    store::make_dir(&build.join("bin"))?;
    let bytes = util::read(&wp_dir.join(".lake/build/bin/wpgate"))?;
    let copy = build.join("bin/wpgate");
    store::write_new(&copy, &bytes, 0o555)?;
    store::seal(&view)?;
    store::links_inside(&view, &view)?;
    let executable = store::held_copy(&copy, &bytes)?;
    Ok((view, executable))
}

/// A Lean toolchain the record admits: a read-only copy in a store of the directory given as an
/// absolute path, with `bin/lean` an executable regular file, every symbolic link in it naming a
/// file or directory in it, and every regular file in it as the record lists it
/// ([`crate::provenance::copy_toolchain`]). Everything after runs and reads the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    root: PathBuf,
    store: Store,
}

impl Toolchain {
    /// Admits the toolchain at `dir` against `record` (`tools/certify/toolchain.sha256` and its
    /// sibling `toolchain.files`), copying it into `store` and checking the copy, running
    /// nothing.
    pub fn admit(dir: &Path, record: &Path, store: &Store) -> Result<Self> {
        if !dir.is_absolute() {
            return Err(Error::refused(format!(
                "the Lean toolchain {} is not an absolute path",
                dir.display()
            )));
        }
        let root = crate::provenance::copy_toolchain(dir, record, store, None, &["lean"])?;
        Ok(Self { root, store: store.clone() })
    }

    /// The root of the toolchain's copy, a realpath.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The store the copy is in.
    pub fn store(&self) -> &Store {
        &self.store
    }
}

/// The directory of the elan toolchain the package at `wp_dir` names in its `lean-toolchain`
/// file, under `elan_home` (`ELAN_HOME`) or else `<home>/.elan` (`HOME`): elan's name for it,
/// `/` as `--` and `:` as `---`, under `toolchains`.
pub fn elan_toolchain(
    elan_home: Option<&str>,
    home: Option<&str>,
    wp_dir: &Path,
) -> Result<PathBuf> {
    let file = wp_dir.join("lean-toolchain");
    let name = util::read_to_string(&file)?.trim().to_string();
    let named = !name.is_empty()
        && !name.contains(char::is_whitespace)
        && !name.split(['/', ':']).any(|p| p.is_empty() || p == "." || p == "..");
    if !named {
        return Err(Error::refused(format!("{} is not one toolchain name", file.display())));
    }
    let elan = match (elan_home, home) {
        (Some(e), _) if !e.is_empty() => PathBuf::from(e),
        (_, Some(h)) if !h.is_empty() => Path::new(h).join(".elan"),
        _ => {
            return Err(Error::refused(
                "no Lean toolchain: neither ELAN_HOME nor HOME is set; pass --lean-toolchain",
            ));
        }
    };
    Ok(elan.join("toolchains").join(name.replace('/', "--").replace(':', "---")))
}

/// Points where a refusing control edits a run; every hook is a no-op by default.
pub trait Hooks: Sync {
    /// Before a job's output directory is made.
    fn before_compile(&self, _job: &Job, _out: &Path) -> Result<()> {
        Ok(())
    }
    /// After a compile; returns the exit status the gate sees.
    fn after_compile(&self, _job: &Job, _out: &Path, exit: i32) -> Result<i32> {
        Ok(exit)
    }
    /// Whether the gate leaves a pair without a result.
    fn skip_pair(&self, _pair: &Pair) -> bool {
        false
    }
    /// Before Lean runs, after the gate made its request and its run directory.
    fn before_lean(&self, _export: &Export, _request: &mut LeanRequest) -> Result<()> {
        Ok(())
    }
}

/// No edits.
#[derive(Debug, Default)]
pub struct NoHooks;

impl Hooks for NoHooks {}

/// A checked export: what later checks compare against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    /// `gen/<contract>`.
    pub dir: PathBuf,
    /// The Lean namespace of its stage definitions.
    pub namespace: String,
    /// The stages `stages.json` lists.
    pub stages: Vec<StageEntry>,
    /// Each stage document's SHA-256 as checked.
    pub documents: BTreeMap<String, Sha256>,
    /// Each stage's Lean file's SHA-256 as checked.
    pub lean: BTreeMap<String, Sha256>,
}

impl Export {
    fn entry(&self, file: &str) -> Option<&StageEntry> {
        self.stages.iter().find(|s| s.file == file)
    }

    /// A stage's definition, qualified by the namespace.
    pub fn definition(&self, entry: &StageEntry) -> String {
        format!("{}.{}", self.namespace, entry.definition)
    }
}

fn read_doc<T: Body>(bytes: &[u8]) -> std::result::Result<T, String> {
    std::str::from_utf8(bytes)
        .map_err(|e| e.to_string())
        .and_then(|t| T::read(t).map_err(|e| e.to_string()))
}

/// Checks a contract's export of a job that compiled. Returns its digest chain and what pairs
/// check against, or every reason it fails.
pub fn check_export(
    job: &Job,
    root: &Path,
    dir: &Path,
    inventory: &BindingInventory,
    binary_sha256: Sha256,
) -> std::result::Result<(DigestChain, Export), Vec<String>> {
    check_export_caught(job, root, dir, inventory, binary_sha256, &mut BTreeSet::new())
}

/// [`check_export`], recording in `caught` each control whose check refused the export.
fn check_export_caught(
    job: &Job,
    root: &Path,
    dir: &Path,
    inventory: &BindingInventory,
    binary_sha256: Sha256,
    caught: &mut BTreeSet<Control>,
) -> std::result::Result<(DigestChain, Export), Vec<String>> {
    let mut why = Vec::new();
    let Ok(manifest_bytes) = util::read(&dir.join("stages.json")) else {
        return Err(vec![format!(
            "{}: no stages.json: the compile exported no stages of the named contract",
            job.contract
        )]);
    };
    let manifest: StageManifest = match read_doc(&manifest_bytes) {
        Ok(m) => m,
        Err(e) => return Err(vec![format!("stages.json: {e}")]),
    };
    if manifest.contract != job.contract {
        why.push(format!("stages.json is of `{}`, not `{}`", manifest.contract, job.contract));
    }

    // The exact inventory of the directory.
    let listed: BTreeSet<&str> = manifest.stages.iter().map(|s| s.file.as_str()).collect();
    if listed.len() != manifest.stages.len() {
        why.push("stages.json lists a stage document twice".to_string());
    }
    let mut present = BTreeSet::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().is_ok_and(|t| !t.is_file()) {
                    why.push(format!("unexpected directory {name} in the export"));
                } else if is_stage_document(&name) {
                    present.insert(name);
                } else if !EXPORT_FILES.contains(&name.as_str())
                    && !(name.ends_with(".lean")
                        && listed.contains(name.replace(".lean", ".json").as_str()))
                {
                    why.push(format!("unexpected file {name} in the export"));
                }
            }
        }
        Err(e) => why.push(format!("cannot list the export: {e}")),
    }
    for extra in present.iter().filter(|p| !listed.contains(p.as_str())) {
        caught.insert(Control::ExtraFile);
        why.push(format!("extra stage document {extra} that stages.json does not list"));
    }
    for missing in listed.iter().filter(|l| !present.contains(**l)) {
        why.push(format!("missing stage document {missing} that stages.json lists"));
    }

    // Each document: its digest and what it says it is.
    let mut documents = BTreeMap::new();
    for entry in &manifest.stages {
        let Ok(bytes) = util::read(&dir.join(&entry.file)) else { continue };
        let sha = util::sha256(&bytes);
        if sha != entry.sha256 {
            why.push(format!(
                "{} has SHA-256 {sha}, stages.json says {}",
                entry.file, entry.sha256
            ));
        }
        documents.insert(entry.file.clone(), sha);
        match read_doc::<Stage>(&bytes) {
            Ok(stage) => {
                let kind = format!("{:?}", entry.kind).to_lowercase();
                if stage.contract != job.contract
                    || stage.pass != entry.pass
                    || stage.index != entry.index
                    || stage.program.kind() != kind
                {
                    why.push(format!("{} is not the stage stages.json lists", entry.file));
                }
            }
            Err(e) => why.push(format!("{}: {e}", entry.file)),
        }
    }

    // The chain: Stage0 first, then each stage after the one before it.
    match manifest.stages.first() {
        None => why.push("stages.json lists no stage".to_string()),
        Some(first) => {
            if first.file != "Stage0.json" || first.previous.is_some() {
                caught.insert(Control::Stage0Mislabelled);
                why.push(format!(
                    "Stage0 mislabelled: the first stage is {} after {:?}, not Stage0.json after none",
                    first.file, first.previous
                ));
            }
            let input = first.pass == "input";
            // NOTE: the source's own kind decides, never the declared one, which must agree.
            let observed = input_kind(&job.source);
            if observed != Some(job.input) {
                why.push(format!(
                    "the job declares a {:?} input, but its source {} is {}",
                    job.input,
                    job.source,
                    observed
                        .map_or("neither .sol nor .mir".to_string(), |k| format!("a {k:?} input"))
                ));
            }
            match observed.unwrap_or(job.input) {
                InputKind::Mir if !input => why.push(format!(
                    "Stage0 mislabelled: a MIR input's first stage is pass `input`, not `{}`",
                    first.pass
                )),
                InputKind::Sol if input => why.push(
                    "Stage0 mislabelled: a Solidity input's first stage is its lowering pass, not `input`"
                        .to_string(),
                ),
                _ => {}
            }
        }
    }
    for w in manifest.stages.windows(2) {
        if w[1].previous.as_deref() != Some(w[0].file.as_str()) {
            why.push(format!("{} follows {:?}, not {}", w[1].file, w[1].previous, w[0].file));
        }
        if w[1].file == "Stage0.json" {
            why.push("Stage0 mislabelled: Stage0.json is not first".to_string());
        }
    }

    // The bytecode and the compiler.
    if util::sha256(&manifest.bytecode.hex.0) != manifest.bytecode.sha256 {
        why.push("the bytecode's SHA-256 is not stages.json's".to_string());
    }
    let compiler = &manifest.compiler;
    if compiler.commit.as_deref() != Some(inventory.compiler.commit.as_str()) {
        caught.insert(Control::WrongCompiler);
        why.push(format!(
            "compiler commit {:?} is not the inventory's {}",
            compiler.commit, inventory.compiler.commit
        ));
    }
    if compiler.binary_sha256 != binary_sha256 {
        why.push(format!(
            "compiler binary {} is not the binary that ran ({binary_sha256})",
            compiler.binary_sha256
        ));
    }
    let pinned = inventory.compiler.binary_sha256;
    if compiler.binary_sha256 != pinned {
        why.push(format!("compiler binary {} is not the pinned {pinned}", compiler.binary_sha256));
    }
    if !compiler.tree_clean {
        why.push("the compiler was not built from a clean tree".to_string());
    }
    // The sources the compile read must be the job's closure exactly.
    let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut read = BTreeSet::new();
    for s in &manifest.sources {
        let path = Path::new(&s.path);
        let path = if path.is_absolute() { path.to_path_buf() } else { real_root.join(path) };
        let real = path.canonicalize().unwrap_or(path);
        match real.strip_prefix(&real_root) {
            Ok(rel) => {
                read.insert((rel.display().to_string(), s.sha256));
            }
            Err(_) => {
                why.push(format!("the compile read {} outside the closure's directory", s.path))
            }
        }
    }
    let listed: BTreeSet<(String, Sha256)> =
        job.sources.iter().map(|s| (s.path.clone(), s.sha256)).collect();
    for (path, sha) in read.difference(&listed) {
        why.push(format!("the compile read {path} ({sha}), which the job's closure does not list"));
    }
    for (path, sha) in listed.difference(&read) {
        why.push(format!("the job's closure lists {path} ({sha}), which the compile did not read"));
    }
    // NOTE: the closure is the one the export observed; the job's declared closure is only a pin
    // that must equal it.
    match (manifest.source_closure_sha256, job_closure(job)) {
        (None, _) => why.push("stages.json records no source closure".to_string()),
        (Some(_), Err(e)) => why.push(format!("the job's closure has no digest: {e}")),
        (Some(exported), Ok(closure)) if exported != closure => {
            why.push(format!("stages.json's source closure {exported} is not the job's {closure}"))
        }
        (Some(_), Ok(_)) => {}
    }
    let observed_sources: Vec<solar_certify_schema::manifest::SourceFile> = read
        .iter()
        .map(|(path, sha256)| solar_certify_schema::manifest::SourceFile {
            path: path.clone(),
            sha256: *sha256,
        })
        .collect();

    // Each stage's Lean file, as manifest.json lists it.
    let mut lean = BTreeMap::new();
    let listed_lean: BTreeMap<String, String> = util::read_to_string(&dir.join("manifest.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("stages").and_then(|s| s.as_array()).cloned())
        .map(|stages| {
            stages
                .iter()
                .filter_map(|s| {
                    Some((s.get("file")?.as_str()?.to_string(), s.get("sha256")?.as_str()?.into()))
                })
                .collect()
        })
        .unwrap_or_default();
    if listed_lean.is_empty() {
        why.push("manifest.json lists no Lean file".to_string());
    }
    for entry in &manifest.stages {
        let name = lean_sibling(&entry.file);
        match util::read(&dir.join(&name)) {
            Err(_) => why.push(format!("missing Lean file {name}")),
            Ok(bytes) => {
                let sha = util::sha256(&bytes);
                if listed_lean.get(&name) != Some(&sha.to_string()) {
                    why.push(format!("{name} (SHA-256 {sha}) is not listed so in manifest.json"));
                }
                lean.insert(name, sha);
            }
        }
    }

    if !why.is_empty() {
        return Err(why);
    }
    let chain = DigestChain {
        compiler_commit: inventory.compiler.commit.clone(),
        compiler_sha256: binary_sha256,
        compiler_tree_clean: compiler.tree_clean,
        source_sha256: job.source_sha256,
        options_sha256: options_sha256(&job.options),
        stage_manifest_sha256: util::sha256(&manifest_bytes),
        stages: manifest
            .stages
            .iter()
            .map(|s| StageDigest { file: s.file.clone(), sha256: s.sha256 })
            .collect(),
        runtime_sha256: manifest.bytecode.sha256,
        sources: observed_sources,
        remappings: manifest.remappings.clone(),
        source_closure_sha256: manifest.source_closure_sha256,
    };
    let export = Export {
        dir: dir.to_path_buf(),
        namespace: manifest.namespace,
        stages: manifest.stages,
        documents,
        lean,
    };
    Ok((chain, export))
}

/// Why a job's source closure on disk is not the one its inventory lists: each file hashed now.
pub fn closure_changes(job: &Job, dir: &Path) -> Vec<String> {
    let mut why = Vec::new();
    for s in &job.sources {
        let now = source_path(dir, &s.path).ok().and_then(|p| util::sha256_file(&p).ok());
        match now {
            None => why.push(format!("closure file {} cannot be read", s.path)),
            Some(now) if now != s.sha256 => why.push(format!(
                "closure file {} has SHA-256 {now}, the inventory says {}",
                s.path, s.sha256
            )),
            Some(_) => {}
        }
    }
    why
}

/// Every file under `dir` by its path relative to `dir`, with its bytes, in which each
/// occurrence of `dir`'s own path is replaced by `<run>`, so runs in different directories
/// compare equal when they differ only there.
pub fn snapshot(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    fn walk(
        root: &Path,
        dir: &Path,
        own: &[Vec<u8>],
        out: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<()> {
        let entries = std::fs::read_dir(dir).map_err(|e| Error::io("listing a run", e))?;
        for entry in entries {
            let path = entry.map_err(|e| Error::io("listing a run", e))?.path();
            let rel = path.strip_prefix(root).unwrap_or(&path).display().to_string();
            if path.is_dir() {
                // NOTE: the file list only: an empty directory is not a file.
                walk(root, &path, own, out)?;
            } else {
                let mut bytes = util::read(&path)?;
                for own in own {
                    bytes = replace_bytes(&bytes, own, b"<run>");
                }
                out.insert(rel, bytes);
            }
        }
        Ok(())
    }
    let mut own = vec![dir.display().to_string().into_bytes()];
    if let Ok(real) = dir.canonicalize() {
        own.push(real.display().to_string().into_bytes());
    }
    // NOTE: the longer spelling first, so a canonical path that extends the given one is whole.
    own.sort_by_key(|o| std::cmp::Reverse(o.len()));
    let mut out = BTreeMap::new();
    walk(dir, dir, &own, &mut out)?;
    Ok(out)
}

fn replace_bytes(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(with);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

/// How two runs' snapshots differ: files only one has, and files whose bytes differ.
pub fn differences(a: &BTreeMap<String, Vec<u8>>, b: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut why = Vec::new();
    for (name, bytes) in a {
        match b.get(name) {
            None => why.push(format!("{name} is missing")),
            Some(other) if other != bytes => why.push(format!("{name} has other bytes")),
            Some(_) => {}
        }
    }
    why.extend(b.keys().filter(|k| !a.contains_key(*k)).map(|k| format!("{k} is new")));
    why
}

/// Every bindable file or staging directory under `dir`, relative to it, sorted.
pub fn leftovers(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_bindable(&name) {
                out.push(path.strip_prefix(root).unwrap_or(&path).display().to_string());
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// What the gate found for the jobs and pairs of one inventory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    /// Every job's result.
    pub jobs: Vec<JobResult>,
    /// The pairs' results; a pair without one is an omission.
    pub pairs: Vec<PairResult>,
    /// What the gate observed of the checker, when the executable did not change and every
    /// pair's report gave the same imports digest.
    pub checker: Option<CheckerObserved>,
    /// Failures of the checker outside any one pair.
    pub why: Vec<String>,
    /// Each control whose check refused the run, with the job or pair it refused: recorded where
    /// the check refuses, never read back from a reason's words.
    pub caught: BTreeSet<(Control, String)>,
}

impl Checked {
    /// Every reason the checks fail: failed jobs and pairs, and jobs or pairs without a result.
    pub fn failures(&self, inventory: &BindingInventory) -> Vec<String> {
        let mut why = self.why.clone();
        for job in &inventory.jobs {
            match self.jobs.iter().find(|r| r.job == job.id) {
                None => why.push(format!("job `{}` omitted: it has no result", job.id)),
                Some(r) if r.outcome != Outcome::Pass || !r.why.is_empty() => {
                    why.extend(r.why.iter().map(|w| format!("job `{}`: {w}", job.id)))
                }
                Some(_) => {}
            }
        }
        for pair in &inventory.pairs {
            match self.pairs.iter().find(|r| r.pair == pair.id) {
                None => why.push(format!("pair `{}` omitted: it has no result", pair.id)),
                Some(r) if r.outcome != Outcome::Pass || !r.why.is_empty() => {
                    why.extend(r.why.iter().map(|w| format!("pair `{}`: {w}", pair.id)))
                }
                Some(_) => {}
            }
        }
        let known: BTreeSet<&str> = inventory.pairs.iter().map(|p| p.id.as_str()).collect();
        for r in self.pairs.iter().filter(|r| !known.contains(r.pair.as_str())) {
            why.push(format!("pair `{}` is not in the inventory", r.pair));
        }
        if self.jobs.len() != inventory.jobs.len() || self.pairs.len() > inventory.pairs.len() {
            why.push("the results do not match the inventory one for one".to_string());
        }
        why
    }
}

/// The gate: the compiler, the Lean check and the edits of a control.
pub struct Gate<'a> {
    /// The compiler.
    pub compile: &'a dyn Compile,
    /// The Lean check; without one every pair fails.
    pub lean: Option<&'a dyn PairLean>,
    /// The edits.
    pub hooks: &'a dyn Hooks,
    /// The control the gate runs (`main` for the inventory's own run), which names its steps.
    pub control: &'a str,
    /// How many times each job is compiled; every run must export the same files and bytes.
    pub runs: u32,
    /// How many compiles or Lean checks run at a time.
    pub jobs: usize,
    /// Each control whose check refused the run being checked, with its job or pair.
    pub caught: Mutex<BTreeSet<(Control, String)>>,
}

/// Runs `f` on every item, at most `n` at a time; returns the results in the items' order.
pub fn parallel<T: Sync, R: Send>(items: &[T], n: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..n.clamp(1, items.len().max(1)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner().unwrap_or_else(|e| e.into_inner()).expect("every item runs exactly once")
        })
        .collect()
}

fn fail(outcome: &mut Outcome, why: &mut Vec<String>, reason: impl Into<String>) {
    *outcome = Outcome::Fail;
    why.push(reason.into());
}

fn new_job_result(job: &Job) -> JobResult {
    JobResult {
        job: job.id.clone(),
        exit: -1,
        fresh_output: false,
        chain: None,
        leftovers: Vec::new(),
        outcome: Outcome::Pass,
        why: Vec::new(),
    }
}

fn new_pair_result(pair: &Pair) -> PairResult {
    PairResult {
        pair: pair.id.clone(),
        previous_sha256: None,
        file_sha256: None,
        imports: Vec::new(),
        fresh_imports: false,
        lean_report_sha256: None,
        outcome: Outcome::Pass,
        why: Vec::new(),
    }
}

impl Gate<'_> {
    /// Checks every job and pair of `inventory` (whose sources are relative to `dir`), writing
    /// under `work`, which must not exist.
    pub fn check(&self, inventory: &BindingInventory, dir: &Path, work: &Path) -> Result<Checked> {
        if work.exists() {
            return Err(Error::refused(format!("{} already exists", work.display())));
        }
        util::create_dir(&work.join("jobs"))?;
        util::create_dir(&work.join("pairs"))?;
        self.caught.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut checked = Checked::default();
        let mut exports = BTreeMap::new();
        let jobs_dir = work.join("jobs");
        // NOTE: results keep the inventory's order whatever order the jobs finish in.
        let results = parallel(&inventory.jobs, self.jobs, |job| {
            self.job(job, inventory, dir, &jobs_dir).unwrap_or_else(|e| {
                let mut r = new_job_result(job);
                fail(&mut r.outcome, &mut r.why, format!("error: {e}"));
                (r, None)
            })
        });
        for (job, (result, export)) in inventory.jobs.iter().zip(results) {
            if let Some(export) = export {
                exports.insert(job.id.clone(), export);
            }
            checked.jobs.push(result);
        }
        let pairs: Vec<&Pair> =
            inventory.pairs.iter().filter(|p| !self.hooks.skip_pair(p)).collect();
        let pairs_dir = work.join("pairs");
        // The checker is hashed before the first pair and after the last; one that is not the
        // pinned executable checks no pair.
        let pinned = &inventory.checker;
        let before = match self.lean {
            Some(lean) if !pairs.is_empty() => Some(lean.executable_sha256()),
            _ => None,
        };
        // The refusal, and whether it is the pin's: an executable that cannot be read is not.
        let refusal = match &before {
            Some(Ok(sha)) if *sha != pinned.executable_sha256 => Some((
                format!(
                    "checker executable has SHA-256 {sha}, the inventory pins {}",
                    pinned.executable_sha256
                ),
                true,
            )),
            Some(Err(e)) => Some((format!("checker executable: {e}"), false)),
            _ => None,
        };
        let results = parallel(&pairs, self.jobs, |pair| {
            self.pair(pair, exports.get(&pair.job), pinned, refusal.as_ref(), &pairs_dir)
                .unwrap_or_else(|e| {
                    let mut r = new_pair_result(pair);
                    fail(&mut r.outcome, &mut r.why, format!("error: {e}"));
                    (r, None)
                })
        });
        let mut imports = Vec::new();
        for (result, digest) in results {
            imports.push(digest);
            checked.pairs.push(result);
        }
        if let (Some(lean), Some(Ok(before))) = (self.lean, before) {
            match lean.executable_sha256() {
                Ok(after) if after == before => {
                    if let Some(Some(first)) = imports.first()
                        && imports.iter().all(|d| d.as_ref() == Some(first))
                    {
                        checked.checker = Some(CheckerObserved {
                            executable_sha256: before,
                            imports_sha256: *first,
                        });
                    }
                }
                Ok(after) => checked.why.push(format!(
                    "checker executable changed during the run: SHA-256 {before} before the first \
                     pair, {after} after the last"
                )),
                Err(e) => checked.why.push(format!("checker executable after the last pair: {e}")),
            }
        }
        checked.caught =
            std::mem::take(&mut *self.caught.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(checked)
    }

    /// Records that `control`'s check refused `subject`, a job or pair of the run.
    fn catch(&self, control: Control, subject: &str) {
        let mut caught = self.caught.lock().unwrap_or_else(|e| e.into_inner());
        caught.insert((control, subject.to_string()));
    }

    fn job(
        &self,
        job: &Job,
        inventory: &BindingInventory,
        dir: &Path,
        jobs: &Path,
    ) -> Result<(JobResult, Option<Export>)> {
        let out = jobs.join(&job.id);
        let mut r = new_job_result(job);
        self.hooks.before_compile(job, &out)?;
        // NOTE: `create_dir` fails on an existing directory, so an output is never reused.
        if let Err(e) = std::fs::create_dir(&out) {
            self.catch(Control::NonFreshOutput, &job.id);
            fail(
                &mut r.outcome,
                &mut r.why,
                format!("output directory jobs/{} is not new: {e}", job.id),
            );
            return Ok((r, None));
        }
        r.fresh_output = true;
        // NOTE: every run compiles the job's own copy of its closure, hashed as it is written, so
        // a file changed in the inventory's directory after it was hashed is never compiled.
        let input = out.join("input");
        util::create_dir(&input)?;
        let copied = snapshot_closure(job, dir, &input)?;
        if !copied.is_empty() {
            for reason in copied {
                fail(&mut r.outcome, &mut r.why, reason);
            }
            return Ok((r, None));
        }
        let dir = input.as_path();
        let source = match source_path(dir, &job.source) {
            Ok(s) => s,
            Err(e) => {
                fail(&mut r.outcome, &mut r.why, e);
                return Ok((r, None));
            }
        };
        let sha = util::sha256_file(&source)?;
        if sha != job.source_sha256 {
            let reason = format!(
                "source {} has SHA-256 {sha}, the inventory says {}",
                job.source, job.source_sha256
            );
            fail(&mut r.outcome, &mut r.why, reason);
            return Ok((r, None));
        }
        let (mut r, export) = self.first_run(job, inventory, dir, &source, &out, r)?;
        if r.outcome != Outcome::Pass {
            return Ok((r, None));
        }
        let run0 = out.join("run0");
        let reference = snapshot(&run0)?;
        for run in 1..self.runs.max(1) {
            let run_dir = out.join(format!("run{run}"));
            if let Err(e) = std::fs::create_dir(&run_dir) {
                let reason = format!("output directory jobs/{}/run{run} is not new: {e}", job.id);
                fail(&mut r.outcome, &mut r.why, reason);
                return Ok((r, None));
            }
            let changed = closure_changes(job, dir);
            if !changed.is_empty() {
                for reason in changed {
                    fail(&mut r.outcome, &mut r.why, format!("run {run}: {reason}"));
                }
                return Ok((r, None));
            }
            let unit = step_unit(self.control, &job.id, &format!("run{run}-compile"));
            let exit = self.compile.compile(job, &source, &run_dir.join("gen"), &unit)?;
            let exit = self.hooks.after_compile(job, &run_dir, exit)?;
            if exit != r.exit {
                let reason = format!("run {run} exited {exit}, run 0 exited {}", r.exit);
                fail(&mut r.outcome, &mut r.why, reason);
            }
            if job.expect == Expect::Fails {
                let left = leftovers(&run_dir);
                if !left.is_empty() {
                    self.catch(Control::FailedCompileLeftover, &job.id);
                    let reason = format!(
                        "the failed compile left bindable files in run {run}: {}",
                        left.join(", ")
                    );
                    fail(&mut r.outcome, &mut r.why, reason);
                    r.leftovers.extend(left.into_iter().map(|f| format!("run{run}/{f}")));
                }
            }
            for difference in differences(&reference, &snapshot(&run_dir)?) {
                fail(
                    &mut r.outcome,
                    &mut r.why,
                    format!("run {run} differs from run 0: {difference}"),
                );
            }
        }
        if r.outcome != Outcome::Pass {
            return Ok((r, None));
        }
        Ok((r, export))
    }

    /// The first run of a job, in `out/run0`: the compile, its exit and its export's check.
    fn first_run(
        &self,
        job: &Job,
        inventory: &BindingInventory,
        root: &Path,
        source: &Path,
        out: &Path,
        mut r: JobResult,
    ) -> Result<(JobResult, Option<Export>)> {
        let run_dir = out.join("run0");
        if let Err(e) = std::fs::create_dir(&run_dir) {
            let reason = format!("output directory jobs/{}/run0 is not new: {e}", job.id);
            fail(&mut r.outcome, &mut r.why, reason);
            return Ok((r, None));
        }
        let gen_dir = run_dir.join("gen");
        let changed = closure_changes(job, root);
        if !changed.is_empty() {
            for reason in changed {
                fail(&mut r.outcome, &mut r.why, reason);
            }
            return Ok((r, None));
        }
        let unit = step_unit(self.control, &job.id, "run0-compile");
        let exit = self.compile.compile(job, source, &gen_dir, &unit)?;
        let exit = self.hooks.after_compile(job, &run_dir, exit)?;
        r.exit = exit;
        match job.expect {
            Expect::Compiles => {
                if exit != 0 {
                    fail(
                        &mut r.outcome,
                        &mut r.why,
                        format!("solar exited {exit}, expected to compile"),
                    );
                    return Ok((r, None));
                }
                for staging in STAGING_DIRS {
                    if gen_dir.join(staging).exists() {
                        fail(&mut r.outcome, &mut r.why, format!("the export left {staging}"));
                    }
                }
                let binary = self.compile.binary_sha256();
                let export_dir = gen_dir.join(&job.contract);
                let mut caught = BTreeSet::new();
                let checked =
                    check_export_caught(job, root, &export_dir, inventory, binary, &mut caught);
                for control in caught {
                    self.catch(control, &job.id);
                }
                match checked {
                    Ok((chain, export)) => {
                        r.chain = Some(chain);
                        if r.outcome == Outcome::Pass {
                            return Ok((r, Some(export)));
                        }
                    }
                    Err(why) => {
                        r.outcome = Outcome::Fail;
                        r.why.extend(why);
                    }
                }
            }
            Expect::Fails => {
                if exit == 0 {
                    fail(&mut r.outcome, &mut r.why, "solar exited 0, expected to fail");
                }
                r.leftovers = leftovers(&run_dir);
                if !r.leftovers.is_empty() {
                    self.catch(Control::FailedCompileLeftover, &job.id);
                    let reason = format!(
                        "the failed compile left bindable files: {}",
                        r.leftovers.join(", ")
                    );
                    fail(&mut r.outcome, &mut r.why, reason);
                }
            }
        }
        Ok((r, None))
    }

    fn pair(
        &self,
        pair: &Pair,
        export: Option<&Export>,
        checker: &Checker,
        refusal: Option<&(String, bool)>,
        pairs: &Path,
    ) -> Result<(PairResult, Option<Sha256>)> {
        let mut r = new_pair_result(pair);
        let Some(export) = export else {
            fail(&mut r.outcome, &mut r.why, format!("job `{}` has no checked export", pair.job));
            return Ok((r, None));
        };
        let (Some(previous), Some(file)) = (export.entry(&pair.previous), export.entry(&pair.file))
        else {
            for f in [&pair.previous, &pair.file] {
                if export.entry(f).is_none() {
                    fail(
                        &mut r.outcome,
                        &mut r.why,
                        format!("{f} is not a stage of job `{}`", pair.job),
                    );
                }
            }
            return Ok((r, None));
        };
        r.previous_sha256 = Some(previous.sha256);
        r.file_sha256 = Some(file.sha256);
        if file.pass != pair.pass || file.pass_run != pair.pass_run {
            let reason = format!(
                "{} is pass `{}` run {}, the pair says `{}` run {}",
                file.file, file.pass, file.pass_run, pair.pass, pair.pass_run
            );
            fail(&mut r.outcome, &mut r.why, reason);
        }
        if file.previous.as_deref() != Some(previous.file.as_str()) {
            let reason =
                format!("{} follows {:?}, not {}", file.file, file.previous, previous.file);
            fail(&mut r.outcome, &mut r.why, reason);
        }
        if r.outcome == Outcome::Fail {
            return Ok((r, None));
        }
        let before_name = lean_sibling(&previous.file);
        let after_name = lean_sibling(&file.file);
        let run_dir = pairs.join(&pair.id);
        if let Err(e) = std::fs::create_dir(&run_dir) {
            fail(
                &mut r.outcome,
                &mut r.why,
                format!("run directory pairs/{} is not new: {e}", pair.id),
            );
            return Ok((r, None));
        }
        let recorded = |name: &str| -> Result<(PathBuf, Sha256)> {
            let sha = export
                .lean
                .get(name)
                .copied()
                .ok_or_else(|| Error::refused(format!("{name} has no recorded digest")))?;
            Ok((export.dir.join(name), sha))
        };
        let (before, before_sha256) = recorded(&before_name)?;
        let (after, after_sha256) = recorded(&after_name)?;
        let report_path = run_dir.join("lean_report.json");
        let build_dir = run_dir.join("build");
        let mut request = LeanRequest {
            pair: pair.clone(),
            before,
            before_sha256,
            after,
            after_sha256,
            report: report_path.clone(),
            build_dir: build_dir.clone(),
            before_definition: export.definition(previous),
            after_definition: export.definition(file),
            checker_sha256: checker.executable_sha256,
            unit: step_unit(self.control, &pair.job, &format!("{}-lean", pair.id)),
        };
        self.hooks.before_lean(export, &mut request)?;

        // Lean must be handed the export's own two files with their checked digests.
        for (path, name, sha) in [
            (&request.before, &before_name, request.before_sha256),
            (&request.after, &after_name, request.after_sha256),
        ] {
            let real = path.canonicalize().ok();
            if real.is_none() || real != export.dir.join(name).canonicalize().ok() {
                self.catch(Control::SubstitutedImport, &pair.id);
                let reason = format!(
                    "imported {} is not one of the export's Lean files: it is handed {}",
                    name,
                    path.display()
                );
                fail(&mut r.outcome, &mut r.why, reason);
            } else if export.lean.get(name.as_str()) != Some(&sha) {
                self.catch(Control::SubstitutedImport, &pair.id);
                fail(
                    &mut r.outcome,
                    &mut r.why,
                    format!("imported {name} differs from the export"),
                );
            }
        }

        // The export must still be as its check found it.
        let stale = |r: &mut PairResult| {
            for (name, digests) in [
                (&before_name, &export.lean),
                (&after_name, &export.lean),
                (&previous.file, &export.documents),
                (&file.file, &export.documents),
            ] {
                let now = util::sha256_file(&export.dir.join(name)).ok();
                if now.as_ref() != digests.get(name.as_str()) {
                    self.catch(Control::StaleImport, &pair.id);
                    fail(
                        &mut r.outcome,
                        &mut r.why,
                        format!("{name} changed after its digest check"),
                    );
                }
            }
        };
        stale(&mut r);
        // NOTE: a build directory of this run alone, so Lean reads every import afresh.
        match std::fs::create_dir(&build_dir) {
            Ok(()) => r.fresh_imports = true,
            Err(e) => {
                self.catch(Control::StaleBindingModule, &pair.id);
                let reason = format!("build directory pairs/{}/build is not new: {e}", pair.id);
                fail(&mut r.outcome, &mut r.why, reason);
            }
        }
        if r.outcome == Outcome::Fail {
            return Ok((r, None));
        }
        let Some(lean) = self.lean else {
            fail(&mut r.outcome, &mut r.why, "no Lean check (--wp-dir) to run");
            return Ok((r, None));
        };
        if let Some((reason, pin)) = refusal {
            if *pin {
                self.catch(Control::WrongCheckerBinary, &pair.id);
            }
            fail(&mut r.outcome, &mut r.why, reason.clone());
            return Ok((r, None));
        }
        // NOTE: only a report this check wrote, after it exited 0, is read: a report that was
        // there before it, or one a failed check left, is no answer of the pinned checker.
        if std::fs::symlink_metadata(&report_path).is_ok() {
            fail(&mut r.outcome, &mut r.why, "lean_report exists before the check");
            return Ok((r, None));
        }
        let exit = lean.check(&request)?;
        if exit != 0 {
            fail(&mut r.outcome, &mut r.why, format!("Lean exited {exit}"));
            stale(&mut r);
            return Ok((r, None));
        }
        if !std::fs::symlink_metadata(&report_path).is_ok_and(|m| m.file_type().is_file()) {
            fail(&mut r.outcome, &mut r.why, "Lean wrote no lean_report");
            return Ok((r, None));
        }
        let Ok(bytes) = util::read(&report_path) else {
            fail(&mut r.outcome, &mut r.why, "Lean wrote no lean_report");
            return Ok((r, None));
        };
        r.lean_report_sha256 = Some(util::sha256(&bytes));
        let report: LeanReport = match read_doc(&bytes) {
            Ok(report) => report,
            Err(e) => {
                fail(&mut r.outcome, &mut r.why, format!("lean_report: {e}"));
                return Ok((r, None));
            }
        };
        let mut why = Vec::new();
        if report.module != pair.module {
            why.push(format!("lean_report is of module {}, not {}", report.module, pair.module));
        }
        match report.theorems.iter().find(|t| t.name == pair.theorem) {
            None => why.push(format!("lean_report has no theorem {}", pair.theorem)),
            Some(t) => {
                if t.status != TheoremStatus::Checked {
                    let reason = t.why.clone().unwrap_or_default();
                    why.push(format!("theorem {} is {:?}: {reason}", t.name, t.status));
                }
                for a in t.axioms.iter().filter(|a| !ALLOWED_AXIOMS.contains(&a.as_str())) {
                    why.push(format!("theorem {} rests on axiom {a}", t.name));
                }
            }
        }
        match report
            .probes
            .get("imports")
            .map(|v| serde_json::from_value::<Vec<ImportDigest>>(v.clone()))
        {
            None => why.push("lean_report has no imports probe".to_string()),
            Some(Err(e)) => why.push(format!("lean_report's imports probe: {e}")),
            Some(Ok(imports)) => {
                let package = lean.package_build();
                why.extend(check_imports(
                    export,
                    package.as_deref(),
                    &imports,
                    [&before_name, &after_name],
                ));
                r.imports = imports;
            }
        }
        let mut imports_sha256 = None;
        match report
            .probes
            .get("package_imports")
            .map(|v| serde_json::from_value::<Vec<ImportDigest>>(v.clone()))
        {
            None => why.push("lean_report has no package_imports probe".to_string()),
            Some(Err(e)) => why.push(format!("lean_report's package_imports probe: {e}")),
            Some(Ok(files)) => match package_imports_sha256(&files) {
                Err(e) => why.push(format!("checker imports have no digest: {e}")),
                Ok(digest) => {
                    if digest != checker.imports_sha256 {
                        self.catch(Control::WrongCheckerImports, &pair.id);
                        why.push(format!(
                            "checker imports have SHA-256 {digest}, the inventory pins {}",
                            checker.imports_sha256
                        ));
                    }
                    imports_sha256 = Some(digest);
                }
            },
        }
        let (theorems, restated) =
            check_theorems(&report, checker, &request.before_definition, &request.after_definition);
        if restated {
            self.catch(Control::WrongTheoremStatement, &pair.id);
        }
        why.extend(theorems);
        for reason in why {
            fail(&mut r.outcome, &mut r.why, reason);
        }
        stale(&mut r);
        Ok((r, imports_sha256))
    }
}

/// Checks that Lean imported only the export's Lean files, as their checks recorded them, and the
/// pair's two among them, besides the build products (`.olean` files) of the Lean package.
fn check_imports(
    export: &Export,
    package: Option<&Path>,
    imports: &[ImportDigest],
    pair: [&String; 2],
) -> Vec<String> {
    let mut why = Vec::new();
    let root = export.dir.canonicalize().unwrap_or_else(|_| export.dir.clone());
    let package = package.and_then(|p| p.canonicalize().ok());
    let mut seen = BTreeSet::new();
    for import in imports {
        let path = Path::new(&import.path);
        if let Some(package) = &package
            && path.extension().is_some_and(|e| e == "olean")
            && path.canonicalize().is_ok_and(|real| real.starts_with(package))
        {
            continue;
        }
        let shown = path
            .file_name()
            .map_or_else(|| import.path.clone(), |n| n.to_string_lossy().into_owned());
        let name = path
            .canonicalize()
            .ok()
            .filter(|real| real.parent() == Some(root.as_path()))
            .and_then(|real| real.file_name().map(|n| n.to_string_lossy().into_owned()));
        match name.and_then(|n| export.lean.get(&n).map(|sha| (n, sha))) {
            None => why.push(format!("imported {shown} is not one of the export's Lean files")),
            Some((n, sha)) => {
                if import.sha256 != *sha {
                    why.push(format!("imported {n} differs from the export"));
                }
                seen.insert(n);
            }
        }
    }
    for name in pair {
        if !seen.contains(name) {
            why.push(format!("Lean did not import {name}"));
        }
    }
    why
}

/// The digest of the checker's import closure: [`closure_sha256`] of the files its report's
/// `package_imports` probe lists, without remappings; none when it lists a path twice.
pub fn package_imports_sha256(files: &[ImportDigest]) -> std::result::Result<Sha256, String> {
    let files: Vec<SourceFile> =
        files.iter().map(|f| SourceFile { path: f.path.clone(), sha256: f.sha256 }).collect();
    closure_sha256(&files, &[])
}

/// A pinned statement for one pair: `{before}` and `{after}` replaced by its stage definitions.
pub fn instantiate(statement: &str, before: &str, after: &str) -> String {
    statement.replace("{before}", before).replace("{after}", after)
}

/// Checks that the report holds every theorem the checker pins, checked, on the allowed axioms,
/// with exactly its pinned statement for the pair's two stage definitions.
fn check_theorems(
    report: &LeanReport,
    checker: &Checker,
    before: &str,
    after: &str,
) -> (Vec<String>, bool) {
    let mut why = Vec::new();
    let mut restated = false;
    for expected in &checker.theorems {
        let Some(t) = report.theorems.iter().find(|t| t.name == expected.name) else {
            why.push(format!("lean_report has no checker theorem {}", expected.name));
            continue;
        };
        if t.status != TheoremStatus::Checked {
            let reason = t.why.clone().unwrap_or_default();
            why.push(format!("checker theorem {} is {:?}: {reason}", t.name, t.status));
        }
        for a in t.axioms.iter().filter(|a| !ALLOWED_AXIOMS.contains(&a.as_str())) {
            why.push(format!("checker theorem {} rests on axiom {a}", t.name));
        }
        let want = instantiate(&expected.statement, before, after);
        if t.statement.as_deref() != Some(want.as_str()) {
            restated = true;
            why.push(format!(
                "checker theorem {} states {:?}, not the pinned statement {want:?}",
                t.name,
                t.statement.as_deref().unwrap_or("nothing")
            ));
        }
    }
    (why, restated)
}

/// A refusing control: a typed edit of a run the gate must refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Control {
    /// A pair left without a result.
    OmittedPair,
    /// A stage document `stages.json` does not list.
    ExtraFile,
    /// Lean handed a Lean file from outside the export.
    SubstitutedImport,
    /// A stage file edited after its digest check.
    StaleImport,
    /// A compile that fails but leaves its export.
    FailedCompileLeftover,
    /// Stage0 with a previous stage.
    Stage0Mislabelled,
    /// An inventory naming another compiler.
    WrongCompiler,
    /// A job's output directory made before the compile.
    NonFreshOutput,
    /// A pair's build directory with an olean already in it.
    StaleBindingModule,
    /// An inventory pinning another checker executable.
    WrongCheckerBinary,
    /// An inventory pinning another checker import closure.
    WrongCheckerImports,
    /// An inventory pinning another statement of a checker theorem.
    WrongTheoremStatement,
    /// An inventory without the compiler's digest.
    MissingCompilerDigest,
    /// An inventory whose compiler digest is `null`.
    NullCompilerDigest,
}

impl Control {
    /// Every control, in report order.
    pub const ALL: [Self; 14] = [
        Self::OmittedPair,
        Self::ExtraFile,
        Self::SubstitutedImport,
        Self::StaleImport,
        Self::FailedCompileLeftover,
        Self::Stage0Mislabelled,
        Self::WrongCompiler,
        Self::NonFreshOutput,
        Self::StaleBindingModule,
        Self::WrongCheckerBinary,
        Self::WrongCheckerImports,
        Self::WrongTheoremStatement,
        Self::MissingCompilerDigest,
        Self::NullCompilerDigest,
    ];

    /// The control of a name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Its name in the report.
    pub const fn name(self) -> &'static str {
        match self {
            Self::OmittedPair => "omitted-pair",
            Self::ExtraFile => "extra-file",
            Self::SubstitutedImport => "substituted-import",
            Self::StaleImport => "stale-import",
            Self::FailedCompileLeftover => "failed-compile-leftover",
            Self::Stage0Mislabelled => "stage0-mislabelled",
            Self::WrongCompiler => "wrong-compiler",
            Self::NonFreshOutput => "non-fresh-output",
            Self::StaleBindingModule => "stale-binding-module",
            Self::WrongCheckerBinary => "wrong-checker-binary",
            Self::WrongCheckerImports => "wrong-checker-imports",
            Self::WrongTheoremStatement => "wrong-theorem-statement",
            Self::MissingCompilerDigest => "missing-compiler-digest",
            Self::NullCompilerDigest => "null-compiler-digest",
        }
    }

    /// What it edits, in words.
    pub const fn edit(self) -> &'static str {
        match self {
            Self::OmittedPair => "the pair is left without a result",
            Self::ExtraFile => "Mir999.json added to the export after the compile",
            Self::SubstitutedImport => {
                "Lean is handed a copy of the input stage's Lean file as the output's"
            }
            Self::StaleImport => "the output stage's Lean file is edited after its digest check",
            Self::FailedCompileLeftover => {
                "the job must fail; the compile exits 1 but keeps its export"
            }
            Self::Stage0Mislabelled => "Stage0's previous stage is set in stages.json",
            Self::WrongCompiler => "the inventory names another compiler commit",
            Self::NonFreshOutput => {
                "the job's output directory is made, with a file, before the compile"
            }
            Self::StaleBindingModule => {
                "the pair's build directory is made, with an olean, before Lean runs"
            }
            Self::WrongCheckerBinary => "the inventory pins another checker executable digest",
            Self::WrongCheckerImports => "the inventory pins another checker imports digest",
            Self::WrongTheoremStatement => {
                "the first checker theorem's pinned statement has ` ∧ True` appended"
            }
            Self::MissingCompilerDigest => "the inventory's `compiler.binary_sha256` is removed",
            Self::NullCompilerDigest => "the inventory's `compiler.binary_sha256` is `null`",
        }
    }

    /// What the gate's reason for the refusal says. A refusal counts by [`Self::caught`] and
    /// [`Self::refuses_text`], never by these words, which a reason can hold for another cause:
    /// a reason quotes what Lean, the compiler or the inventory wrote.
    pub const fn marker(self) -> &'static str {
        match self {
            Self::OmittedPair => "omitted",
            Self::ExtraFile => "extra stage document",
            Self::SubstitutedImport => "imported",
            Self::StaleImport => "changed after its digest check",
            Self::FailedCompileLeftover => "left bindable files",
            Self::Stage0Mislabelled => "Stage0 mislabelled",
            Self::WrongCompiler => "compiler commit",
            Self::NonFreshOutput => "output directory",
            Self::StaleBindingModule => "build directory",
            Self::WrongCheckerBinary => "checker executable",
            Self::WrongCheckerImports => "checker imports",
            Self::WrongTheoremStatement => "pinned statement",
            Self::MissingCompilerDigest | Self::NullCompilerDigest => "binary_sha256",
        }
    }

    /// Whether the gate refused the run it edits for this control's own reason: the check the
    /// control is for refused its job or pair ([`Checked::caught`], recorded at the check), or,
    /// for an omitted pair, the pair has no result. A failure of anything else, Lean's exit, a
    /// missing or unreadable report or what a report says, never counts.
    pub fn caught(self, checked: &Checked, edited: &BindingInventory) -> bool {
        let subject = if self.needs_pair() {
            edited.pairs.first().map(|p| &p.id)
        } else {
            edited.jobs.first().map(|j| &j.id)
        };
        let Some(subject) = subject else { return false };
        if self == Self::OmittedPair {
            return !checked.pairs.iter().any(|r| r.pair == *subject);
        }
        checked.caught.contains(&(self, subject.clone()))
    }

    /// Whether reading its edited inventory was refused for its own reason: exactly the refusal
    /// of the field it removes or nulls.
    pub fn refuses_text(self, refusal: &[String]) -> bool {
        let want = match self {
            Self::MissingCompilerDigest => "is missing",
            Self::NullCompilerDigest => "is null",
            _ => return false,
        };
        let want = format!(
            "the inventory's compiler.binary_sha256 {want}: the gate runs only a pinned compiler"
        );
        refusal.contains(&want)
    }

    /// Whether it edits a pair.
    pub const fn needs_pair(self) -> bool {
        matches!(
            self,
            Self::OmittedPair
                | Self::SubstitutedImport
                | Self::StaleImport
                | Self::StaleBindingModule
                | Self::WrongCheckerBinary
                | Self::WrongCheckerImports
                | Self::WrongTheoremStatement
        )
    }

    /// The inventory text the gate reads instead, for a control that edits the document itself:
    /// such an inventory must be refused as it is read.
    pub fn text(self, inventory: &BindingInventory) -> Option<String> {
        let edit: fn(&mut serde_json::Map<String, serde_json::Value>) = match self {
            Self::MissingCompilerDigest => |c| {
                c.remove("binary_sha256");
            },
            Self::NullCompilerDigest => |c| {
                c.insert("binary_sha256".into(), serde_json::Value::Null);
            },
            _ => return None,
        };
        // NOTE: a binding_inventory has no rules beyond its shape, so it always writes; this one
        // was written by discovery (`Body::try_write`) before any control edits it.
        let mut doc: serde_json::Value =
            serde_json::from_str(&inventory.clone().write()).expect("a written document is JSON");
        if let Some(compiler) = doc.pointer_mut("/body/compiler").and_then(|c| c.as_object_mut()) {
            edit(compiler);
        }
        Some(serde_json::to_string_pretty(&doc).expect("a JSON value always serializes"))
    }

    /// Reads the edited inventory `text` from a file in the new directory `dir`; returns why it is
    /// refused, empty when it is read.
    pub fn read_text(self, text: &str, dir: &Path) -> Result<Vec<String>> {
        util::create_dir(dir)?;
        let path = dir.join("inventory.json");
        util::write(&path, text)?;
        Ok(match load(&path)?.inventory {
            Err(why) => why,
            Ok(_) => Vec::new(),
        })
    }

    /// The inventory it runs: the job (and pair) it edits, edited as it says.
    pub fn inventory(
        self,
        inventory: &BindingInventory,
    ) -> std::result::Result<BindingInventory, String> {
        let pair = inventory.pairs.first();
        let job = match pair {
            Some(p) => inventory.jobs.iter().find(|j| j.id == p.job),
            None => inventory.jobs.iter().find(|j| j.expect == Expect::Compiles),
        };
        let Some(job) = job else { return Err("no compiling job to edit".to_string()) };
        let mut edited = inventory.clone();
        edited.jobs = vec![job.clone()];
        edited.pairs = Vec::new();
        if self.needs_pair() {
            let Some(pair) = pair else { return Err("no pair to edit".to_string()) };
            edited.pairs = vec![pair.clone()];
        }
        match self {
            Self::FailedCompileLeftover => edited.jobs[0].expect = Expect::Fails,
            Self::WrongCompiler => {
                let other = if edited.compiler.commit == "0".repeat(40) { "1" } else { "0" };
                edited.compiler.commit = other.repeat(40);
            }
            Self::WrongCheckerBinary => {
                edited.checker.executable_sha256 = other_digest(edited.checker.executable_sha256)
            }
            Self::WrongCheckerImports => {
                edited.checker.imports_sha256 = other_digest(edited.checker.imports_sha256)
            }
            Self::WrongTheoremStatement => {
                let Some(t) = edited.checker.theorems.first_mut() else {
                    return Err("no checker theorem to edit".to_string());
                };
                t.statement.push_str(" ∧ True");
            }
            _ => {}
        }
        Ok(edited)
    }
}

/// Another digest than `s`: its first byte flipped.
fn other_digest(s: Sha256) -> Sha256 {
    let mut bytes = s.0;
    bytes[0] ^= 0xff;
    Sha256(bytes)
}

impl Hooks for Control {
    fn before_compile(&self, _job: &Job, out: &Path) -> Result<()> {
        if *self == Self::NonFreshOutput {
            util::write(&out.join("Stage0.json"), "{}")?;
        }
        Ok(())
    }

    fn after_compile(&self, job: &Job, out: &Path, exit: i32) -> Result<i32> {
        let dir = out.join("gen").join(&job.contract);
        match self {
            Self::FailedCompileLeftover => return Ok(1),
            Self::ExtraFile => {
                util::write(&dir.join("Mir999.json"), util::read(&dir.join("Stage0.json"))?)?;
            }
            Self::Stage0Mislabelled => {
                let path = dir.join("stages.json");
                let mut manifest: StageManifest = read_doc(&util::read(&path)?)
                    .map_err(|e| Error::refused(format!("stages.json: {e}")))?;
                let next =
                    manifest.stages.get(1).map_or("Sched.json", |s| s.file.as_str()).to_string();
                if let Some(first) = manifest.stages.first_mut() {
                    first.previous = Some(next);
                }
                util::write(&path, manifest.try_write()?)?;
            }
            _ => {}
        }
        Ok(exit)
    }

    fn skip_pair(&self, _pair: &Pair) -> bool {
        *self == Self::OmittedPair
    }

    fn before_lean(&self, export: &Export, request: &mut LeanRequest) -> Result<()> {
        match self {
            Self::StaleImport => {
                let mut bytes = util::read(&request.after)?;
                bytes.extend_from_slice(b"\n-- edited\n");
                util::write(&request.after, bytes)?;
            }
            Self::SubstitutedImport => {
                let run_dir = request.report.parent().unwrap_or(&export.dir);
                let name = request.after.file_name().map(PathBuf::from).unwrap_or_default();
                let substitute = run_dir.join("substitute").join(name);
                util::write(&substitute, util::read(&request.before)?)?;
                request.after = substitute;
            }
            Self::StaleBindingModule => {
                util::write(&request.build_dir.join("lib/Bind.olean"), "stale")?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Runs every control, each in its own directory under `work`.
pub fn controls(
    inventory: &BindingInventory,
    dir: &Path,
    work: &Path,
    compile: &dyn Compile,
    lean: Option<&dyn PairLean>,
    runs: u32,
    jobs: usize,
) -> Vec<ControlResult> {
    let mut results = Vec::new();
    for control in Control::ALL {
        let mut result = ControlResult {
            control: control.name().to_string(),
            edit: control.edit().to_string(),
            refused: false,
            why: Vec::new(),
        };
        if let Some(text) = control.text(inventory) {
            match control.read_text(&text, &work.join(control.name())) {
                Ok(why) if why.is_empty() => result.why.push("the inventory was read".to_string()),
                Ok(why) => result.why = why,
                Err(e) => result.why.push(format!("error: {e}")),
            }
            result.refused = control.refuses_text(&result.why);
            results.push(result);
            continue;
        }
        match control.inventory(inventory) {
            Err(e) => result.why.push(format!("cannot run: {e}")),
            Ok(edited) => {
                let gate = Gate {
                    compile,
                    lean,
                    hooks: &control,
                    control: control.name(),
                    runs,
                    jobs,
                    caught: Mutex::default(),
                };
                match gate.check(&edited, dir, &work.join(control.name())) {
                    Ok(checked) => {
                        result.why = checked.failures(&edited);
                        result.refused = control.caught(&checked, &edited);
                    }
                    Err(e) => result.why.push(format!("error: {e}")),
                }
            }
        }
        results.push(result);
    }
    results
}

/// Where a binding run reads and writes.
#[derive(Clone, Debug)]
pub struct Options {
    /// The inventory.
    pub inventory: PathBuf,
    /// The report.
    pub report: PathBuf,
    /// The solar checkout whose `HEAD` the bases check.
    pub checkout: PathBuf,
    /// The run's directory, which must not exist.
    pub work: PathBuf,
    /// How many times each job is compiled.
    pub runs: u32,
    /// How many compiles or Lean checks run at a time.
    pub jobs: usize,
    /// Runs this one control as the gate's run instead of the inventory and every control.
    pub control: Option<Control>,
    /// The SHA-256 the inventory's bytes must have.
    pub inventory_sha256: Sha256,
    /// Why the gate's steps cannot be admitted, which refuses the run before anything runs; none
    /// once every step runs in a capped child cgroup whose admission it records.
    pub unadmitted: Option<String>,
}

/// A binding run's report and every reason it fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The report.
    pub report: BindingReport,
    /// Why it fails; empty when `report.ok`.
    pub why: Vec<String>,
}

/// Runs the gate and writes the report, whenever the inventory can be read.
pub fn bind(
    opts: &Options,
    compile: &dyn Compile,
    lean: Option<&dyn PairLean>,
    admissions: &dyn Fn() -> Result<Vec<Admission>>,
) -> Result<Bound> {
    let loaded = load(&opts.inventory)?;
    // Failures of the run itself (the inventory, the bases, the admission, the gate's errors):
    // all the report's `why` holds, since jobs, pairs and controls record their own. `why`
    // gathers every failure for the command.
    let mut outside = Vec::new();
    let mut why = Vec::new();
    let mut report = BindingReport {
        inventory_sha256: loaded.sha256,
        bases: Vec::new(),
        allowed_patches: Vec::new(),
        checker: None,
        admission: Vec::new(),
        jobs: Vec::new(),
        pairs: Vec::new(),
        controls: Vec::new(),
        ok: false,
        exit: 1,
        why: Vec::new(),
    };
    // Refusals before anything runs: the admission, the pinned bytes, the run count and the
    // pinned binary.
    if let Some(unadmitted) = &opts.unadmitted {
        outside.push(format!("admission: {unadmitted}"));
    }
    if loaded.sha256 != opts.inventory_sha256 {
        outside.push(format!(
            "the inventory's SHA-256 is {}, the pin is {}",
            loaded.sha256, opts.inventory_sha256
        ));
    }
    if opts.runs < 2 {
        outside
            .push(format!("--runs is {}; the gate compiles every job at least twice", opts.runs));
    }
    if let Ok(inventory) = &loaded.inventory
        && compile.binary_sha256() != inventory.compiler.binary_sha256
    {
        outside.push(format!(
            "the solar binary has SHA-256 {}, the inventory pins {}",
            compile.binary_sha256(),
            inventory.compiler.binary_sha256
        ));
    }
    match &loaded.inventory {
        Err(e) => outside.extend(e.iter().cloned()),
        Ok(_) if !outside.is_empty() => {}
        Ok(inventory) => {
            report.bases = inventory.bases.clone();
            report.allowed_patches = inventory.allowed_patches.clone();
            outside.extend(check_bases(&opts.checkout, inventory));
            if opts.work.exists() {
                outside.push(format!("the run's directory {} already exists", opts.work.display()));
            } else if let Some(control) = opts.control {
                // NOTE: one control as the gate's run: its refusal fails the report, so the
                // command's exit shows it.
                let mut result = ControlResult {
                    control: control.name().to_string(),
                    edit: control.edit().to_string(),
                    refused: false,
                    why: Vec::new(),
                };
                let text = control.text(inventory);
                match (text, control.inventory(inventory)) {
                    (Some(text), _) => match control.read_text(&text, &opts.work.join("run")) {
                        Ok(refusal) if refusal.is_empty() => {
                            result.why.push("the inventory was read".to_string())
                        }
                        Ok(refusal) => {
                            result.refused = control.refuses_text(&refusal);
                            result.why = refusal;
                        }
                        Err(e) => result.why.push(format!("error: {e}")),
                    },
                    (None, Err(e)) => result.why.push(format!("cannot run: {e}")),
                    (None, Ok(edited)) => {
                        let gate = Gate {
                            compile,
                            lean,
                            hooks: &control,
                            control: control.name(),
                            runs: opts.runs,
                            jobs: opts.jobs,
                            caught: Mutex::default(),
                        };
                        match gate.check(&edited, &loaded.dir, &opts.work.join("run")) {
                            Ok(checked) => {
                                result.why = checked.failures(&edited);
                                result.refused = control.caught(&checked, &edited);
                                report.checker = checked.checker;
                                report.jobs = checked.jobs;
                                report.pairs = checked.pairs;
                            }
                            Err(e) => result.why.push(format!("error: {e}")),
                        }
                    }
                }
                why.extend(result.why.iter().cloned());
                if !result.refused {
                    why.push(format!(
                        "control {} was not refused for its own reason",
                        result.control
                    ));
                }
                report.controls = vec![result];
            } else {
                let gate = Gate {
                    compile,
                    lean,
                    hooks: &NoHooks,
                    control: "main",
                    runs: opts.runs,
                    jobs: opts.jobs,
                    caught: Mutex::default(),
                };
                match gate.check(inventory, &loaded.dir, &opts.work.join("run")) {
                    Ok(checked) => {
                        why.extend(checked.failures(inventory));
                        report.checker = checked.checker;
                        report.jobs = checked.jobs;
                        report.pairs = checked.pairs;
                    }
                    Err(e) => outside.push(format!("error: {e}")),
                }
                report.controls = controls(
                    inventory,
                    &loaded.dir,
                    &opts.work.join("controls"),
                    compile,
                    lean,
                    opts.runs,
                    opts.jobs,
                );
                for c in report.controls.iter().filter(|c| !c.refused) {
                    why.push(format!(
                        "control {} was not refused: {}",
                        c.control,
                        c.why.join("; ")
                    ));
                }
            }
        }
    }
    match admissions() {
        Ok(a) => report.admission = a,
        Err(e) => outside.push(format!("admission: {e}")),
    }
    why.splice(0..0, outside.iter().cloned());
    report.why = outside;
    report.ok = why.is_empty();
    report.exit = i32::from(!report.ok);
    // A report about to claim success must agree with the inventory it checked.
    if report.ok
        && let Ok(inventory) = &loaded.inventory
        && let Err(inconsistent) = report.check_against(inventory)
    {
        let reasons: Vec<String> = inconsistent
            .into_iter()
            .map(|w| format!("the report disagrees with the inventory: {w}"))
            .collect();
        report.why.extend(reasons.iter().cloned());
        why.extend(reasons);
        report.ok = false;
        report.exit = 1;
    }
    util::write(&opts.report, report.clone().try_write()?)?;
    Ok(Bound { report, why })
}

/// The tests' fixtures and fakes.
#[doc(hidden)]
pub mod testing {
    use super::*;

    /// An edit of a copied export (`gen/<contract>`).
    pub type ExportEdit = Box<dyn Fn(&Job, &Path) + Send + Sync>;

    /// A compiler that copies a committed export (`<exports>/<job>/gen`) into the output
    /// directory and applies `edit` to the copy, or exports nothing and exits 1 for a job
    /// without one.
    pub struct FixtureCompiler {
        /// The committed exports.
        pub exports: PathBuf,
        /// The binary digest the exports record.
        pub sha256: Sha256,
        /// An edit of each copied export (`gen/<contract>`).
        pub edit: ExportEdit,
        /// The step of every compile, in order.
        pub units: Mutex<Vec<String>>,
    }

    /// Copies a directory tree.
    pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
        util::create_dir(to)?;
        for entry in std::fs::read_dir(from).map_err(|e| Error::io("listing a fixture", e))? {
            let entry = entry.map_err(|e| Error::io("listing a fixture", e))?;
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_tree(&entry.path(), &target)?;
            } else {
                util::write(&target, util::read(&entry.path())?)?;
            }
        }
        Ok(())
    }

    impl Compile for FixtureCompiler {
        fn compile(&self, job: &Job, _source: &Path, gen_dir: &Path, unit: &str) -> Result<i32> {
            self.units.lock().unwrap_or_else(|e| e.into_inner()).push(unit.to_string());
            util::create_dir(gen_dir)?;
            let fixture = self.exports.join(&job.id).join("gen");
            if !fixture.is_dir() {
                return Ok(1);
            }
            copy_tree(&fixture, gen_dir)?;
            (self.edit)(job, &gen_dir.join(&job.contract));
            Ok(0)
        }

        fn binary_sha256(&self) -> Sha256 {
            self.sha256
        }
    }

    /// The statement the fake checker states of a pair, as the inventory pins it.
    pub const FAKE_STATEMENT: &str =
        "∀ (o : Oracle), Refines moduleLayer moduleLayer o {before} {after} fun x => True";

    /// The theorem the fake checker states it checked.
    pub const FAKE_THEOREM: &str = "WPGatePair.refines";

    /// The fake checker executable's digest.
    pub fn fake_executable_sha256() -> Sha256 {
        util::sha256(b"fake wpgate")
    }

    /// The package files the fake checker reports it imported.
    pub fn fake_package_imports() -> Vec<ImportDigest> {
        ["WPGate/Pair.olean", "WPGate/Refines.olean"]
            .map(|path| ImportDigest { path: path.into(), sha256: util::sha256(path.as_bytes()) })
            .to_vec()
    }

    /// The checker pin of the fake checker, at `commit`.
    pub fn fake_checker(commit: &str) -> Checker {
        Checker {
            repository: "fake checker".into(),
            commit: commit.into(),
            executable_sha256: fake_executable_sha256(),
            imports_sha256: package_imports_sha256(&fake_package_imports())
                .expect("the fake imports name each path once"),
            theorems: vec![solar_certify_schema::binding::ExpectedTheorem {
                name: FAKE_THEOREM.into(),
                statement: FAKE_STATEMENT.into(),
            }],
        }
    }

    /// An edit of a fake Lean report; returning `None` writes no report.
    pub type ReportEdit = Box<dyn Fn(&LeanRequest, &mut LeanReport) -> Option<()> + Send + Sync>;

    /// A Lean check that reads the two files it is handed and reports the theorem checked with
    /// what it read, after `edit` changes the report.
    pub struct FakeLean {
        /// The edit.
        pub edit: ReportEdit,
        /// The step of every check, in order.
        pub units: Mutex<Vec<String>>,
    }

    impl FakeLean {
        /// A check that changes nothing.
        pub fn new() -> Self {
            Self { edit: Box::new(|_, _| Some(())), units: Mutex::default() }
        }
    }

    impl Default for FakeLean {
        fn default() -> Self {
            Self::new()
        }
    }

    impl PairLean for FakeLean {
        fn check(&self, request: &LeanRequest) -> Result<i32> {
            self.units.lock().unwrap_or_else(|e| e.into_inner()).push(request.unit.clone());
            let imports = [&request.before, &request.after]
                .iter()
                .map(|p| {
                    Ok(serde_json::json!({
                        "path": p.display().to_string(),
                        "sha256": util::sha256_file(p)?.to_string(),
                    }))
                })
                .collect::<Result<Vec<_>>>()?;
            let theorem =
                |name: &str, statement: Option<String>| solar_certify_schema::lean::TheoremResult {
                    name: name.into(),
                    status: TheoremStatus::Checked,
                    axioms: vec!["propext".into(), "Quot.sound".into()],
                    statement,
                    why: None,
                    error: None,
                    class: None,
                    companion_of: None,
                };
            let statement =
                instantiate(FAKE_STATEMENT, &request.before_definition, &request.after_definition);
            let mut theorems = vec![theorem(FAKE_THEOREM, Some(statement))];
            if request.pair.theorem != FAKE_THEOREM {
                theorems.push(theorem(&request.pair.theorem, None));
            }
            let package = serde_json::to_value(fake_package_imports()).expect("digests serialize");
            let mut report = LeanReport {
                module: request.pair.module.clone(),
                tool: "wpgate".into(),
                theorems,
                probes: [
                    ("imports".to_string(), serde_json::Value::Array(imports)),
                    ("package_imports".to_string(), package),
                ]
                .into(),
                capabilities: vec![],
            };
            if (self.edit)(request, &mut report).is_some() {
                util::write(&request.report, report.try_write()?)?;
            }
            Ok(0)
        }

        fn executable_sha256(&self) -> Result<Sha256> {
            Ok(fake_executable_sha256())
        }
    }
}

#[cfg(test)]
mod tests;
