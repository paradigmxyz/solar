//! The loop-head manifest: `--emit-loop-heads FILE` writes, for every loop the verification of the
//! file reaches, what each SSA term at the loop's head denotes in the source: a state variable
//! (with its storage slot and offset from the compiler's own storage layout), a parameter, a
//! return variable or a local. `--check-loop-heads FILE` builds the manifest again and rejects one
//! that differs, naming the first field: a manifest of another source (its sha256), another
//! compiler, other options, or another slot is stale.
//!
//! `--emit-loop-heads-doc FILE` writes the same record as a `loop_heads` document of the
//! certification schema (`solar_certify_schema::loops::LoopHeads`, see [`document`]): each loop
//! with its span, each function with what failed to verify, and the digest of the solar-verify
//! binary that wrote it.
//!
//! The manifest binds one source file, the compiler build (its version names the commit, with
//! `-dev` for a build from a modified tree) and the options that change the terms (SSA numbers
//! depend on what the run declares, so on `--strict` and on inference). A file that imports
//! others is bound with the closure it was read from (every file with its SHA-256 and the
//! remappings, as the spec export binds one), and its storage layout is the compiler's layout of
//! the whole closure, so state that an imported base declares keeps the slot the deployed contract
//! gives it. A loop of a function inherited from an imported file names that file.

use crate::vc::LoopHead;
use serde::{Deserialize, Serialize};
use solar_certify_schema::{
    Sha256,
    interface::Span as DocSpan,
    loops::{self, HeadOptions, HeadTerm, VarKind},
    manifest::SourceFile,
    spec::SpecClosure,
};
use solar_parse::interface::{Session, Span, source_map::SourceFile as LoadedFile};
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// The manifest format, which a reader checks first.
pub(crate) const FORMAT: &str = "solar-verify loop heads 1";

/// One verified function's loop heads, as the run reported them.
pub(crate) struct FnHeads {
    pub name: String,
    pub contract: String,
    pub status: String,
    pub heads: Vec<LoopHead>,
    /// What failed to verify, as the run reports it (empty when nothing did).
    pub failures: Vec<String>,
}

/// The options of a run that change the terms at a loop's heads, as the manifest records them.
/// Fields are in the manifest's (sorted) key order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestOptions {
    pub dry_run: bool,
    pub infer: bool,
    pub infer_absint: bool,
    pub infer_bound_measures: bool,
    pub only: Option<String>,
    pub strict: bool,
}

/// The loop-head manifest of one run (`--emit-loop-heads`, see the module docs), a closed schema
/// read back by `--check-loop-heads`. Fields are in the manifest's (sorted) key order, but for
/// `closure`, which only a file that imports others has: it comes last, so a manifest of one file
/// reads (and is refused in any other form) as before it was added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub compiler: String,
    pub format: String,
    pub functions: Vec<ManifestFn>,
    pub options: ManifestOptions,
    pub source: ManifestSource,
    /// The import closure the run read, for a file that imports others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure: Option<SpecClosure>,
}

/// The source file a manifest binds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestSource {
    pub path: String,
    pub sha256: String,
}

/// One function's loops.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestFn {
    pub function: String,
    pub loops: Vec<ManifestLoop>,
    pub status: String,
}

/// One loop, by where its head is (and which occurrence of that position, for loops the
/// verification reaches more than once). `file` comes last, as `Manifest::closure` does.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestLoop {
    pub column: usize,
    pub line: usize,
    pub occurrence: usize,
    pub vars: Vec<ManifestVar>,
    /// The file the loop is in, when it is not the source (a function inherited from an import).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A variable at a loop's head: what its SSA terms denote, and for state its storage slot.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestVar {
    pub entry: Term,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_length: Option<Term>,
    pub havocked: bool,
    pub head: Term,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_length: Option<Term>,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    pub sort: String,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
}

/// A term as the manifest writes it: `{"ssa": name}` for a symbol, else `{"term": text}`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) enum Term {
    #[serde(rename = "ssa")]
    Ssa(String),
    #[serde(rename = "term")]
    Term(String),
}

/// The part of the compiler's Standard JSON output this module reads (an open schema: other
/// fields are ignored).
#[derive(Deserialize)]
struct SolcOutput {
    #[serde(default)]
    errors: Vec<SolcError>,
    #[serde(default)]
    contracts: BTreeMap<String, BTreeMap<String, SolcContract>>,
}

#[derive(Deserialize)]
struct SolcError {
    severity: String,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct SolcContract {
    #[serde(rename = "storageLayout", default)]
    storage_layout: SolcStorageLayout,
}

#[derive(Deserialize, Default)]
struct SolcStorageLayout {
    #[serde(default)]
    storage: Vec<StorageEntry>,
}

/// One state variable of the compiler's storage layout.
#[derive(Deserialize, Clone)]
pub(crate) struct StorageEntry {
    label: String,
    slot: String,
    offset: u64,
    #[serde(rename = "type")]
    ty: String,
}

/// What a run read: the file it verified and, for a file that imports others, every file it was
/// read from.
pub(crate) struct Sources<'a> {
    /// The file as the outputs name it (the path it was given by).
    pub path: &'a str,
    /// The file the run verified.
    pub entry: &'a Arc<LoadedFile>,
    /// Every file the run read (the file and its imports), each by the name the loader gave it.
    pub files: &'a [Arc<LoadedFile>],
    /// The import remappings, as written.
    pub remappings: &'a [String],
    /// The closure the run read (`closure_of`), or None for a file that imports none.
    pub closure: Option<SpecClosure>,
}

impl Sources<'_> {
    /// The file `sp` starts in, and `sp`'s start as a byte offset in it: None for the file the
    /// run verified, else that file's name. A position in no file the run read is an error.
    fn file_of(&self, sess: &Session, sp: Span) -> Result<(Option<String>, u32), String> {
        let at = sess.source_map().lookup_byte_offset(sp.lo());
        if Arc::ptr_eq(&at.sf, self.entry) {
            return Ok((None, at.pos.0));
        }
        if self.files.iter().any(|f| Arc::ptr_eq(f, &at.sf)) {
            return Ok((Some(at.sf.name.display().to_string()), at.pos.0));
        }
        Err(format!("a loop at a position in {}, which the run did not read", at.sf.name.display()))
    }
}

/// The storage layout of each contract of the file `sources` verified, label to entry, from the
/// compiler's Standard JSON output for every file the run read. Each file is given by the name
/// the loader gave it, so its imports resolve to the files the run read: the compiler reads no
/// other file (it is given no import callback), and an import it cannot resolve among them is an
/// error, never a layout of some other file. A contract's layout lists the state its bases
/// declare, in the files that declare them, at the slots the deployed contract gives them.
pub(crate) fn storage_layouts(
    sources: &Sources<'_>,
) -> Result<BTreeMap<String, BTreeMap<String, StorageEntry>>, String> {
    #[derive(Serialize)]
    struct Input<'s> {
        language: &'static str,
        sources: BTreeMap<String, Content<'s>>,
        settings: Settings<'s>,
    }
    #[derive(Serialize)]
    struct Content<'s> {
        content: &'s str,
    }
    #[derive(Serialize)]
    struct Settings<'s> {
        remappings: &'s [String],
        #[serde(rename = "outputSelection")]
        output_selection: BTreeMap<&'static str, BTreeMap<&'static str, [&'static str; 1]>>,
    }
    let mut files = BTreeMap::new();
    for f in sources.files {
        let name = f.name.display().to_string();
        if files.insert(name.clone(), Content { content: f.src.as_str() }).is_some() {
            return Err(format!("two files are named {name}"));
        }
    }
    let path = sources.entry.name.display().to_string();
    if !files.contains_key(&path) {
        return Err(format!("{path} is not among the files the run read"));
    }
    let input = serde_json::to_string(&Input {
        language: "Solidity",
        sources: files,
        settings: Settings {
            remappings: sources.remappings,
            output_selection: BTreeMap::from([("*", BTreeMap::from([("*", ["storageLayout"])]))]),
        },
    })
    .map_err(|e| e.to_string())?;
    // The compiler keeps its session in thread-local state: give it a thread of its own.
    let out = std::thread::spawn(move || {
        let mut out = Vec::new();
        solar_cli::standard_json::compile_standard_json(
            &input,
            solar_cli::CompileOpts::default(),
            None,
            &mut out,
        )
        .map(|()| out)
        .map_err(|e| e.to_string())
    })
    .join()
    .map_err(|_| "the compiler panicked".to_string())??;
    let mut out: SolcOutput = serde_json::from_slice(&out).map_err(|e| e.to_string())?;
    if let Some(e) = out.errors.iter().find(|e| e.severity == "error") {
        let message = serde_json::to_string(&e.message).map_err(|e| e.to_string())?;
        if sources.closure.is_some() {
            // The loader names a file a remapping maps to an absolute path by its path from the
            // base path, and the compiler resolves the remapping to the absolute path, which no
            // file is named: such an import does not resolve.
            let absolute: Vec<&str> = sources
                .remappings
                .iter()
                .filter(|r| r.split_once('=').is_some_and(|(_, to)| Path::new(to).is_absolute()))
                .map(String::as_str)
                .collect();
            if !absolute.is_empty() {
                return Err(format!(
                    "the compiler rejects the closure, read by the names the run gave its files: \
                     the run names each file relative to the base path, and the remappings {} \
                     map to absolute paths, which name no file it read (give each target \
                     relative to the base path): {message}",
                    absolute.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(", ")
                ));
            }
            // The compiler reads the closure by the loader's names and the remappings only, so an
            // import the loader found through `--base-path` or `--include-path` does not resolve.
            return Err(format!(
                "the compiler rejects the closure, read by the names the run gave its files and the \
                 remappings (an import found through --base-path or --include-path is not \
                 resolved: give it as a remapping): {message}"
            ));
        }
        return Err(format!("the compiler rejects the file: {message}"));
    }
    let mut layouts = BTreeMap::new();
    for (name, c) in out.contracts.remove(&path).unwrap_or_default() {
        let mut vars = BTreeMap::new();
        for e in c.storage_layout.storage {
            let label = e.label.clone();
            if vars.insert(label.clone(), e).is_some() {
                return Err(format!("contract {name} has two state variables named {label}"));
            }
        }
        layouts.insert(name, vars);
    }
    Ok(layouts)
}

/// A term's SSA name: the symbol without its bars, or None for a compound term.
fn ssa(t: &str) -> Option<String> {
    let inner = t.strip_prefix('|')?.strip_suffix('|')?;
    (!inner.contains('|')).then(|| inner.to_string())
}

/// A term as the manifest writes it (see [`Term`]).
fn term(t: &str) -> Term {
    match ssa(t) {
        Some(n) => Term::Ssa(n),
        None => Term::Term(t.to_string()),
    }
}

/// The 1-based line and column of `sp`'s start.
fn line_col(sess: &Session, sp: Span) -> (usize, usize) {
    let p = sess.source_map().lookup_char_pos(sp.lo());
    (p.data.line, p.data.col.0 + 1)
}

/// The manifest of one run.
pub(crate) fn manifest(
    sess: &Session,
    sources: &Sources<'_>,
    options: ManifestOptions,
    fns: &[FnHeads],
) -> Result<Manifest, String> {
    use sha2::Digest;
    let layouts = storage_layouts(sources)?;
    let digest: String = sha2::Sha256::digest(sources.entry.src.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut functions = vec![];
    for f in fns {
        let mut loops = vec![];
        let mut seen = BTreeMap::<(Option<String>, usize, usize), usize>::new();
        for h in &f.heads {
            let (file, _) = sources.file_of(sess, h.span)?;
            let (line, col) = line_col(sess, h.span);
            let occurrence = seen.entry((file.clone(), line, col)).or_insert(0);
            let mut vars = vec![];
            for v in &h.vars {
                let mut o = ManifestVar {
                    entry: term(&v.entry),
                    entry_length: v.entry_len.as_deref().map(term),
                    havocked: v.havocked,
                    head: term(&v.head),
                    head_length: v.head_len.as_deref().map(term),
                    kind: v.kind.to_string(),
                    name: v.name.clone(),
                    offset: None,
                    slot: None,
                    sort: v.sort.clone(),
                    ty: None,
                };
                if matches!(v.kind, "storage" | "transient") {
                    let e = layouts
                        .get(&f.contract)
                        .and_then(|l| l.get(&v.name))
                        .filter(|_| v.kind == "storage")
                        .ok_or_else(|| {
                            format!(
                                "{}: the compiler's storage layout of {} has no slot for {} ({})",
                                f.name, f.contract, v.name, v.kind
                            )
                        })?;
                    o.slot = Some(e.slot.clone());
                    o.offset = Some(e.offset);
                    o.ty = Some(e.ty.clone());
                }
                vars.push(o);
            }
            loops.push(ManifestLoop { column: col, line, occurrence: *occurrence, vars, file });
            *occurrence += 1;
        }
        functions.push(ManifestFn { function: f.name.clone(), loops, status: f.status.clone() });
    }
    Ok(Manifest {
        compiler: solar_cli::version::solc_compat_version().to_string(),
        format: FORMAT.to_string(),
        functions,
        options,
        source: ManifestSource { path: sources.path.to_string(), sha256: digest },
        closure: sources.closure.clone(),
    })
}

/// A term at a loop head as the document holds it.
fn head_term(t: &str) -> HeadTerm {
    match ssa(t) {
        Some(n) => HeadTerm::Ssa(n),
        None => HeadTerm::Term(t.to_string()),
    }
}

fn var_kind(kind: &str) -> Result<VarKind, String> {
    Ok(match kind {
        "storage" => VarKind::Storage,
        "transient" => VarKind::Transient,
        "ghost" => VarKind::Ghost,
        "model" => VarKind::Model,
        "param" => VarKind::Param,
        "return" => VarKind::Return,
        "local" => VarKind::Local,
        _ => return Err(format!("a loop variable of kind {kind}")),
    })
}

/// Where `sp` is in its file (the source, or the imported file it is in): byte offsets, and the
/// 1-based line and column of its start.
fn doc_span(sess: &Session, sources: &Sources<'_>, sp: Span) -> Result<DocSpan, String> {
    let (file, start) = sources.file_of(sess, sp)?;
    let end = start + (sp.hi().0 - sp.lo().0);
    let (line, column) = line_col(sess, sp);
    let n = |x: usize| u32::try_from(x).map_err(|e| e.to_string());
    Ok(DocSpan {
        file: file.unwrap_or_else(|| sources.path.to_string()),
        start,
        end,
        line: n(line)?,
        column: n(column)?,
    })
}

/// The SHA-256 of the running solar-verify binary, when it can be read.
fn exporter_sha256() -> Option<Sha256> {
    use sha2::Digest;
    let exe = std::env::current_exe().ok()?;
    // The binary is not a source the session loads.
    #[allow(clippy::disallowed_methods)]
    let bytes = std::fs::read(exe).ok()?;
    Some(Sha256(sha2::Sha256::digest(&bytes).into()))
}

/// The `loop_heads` document of one run (`--emit-loop-heads-doc`): what `manifest` records, with
/// each loop's span and each function's failures.
pub(crate) fn document(
    sess: &Session,
    sources: &Sources<'_>,
    options: HeadOptions,
    fns: &[FnHeads],
) -> Result<loops::LoopHeads, String> {
    use sha2::Digest;
    let layouts = storage_layouts(sources)?;
    let mut functions = vec![];
    for f in fns {
        let mut out = vec![];
        let mut seen = BTreeMap::<(Option<String>, (usize, usize)), u32>::new();
        for h in &f.heads {
            let (file, _) = sources.file_of(sess, h.span)?;
            let occurrence = seen.entry((file, line_col(sess, h.span))).or_insert(0);
            let mut vars = vec![];
            for v in &h.vars {
                let mut var = loops::HeadVar {
                    name: v.name.clone(),
                    kind: var_kind(v.kind)?,
                    havocked: v.havocked,
                    sort: v.sort.clone(),
                    head: head_term(&v.head),
                    entry: head_term(&v.entry),
                    head_length: v.head_len.as_deref().map(head_term),
                    entry_length: v.entry_len.as_deref().map(head_term),
                    slot: None,
                    offset: None,
                    ty: None,
                };
                if matches!(v.kind, "storage" | "transient") {
                    let e = layouts
                        .get(&f.contract)
                        .and_then(|l| l.get(&v.name))
                        .filter(|_| v.kind == "storage")
                        .ok_or_else(|| {
                            format!(
                                "{}: the compiler's storage layout of {} has no slot for {} ({})",
                                f.name, f.contract, v.name, v.kind
                            )
                        })?;
                    let bad =
                        |what: &str| format!("{}: {} has no {what} in the layout", f.name, v.name);
                    var.slot = Some(e.slot.parse().map_err(|_| bad("slot"))?);
                    var.offset = Some(u32::try_from(e.offset).map_err(|_| bad("offset"))?);
                    var.ty = Some(e.ty.clone());
                }
                vars.push(var);
            }
            out.push(loops::Loop {
                span: doc_span(sess, sources, h.span)?,
                occurrence: *occurrence,
                vars,
            });
            *occurrence += 1;
        }
        functions.push(loops::FunctionHeads {
            function: f.name.clone(),
            status: f.status.clone(),
            loops: out,
            failures: f.failures.clone(),
        });
    }
    Ok(loops::LoopHeads {
        source: SourceFile {
            path: sources.path.to_string(),
            sha256: Sha256(sha2::Sha256::digest(sources.entry.src.as_bytes()).into()),
        },
        compiler: solar_cli::version::solc_compat_version().to_string(),
        options,
        functions,
        exporter_sha256: exporter_sha256(),
        closure: sources.closure.clone(),
    })
}

/// The manifest `text` holds, read strictly: it must be the manifest's own JSON form, objects
/// with exactly its fields at every level. Deriving `Deserialize` also accepts a struct written
/// as an array of its fields in order, which `deny_unknown_fields` does not forbid, so the
/// manifest read must write back as the very JSON value it was read from.
pub(crate) fn read_manifest(text: &str) -> Result<Manifest, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let manifest = Manifest::deserialize(&value).map_err(|e| e.to_string())?;
    let written = serde_json::to_value(&manifest).map_err(|e| e.to_string())?;
    if let Some((p, g, _)) = first_diff(&value, &written, "") {
        return Err(format!(
            "not a loop-head manifest in its schema's form: {} is {g}",
            if p.is_empty() { "the document" } else { p.trim_start_matches('.') }
        ));
    }
    Ok(manifest)
}

/// The first path at which `a` and `b` differ, with both values, or None: a structural
/// comparison of two manifests' typed values (as JSON), to name the first field that differs.
fn first_diff(
    a: &serde_json::Value,
    b: &serde_json::Value,
    path: &str,
) -> Option<(String, serde_json::Value, serde_json::Value)> {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            // A key only one side has differs even when the other side's value is null: a
            // manifest that writes `null` for a field its form omits is not in that form.
            keys.into_iter().find_map(|k| {
                let p = format!("{path}.{k}");
                match (x.get(k), y.get(k)) {
                    (Some(u), Some(v)) => first_diff(u, v, &p),
                    (u, v) => {
                        let n = |v: Option<&Value>| v.cloned().unwrap_or(Value::Null);
                        Some((p, n(u), n(v)))
                    }
                }
            })
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (u, v))| first_diff(u, v, &format!("{path}[{i}]"))),
        _ => (a != b).then(|| (path.to_string(), a.clone(), b.clone())),
    }
}

/// Why the manifest `given` is not the one this run builds (`built`), or None. The format and
/// the source digest are checked first, so a manifest of another file says so.
pub(crate) fn check(given: &Manifest, built: &Manifest) -> Option<String> {
    // A manifest with a closure names only files the closure holds: its source and each loop's
    // file. One that names another file is refused whatever it is compared with.
    for m in [given, built] {
        if let Some(why) = unlisted(m) {
            return Some(why);
        }
    }
    if given == built {
        return None;
    }
    fn json(v: &impl Serialize) -> serde_json::Value {
        serde_json::to_value(v).expect("a manifest field is JSON")
    }
    let fields: [(&str, serde_json::Value, serde_json::Value); 6] = [
        ("format", json(&given.format), json(&built.format)),
        ("source", json(&given.source), json(&built.source)),
        ("closure", json(&given.closure), json(&built.closure)),
        ("compiler", json(&given.compiler), json(&built.compiler)),
        ("options", json(&given.options), json(&built.options)),
        ("functions", json(&given.functions), json(&built.functions)),
    ];
    for (key, g, b) in &fields {
        if let Some((p, g, b)) = first_diff(g, b, key) {
            return Some(format!("{p} is {g} in the manifest, {b} for this source and compiler"));
        }
    }
    Some("the manifest differs from this run's".into())
}

/// The first file `m` names that its closure does not list, as a refusal, or None.
fn unlisted(m: &Manifest) -> Option<String> {
    let closure = m.closure.as_ref()?;
    let listed = |p: &str| closure.sources.iter().any(|s| s.path == p);
    if !listed(&m.source.path) {
        return Some(format!(
            "source.path {} is not a file of the manifest's closure",
            m.source.path
        ));
    }
    m.functions
        .iter()
        .flat_map(|f| f.loops.iter().filter_map(|l| l.file.as_deref()).map(move |file| (f, file)))
        .find_map(|(f, file)| {
            (!listed(file)).then(|| {
                format!(
                    "a loop of {} is in {file}, which is not a file of the manifest's closure",
                    f.function
                )
            })
        })
}
