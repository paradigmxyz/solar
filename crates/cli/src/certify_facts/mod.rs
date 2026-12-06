//! The facts the certification driver reads about each contract, for
//! `-Zemit-certify-facts=DIR`: `DIR/<Contract>/interface.json` (a
//! [`solar_certify_schema::interface::Interface`]) and `DIR/<Contract>/source_facts.json` (a
//! [`solar_certify_schema::source::SourceFacts`]), documents of the `solar-certify` schema.
//!
//! Both are read from solar's own front end: the solc-compatible AST JSON of each source (with its
//! types, resolved declarations and C3 linearizations), the contract's ABI and its storage layout.
//! Writing them changes no compilation output: the option only keeps the ASTs alive until the
//! output is written.
//!
//! The interface holds every external entry point by selector, with each parameter's ABI words
//! (`bool`, `address` as a 160-bit word, `uintN`, `intN`, an enum by its member count, `bytes32`
//! as a 256-bit word, `bytesN` below 32 bytes as fixed bytes, a static array as its element's
//! words repeated, a struct as its members' words in order; `null` for a dynamic value), the
//! events with their topics, the constructor, `fallback` and `receive`, the immutables numbered
//! as the backend stages number them, the storage layout, the linearization and the NatSpec, with
//! `@inheritdoc` resolved as solc resolves it and the specification tags the driver reads.
//!
//! The source facts hold every loop of the contract's code (its linearization and the library
//! and free functions it runs inline): its counter, its trip count when it is closed (at most 256
//! iterations), what its body contains, whether only creation runs it, and its
//! `@custom:invariant` annotations; every cycle of internal calls with its
//! `@custom:decreases` measure; and every construct outside the certified subset, named as the
//! driver's `BLOCKED` line names it, in the order the driver reports them.

use alloy_primitives::{U256, keccak256};
use serde_json::Value;
use solar_certify_schema::{
    Body, Int, Word, WriteError,
    interface::{
        Constructor, EntryKind, Event, Function, Immutable, Interface, Mutability, Param, Span,
        StorageVar, Tag, WordType,
    },
    source::{
        Bound, Cmp, Counter, ExitKind, Feature, LoopExit, LoopKind, Recursion, SourceFacts,
        SourceLoop, Step,
    },
};
use solar_data_structures::map::{FxHashMap, FxHashSet};
use solar_interface::Result;
use solar_sema::Gcx;
use std::{collections::BTreeMap, path::Path};

mod analysis;
mod environment;
mod facts;
mod language;
use facts::Facts;

/// The most iterations a closed loop is unrolled for.
const UNROLL_BUDGET: u64 = 256;

/// Writes the facts of every contract to the directory `-Zemit-certify-facts` names: the temporary
/// sibling of the requested directory that `commands::compile` reserved, which it publishes
/// ([`publish`]) only when the whole compilation succeeded, so a failed export or compilation
/// leaves no file and does not create the directory, as `-Zemit-lean-stages` publishes its stages.
pub(crate) fn emit(gcx: Gcx<'_>) -> Result {
    if gcx.sess.opts.unstable.emit_certify_facts.is_none() {
        return Ok(());
    }
    let Some(dir) = gcx.sess.opts.unstable.certify_facts_staging.as_deref() else {
        return Err(gcx
            .dcx()
            .err("-Zemit-certify-facts: no temporary directory was reserved for the facts")
            .emit());
    };
    // A compilation that already failed writes no facts: a driver must not read documents of a
    // source the compiler rejects.
    if gcx.dcx().has_errors().is_err() {
        return Ok(());
    }
    if !gcx.sess.opts.unstable.keep_asts {
        return Err(gcx.dcx().err("-Zemit-certify-facts: the ASTs were not kept").emit());
    }
    write_all(gcx, dir)
}

/// Moves the written documents in `staging` to `dir`, missing or empty, in one rename.
pub(crate) fn publish(dir: &Path, staging: &Path) -> std::result::Result<(), String> {
    if dir.is_dir() {
        // Some platforms rename onto no existing directory, even an empty one.
        std::fs::remove_dir(dir)
            .map_err(|e| format!("cannot publish {}: it is no longer empty: {e}", dir.display()))?;
    }
    std::fs::rename(staging, dir).map_err(|e| format!("cannot publish {}: {e}", dir.display()))
}

/// Writes every contract's documents under `dir`.
fn write_all(gcx: Gcx<'_>, dir: &Path) -> Result {
    let ast_json = gcx.ast_json(false);
    let mut asts = BTreeMap::new();
    let mut files = FxHashMap::default();
    for id in gcx.hir.source_ids() {
        let file = &gcx.hir.source(id).file;
        files.insert(id.index(), (file.name.display().to_string(), file.src.to_string()));
        let Some(json) = ast_json.source(id) else { continue };
        let value = serde_json::to_value(json).map_err(|e| {
            gcx.dcx()
                .err(format!("-Zemit-certify-facts: the AST JSON does not serialize: {e}"))
                .emit()
        })?;
        asts.insert(id.index(), value);
    }
    let mut by_id = FxHashMap::default();
    for ast in asts.values() {
        for n in walk(ast) {
            if let Some(id) = n.get("id").and_then(Value::as_i64) {
                by_id.entry(id).or_insert(n);
            }
        }
    }
    let units = asts.values().collect();
    let cx = Cx { by_id, files, units };
    // The documents are keyed by the contract's name. A name several contracts share (the same
    // library vendored twice in one import closure) names none of them: their documents are not
    // written, so a driver asking for one finds none and refuses, and every other contract's
    // documents are written as they would be alone.
    let mut sources: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for id in gcx.hir.contract_ids() {
        let contract = gcx.hir.contract(id);
        let file = gcx.hir.source(contract.source).file.name.display().to_string();
        sources.entry(contract.name.as_str()).or_default().push(file);
    }
    for (name, files) in sources.iter().filter(|(_, files)| files.len() > 1) {
        gcx.dcx()
            .warn(format!(
                "-Zemit-certify-facts: {} contracts are named `{name}` ({}): the facts of none of them are written",
                files.len(),
                files.join(", ")
            ))
            .emit();
    }
    for id in gcx.hir.contract_ids() {
        let contract = gcx.hir.contract(id);
        let name = contract.name.as_str();
        if sources.get(name).is_some_and(|files| files.len() > 1) {
            continue;
        }
        let Some(ast) = asts.get(&contract.source.index()) else { continue };
        let Some(cdef) = nodes(ast).find(|n| nt(n) == "ContractDefinition" && s(n, "name") == name)
        else {
            continue;
        };
        let layout = gcx.storage_layout(id);
        let slots: FxHashMap<i64, U256> = layout
            .storage
            .iter()
            .filter_map(|e| Some((e.ast_id as i64, e.slot.parse().ok()?)))
            .collect();
        let abi = serde_json::to_value(gcx.contract_abi(id)).expect("the ABI serializes");
        let mut facts = Facts::new(&cx, ast, cdef, &slots);
        let interface = facts.interface(&abi, &layout.storage);
        let source = facts.source_facts(&abi);
        let out = dir.join(name);
        write(gcx, &out, "interface.json", interface.try_write())?;
        write(gcx, &out, "source_facts.json", source.try_write())?;
    }
    Ok(())
}

fn write(gcx: Gcx<'_>, dir: &Path, name: &str, text: Result<String, WriteError>) -> Result {
    let path = dir.join(name);
    let text = text.map_err(|e| {
        gcx.dcx()
            .err(format!("-Zemit-certify-facts: {} is not written: {e}", path.display()))
            .emit()
    })?;
    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, text)).map_err(|e| {
        gcx.dcx().err(format!("-Zemit-certify-facts: cannot write {}: {e}", path.display())).emit()
    })
}

// --- the AST JSON ----------------------------------------------------------------------------

/// The node's `nodeType`.
fn nt(n: &Value) -> &str {
    s(n, "nodeType")
}

/// The string field `k` of `n`, or `""`.
fn s<'a>(n: &'a Value, k: &str) -> &'a str {
    n.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The object field `k` of `n`, if it is one.
fn obj<'a>(n: &'a Value, k: &str) -> Option<&'a Value> {
    n.get(k).filter(|v| v.is_object())
}

/// The array field `k` of `n`, or none.
fn arr<'a>(n: &'a Value, k: &str) -> &'a [Value] {
    n.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn int(n: &Value, k: &str) -> Option<i64> {
    n.get(k).and_then(Value::as_i64)
}

/// The node's `typeDescriptions.typeString`.
fn ty(n: &Value) -> &str {
    n.get("typeDescriptions").map_or("", |t| s(t, "typeString"))
}

/// The identity of a node of the AST JSON, which lives as long as the facts.
fn key(n: &Value) -> usize {
    std::ptr::from_ref(n) as usize
}

/// Every object of `root`, before its children, children by key as solc's JSON orders them.
fn walk(root: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(map) => {
                out.push(v);
                let mut keys: Vec<_> = map.keys().collect();
                keys.sort();
                for k in keys.into_iter().rev() {
                    stack.push(&map[k]);
                }
            }
            Value::Array(items) => stack.extend(items.iter().rev()),
            _ => {}
        }
    }
    out
}

/// The top-level nodes of a source unit or contract.
fn nodes(n: &Value) -> impl Iterator<Item = &Value> {
    arr(n, "nodes").iter()
}

fn is_loop(n: &Value) -> bool {
    matches!(nt(n), "ForStatement" | "WhileStatement" | "DoWhileStatement")
}

fn is_callable(n: &Value) -> bool {
    matches!(nt(n), "FunctionDefinition" | "ModifierDefinition")
}

/// A callable's name, or its kind when it has none (`constructor`...).
fn callable_name(n: &Value) -> &str {
    let name = s(n, "name");
    if name.is_empty() { s(n, "kind") } else { name }
}

/// The value of a plain number literal below 2^256.
fn number(e: &Value) -> Option<U256> {
    if nt(e) != "Literal"
        || s(e, "kind") != "number"
        || e.get("subdenomination").is_some_and(|d| !d.is_null())
    {
        return None;
    }
    let v = s(e, "value").replace('_', "");
    match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        Some(hex) => U256::from_str_radix(hex, 16).ok(),
        None => U256::from_str_radix(&v, 10).ok(),
    }
}

/// The declaration an identifier names.
fn ident(e: &Value) -> Option<i64> {
    (nt(e) == "Identifier").then(|| int(e, "referencedDeclaration")).flatten()
}

fn uint_bits(t: &str) -> Option<u16> {
    let rest = t.trim().strip_prefix("uint")?;
    if rest.is_empty() { Some(256) } else { rest.parse().ok() }
}

struct Cx<'a> {
    /// Every node of every source with an `id`, by it.
    by_id: FxHashMap<i64, &'a Value>,
    /// Each source's name and text, by its index in `src`.
    files: FxHashMap<usize, (String, String)>,
    /// Every source's AST, in source order: the import closure, whose libraries and free
    /// functions a contract runs inline wherever they are declared.
    units: Vec<&'a Value>,
}

impl Cx<'_> {
    /// Where a node is, from its `src`.
    fn span(&self, n: &Value) -> Span {
        let mut parts = s(n, "src").split(':').map(|p| p.parse::<usize>().unwrap_or(0));
        let (start, len, file) =
            (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        let (name, text) =
            self.files.get(&file).map_or(("", ""), |(n, t)| (n.as_str(), t.as_str()));
        let before = text.get(..start.min(text.len())).unwrap_or("");
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        Span {
            file: name.to_string(),
            start: start as u32,
            end: (start + len) as u32,
            line: line as u32,
            column: column as u32,
        }
    }

    fn text(&self, n: &Value) -> &str {
        let span = self.span(n);
        let file = s(n, "src").rsplit(':').next().and_then(|f| f.parse().ok()).unwrap_or(0);
        self.files
            .get(&file)
            .and_then(|(_, t)| t.get(span.start as usize..span.end as usize))
            .unwrap_or("")
    }

    fn source_text(&self, n: &Value) -> &str {
        let file = s(n, "src").rsplit(':').next().and_then(|f| f.parse().ok()).unwrap_or(0);
        self.files.get(&file).map_or("", |(_, t)| t.as_str())
    }
}
