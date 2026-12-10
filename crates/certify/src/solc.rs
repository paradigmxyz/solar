//! solc's AST of the run's source, the binding of a checked source AST to the run's source, and
//! the succeeds witness of a specification without succeeds-if conditions.
//!
//! Ports `tools/certify/generic.py`'s `solc_ast` (line 239), `source_bound` (line 5896),
//! `spec_witness` (line 2690) and `synth_witness` (line 2708), `tools/certify/source_bind.sh` and
//! `tools/certify/succeeds_witness.py`'s `check` and `call_term`.

use crate::{
    Error, Result,
    store::Store,
    util::{self, HeldExe},
    verdict::{Outcome, Reason, clip, group},
};
use alloy_primitives::U256;
use solar_certify_schema::{
    Body, Int, Sha256,
    closure::Closure,
    manifest::SourceFile,
    pins::SolcPin,
    request::SucceedsWitness,
    source::{ClosureUnit, SolcAst, SolcClosure},
};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

// --- refusals ------------------------------------------------------------------------------------

/// Why a step of this module refused the run, as `generic.py` raises it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The source is outside the subset (`Blocked`): the run ends `BLOCKED`, exit 3.
    Blocked(Vec<Reason>),
    /// A check failed (`Failed`): the run ends `REJECTED`, exit 1.
    Failed(String),
}

impl Refusal {
    /// The outcome the run ends with.
    pub fn outcome(&self) -> Outcome {
        match self {
            Self::Blocked(reasons) => Outcome::Blocked(group(reasons)),
            Self::Failed(message) => Outcome::Rejected(message.clone()),
        }
    }
}

impl From<Refusal> for Error {
    fn from(r: Refusal) -> Self {
        let (message, exit) = crate::verdict::line(&r.outcome());
        Self::Refused { message, exit }
    }
}

// --- the pinned solc -----------------------------------------------------------------------------

/// The pinned solc, as the one path that is both hashed and run: `solc` (the `SOLC` variable)
/// when set, else the first of `<lean_dir>/.cache/solc-<version>` and
/// `~/.cache/solc/solc-<version>` that is an executable file with the pin's SHA-256
/// (source_bind.sh lines 22-29). The path is absolute and canonical ([`check_solc`]): `SOLC`
/// must name an existing file, never a bare name that running it would look up on `PATH`, and
/// is refused unless it is executable and pinned. A cache copy that is not is passed over for
/// the next.
pub fn find_solc(
    solc: Option<&Path>,
    lean_dir: Option<&Path>,
    home: Option<&Path>,
    pin: &SolcPin,
) -> Result<PathBuf> {
    if let Some(s) = solc.filter(|s| !s.as_os_str().is_empty()) {
        return check_solc(s, pin);
    }
    let name = format!("solc-{}", pin.version);
    let candidates = [
        lean_dir.map(|d| d.join(".cache").join(&name)),
        home.map(|h| h.join(".cache").join("solc").join(&name)),
    ];
    let mut why = Vec::new();
    for c in candidates.into_iter().flatten() {
        match pinned(&c, pin)? {
            Ok(path) => return Ok(path),
            Err(Unpinned::Missing) => {}
            Err(e) => why.push(format!("{}: {}", c.display(), e.why(pin))),
        }
    }
    let none = format!("no solc {} (set SOLC)", pin.version);
    Err(Error::refused(if why.is_empty() { none } else { format!("{none}: {}", why.join("; ")) }))
}

/// The absolute canonical path of `solc` when it is an executable file whose SHA-256 is the
/// pin's (source_bind.sh lines 28-29), refused otherwise: the path returned is the file hashed,
/// and the one to run, so a relative path or a symbolic link is never looked up again.
pub fn check_solc(solc: &Path, pin: &SolcPin) -> Result<PathBuf> {
    match pinned(solc, pin)? {
        Ok(path) => Ok(path),
        Err(Unpinned::Missing) => Err(Error::refused(format!(
            "no solc {} at {} (set SOLC to an existing file)",
            pin.version,
            solc.display()
        ))),
        Err(e) => Err(Error::refused(format!("{} {}", solc.display(), e.why(pin)))),
    }
}

/// The pinned solc at `solc` ([`check_solc`]) as a read-only copy in `store` (its entry `solc`),
/// read once, held open and digested again through the descriptor that runs it: the file hashed
/// is the file that runs, whatever is later rewritten, renamed or linked at `solc` or at any of
/// its parents.
pub fn store_solc(solc: &Path, pin: &SolcPin, store: &Store) -> Result<HeldExe> {
    let path = check_solc(solc, pin)?;
    let exe = store.file(&path, "solc")?;
    if exe.sha256()? != pin.sha256 {
        return Err(Error::refused(format!("{} {}", path.display(), Unpinned::Digest.why(pin))));
    }
    Ok(exe)
}

/// Why a path is not the pinned solc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unpinned {
    /// It names no file.
    Missing,
    /// It is a file nobody may execute.
    NotExecutable,
    /// Its SHA-256 is not the pin's.
    Digest,
}

impl Unpinned {
    /// The words after the path.
    fn why(self, pin: &SolcPin) -> String {
        match self {
            Self::Missing => "is not a file".into(),
            Self::NotExecutable => "is not executable".into(),
            Self::Digest => format!("is not the pinned solc {}", pin.version),
        }
    }
}

/// `path`'s absolute canonical form when it is an executable file with the pin's SHA-256, or why
/// it is not; an error only when a file that exists cannot be read.
fn pinned(path: &Path, pin: &SolcPin) -> Result<std::result::Result<PathBuf, Unpinned>> {
    let Ok(canonical) = path.canonicalize() else { return Ok(Err(Unpinned::Missing)) };
    let Ok(meta) = canonical.metadata() else { return Ok(Err(Unpinned::Missing)) };
    if !meta.is_file() {
        return Ok(Err(Unpinned::Missing));
    }
    if meta.permissions().mode() & 0o111 == 0 {
        return Ok(Err(Unpinned::NotExecutable));
    }
    if util::sha256_file(&canonical)? != pin.sha256 {
        return Ok(Err(Unpinned::Digest));
    }
    Ok(Ok(canonical))
}

/// Refuses unless `got`, the digest of `solc`, is the pin's.
pub fn check_digest(solc: &Path, got: &Sha256, pin: &SolcPin) -> Result<()> {
    if *got != pin.sha256 {
        return Err(Error::refused(format!(
            "{} is not the pinned solc {}",
            solc.display(),
            pin.version
        )));
    }
    Ok(())
}

// --- solc's AST ----------------------------------------------------------------------------------

/// What solc gives for the source: its AST and its contracts' ABIs.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    /// The source unit's compact AST.
    pub ast: serde_json::Value,
    /// `contracts[<source>]`: each contract's `abi`.
    pub contracts: serde_json::Value,
}

/// The standard JSON input solc reads for `name`, the source's file name (generic.py line 242).
pub fn standard_input(name: &str) -> String {
    serde_json::json!({
        "language": "Solidity",
        "sources": {name: {"urls": [name]}},
        "settings": {"outputSelection": {"*": {"": ["ast"], "*": ["abi"]}}},
    })
    .to_string()
}

/// The AST and ABIs in solc's standard JSON output `out` for `name`, or the refusal of solc's
/// first error (generic.py lines 260-276): an import solc cannot find blocks the run (the driver
/// takes one self-contained file), any other error rejects it.
pub fn parse_output(out: &str, name: &str) -> Result<Compiled> {
    let res: serde_json::Value = serde_json::from_str(out)
        .map_err(|e| Error::Other(format!("solc's output is not JSON: {e}")))?;
    let first_error = res
        .get("errors")
        .and_then(|e| e.as_array())
        .into_iter()
        .flatten()
        .find(|e| e.get("severity").and_then(|s| s.as_str()) == Some("error"));
    if let Some(e) = first_error {
        // generic.py line 264: formattedMessage, else message, else "".
        let msg = e
            .get("formattedMessage")
            .or_else(|| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("");
        if msg.contains("not found") && msg.to_lowercase().contains("import") {
            return Err(Refusal::Blocked(vec![Reason::new(
                "imports",
                "",
                "the source imports other files; the driver takes one self-contained file and never flattens (a frozen import closure is not supported yet)",
            )])
            .into());
        }
        return Err(
            Refusal::Failed(format!("solc rejects the source: {}", clip(msg.trim(), 400))).into()
        );
    }
    let ast = res.pointer(&format!("/sources/{}/ast", escape(name))).cloned();
    let contracts = res.pointer(&format!("/contracts/{}", escape(name))).cloned();
    match (ast, contracts) {
        (Some(ast), Some(contracts)) => Ok(Compiled { ast, contracts }),
        _ => Err(Error::Other(format!("solc's output has no AST and ABIs for {name}"))),
    }
}

/// A JSON pointer token.
fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

/// Runs `solc` on `source` with its standard JSON input, reading imports only from the source's
/// directory, and returns its AST and ABIs (generic.py `solc_ast`, line 239).
pub fn compile(solc: &HeldExe, source: &Path) -> Result<Compiled> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Other(format!("{} has no file name", source.display())))?;
    let dir = match source.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let paths =
        [OsStr::new("--base-path"), dir.as_os_str(), OsStr::new("--allow-paths"), dir.as_os_str()];
    let stdout = standard_json(solc, &paths, &standard_input(name))?;
    parse_output(&stdout, name)
}

/// Runs the held `solc --standard-json ARGS` on `input` and returns its standard output.
fn standard_json(solc: &HeldExe, args: &[&OsStr], input: &str) -> Result<String> {
    let shown = solc.path();
    let mut cmd = solc.command();
    cmd.arg("--standard-json")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = util::retry_busy(|| cmd.spawn())
        .map_err(|e| Error::io(format!("running {}", shown.display()), e))?;
    let written = child.stdin.take().expect("piped stdin").write_all(input.as_bytes());
    let out = child
        .wait_with_output()
        .map_err(|e| Error::io(format!("running {}", shown.display()), e))?;
    finish(shown, written, &out)
}

/// The standard output of a solc run whose input was `written`, or why it is refused: its exit
/// status when it failed, whether or not it read its input first (one that exits early closes the
/// pipe), else a failed write.
fn finish(solc: &Path, written: std::io::Result<()>, out: &std::process::Output) -> Result<String> {
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let rc = out.status.code().unwrap_or(-1);
        return Err(Refusal::Failed(format!(
            "solc --standard-json exits {rc}: {}",
            clip(err.trim(), 400)
        ))
        .into());
    }
    written.map_err(|e| Error::io(format!("writing to {}", solc.display()), e))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The `solc_ast` document of `compiled`, for the source at `path` (as the request names it)
/// with SHA-256 `source_sha256`, from the pinned `solc`: a run of one source, without a closure
/// ([`solc_ast_closure`] writes a closure run's).
pub fn document(compiled: &Compiled, path: &str, source_sha256: Sha256, solc: &SolcPin) -> SolcAst {
    SolcAst {
        source: SourceFile { path: path.to_string(), sha256: source_sha256 },
        solc: solc.clone(),
        ast: compiled.ast.clone().into(),
        closure: None,
    }
}

/// Checks that `solc` is the pinned one, runs its checked copy in `store` ([`store_solc`]) on
/// `source`, and writes the `solc_ast` document to `out` canonically, naming the source as `path`.
/// Returns what solc gave and the document.
pub fn solc_ast(
    solc: &Path,
    pin: &SolcPin,
    source: &Path,
    path: &str,
    out: &Path,
    store: &Store,
) -> Result<(Compiled, SolcAst)> {
    let solc = store_solc(solc, pin, store)?;
    let source_sha256 = util::sha256_file(source)?;
    let compiled = compile(&solc, source)?;
    let doc = document(&compiled, path, source_sha256, pin);
    util::write(out, doc.clone().try_write()?)?;
    Ok((compiled, doc))
}

// --- solc's AST of a frozen closure --------------------------------------------------------------

/// solc's standard JSON input for a frozen closure: every listed source by its content (no URL,
/// so solc reads no file), the closure's remappings, and the outputs [`standard_input`] asks for.
pub fn closure_input(closure: &Closure, contents: &BTreeMap<String, String>) -> String {
    let sources: serde_json::Map<String, serde_json::Value> = contents
        .iter()
        .map(|(path, text)| (path.clone(), serde_json::json!({ "content": text })))
        .collect();
    serde_json::json!({
        "language": "Solidity",
        "sources": sources,
        "settings": {
            "remappings": closure.remapping_args(),
            "outputSelection": {"*": {"": ["ast"], "*": ["abi"]}},
        },
    })
    .to_string()
}

/// The entry's AST and ABIs, and every unit's AST in solc's source order (by source id), in
/// solc's standard JSON output `out` for `closure`: refused on solc's first error and when the
/// output names a source the closure does not list or misses one it lists.
pub fn parse_closure_output(out: &str, closure: &Closure) -> Result<(Compiled, Vec<ClosureUnit>)> {
    let res: serde_json::Value = serde_json::from_str(out)
        .map_err(|e| Error::Other(format!("solc's output is not JSON: {e}")))?;
    let first_error = res
        .get("errors")
        .and_then(|e| e.as_array())
        .into_iter()
        .flatten()
        .find(|e| e.get("severity").and_then(|s| s.as_str()) == Some("error"));
    if let Some(e) = first_error {
        let msg = e
            .get("formattedMessage")
            .or_else(|| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("");
        return Err(Refusal::Failed(format!(
            "solc rejects the source closure: {}",
            clip(msg.trim(), 400)
        ))
        .into());
    }
    let empty = serde_json::Map::new();
    let sources = res.get("sources").and_then(|s| s.as_object()).unwrap_or(&empty);
    let mut why = Vec::new();
    for path in sources.keys() {
        if !closure.sources.iter().any(|s| &s.path == path) {
            why.push(format!(
                "solc's output names {path}, which {} does not list",
                crate::closure::CLOSURE_JSON
            ));
        }
    }
    for s in &closure.sources {
        if !sources.contains_key(&s.path) {
            why.push(format!(
                "{} lists {}, which solc's output does not name",
                crate::closure::CLOSURE_JSON,
                s.path
            ));
        }
    }
    if !why.is_empty() {
        return Err(Error::refused(format!(
            "solc's output is not the source closure: {}",
            why.join("; ")
        )));
    }
    let mut units = Vec::with_capacity(sources.len());
    for (path, s) in sources {
        let (Some(id), Some(ast)) = (s.get("id").and_then(|i| i.as_u64()), s.get("ast")) else {
            return Err(Error::Other(format!("solc's output has no source id and AST for {path}")));
        };
        units.push(ClosureUnit { path: path.clone(), source_id: id, ast: ast.clone().into() });
    }
    units.sort_by_key(|u| u.source_id);
    let entry = &closure.entry;
    let ast = sources.get(entry).and_then(|s| s.get("ast")).cloned();
    let contracts = res.pointer(&format!("/contracts/{}", escape(entry))).cloned();
    // NOTE: an entry of no contract stays a pass here: a closure run's contract may be one the
    // entry imports, and the export refuses one no unit declares.
    let contracts = contracts.unwrap_or_else(|| serde_json::Value::Object(Default::default()));
    match ast {
        Some(ast) => Ok((Compiled { ast, contracts }, units)),
        None => Err(Error::Other(format!("solc's output has no AST for {entry}"))),
    }
}

/// Runs the held `solc` on the closure whose files are in `files` (the run's `closure/`): every
/// listed source by its content, each read once and hashed against the listing, and the
/// closure's remappings, on standard input, with no base or allowed path. Returns what solc gave,
/// every unit, and the entry's SHA-256.
pub fn compile_closure(
    solc: &HeldExe,
    files: &Path,
    closure: &Closure,
) -> Result<(Compiled, Vec<ClosureUnit>, Sha256)> {
    let dir = crate::closure::CLOSURE_DIR;
    let mut contents = BTreeMap::new();
    let mut entry_sha256 = None;
    for s in &closure.sources {
        let bytes = util::read(&files.join(&s.path))?;
        let found = util::sha256(&bytes);
        if found != s.sha256 {
            return Err(Error::refused(format!(
                "{dir}/{} has SHA-256 {found}, not the listed {}",
                s.path, s.sha256
            )));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| Error::refused(format!("{dir}/{} is not UTF-8", s.path)))?;
        if s.path == closure.entry {
            entry_sha256 = Some(found);
        }
        contents.insert(s.path.clone(), text);
    }
    let Some(entry_sha256) = entry_sha256 else {
        return Err(Error::refused(format!("the entry {} is not listed", closure.entry)));
    };
    let out = standard_json(solc, &[], &closure_input(closure, &contents))?;
    let (compiled, units) = parse_closure_output(&out, closure)?;
    Ok((compiled, units, entry_sha256))
}

/// [`solc_ast`] of a closure run: checks that `solc` is the pinned one, runs its checked copy in
/// `store` on the closure in `files` ([`compile_closure`]), and writes the `solc_ast` document of
/// the entry to `out` canonically, naming it as `path`, with the closure's listing and every unit
/// solc gave under [`crate::closure::CLOSURE_DIR`]; refused when that document does not hold
/// ([`SolcAst::validate`]).
pub fn solc_ast_closure(
    solc: &Path,
    pin: &SolcPin,
    files: &Path,
    closure: &Closure,
    path: &str,
    out: &Path,
    store: &Store,
) -> Result<(Compiled, SolcAst)> {
    let solc = store_solc(solc, pin, store)?;
    let (compiled, units, entry_sha256) = compile_closure(&solc, files, closure)?;
    let mut doc = document(&compiled, path, entry_sha256, pin);
    doc.closure = Some(SolcClosure {
        root: crate::closure::CLOSURE_DIR.into(),
        listing: closure.clone(),
        units,
    });
    doc.validate().map_err(|e| {
        Error::refused(format!("the solc_ast of the source closure is refused: {}", e.join("; ")))
    })?;
    util::write(out, doc.clone().try_write()?)?;
    Ok((compiled, doc))
}

// --- the source binding --------------------------------------------------------------------------

/// The label line source_bind.sh sets aside (the path the AST was generated from).
const IMPORTED_SOURCE_NAME: &str = "def importedSourceName : String := ";

/// The header source_bind.sh puts before the front end's body (line 37).
const HEADER: &str = "\nimport SolidCore.Solidity.Checked\n\nopen SolidCore.Solidity\n\n";

/// `grep -v '^def importedSourceName : String := '`: every other line, each ended by a newline.
fn without_label(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 1);
    for line in text.split_inclusive('\n') {
        let line = line.strip_suffix('\n').unwrap_or(line);
        if !line.starts_with(IMPORTED_SOURCE_NAME) {
            s.push_str(line);
            s.push('\n');
        }
    }
    s
}

/// Refuses unless `checked`, the checked-in AST module `file`, is `body`, the front end's
/// output for `contract` in `sol`: the same text after its first line (which must be its
/// generator's comment) and the label set aside, under the header (source_bind.sh lines 33-42).
pub fn compare_bound(
    checked: &str,
    body: &str,
    file: &str,
    contract: &str,
    sol: &str,
) -> Result<()> {
    let (first, rest) = checked.split_once('\n').unwrap_or((checked, ""));
    if !first.starts_with("-- Generated") {
        return Err(Error::refused(format!("{file} does not start with its generator's comment")));
    }
    let fresh = format!("{HEADER}{}", without_label(body));
    if without_label(rest) != fresh {
        return Err(Error::refused(format!(
            "{file} is not the front end's AST of {contract} in {sol}"
        )));
    }
    Ok(())
}

/// The line source_bind.sh prints after `source: ` when `file` is bound (line 43).
pub fn bound_line(file: &str, contract: &str, sol: &str, version: &str) -> String {
    format!("{file} is the front end's AST of {contract} in {sol} (solc {version})")
}

/// Whether a record's `statuses.source` and `source_ast` are both the binding line of the run's
/// own generated source AST under the pinned solc (generic.py `source_bound`, line 5896). An
/// absent or other value is not a binding.
pub fn source_bound(
    status: Option<&str>,
    source_ast: Option<&str>,
    name: &str,
    contract: &str,
    version: &str,
) -> bool {
    let want = bound_line(
        &format!("Certified/{name}/Source.lean"),
        contract,
        &format!("Certified/{name}/{name}.sol"),
        version,
    );
    status == Some(want.as_str()) && source_ast == Some(want.as_str())
}

/// What [`check_source_binding`] needs.
#[derive(Clone, Debug)]
pub struct Binding<'a> {
    /// The solidity-lean checkout.
    pub lean_dir: &'a Path,
    /// The run's Solidity source.
    pub sol: &'a Path,
    /// The checked AST module, relative to `lean_dir`.
    pub file: &'a str,
    /// Its namespace.
    pub namespace: &'a str,
    /// The contract.
    pub contract: &'a str,
    /// `SOLC`, when set.
    pub solc: Option<&'a Path>,
    /// The home directory.
    pub home: Option<&'a Path>,
}

/// Regenerates the AST of the contract with the checkout's own front end and its pinned solc, and
/// refuses unless the checked-in module is that output (source_bind.sh). Returns the line printed
/// after `source: `.
pub fn check_source_binding(b: &Binding<'_>) -> Result<String> {
    let gen_sh = b.lean_dir.join("scripts/refinement/gen.sh");
    if !gen_sh.is_file() {
        return Err(Error::refused(format!("{} is missing", gen_sh.display())));
    }
    let pin = crate::pins::parse_solc(&util::read_to_string(&gen_sh)?).map_err(|_| {
        Error::refused(format!("cannot read the pinned solc from {}", gen_sh.display()))
    })?;
    let solc = find_solc(b.solc, Some(b.lean_dir), b.home, &pin)?;
    let module = b.lean_dir.join(b.file);
    if !module.is_file() {
        return Err(Error::refused(format!("{} is not in {}", b.file, b.lean_dir.display())));
    }
    // NOTE: the front end runs solc by path, so it gets the path of a checked copy in a store of
    // its own, which no change to the file found reaches.
    let store = Store::new_in(&std::env::temp_dir(), "certify-solc")?;
    let solc = store_solc(&solc, &pin, &store)?;
    let out = Command::new("python3")
        .arg(b.lean_dir.join("scripts/solc_ast_to_lean_source.py"))
        .arg(b.sol)
        .arg("--contract")
        .arg(b.contract)
        .arg("--solc")
        .arg(solc.path())
        .arg("--namespace")
        .arg(b.namespace)
        .arg("--body-only")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::io("running the front end", e))?;
    let sol = b.sol.display().to_string();
    if !out.status.success() {
        return Err(Error::refused(format!("the front end cannot read {sol}")));
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let checked = String::from_utf8_lossy(&util::read(&module)?).into_owned();
    compare_bound(&checked, &body, b.file, b.contract, &sol)?;
    Ok(bound_line(b.file, b.contract, &sol, &pin.version))
}

// --- the succeeds witness ------------------------------------------------------------------------

/// What the witness choice reads of a function in the envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Its name.
    pub name: String,
    /// Its signature (`f(uint256)`), as the probe names its run.
    pub sig: String,
    /// Its selector.
    pub selector: u32,
    /// Its parameter count.
    pub arity: u32,
    /// Whether it may write state.
    pub mutates: bool,
    /// Whether it has a spec (requires or ensures).
    pub specified: bool,
    /// Whether it has succeeds-if conditions.
    pub succeeds: bool,
}

/// The non-vacuity witness of a spec run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecWitness {
    /// A function with succeeds-if conditions.
    Function(String),
    /// None has any: the succeeds witness is chosen after the probe ([`synth_witness`]).
    Synthesized,
}

/// How the scoreboard names [`SpecWitness::Synthesized`] (generic.py `SYNTH_WITNESS`).
pub const SYNTH_WITNESS: &str = "<succeeds witness>";

/// The first function with succeeds-if conditions, mutating first, else
/// [`SpecWitness::Synthesized`] when some function has a spec; refuses when none has (generic.py
/// `spec_witness`, line 2690).
pub fn spec_witness(fns: &[Candidate]) -> Result<SpecWitness> {
    let w =
        fns.iter().find(|f| f.mutates && f.succeeds).or_else(|| fns.iter().find(|f| f.succeeds));
    if let Some(f) = w {
        return Ok(SpecWitness::Function(f.name.clone()));
    }
    if fns.iter().any(|f| f.specified) {
        return Ok(SpecWitness::Synthesized);
    }
    Err(Refusal::Failed(
        "spec: no function has @custom:succeeds-if, so the spec's allowed statuses reject nothing and \
         the certified statement's non-vacuity (a revert the spec rejects) cannot hold; add succeeds-if \
         conditions, or run with SPEC none"
            .into(),
    )
    .into())
}

/// The succeeds witness of a spec without succeeds-if conditions: the zero call (zero words, no
/// value, the constructor's slots written with 0) of the first function with a spec, mutating
/// first, whose probe run (`probe("run fn <sig>")`) is `success` (generic.py `synth_witness`,
/// line 2708). Untrusted: the proofs check it. Refuses, naming every verdict, when none succeeds.
pub fn synth_witness<'a>(
    probe: impl Fn(&str) -> Option<&'a str>,
    fns: &[Candidate],
    contract: &str,
) -> Result<SucceedsWitness> {
    // generic.py line 2716 sorts by `not mutates`, stably: mutating first, each group in order.
    let cands: Vec<&Candidate> = fns
        .iter()
        .filter(|f| f.specified && f.mutates)
        .chain(fns.iter().filter(|f| f.specified && !f.mutates))
        .collect();
    for f in &cands {
        if probe(&format!("run fn {}", f.sig)) == Some("success") {
            return Ok(SucceedsWitness {
                function: format!("{contract}.{}", f.name),
                selector: f.selector,
                arity: f.arity,
                args: vec![Int::from(0u8); f.arity as usize],
                value: Int::from(0u8),
            });
        }
    }
    let seen = cands
        .iter()
        .map(|f| format!("{}: {}", f.sig, probe(&format!("run fn {}", f.sig)).unwrap_or("not run")))
        .collect::<Vec<_>>()
        .join(", ");
    Err(Refusal::Failed(format!(
        "spec: no succeeds witness: no function has @custom:succeeds-if, and no spec'd function's zero \
         call (zero words, no value, the constructor's slots written with 0) succeeds in SolidCore \
         ({seen}); the spec may be vacuous there (the witness proofs support only the zero call); \
         add succeeds-if conditions, or run with SPEC none"
    ))
    .into())
}

/// The run's succeeds witness: none when a function has succeeds-if conditions, else the
/// synthesized one, checked (generic.py lines 7118-7122).
pub fn succeeds_witness<'a>(
    witness: &SpecWitness,
    probe: impl Fn(&str) -> Option<&'a str>,
    fns: &[Candidate],
    contract: &str,
) -> Result<Option<SucceedsWitness>> {
    match witness {
        SpecWitness::Function(_) => Ok(None),
        SpecWitness::Synthesized => {
            let sw = synth_witness(probe, fns, contract)?;
            check(&sw, contract)?;
            Ok(Some(sw))
        }
    }
}

/// Refuses a succeeds witness that is not the spec witness `witness` (generic.py line 4695).
pub fn check_is_spec_witness(sw: &SucceedsWitness, witness: &str, contract: &str) -> Result<()> {
    if sw.function != format!("{contract}.{witness}") {
        return Err(Refusal::Failed("the succeeds witness must be the spec witness".into()).into());
    }
    Ok(())
}

/// A word below 2^256.
fn word(n: &Int) -> Option<U256> {
    if n.is_negative() {
        return None;
    }
    U256::from_str_radix(n.as_str(), 10).ok()
}

/// Refuses a succeeds witness the proofs do not support (succeeds_witness.py `check` and
/// `call_term`): its function must be `<contract>.<name>`, its arity below 64 with that many
/// argument words below 2^256, and it must be the zero call (zero words, no value).
pub fn check(sw: &SucceedsWitness, contract: &str) -> Result<()> {
    let bad = |m: &str| Err(Refusal::Failed(m.to_string()).into());
    let name = sw.function.strip_prefix(contract).and_then(|r| r.strip_prefix('.'));
    if !name.is_some_and(is_identifier) {
        return bad("succeeds_witness.function must be a Solidity name");
    }
    if sw.arity >= 64 {
        return bad("succeeds_witness: sel and arity");
    }
    if sw.args.len() != sw.arity as usize || !sw.args.iter().all(|w| word(w).is_some()) {
        return bad("succeeds_witness.args must be arity words below 2^256");
    }
    if word(&sw.value).is_none() {
        return bad("succeeds_witness.value must be a word below 2^256");
    }
    // call_term: only the zero call is supported so far.
    if sw.args.iter().chain([&sw.value]).any(|w| word(w) != Some(U256::ZERO)) {
        return bad("succeeds_witness: only the zero call is supported");
    }
    Ok(())
}

/// Python's `str.isidentifier` for the ASCII names Solidity allows.
fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/solc").join(name)
    }

    fn message(e: Error) -> String {
        format!("{} (exit {})", e, e.exit())
    }

    fn pin(sha256: Sha256) -> SolcPin {
        SolcPin { version: "0.8.35".into(), sha256 }
    }

    #[test]
    fn standard_input_reads_the_ast_and_abis() {
        assert_data_eq!(
            standard_input("Entry.sol"),
            str![[
                r#"{"language":"Solidity","settings":{"outputSelection":{"*":{"":["ast"],"*":["abi"]}}},"sources":{"Entry.sol":{"urls":["Entry.sol"]}}}"#
            ]]
        );
    }

    #[test]
    fn output_gives_the_ast_and_abis() {
        let out = util::read_to_string(&fixture("output.json")).unwrap();
        let c = parse_output(&out, "Entry.sol").unwrap();
        assert_eq!(c.ast["nodeType"], "SourceUnit");
        assert!(c.contracts["C"]["abi"].is_array());
        // Warnings are not errors.
        let missing = parse_output(&out, "Other.sol").unwrap_err();
        assert_data_eq!(
            message(missing),
            str!["solc's output has no AST and ABIs for Other.sol (exit 1)"]
        );
    }

    #[test]
    fn a_missing_import_blocks() {
        let out = r#"{"errors":[{"severity":"error","formattedMessage":"ParserError: Source \"B.sol\" not found: File not found.\n --> Entry.sol:2:1:\n  |\n2 | import \"./B.sol\";\n"}]}"#;
        assert_data_eq!(
            message(parse_output(out, "Entry.sol").unwrap_err()),
            str![
                "BLOCKED: imports (1x, first the source imports other files; the driver takes one self-contained file and never flattens (a frozen import closure is not supported yet)) (exit 3)"
            ]
        );
    }

    #[test]
    fn another_error_rejects() {
        let out = r#"{"errors":[{"severity":"warning","message":"w"},{"severity":"error","message":"  TypeError: no  "}]}"#;
        assert_data_eq!(
            message(parse_output(out, "Entry.sol").unwrap_err()),
            str!["REJECTED: solc rejects the source: TypeError: no (exit 1)"]
        );
        let long = format!(
            r#"{{"errors":[{{"severity":"error","formattedMessage":"{}"}}]}}"#,
            "é".repeat(500)
        );
        let m = parse_output(&long, "Entry.sol").unwrap_err().to_string();
        assert_eq!(m.chars().filter(|c| *c == 'é').count(), 400);
        assert_data_eq!(
            message(parse_output("{", "Entry.sol").unwrap_err()),
            str![
                "solc's output is not JSON: EOF while parsing an object at line 1 column 1 (exit 1)"
            ]
        );
    }

    /// Writes `bytes` to `path` with `mode`.
    fn file(path: &Path, bytes: &[u8], mode: u32) {
        util::write_executable(path, bytes, mode);
    }

    #[test]
    fn only_the_pinned_solc() {
        let dir = tempfile::tempdir().unwrap();
        let solc = dir.path().join("solc-0.8.35");
        file(&solc, b"not solc", 0o755);
        let ok = pin(util::sha256(b"not solc"));
        assert_eq!(check_solc(&solc, &ok).unwrap(), solc.canonicalize().unwrap());
        let other = pin(util::sha256(b"solc"));
        let e = check_solc(&solc, &other).unwrap_err().to_string();
        assert_eq!(e, format!("{} is not the pinned solc 0.8.35", solc.display()));
        let strip = |e: Error| message(e).replace(&dir.path().display().to_string(), "[DIR]");
        let e = check_solc(&dir.path().join("none"), &ok).unwrap_err();
        assert_data_eq!(
            strip(e),
            str!["no solc 0.8.35 at [DIR]/none (set SOLC to an existing file) (exit 1)"]
        );
    }

    #[test]
    fn solc_is_found_where_the_script_looks() {
        let dir = tempfile::tempdir().unwrap();
        let ok = pin(util::sha256(b"solc"));
        let given = dir.path().join("given");
        file(&given, b"solc", 0o755);
        let canonical = |p: &Path| p.canonicalize().unwrap();
        assert_eq!(
            find_solc(Some(&given), None, Some(dir.path()), &ok).unwrap(),
            canonical(&given)
        );
        let e = find_solc(None, Some(dir.path()), Some(dir.path()), &ok).unwrap_err();
        assert_data_eq!(message(e), str!["no solc 0.8.35 (set SOLC) (exit 1)"]);
        let cached = dir.path().join(".cache/solc/solc-0.8.35");
        file(&cached, b"solc", 0o755);
        assert_eq!(find_solc(None, None, Some(dir.path()), &ok).unwrap(), canonical(&cached));
        let local = dir.path().join(".cache/solc-0.8.35");
        file(&local, b"solc", 0o755);
        assert_eq!(
            find_solc(Some(Path::new("")), Some(dir.path()), Some(dir.path()), &ok).unwrap(),
            canonical(&local)
        );
    }

    /// `SOLC` is the file that is hashed and run: a bare name that names no file here is refused
    /// (running it would look it up on `PATH`, which nothing hashed), a symbolic link resolves to
    /// its target, and a file nobody may execute or of another digest is refused.
    #[test]
    fn solc_is_one_canonical_executable_file() {
        let dir = tempfile::tempdir().unwrap();
        let ok = pin(util::sha256(b"solc"));
        let real = dir.path().join("real");
        file(&real, b"solc", 0o755);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(find_solc(Some(&link), None, None, &ok).unwrap(), real.canonicalize().unwrap());
        let plain = dir.path().join("plain");
        file(&plain, b"solc", 0o644);
        let strip = |e: Error| message(e).replace(&dir.path().display().to_string(), "[DIR]");
        let lines = [
            message(find_solc(Some(Path::new("sh")), None, None, &ok).unwrap_err()),
            strip(find_solc(Some(&plain), None, None, &ok).unwrap_err()),
            strip(find_solc(Some(&link), None, None, &pin(util::sha256(b"other"))).unwrap_err()),
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
no solc 0.8.35 at sh (set SOLC to an existing file) (exit 1)
[DIR]/plain is not executable (exit 1)
[DIR]/link is not the pinned solc 0.8.35 (exit 1)
"#]]
        );
    }

    /// Each cache copy must be an executable file with the pin's digest: one that is not is passed
    /// over for the next, and the refusal names why each was.
    #[test]
    fn cache_discovery_takes_the_first_pinned_executable() {
        let dir = tempfile::tempdir().unwrap();
        let (lean, home) = (dir.path().join("lean"), dir.path().join("home"));
        let ok = pin(util::sha256(b"solc"));
        let local = lean.join(".cache/solc-0.8.35");
        let cached = home.join(".cache/solc/solc-0.8.35");
        file(&cached, b"solc", 0o755);
        let found = || find_solc(None, Some(&lean), Some(&home), &ok);
        file(&local, b"solc", 0o644);
        assert_eq!(found().unwrap(), cached.canonicalize().unwrap());
        file(&local, b"other", 0o755);
        assert_eq!(found().unwrap(), cached.canonicalize().unwrap());
        file(&cached, b"solc", 0o600);
        let e = found().unwrap_err();
        assert_data_eq!(
            message(e).replace(&dir.path().display().to_string(), "[DIR]"),
            str![
                "no solc 0.8.35 (set SOLC): [DIR]/lean/.cache/solc-0.8.35: is not the pinned solc 0.8.35; [DIR]/home/.cache/solc/solc-0.8.35: is not executable (exit 1)"
            ]
        );
    }

    /// solc's AST comes from the file that was hashed: through a symbolic link, what runs is the
    /// link's target, held open, as the fake solc's `$0`, its descriptor, shows.
    #[test]
    fn solc_ast_runs_the_hashed_path() {
        let dir = tempfile::tempdir().unwrap();
        let script = b"#!/bin/sh\necho \"ran $0\" >&2\nexit 1\n";
        let real = dir.path().join("real");
        file(&real, script, 0o755);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let out = dir.path().join("solc_ast.json");
        let store = Store::new_in(dir.path(), "store").unwrap();
        let (pin, source) = (pin(util::sha256(script)), fixture("Entry.sol"));
        let e = solc_ast(&link, &pin, &source, "Entry.sol", &out, &store).unwrap_err();
        let e = e.to_string();
        assert!(e.starts_with("REJECTED: solc --standard-json exits 1: ran /proc/self/fd/"), "{e}");
    }

    /// A link the checkout planted at `solc_ast.json` is replaced by the document, and the file it
    /// pointed at keeps its bytes.
    #[test]
    fn solc_ast_replaces_a_planted_link() {
        let dir = tempfile::tempdir().unwrap();
        let output = fixture("output.json");
        let script = format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", output.display());
        let solc = dir.path().join("solc");
        file(&solc, script.as_bytes(), 0o755);
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let out = dir.path().join("solc_ast.json");
        std::os::unix::fs::symlink(&victim, &out).unwrap();
        let pin = pin(util::sha256(script.as_bytes()));
        let store = Store::new_in(dir.path(), "store").unwrap();
        let (_, doc) =
            solc_ast(&solc, &pin, &fixture("Entry.sol"), "Entry.sol", &out, &store).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!out.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(SolcAst::read(&util::read_to_string(&out).unwrap()).unwrap(), doc);
    }

    #[test]
    fn the_document_is_canonical() {
        let out = util::read_to_string(&fixture("output.json")).unwrap();
        let c = parse_output(&out, "Entry.sol").unwrap();
        let mut c = c;
        c.ast =
            serde_json::json!({"nodeType": "SourceUnit", "absolutePath": "Entry.sol", "nodes": []});
        let doc = document(
            &c,
            "Entry.sol",
            "f4f025137b9fbabcb0e9855fc8717c5ecf415615261ec55b613b2ee7e546a2f1".parse().unwrap(),
            &pin("35".repeat(32).parse().unwrap()),
        );
        let text = doc.clone().write();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures/solc_ast.json");
        assert_eq!(text, util::read_to_string(&fixture).unwrap());
        assert_eq!(SolcAst::read(&text).unwrap(), doc);
    }

    /// The pinned solc, when this machine has one.
    fn real_solc() -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).map(|d| d.join("solc")).find(|p| p.is_file())
    }

    #[test]
    fn real_solc_writes_the_document() {
        let Some(solc) = real_solc() else { return };
        let pinned = pin(util::sha256_file(&solc).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("solc_ast.json");
        let store = || Store::new_in(dir.path(), "store").unwrap();
        let (c, doc) =
            solc_ast(&solc, &pinned, &fixture("Entry.sol"), "Entry.sol", &out, &store()).unwrap();
        assert!(c.contracts.get("C").is_some());
        assert_eq!(doc.ast.decode::<serde_json::Value>().unwrap()["nodeType"], "SourceUnit");
        assert_eq!(SolcAst::read(&util::read_to_string(&out).unwrap()).unwrap(), doc);
        let e = solc_ast(&solc, &pinned, &fixture("Imports.sol"), "Imports.sol", &out, &store())
            .unwrap_err();
        assert_eq!(e.exit(), 3);
        assert!(e.to_string().starts_with("BLOCKED: imports (1x, first the source imports"));
        let other = pin(util::sha256(b"other"));
        assert!(
            solc_ast(&solc, &other, &fixture("Entry.sol"), "Entry.sol", &out, &store()).is_err()
        );
    }

    const BODY: &str = "def importedSourceName : String := \"/tmp/x/C.sol\"\ndef unit := 1\n";

    #[test]
    fn the_checked_ast_is_the_front_ends() {
        let checked = format!(
            "-- Generated by solc_ast_to_lean_source.py\n{HEADER}def importedSourceName : String := \"C.sol\"\ndef unit := 1"
        );
        compare_bound(&checked, BODY, "F.lean", "C", "C.sol").unwrap();
        let edited = checked.replace(":= 1", ":= 2");
        let e = compare_bound(&edited, BODY, "F.lean", "C", "C.sol").unwrap_err();
        assert_data_eq!(
            message(e),
            str!["F.lean is not the front end's AST of C in C.sol (exit 1)"]
        );
        let e = compare_bound(&checked[3..], BODY, "F.lean", "C", "C.sol").unwrap_err();
        assert_data_eq!(
            message(e),
            str!["F.lean does not start with its generator's comment (exit 1)"]
        );
    }

    #[test]
    fn the_binding_refuses_before_the_front_end() {
        let dir = tempfile::tempdir().unwrap();
        let lean = dir.path();
        let b = Binding {
            lean_dir: lean,
            sol: Path::new("C.sol"),
            file: "Certified/c_1/Source.lean",
            namespace: "N",
            contract: "C",
            solc: None,
            home: Some(lean),
        };
        let strip = |e: Error| message(e).replace(&lean.display().to_string(), "[LEAN]");
        assert_data_eq!(
            strip(check_source_binding(&b).unwrap_err()),
            str!["[LEAN]/scripts/refinement/gen.sh is missing (exit 1)"]
        );
        let gen_sh = lean.join("scripts/refinement/gen.sh");
        util::write(&gen_sh, "solc_version=0.8.35\n").unwrap();
        assert_data_eq!(
            strip(check_source_binding(&b).unwrap_err()),
            str!["cannot read the pinned solc from [LEAN]/scripts/refinement/gen.sh (exit 1)"]
        );
        let solc = lean.join("solc");
        file(&solc, b"fake", 0o755);
        let sha = util::sha256_hex(b"fake");
        util::write(&gen_sh, format!("solc_version=0.8.35\nsolc_sha256={sha}\n")).unwrap();
        assert_data_eq!(
            strip(check_source_binding(&b).unwrap_err()),
            str!["no solc 0.8.35 (set SOLC) (exit 1)"]
        );
        let b = Binding { solc: Some(&solc), ..b };
        assert_data_eq!(
            strip(check_source_binding(&b).unwrap_err()),
            str!["Certified/c_1/Source.lean is not in [LEAN] (exit 1)"]
        );
        util::write(&gen_sh, format!("solc_version=0.8.35\nsolc_sha256={}\n", "0".repeat(64)))
            .unwrap();
        assert_data_eq!(
            strip(check_source_binding(&b).unwrap_err()),
            str!["[LEAN]/solc is not the pinned solc 0.8.35 (exit 1)"]
        );
    }

    #[test]
    fn source_bound_only_for_the_runs_own_line() {
        let want = "Certified/c_1/Source.lean is the front end's AST of C in Certified/c_1/c_1.sol (solc 0.8.35)";
        assert!(source_bound(Some(want), Some(want), "c_1", "C", "0.8.35"));
        assert!(!source_bound(Some(want), None, "c_1", "C", "0.8.35"));
        assert!(!source_bound(None, Some(want), "c_1", "C", "0.8.35"));
        assert!(!source_bound(Some(want), Some(want), "c_2", "C", "0.8.35"));
        assert!(!source_bound(Some(want), Some(want), "c_1", "C", "0.8.34"));
        assert!(!source_bound(Some(""), Some(""), "c_1", "C", "0.8.35"));
    }

    fn f(name: &str, mutates: bool, specified: bool, succeeds: bool, selector: u32) -> Candidate {
        Candidate {
            name: name.into(),
            sig: format!("{name}(uint256)"),
            selector,
            arity: 1,
            mutates,
            specified,
            succeeds,
        }
    }

    // test_succeeds_witness.py Choice and test_generic.py test_no_succeeds_if_refused.
    #[test]
    fn the_spec_witness() {
        let fns = [f("a", true, true, false, 1), f("b", true, true, true, 2)];
        assert_eq!(spec_witness(&fns).unwrap(), SpecWitness::Function("b".into()));
        let fns = [f("v", false, true, true, 1), f("m", true, true, true, 2)];
        assert_eq!(spec_witness(&fns).unwrap(), SpecWitness::Function("m".into()));
        let fns = [f("v", false, true, true, 1), f("m", true, true, false, 2)];
        assert_eq!(spec_witness(&fns).unwrap(), SpecWitness::Function("v".into()));
        let fns = [f("a", true, true, false, 1), f("v", false, true, false, 2)];
        assert_eq!(spec_witness(&fns).unwrap(), SpecWitness::Synthesized);
        let e = spec_witness(&[f("a", true, false, false, 1)]).unwrap_err();
        assert_data_eq!(
            message(e),
            str![
                "REJECTED: spec: no function has @custom:succeeds-if, so the spec's allowed statuses reject nothing and the certified statement's non-vacuity (a revert the spec rejects) cannot hold; add succeeds-if conditions, or run with SPEC none (exit 1)"
            ]
        );
    }

    #[test]
    fn the_synthesized_witness() {
        let fns = [
            f("v", false, true, false, 7),
            f("u", true, false, false, 8),
            f("m", true, true, false, 9),
        ];
        let mut res = std::collections::BTreeMap::from([
            ("run fn v(uint256)", "success"),
            ("run fn u(uint256)", "success"),
            ("run fn m(uint256)", "success"),
        ]);
        let w = synth_witness(|k| res.get(k).copied(), &fns, "C").unwrap();
        assert_eq!(
            w,
            SucceedsWitness {
                function: "C.m".into(),
                selector: 9,
                arity: 1,
                args: vec![Int::from(0u8)],
                value: Int::from(0u8),
            }
        );
        check(&w, "C").unwrap();
        check_is_spec_witness(&w, "m", "C").unwrap();
        let e = check_is_spec_witness(&w, "v", "C").unwrap_err();
        assert_data_eq!(
            message(e),
            str!["REJECTED: the succeeds witness must be the spec witness (exit 1)"]
        );
        res.insert("run fn m(uint256)", "revert");
        let w = synth_witness(|k| res.get(k).copied(), &fns, "C").unwrap();
        assert_eq!(w.function, "C.v");
        let got = succeeds_witness(&SpecWitness::Synthesized, |k| res.get(k).copied(), &fns, "C");
        assert_eq!(got.unwrap().unwrap().function, "C.v");
        let got = succeeds_witness(&SpecWitness::Function("m".into()), |_| None, &fns, "C");
        assert_eq!(got.unwrap(), None);
    }

    #[test]
    fn no_zero_call_succeeds() {
        let fns = [
            f("m", true, true, false, 1),
            f("u", true, false, false, 2),
            f("v", false, true, false, 3),
        ];
        let res = std::collections::BTreeMap::from([
            ("run fn m(uint256)", "revert"),
            ("run fn u(uint256)", "success"),
        ]);
        let e = synth_witness(|k| res.get(k).copied(), &fns, "C").unwrap_err();
        assert_data_eq!(
            message(e),
            str![
                "REJECTED: spec: no succeeds witness: no function has @custom:succeeds-if, and no spec'd function's zero call (zero words, no value, the constructor's slots written with 0) succeeds in SolidCore (m(uint256): revert, v(uint256): not run); the spec may be vacuous there (the witness proofs support only the zero call); add succeeds-if conditions, or run with SPEC none (exit 1)"
            ]
        );
    }

    // test_succeeds_witness.py test_only_the_zero_call.
    #[test]
    fn only_the_zero_call() {
        let sw = SucceedsWitness {
            function: "C.set".into(),
            selector: 1627429335,
            arity: 1,
            args: vec![Int::from(0u8)],
            value: Int::from(0u8),
        };
        check(&sw, "C").unwrap();
        let cases = [
            SucceedsWitness { args: vec![Int::from(1u8)], ..sw.clone() },
            SucceedsWitness { value: Int::from(5u8), ..sw.clone() },
            SucceedsWitness { arity: 2, ..sw.clone() },
            SucceedsWitness { arity: 64, args: vec![Int::from(0u8); 64], ..sw.clone() },
            SucceedsWitness { args: vec![Int::from(-1i8)], ..sw.clone() },
            SucceedsWitness { args: vec![Int::from(U256::MAX)], ..sw.clone() },
            SucceedsWitness { function: "D.set".into(), ..sw.clone() },
            SucceedsWitness { function: "C.1x".into(), ..sw },
        ];
        let got: Vec<String> =
            cases.iter().map(|c| check(c, "C").unwrap_err().to_string()).collect();
        assert_data_eq!(
            got.join("\n"),
            str![[r#"
REJECTED: succeeds_witness: only the zero call is supported
REJECTED: succeeds_witness: only the zero call is supported
REJECTED: succeeds_witness.args must be arity words below 2^256
REJECTED: succeeds_witness: sel and arity
REJECTED: succeeds_witness.args must be arity words below 2^256
REJECTED: succeeds_witness: only the zero call is supported
REJECTED: succeeds_witness.function must be a Solidity name
REJECTED: succeeds_witness.function must be a Solidity name
"#]]
        );
    }

    /// A solc that exits before reading its input is refused for its exit status, never for the
    /// pipe it closed; one that exits 0 without reading it all is refused for the write.
    #[test]
    fn an_early_exit_is_refused_for_its_status() {
        use std::os::unix::process::ExitStatusExt;
        let pipe = || Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        let out = |code: i32| std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: b"{}".to_vec(),
            stderr: b"ran".to_vec(),
        };
        let solc = Path::new("/s/solc");
        let lines = [
            finish(solc, pipe(), &out(1)).unwrap_err().to_string(),
            finish(solc, pipe(), &out(0)).unwrap_err().to_string(),
            finish(solc, Ok(()), &out(0)).unwrap(),
        ];
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
REJECTED: solc --standard-json exits 1: ran
writing to /s/solc: broken pipe
{}
"#]]
        );
    }

    /// solc runs from the file hashed, held open: its directory swapped afterwards for one
    /// holding another solc runs nothing else.
    #[test]
    fn solc_runs_the_file_hashed() {
        let dir = tempfile::tempdir().unwrap();
        let (bin, moved) = (dir.path().join("bin"), dir.path().join("moved"));
        let output = fixture("output.json");
        let script = format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", output.display());
        file(&bin.join("solc"), script.as_bytes(), 0o755);
        let store = Store::new_in(dir.path(), "store").unwrap();
        let pin = pin(util::sha256(script.as_bytes()));
        let solc = store_solc(&bin.join("solc"), &pin, &store).unwrap();
        std::fs::rename(&bin, &moved).unwrap();
        file(&bin.join("solc"), b"#!/bin/sh\necho planted >&2\nexit 1\n", 0o755);
        let compiled = compile(&solc, &fixture("Entry.sol")).unwrap();
        let want = parse_output(&util::read_to_string(&output).unwrap(), "Entry.sol").unwrap();
        assert_eq!(compiled.ast, want.ast);
    }

    /// solc runs its checked copy: the file found rewritten in place afterwards, its inode kept,
    /// runs nothing else.
    #[test]
    fn solc_runs_its_copy_when_rewritten_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let solc_path = dir.path().join("solc");
        let output = fixture("output.json");
        let script = format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", output.display());
        file(&solc_path, script.as_bytes(), 0o755);
        let store = Store::new_in(dir.path(), "store").unwrap();
        let solc = store_solc(&solc_path, &pin(util::sha256(script.as_bytes())), &store).unwrap();
        let planted = b"#!/bin/sh\necho planted >&2\nexit 1\n";
        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&solc_path)
            .and_then(|mut f| f.write_all(planted))
            .unwrap();
        assert_eq!(util::read(&solc_path).unwrap(), planted);
        let compiled = compile(&solc, &fixture("Entry.sol")).unwrap();
        let want = parse_output(&util::read_to_string(&output).unwrap(), "Entry.sol").unwrap();
        assert_eq!(compiled.ast, want.ast);
    }
}
