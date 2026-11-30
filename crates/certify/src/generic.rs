//! The generic route's decisions that need no compiler run: what blocks a source before any
//! build, the scan of the runtime bytecode, the strict tier predicate and the record's fields,
//! and the routes, caller and constructor widths the request carries.
//!
//! Each rule mirrors `tools/certify/generic.py`; comments cite its lines where a rule is subtle.

use crate::verdict::{Outcome, Reason, group};
use serde_json::{Value, json};
use solar_certify_schema::{
    interface::{Interface, Param, WordType},
    request::{FunctionRoute, Route, Tier},
    run::Blocked,
    source::{Cmp, LoopKind, SourceFacts, SourceLoop},
};
use std::collections::BTreeMap;

/// What the run asks for, as far as the envelope depends on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// A NatSpec specification is requested (`--spec natspec`).
    pub natspec: bool,
    /// The lifecycle tier is requested.
    pub lifecycle: bool,
    /// An invariants file was supplied.
    pub invariants: bool,
}

/// One reason with whether only creation reaches it (`creation` in generic.py's `block`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvReason {
    /// The reason.
    pub reason: Reason,
    /// Whether it is about code only creation runs.
    pub creation: bool,
}

/// A loop only creation runs (generic.py `Fns.ctor_loops`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtorLoop {
    /// Its index in `source_facts.loops`.
    pub index: usize,
    /// Where it is (`line 7`).
    pub location: String,
    /// The function holding it.
    pub function: String,
}

/// A runtime loop with a closed trip count that the generic route unrolls (generic.py
/// `Fns.unrolled`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unrolled {
    /// Its index in `source_facts.loops`.
    pub index: usize,
    /// Where it is.
    pub location: String,
    /// The function holding it.
    pub function: String,
    /// Its trip count.
    pub iterations: solar_certify_schema::Int,
}

/// A constructor word parameter (generic.py `ctor_word_params`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtorWord {
    /// Its name, `_` when it has none.
    pub name: String,
    /// Its ABI type.
    pub ty: String,
    /// Its width in bits.
    pub width: u16,
}

/// What the source envelope decides (generic.py `envelope`, lines 882-1376).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Envelope {
    /// The reasons that block the run, in the order they were found.
    pub reasons: Vec<EnvReason>,
    /// Loops only creation runs.
    pub ctor_loops: Vec<CtorLoop>,
    /// Runtime loops the generic route unrolls.
    pub unrolled: Vec<Unrolled>,
    /// Runtime loops left open on the lifecycle tier.
    pub open: Vec<Reason>,
    /// The constructor's word parameters, when it has parameters that are all words.
    pub ctor: Option<Vec<CtorWord>>,
    /// The runtime-only tier's reasons, when every reason is about creation alone (generic.py
    /// lines 1347-1373).
    pub runtime: Option<Vec<String>>,
}

impl Envelope {
    /// What blocks the run, grouped as the `BLOCKED` line lists it, or `None`.
    pub fn blocked(&self) -> Option<Vec<Blocked>> {
        if self.reasons.is_empty() {
            return None;
        }
        let reasons: Vec<Reason> = self.reasons.iter().map(|r| r.reason.clone()).collect();
        Some(group(&reasons))
    }
}

/// The location generic.py's `line_of` gives a span.
fn line_of(span: &solar_certify_schema::interface::Span) -> String {
    format!("line {}", span.line)
}

/// The bare name of `Contract.f`.
fn bare(function: &str) -> &str {
    function.rsplit('.').next().unwrap_or(function)
}

/// The features the envelope derives itself rather than reading from `source_facts.features`.
const DERIVED: &[&str] = &["loop", "recursion", "no functions", "constructor parameters"];

/// The operator of a loop condition.
fn cmp_op(c: Cmp) -> &'static str {
    match c {
        Cmp::Lt => "<",
        Cmp::Le => "<=",
        Cmp::Ne => "!=",
        Cmp::Gt => ">",
        Cmp::Ge => ">=",
    }
}

/// Why a loop is certainly outside the counted-loop erasure, or `None` when only the erasure can
/// tell (tools/certify/loop_cuts.py `_loop_refusal`, the parts `source_facts` decides).
fn loop_refusal(l: &SourceLoop, count: usize, external: bool) -> Option<String> {
    let name = bare(&l.function);
    if !external {
        // loop_cuts.py: a loop in a modifier, the constructor or a callee.
        return Some(format!(
            "a loop in {name}: the erasure covers a loop in an external function's own body"
        ));
    }
    let several = || {
        Some(format!("{count} loops in {name}: the cut certificate covers one loop per function"))
    };
    match l.kind {
        LoopKind::While if count > 1 => several(),
        LoopKind::While => None,
        LoopKind::DoWhile => {
            Some("a do-while loop: the erasure covers counted for loops only".into())
        }
        LoopKind::For if count > 1 => several(),
        LoopKind::For => match &l.counter {
            None => Some(
                "the left side of the loop's condition is not a variable: the erasure needs `counter < bound`"
                    .into(),
            ),
            Some(c) if c.cmp != Cmp::Lt => Some(format!(
                "the loop's condition is `{}`, not `counter < bound`",
                cmp_op(c.cmp)
            )),
            Some(_) => None,
        },
    }
}

/// The constructor's parameters as static words, or one refusal per parameter outside them
/// (generic.py `ctor_word_params`, lines 1776-1834). The type named in a refusal is the ABI
/// type, where generic.py names solc's type string.
pub fn ctor_word_params(inputs: &[Param]) -> Result<Vec<CtorWord>, Vec<String>> {
    let mut ps = Vec::new();
    let mut why = Vec::new();
    for q in inputs {
        let name = if q.name.is_empty() { "_".to_string() } else { q.name.clone() };
        let t = q.abi_type.as_str();
        let is_enum = matches!(q.words.as_deref(), Some([WordType::Enum { .. }]));
        let uint = t.strip_prefix("uint").and_then(|w| {
            if w.is_empty() {
                Some(256)
            } else {
                w.parse::<u16>().ok().filter(|b| b % 8 == 0 && (8..=256).contains(b))
            }
        });
        if let (Some(width), false) = (uint, is_enum) {
            ps.push(CtorWord { name, ty: t.into(), width });
        } else if t == "address" {
            ps.push(CtorWord { name, ty: t.into(), width: 160 });
        } else if t == "bytes" || t == "string" || (t.ends_with(']') && q.words.is_none()) {
            why.push(format!(
                "parameter {name} of type {t}: a dynamic constructor argument; the deployment is stated for static word arguments only"
            ));
        } else if t.ends_with(']') {
            why.push(format!(
                "parameter {name} of type {t}: a static array, not one static word (only uintN and address words are bound for every argument)"
            ));
        } else if t.starts_with('(') {
            why.push(format!(
                "parameter {name} of type {t}: a struct argument, not one static word (only uintN and address words are bound for every argument)"
            ));
        } else if !is_enum && (t == "bool" || t.starts_with("int") || t.starts_with("bytes")) {
            why.push(format!(
                "parameter {name} of type {t}: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); bool, intN and bytesN are not yet"
            ));
        } else {
            why.push(format!(
                "parameter {name} of type {t}: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet"
            ));
        }
    }
    if why.is_empty() { Ok(ps) } else { Err(why) }
}

/// Appends a reason.
fn block(env: &mut Envelope, feature: &str, location: String, detail: String, creation: bool) {
    env.reasons.push(EnvReason { reason: Reason::new(feature, location, detail), creation });
}

/// The source envelope from solar's source facts and interface (generic.py `envelope`).
///
/// Features are taken from `facts.features` with their names and details, except those the
/// envelope derives itself: loops from `facts.loops`, recursion from `facts.recursion`,
/// `no functions` and `constructor parameters` from the interface.
pub fn envelope(facts: &SourceFacts, iface: &Interface, opts: &Options) -> Envelope {
    let mut env = Envelope::default();

    // The features in source order. A recursion feature at a cycle's span is that cycle,
    // decided below; any other is a call through an internal function value (generic.py 1242).
    for f in &facts.features {
        if f.feature == "recursion" {
            if !facts.recursion.iter().any(|r| r.span == f.span) {
                block(
                    &mut env,
                    "recursion",
                    line_of(&f.span),
                    "unsupported: a call through an internal function value, so the call graph is not known to be acyclic".into(),
                    f.creation_only,
                );
            }
            continue;
        }
        if DERIVED.contains(&f.feature.as_str()) {
            continue;
        }
        // generic.py names no place for several contracts (line 931).
        let location =
            if f.feature == "several contracts" { String::new() } else { line_of(&f.span) };
        block(&mut env, &f.feature, location, f.detail.clone(), f.creation_only);
    }

    // Constructor parameters (generic.py 1139-1147): refused per parameter, off the lifecycle
    // tier, at the constructor (whose place the interface does not give).
    let mut ctor_words = None;
    if let Some(c) = &iface.constructor
        && !c.inputs.is_empty()
        && !opts.lifecycle
    {
        match ctor_word_params(&c.inputs) {
            Ok(ps) => ctor_words = Some(ps),
            Err(why) => {
                for w in why {
                    block(&mut env, "constructor parameters", String::new(), w, true);
                }
            }
        }
    }

    // Loops (generic.py 1022-1124): creation-only loops ride with the constructor, runtime loops
    // of a closed trip count are unrolled when every runtime loop is one, the lifecycle tier
    // leaves runtime loops open, and every other loop blocks.
    let runtime: Vec<&SourceLoop> =
        facts.loops.iter().filter(|l| opts.lifecycle || !l.creation_only).collect();
    let unroll_all =
        !opts.lifecycle && !runtime.is_empty() && runtime.iter().all(|l| l.trip_count.is_some());
    for (i, l) in facts.loops.iter().enumerate() {
        let location = line_of(&l.span);
        if opts.lifecycle && !l.creation_only {
            env.open.push(Reason::new(
                "loop",
                location,
                "a runtime loop, outside the lifecycle tier's statement: its fixed-fuel resource obligation and loop proofs are OPEN, not required here",
            ));
        } else if !opts.lifecycle && l.creation_only {
            env.ctor_loops.push(CtorLoop {
                index: i,
                location,
                function: bare(&l.function).into(),
            });
        } else if let (true, Some(n)) = (unroll_all, &l.trip_count) {
            env.unrolled.push(Unrolled {
                index: i,
                location,
                function: bare(&l.function).into(),
                iterations: n.clone(),
            });
        } else {
            let fname = bare(&l.function);
            let count = facts.loops.iter().filter(|m| m.function == l.function).count();
            let external = iface.functions.iter().any(|f| f.name == fname);
            let mut detail = match loop_refusal(l, count, external) {
                Some(why) => format!("{fname}: outside the source erasure's counted loop: {why}"),
                None if l.kind == LoopKind::While => format!(
                    "{fname}: a while loop, the while route's shape (eraseWhile through an invariant; bodyRuns_of_eraseWhile): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet"
                ),
                None => format!(
                    "{fname}: a counted for loop, the source erasure's shape (eraseLoopStmt; bodyRuns_of_eraseLoop): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet"
                ),
            };
            if opts.invariants {
                detail.push_str("; the supplied invariants file is not consumed");
            }
            block(&mut env, "loop", location, detail, l.creation_only);
        }
    }

    // Recursion (generic.py 1213-1248): one function calling itself with a measure has cut
    // points; any other cycle blocks.
    for r in &facts.recursion {
        if r.functions.len() == 1 && r.decreases.as_deref().is_some_and(|d| !d.trim().is_empty()) {
            continue;
        }
        let names: Vec<&str> = r.functions.iter().map(|f| bare(f)).collect();
        let detail = if names.len() > 1 {
            format!(
                "unsupported: {} can call each other (only one function calling itself, with @custom:decreases, has cut points)",
                names.join(" and ")
            )
        } else {
            format!(
                "unsupported: {} can call itself (no @custom:decreases measure for its recursive call sites)",
                names.join(" and ")
            )
        };
        block(&mut env, "recursion", line_of(&r.span), detail, false);
    }

    if iface.functions.is_empty() {
        block(
            &mut env,
            "no functions",
            String::new(),
            "the contract has no external functions".into(),
            false,
        );
    }

    if ctor_words.is_some() {
        // generic.py 1338-1345: immutables make the runtime bytes depend on the arguments.
        for v in &iface.immutables {
            block(
                &mut env,
                "constructor parameters",
                String::new(),
                format!(
                    "immutable {} with constructor arguments: the runtime bytes the constructor deploys depend on the arguments, and the statement binds one runtime bytecode",
                    v.name
                ),
                false,
            );
        }
        env.ctor = ctor_words;
    }

    // The runtime-only tier (generic.py 1347-1373): every reason is about code only creation
    // runs, no specification, no lifecycle and no immutables.
    if !env.reasons.is_empty()
        && !opts.natspec
        && !opts.lifecycle
        && env.reasons.iter().all(|r| r.creation)
        && iface.immutables.is_empty()
    {
        env.ctor = None;
        env.runtime = Some(
            env.reasons
                .iter()
                .map(|r| {
                    format!("{} ({}): {}", r.reason.feature, r.reason.location, r.reason.detail)
                })
                .collect(),
        );
        env.reasons.clear();
    }
    env
}

/// What blocks the source before any build, grouped as the `BLOCKED` line lists it, or `None`.
pub fn blocked(facts: &SourceFacts, iface: &Interface, opts: &Options) -> Option<Vec<Blocked>> {
    envelope(facts, iface, opts).blocked()
}

/// The opcodes in the runtime bytecode outside the fragment (generic.py `BAD_OPS`, line 126):
/// calls, creation, self-destruct, gas and return data reads, balances and code reads.
pub const BAD_OPS: &[(u8, &str)] = &[
    (0xF0, "CREATE"),
    (0xF1, "CALL"),
    (0xF2, "CALLCODE"),
    (0xF4, "DELEGATECALL"),
    (0xF5, "CREATE2"),
    (0xFA, "STATICCALL"),
    (0xFF, "SELFDESTRUCT"),
    (0x5A, "GAS"),
    (0x3D, "RETURNDATASIZE"),
    (0x3E, "RETURNDATACOPY"),
    (0x31, "BALANCE"),
    (0x47, "SELFBALANCE"),
    (0x3B, "EXTCODESIZE"),
    (0x3C, "EXTCODECOPY"),
    (0x3F, "EXTCODEHASH"),
];

/// The first library placeholder `__$<34 hex digits>$__` in `hex`, as a character offset
/// (generic.py `LIBRARY_PLACEHOLDER`, line 1939).
fn library_placeholder(hex: &str) -> Option<usize> {
    let b = hex.as_bytes();
    (0..(b.len() + 1).saturating_sub(40)).find(|&i| {
        b[i..i + 3] == *b"__$"
            && b[i + 37..i + 40] == *b"$__"
            && b[i + 3..i + 37].iter().all(u8::is_ascii_hexdigit)
    })
}

/// The runtime bytecode's opcodes outside the fragment, each with its first pc, in the order first
/// found, after `unlinked library` with the byte offset of the first library placeholder
/// (generic.py `scan_bytecode`, line 1942). Placeholders scan as zeros; the scan stops at
/// `INVALID` (0xfe), the start of the metadata.
pub fn scan_bytecode(hex: &str) -> Result<Vec<(String, usize)>, String> {
    let mut found: Vec<(String, usize)> = Vec::new();
    let mut hex = hex.to_string();
    if let Some(at) = library_placeholder(&hex) {
        found.push(("unlinked library".into(), at / 2));
        while let Some(i) = library_placeholder(&hex) {
            hex.replace_range(i..i + 40, &"0".repeat(40));
        }
    }
    let code = alloy_primitives::hex::decode(&hex)
        .map_err(|e| format!("the runtime bytecode is not hex: {e}"))?;
    let mut i = 0;
    while i < code.len() {
        let op = code[i];
        if op == 0xFE {
            break;
        }
        if let Some((_, name)) = BAD_OPS.iter().find(|(o, _)| *o == op)
            && !found.iter().any(|(n, _)| n == name)
        {
            found.push(((*name).into(), i));
        }
        i += 1 + if (0x60..=0x7F).contains(&op) { (op - 0x5F) as usize } else { 0 };
    }
    Ok(found)
}

/// The reasons the bytecode scan blocks with (generic.py lines 7061-7078).
pub fn bytecode_reasons(found: &[(String, usize)]) -> Vec<Reason> {
    found
        .iter()
        .map(|(op, pc)| {
            if op == "unlinked library" {
                Reason::new(
                    "unlinked library",
                    format!("byte {pc}"),
                    "the runtime bytecode has an unlinked library placeholder",
                )
            } else {
                Reason::new(
                    "bytecode",
                    format!("pc {pc}"),
                    format!("the runtime bytecode has {op}"),
                )
            }
        })
        .collect()
}

/// What blocks the runtime bytecode `hex`, grouped as the `BLOCKED` line lists it, or
/// `None`.
pub fn bytecode_blocked(hex: &str) -> Result<Option<Vec<Blocked>>, String> {
    let found = scan_bytecode(hex)?;
    Ok(if found.is_empty() { None } else { Some(group(&bytecode_reasons(&found))) })
}

/// The record's schema (generic.py line 6887).
pub const RECORD_SCHEMA: &str = "solar-certify-generic/1";

/// The solar options the generic route compiles with (generic.py `OPTIONS`, line 110).
pub const OPTIONS: &[&str] = &["-Ogas", "--evm-version", "osaka"];

/// A tier's name, as the record and the last line spell it (in lowercase).
pub fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Compiled => "compiled",
        Tier::Functional => "functional",
        Tier::OpenFunctional => "open_functional",
        Tier::Certified => "certified",
        Tier::Lifecycle => "lifecycle",
    }
}

/// The strict predicate of a requested tier (generic.py `strict`, lines 5910-5947).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strict {
    /// Whether every needed component holds.
    pub holds: bool,
    /// The components the tier needs, in generic.py's order, each with whether it holds.
    pub need: Vec<(&'static str, bool)>,
    /// Every component.
    pub components: BTreeMap<&'static str, bool>,
}

/// Whether the record's statuses bind its source: this run's own generated source AST, its
/// contract and source file, under the pinned solc (generic.py `source_bound`, line 5895).
fn source_bound(record: &Value, name: &str, contract: &str, solc_version: &str) -> bool {
    let want = format!(
        "Certified/{name}/Source.lean is the front end's AST of {contract} in Certified/{name}/{name}.sol (solc {solc_version})"
    );
    record.pointer("/statuses/source").and_then(Value::as_str) == Some(want.as_str())
        && record.get("source_ast").and_then(Value::as_str) == Some(want.as_str())
}

/// The strict predicate of `tier` over the certify record `record` that Lean's run wrote, for
/// the run `name` of `contract`: each component an explicit boolean read from the record's typed
/// fields, never from caveat wording (generic.py `strict`).
pub fn strict(
    record: &Value,
    name: &str,
    contract: &str,
    tier: Tier,
    solc_version: &str,
) -> Strict {
    let st = |k: &str| record.get("statuses").and_then(|s| s.get(k));
    let proved = |k: &str| st(k).and_then(Value::as_str).is_some_and(|s| s.starts_with("proved"));
    let rp = |k: &str| record.get("replay").and_then(|r| r.get(k));
    let truthy = |v: Option<&Value>| match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
    };
    // generic.py 5928: a positive integer closure, all of it replayed, nothing trusted or
    // unaccounted.
    let closure = rp("closure").and_then(Value::as_u64);
    let replay_full = closure.is_some_and(|c| c > 0)
        && rp("replayed_count").and_then(Value::as_u64) == closure
        && rp("trusted_count").and_then(Value::as_u64) == Some(0)
        && rp("unaccounted").and_then(Value::as_array).is_some_and(Vec::is_empty);
    let components = BTreeMap::from([
        ("published_statement", truthy(record.get("final"))),
        ("equivalence", proved("equivalence")),
        ("termination", proved("termination")),
        ("resources", proved("resources")),
        ("spec", proved("spec")),
        ("source_bound", source_bound(record, name, contract, solc_version)),
        ("provenance_clean", st("provenance").and_then(Value::as_str) == Some("clean")),
        ("replay_full", replay_full),
        ("strongest", st("strongest") == Some(&Value::Bool(true))),
    ]);
    let mut keys = vec![
        "published_statement",
        "equivalence",
        "termination",
        "resources",
        "source_bound",
        "provenance_clean",
        "replay_full",
    ];
    if matches!(tier, Tier::Functional | Tier::Certified) {
        keys.push("spec");
    }
    if tier == Tier::Certified {
        keys.push("strongest");
    }
    let need: Vec<(&'static str, bool)> = keys.iter().map(|k| (*k, components[k])).collect();
    Strict { holds: need.iter().all(|(_, v)| *v), need, components }
}

/// The strongest tier the components reach (generic.py `reached_tier`, line 6039).
pub fn reached_tier(components: &BTreeMap<&'static str, bool>) -> &'static str {
    let c = |k: &str| components.get(k).copied().unwrap_or(false);
    if c("strongest") {
        "certified"
    } else if c("spec") && c("equivalence") {
        "functional"
    } else if c("equivalence") && c("resources") {
        "compiled"
    } else {
        "none"
    }
}

/// The run's outcome from its strict predicate: the requested tier holds, or the tier reached
/// is below it with the components that do not hold (generic.py lines 7360-7388).
pub fn strict_outcome(name: &str, tier: Tier, strict: &Strict, record_path: &str) -> Outcome {
    if strict.holds {
        return Outcome::Tier {
            tier: tier_name(tier).into(),
            name: name.into(),
            record: record_path.into(),
        };
    }
    Outcome::BelowTier {
        name: name.into(),
        reached: reached_tier(&strict.components).into(),
        tier: tier_name(tier).into(),
        missing: strict.need.iter().filter(|(_, v)| !v).map(|(k, _)| (*k).to_string()).collect(),
    }
}

/// The record fields the strict verdict adds (generic.py lines 7362-7370): `strict`,
/// `tier_reached`, `published_statement` and `final`, for `Record.rest`. generic.py also
/// writes `statuses`, `replay` and `caveats` there, which the schema's record types.
pub fn strict_record_fields(
    record: &Value,
    tier: Tier,
    strict: &Strict,
) -> BTreeMap<String, Value> {
    let components: serde_json::Map<String, Value> =
        strict.need.iter().map(|(k, v)| ((*k).to_string(), Value::Bool(*v))).collect();
    BTreeMap::from([
        (
            "strict".to_string(),
            json!({"tier": tier_name(tier), "holds": strict.holds, "components": components}),
        ),
        ("tier_reached".into(), json!(reached_tier(&strict.components))),
        (
            "published_statement".into(),
            record.get("end_to_end_statement").cloned().unwrap_or(Value::Null),
        ),
        ("final".into(), record.get("final").cloned().unwrap_or(Value::Null)),
    ])
}

/// What the record states from the start of a run (generic.py lines 6886-6918).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunInputs {
    /// The run's name.
    pub name: String,
    /// The tier requested.
    pub tier: Tier,
    /// The source's path.
    pub source: String,
    /// Its SHA-256.
    pub source_sha256: String,
    /// Whether the spec is the source's NatSpec (`natspec`) rather than `none`.
    pub natspec: bool,
    /// The invariants file and its SHA-256, when one is supplied.
    pub invariants: Option<(String, String)>,
    /// The pinned solc's version, path and SHA-256 (`None` when it does not exist).
    pub solc: (String, String, Option<String>),
}

/// The generic record's fields known before any build (generic.py lines 6886-6918), for
/// `Record.rest`: `schema`, `requested_tier`, `source`, `spec`, `invariants`, `options` and
/// `solc`. `started`, `command`, `solar` and `lean_toolchain` are the caller's.
pub fn generic_record_fields(inputs: &RunInputs) -> BTreeMap<String, Value> {
    let (inv_file, inv_sha) = match &inputs.invariants {
        Some((f, s)) => (json!(f), json!(s)),
        None => (Value::Null, Value::Null),
    };
    let (version, path, sha) = &inputs.solc;
    BTreeMap::from([
        ("schema".to_string(), json!(RECORD_SCHEMA)),
        ("requested_tier".into(), json!(tier_name(inputs.tier))),
        ("source".into(), json!({"file": inputs.source, "sha256": inputs.source_sha256})),
        (
            "spec".into(),
            json!({
                "kind": if inputs.natspec { "natspec" } else { "none" },
                "sha256": if inputs.natspec { json!(inputs.source_sha256) } else { Value::Null },
            }),
        ),
        ("invariants".into(), json!({"file": inv_file, "sha256": inv_sha})),
        ("options".into(), json!(OPTIONS)),
        ("solc".into(), json!({"version": version, "path": path, "sha256": sha})),
    ])
}

/// Whether SolidCore's core literal `core` reads msg.sender: an `Expr.caller` atom, with or
/// without its namespace, that is not part of a longer name (generic.py `SENDER_ATOM`, line
/// 2622).
pub fn reads_sender(core: &str) -> bool {
    const ATOM: &str = "Expr.caller";
    const NS: &str = "SolidCore.Solidity.Source.";
    let word = |c: char| c.is_alphanumeric() || c == '_';
    core.match_indices(ATOM).any(|(i, _)| {
        let after = core[i + ATOM.len()..].chars().next();
        if after.is_some_and(word) {
            return false;
        }
        let free = |j: usize| core[..j].chars().next_back().is_none_or(|c| !word(c) && c != '.');
        free(i) || (core[..i].ends_with(NS) && free(i - NS.len()))
    })
}

/// Which callers the generic source stage is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// Every caller: the check for every caller agreed for every function.
    Any,
    /// The fixed caller 0x2000.
    Fixed,
}

/// The caller route from the probe's verdicts `probe` (`sym fn <sig>` for the check for every
/// caller, `core` for the core literal) over the functions `sigs` (generic.py `caller_route`,
/// lines 2625-2650): every caller when every function agrees; otherwise the fixed caller, with a
/// `msg.sender` reason per refused function when the source reads msg.sender.
pub fn caller_route(probe: &BTreeMap<String, String>, sigs: &[String]) -> (Caller, Vec<Reason>) {
    let sym: Vec<(&String, Option<&String>)> =
        sigs.iter().map(|s| (s, probe.get(&format!("sym fn {s}")))).collect();
    if !sigs.is_empty() && sym.iter().all(|(_, v)| v.is_some_and(|v| v == "agree")) {
        return (Caller::Any, Vec::new());
    }
    if !reads_sender(probe.get("core").map_or("", String::as_str)) {
        return (Caller::Fixed, Vec::new());
    }
    let reasons = sym
        .into_iter()
        .filter(|(_, v)| !v.is_some_and(|v| v == "agree"))
        .map(|(sig, v)| {
            let v = v.filter(|v| !v.is_empty()).map_or("no verdict", String::as_str);
            Reason::new(
                "msg.sender",
                sig.clone(),
                format!(
                    "{sig}: the generic check for every caller refuses it ({}); a contract that reads msg.sender needs the check for every caller",
                    crate::verdict::clip(v, 500)
                ),
            )
        })
        .collect();
    (Caller::Fixed, reasons)
}

/// The run's caller route (generic.py `decide_route`, lines 2738-2790).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteDecision {
    /// The callers the statement is about.
    pub caller: Caller,
    /// The gas bound of the checker with contexts, on the route for every caller.
    pub any_gas: Option<String>,
    /// The `msg.sender` reasons that block the run.
    pub reasons: Vec<Reason>,
    /// The log line that names the route.
    pub note: String,
}

/// What `decide_route` reads beside the probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RouteInputs {
    /// The probe refused the source (it gave reasons).
    pub probe_refused: bool,
    /// The constructor takes word arguments (`Envelope::ctor`).
    pub ctor: bool,
    /// The run is on the runtime-only tier (`Envelope::runtime`).
    pub runtime: bool,
    /// The run publishes the Expected statement (it has a spec witness).
    pub witness: bool,
}

/// The run's caller route: every caller only when the probe agreed on the check for every caller
/// for every function, the run publishes the Expected statement and the checker with contexts
/// (`ctx_route`, called only then) certifies the probe's export, with its gas bound; otherwise
/// the fixed caller 0x2000, or `msg.sender` reasons for a contract that reads msg.sender and
/// fails the check for every caller (generic.py `decide_route`).
pub fn decide_route(
    probe: &BTreeMap<String, String>,
    sigs: &[String],
    inputs: RouteInputs,
    ctx_route: impl FnOnce() -> Result<String, String>,
) -> RouteDecision {
    let fixed = |why: &str| RouteDecision {
        caller: Caller::Fixed,
        any_gas: None,
        reasons: Vec::new(),
        note: format!("caller route: the fixed caller 0x2000 ({why})"),
    };
    if inputs.probe_refused {
        return fixed("the probe refused");
    }
    let (caller, reasons) = caller_route(probe, sigs);
    if !reasons.is_empty() {
        return RouteDecision {
            caller: Caller::Fixed,
            any_gas: None,
            reasons,
            note: "caller route: BLOCKED (msg.sender)".into(),
        };
    }
    if inputs.ctor {
        return fixed("constructor arguments are stated on the fixed caller");
    }
    if inputs.runtime {
        return fixed(
            "runtime-only tier: the constructor is neither run nor certified; SolidCore's runtime dispatcher, Generic.Loop.solidCoreRuntime, runs calls from it, from any storage; deployment outside the statement",
        );
    }
    if caller != Caller::Any {
        return fixed("the check for every caller refuses it");
    }
    if !inputs.witness {
        return fixed("no specification, so no published Expected statement to add it to");
    }
    match ctx_route() {
        Ok(gas) => RouteDecision {
            caller: Caller::Any,
            note: format!("caller route: any (gas bound of the checker with contexts: {gas})"),
            any_gas: Some(gas),
            reasons: Vec::new(),
        },
        Err(why) => fixed(&why),
    }
}

/// The route each runtime loop function takes, from the envelope's decisions: an unrolled loop's
/// function is unrolled (generic.py lines 1146-1166, 1094-1100); a function whose one loop is a
/// counted `for` loop or a `while` loop the shape scan admits takes the erasure or the while route
/// (loop_cuts.py `loop_shapes`, `while_functions`). Only external functions holding a loop in
/// their own body are routed; a loop function the envelope blocks has no route.
pub fn routes(facts: &SourceFacts, iface: &Interface, env: &Envelope) -> Vec<FunctionRoute> {
    let mut out = Vec::new();
    for f in &iface.functions {
        let function = format!("{}.{}", iface.contract, f.name);
        let mine: Vec<(usize, &SourceLoop)> = facts
            .loops
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.creation_only && bare(&l.function) == f.name)
            .collect();
        let Some(&(first, l)) = mine.first() else { continue };
        let route = if let Some(u) = env.unrolled.iter().find(|u| u.index == first) {
            Route::Unrolled { r#loop: first as u32, iterations: u.iterations.clone() }
        } else if loop_refusal(l, mine.len(), true).is_some() {
            continue;
        } else if l.kind == LoopKind::While {
            Route::While { r#loop: first as u32 }
        } else {
            Route::LoopErasure { r#loop: first as u32 }
        };
        out.push(FunctionRoute { function, selector: f.selector, route });
    }
    out
}

/// The constructor's argument widths in bits, when it takes word arguments.
pub fn constructor_widths(env: &Envelope) -> Vec<u16> {
    env.ctor.iter().flatten().map(|w| w.width).collect()
}
