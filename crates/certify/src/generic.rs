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
    source::{Cmp, LoopKind, SourceFacts, SourceLoop, Step, loop_label, loop_owner, same_contract},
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
    /// The run compiles a frozen source closure (`run --closure`), whose files the driver checked
    /// before the compile and the stage manifest binds: its imports are the closure's, so the
    /// `imports` feature does not block it; every other feature, the imported code's too, does.
    pub closure: bool,
}

/// The feature the facts exporter writes for each import directive.
const IMPORTS: &str = "imports";

/// One reason with whether only creation reaches it (`creation` in generic.py's `block`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvReason {
    /// The reason.
    pub reason: Reason,
    /// Whether it is about code only creation runs.
    pub creation: bool,
    /// Whether data preparation alone may defer this check to the translation proof.
    pub defer: bool,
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

    /// Only a data export may defer a check. Keep the release envelope intact.
    pub(crate) fn blocked_for_translation(&self) -> Option<Vec<Blocked>> {
        let reasons: Vec<_> =
            self.reasons.iter().filter(|r| !r.defer).map(|r| r.reason.clone()).collect();
        (!reasons.is_empty()).then(|| group(&reasons))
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
const DERIVED: &[&str] = &["loop", "recursion", "no functions", CTOR_PARAMS];

/// The feature of the constructor's parameters and of immutables beside them.
const CTOR_PARAMS: &str = "constructor parameters";

/// The detail with which the source facts name the one feature they take from the NatSpec alone:
/// a spec clause that reads the environment (`environment`, generic.py lines 1249-1272).
// NOTE: the facts carry no flag for a feature of the NatSpec alone, so this reads its detail; one
// that drifts from it blocks every tier, as the feature did before, rather than admitting a run.
const SPEC_CLAUSE: &str = "a spec clause reads the environment";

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
fn loop_refusal(
    loops: &[SourceLoop],
    iface: &Interface,
    i: usize,
    external: bool,
) -> Option<String> {
    let l = &loops[i];
    let name = bare(&l.function);
    // NOTE: overloads share a label; the external function that holds each loop (its selector,
    // from the interface) tells their loops apart.
    let owner = |m: &SourceLoop| loop_owner(iface, m).map(|f| f.selector);
    let count = loops.iter().filter(|m| m.function == l.function && owner(m) == owner(l)).count();
    if !external {
        // loop_cuts.py: a loop in a modifier, the constructor or a callee; source_facts does not
        // say which kind of function holds it, beyond its name.
        if matches!(name, "constructor" | "fallback" | "receive") {
            return Some(format!(
                "a loop in the {name}: the erasure covers a loop in an external function's own body"
            ));
        }
        return Some(format!(
            "a loop in internal function {name}: the erasure covers a loop in an external function's own body, not in a callee"
        ));
    }
    let several = || {
        Some(format!("{count} loops in {name}: the cut certificate covers one loop per function"))
    };
    match l.kind {
        LoopKind::DoWhile => {
            Some("a do-while loop: the erasure covers counted for loops only".into())
        }
        LoopKind::While => {
            iteration_refusal(loops, i, true).or_else(|| if count > 1 { several() } else { None })
        }
        LoopKind::For => {
            if let Some(why) = iteration_refusal(loops, i, false) {
                return Some(why);
            }
            if count > 1 {
                return several();
            }
            match &l.counter {
                None => Some(
                    "the left side of the loop's condition is not a variable: the erasure needs `counter < bound`"
                        .into(),
                ),
                Some(c) if c.cmp != Cmp::Lt => Some(format!(
                    "the loop's condition is `{}`, not `counter < bound`",
                    cmp_op(c.cmp)
                )),
                Some(_) => None,
            }
        }
    }
}

/// Why a loop's iteration is certainly outside the erasure, from what its body contains
/// (loop_cuts.py `_iteration_refusal`): a nested loop, then the first body entry it refuses.
fn iteration_refusal(loops: &[SourceLoop], i: usize, while_loop: bool) -> Option<String> {
    let l = &loops[i];
    let nested = loops.iter().any(|m| {
        m.depth > l.depth
            && m.span.file == l.span.file
            && m.span.start >= l.span.start
            && m.span.end <= l.span.end
    });
    if nested {
        return Some("a nested loop: the erasure covers one loop, whose body has none".into());
    }
    let body = l.body.iter().find_map(|b| {
        Some(match b.as_str() {
            "break" | "continue" | "return" => {
                format!("{b} in the loop: an iteration must run to its end")
            }
            "log" => "the loop emits a log: an iteration may only add one to words".into(),
            "revert" | "require" => {
                format!("{b} in the loop: an iteration may only fail with Panic(0x11)")
            }
            "assert" => "assert in the loop: it fails with Panic(0x01), and an iteration may only fail with Panic(0x11)".into(),
            "delete" => "delete in the loop: an iteration may only add one to words".into(),
            "mapping write" => "the loop writes a mapping or array element: an iteration may write constant slots only".into(),
            _ => return None,
        })
    });
    // The update comes after the body (loop_cuts.py walks [body, loopExpression]).
    body.or_else(|| {
        (!while_loop && l.counter.as_ref().is_some_and(|c| c.step == Step::Decrement))
            .then(|| "a decrement in the loop: an iteration may only add one to words".into())
    })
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
    env.reasons.push(EnvReason {
        reason: Reason::new(feature, location, detail),
        creation,
        defer: matches!(feature, "loop" | "inline assembly"),
    });
}

/// The source envelope from solar's source facts and interface (generic.py `envelope`).
///
/// Features are taken from `facts.features` with their names and details, except those the
/// envelope derives itself: loops from `facts.loops`, recursion from `facts.recursion`,
/// `no functions` and `constructor parameters` from the interface; a closure run drops
/// `imports` alone ([`Options::closure`]).
pub fn envelope(facts: &SourceFacts, iface: &Interface, opts: &Options) -> Envelope {
    envelope_for(facts, iface, opts, false)
}

/// Only a data request carrying the whole creation frame can defer linking to Lean.
/// Even then, keep every refusal on the ordinary proof path.
pub(crate) fn envelope_for(
    facts: &SourceFacts,
    iface: &Interface,
    opts: &Options,
    fixed_creation: bool,
) -> Envelope {
    let mut env = Envelope::default();
    // Facts and an interface of two contracts join nothing: every loop and constructor decision
    // below reads both.
    if let Err(why) = same_contract(facts, iface) {
        block(&mut env, "contract", String::new(), why, false);
        return env;
    }

    // The features in source order. A recursion feature at a cycle's span is that cycle,
    // decided below; any other is a call through an internal function value (generic.py 1242).
    for f in &facts.features {
        if f.feature == "recursion" {
            continue;
        }
        if DERIVED.contains(&f.feature.as_str()) {
            continue;
        }
        // A closure's imports are the files it froze.
        if opts.closure && f.feature == IMPORTS {
            continue;
        }
        // A spec clause matters only to a tier whose specification is the NatSpec (generic.py
        // line 1249): one without it reads no clause.
        if !opts.natspec && f.feature == "environment" && f.detail.starts_with(SPEC_CLAUSE) {
            continue;
        }
        // generic.py names no place for several contracts (line 931).
        let location =
            if f.feature == "several contracts" { String::new() } else { line_of(&f.span) };
        block(&mut env, &f.feature, location, f.detail.clone(), f.creation_only);
    }

    // Constructor parameters (generic.py 1139-1147): refused per parameter, off the lifecycle
    // tier, at the constructor (whose place the interface does not give). The interface reads
    // them from the ABI, which erases what solc's types show (a contract type is `address`), so
    // the facts' own refusal of a parameter, a creation-only `constructor parameters` feature,
    // blocks too; their other feature of that name, an immutable beside accepted parameters, is
    // derived below.
    let mut ctor_words = None;
    if let Some(c) = &iface.constructor
        && !c.inputs.is_empty()
        && !opts.lifecycle
    {
        let typed: Vec<String> = facts
            .features
            .iter()
            .filter(|f| f.feature == CTOR_PARAMS && f.creation_only)
            .map(|f| f.detail.clone())
            .collect();
        match ctor_word_params(&c.inputs) {
            Ok(ps) if typed.is_empty() => ctor_words = Some(ps),
            Ok(_) => {
                for w in typed {
                    block(&mut env, CTOR_PARAMS, String::new(), w, true);
                }
            }
            Err(why) => {
                for w in why {
                    block(&mut env, CTOR_PARAMS, String::new(), w, true);
                }
            }
        }
    }

    // Loops (generic.py 1022-1124): creation-only loops ride with the constructor, runtime loops
    // of a closed trip count are unrolled when every runtime loop is one, and every other loop
    // blocks, every loop on the lifecycle tier among them.
    // NOTE: generic.py's lifecycle tier, which states the creation, left a loop creation cannot
    // reach OPEN. The facts cannot show that: `creation_only` says that only creation runs a
    // loop, and its absence not that creation never does, and they carry no call graph, so the
    // constructor or a state variable's initializer may call the function that holds a runtime
    // loop. The lifecycle tier blocks every loop.
    let runtime: Vec<&SourceLoop> =
        facts.loops.iter().filter(|l| opts.lifecycle || !l.creation_only).collect();
    let unroll_all =
        !opts.lifecycle && !runtime.is_empty() && runtime.iter().all(|l| l.trip_count.is_some());
    for (i, l) in facts.loops.iter().enumerate() {
        let location = line_of(&l.span);
        if !opts.lifecycle && l.creation_only {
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
            // The external function that holds the loop (its name, declaring contract and span):
            // an internal function that shares an external one's name is not it.
            let external = loop_owner(iface, l).is_some();
            let mut detail = match loop_refusal(&facts.loops, iface, i, external) {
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
        // An invocation with concrete arguments can reach its base case even without an
        // annotation. Lean must establish this, as well as all MIR, stack and runtime obligations.
        // Do not conflate a direct self-call with another reason also printed as "recursion".
        env.reasons.push(EnvReason {
            reason: Reason::new("recursion", line_of(&r.span), detail),
            creation: false,
            defer: r.functions.len() == 1,
        });
    }

    // Calls through internal function values, after the cycles (generic.py 1242-1248).
    for f in &facts.features {
        if f.feature == "recursion" && !facts.recursion.iter().any(|r| r.span == f.span) {
            block(
                &mut env,
                "recursion",
                line_of(&f.span),
                "unsupported: a call through an internal function value, so the call graph is not known to be acyclic".into(),
                f.creation_only,
            );
        }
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
            env.reasons.push(EnvReason {
                reason: Reason::new(
                    CTOR_PARAMS,
                    "",
                    format!(
                        "immutable {} with constructor arguments: the runtime bytes the constructor deploys depend on the arguments, and the statement binds one runtime bytecode",
                        v.name
                    ),
                ),
                creation: false,
                defer: fixed_creation,
            });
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
    /// The solar options the run compiled with: its own, else the defaults
    /// (`run::DEFAULT_OPTIONS`, generic.py's `OPTIONS`).
    pub options: Vec<String>,
    /// The pinned solc's version, the absolute path that ran and its SHA-256.
    pub solc: (String, String, String),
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
        ("options".into(), json!(inputs.options)),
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
///
/// A loop belongs to the external function that holds it ([`loop_owner`]: its name, declaring
/// contract and span), so an override that holds no loop takes no route from the definition it
/// overrides, and an overload, which shares the name, takes none from another's loop. The route
/// names the function by the contract's label (`Contract.f`, [`loop_label`]), whichever base
/// declares it, as the checker's loop parts look it up; the source facts name it by its declaring
/// contract.
pub fn routes(
    facts: &SourceFacts,
    iface: &Interface,
    env: &Envelope,
) -> Result<Vec<FunctionRoute>, String> {
    same_contract(facts, iface)?;
    let mut out = Vec::new();
    for f in &iface.functions {
        let mine: Vec<(usize, &SourceLoop)> = facts
            .loops
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                !l.creation_only && loop_owner(iface, l).is_some_and(|o| o.selector == f.selector)
            })
            .collect();
        let Some(&(first, l)) = mine.first() else { continue };
        let function = loop_label(iface, l);
        let route = if let Some(u) = env.unrolled.iter().find(|u| u.index == first) {
            Route::Unrolled { r#loop: first as u32, iterations: u.iterations.clone() }
        } else if loop_refusal(&facts.loops, iface, first, true).is_some() {
            continue;
        } else if l.kind == LoopKind::While {
            Route::While { r#loop: first as u32 }
        } else {
            Route::LoopErasure { r#loop: first as u32 }
        };
        out.push(FunctionRoute { function, selector: f.selector, route });
    }
    Ok(out)
}

/// The constructor's argument widths in bits, when it takes word arguments.
pub fn constructor_widths(env: &Envelope) -> Vec<u16> {
    env.ctor.iter().flatten().map(|w| w.width).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use snapbox::{assert_data_eq, str};

    fn facts() -> SourceFacts {
        let doc: Value = serde_json::from_str(include_str!(
            "../../certify-schema/tests/fixtures/source_facts.json"
        ))
        .unwrap();
        let mut facts: SourceFacts = serde_json::from_value(doc["body"].clone()).unwrap();
        // These tests are about Bump.bump's counted loop, the example's first; its other loops,
        // nested in Bump.find, illustrate the schema.
        facts.loops.retain(|l| l.function == "Bump.bump");
        facts
    }

    fn iface() -> Interface {
        serde_json::from_str(include_str!("../tests/fixtures/generic/interface.json")).unwrap()
    }

    fn span(line: u32) -> Value {
        json!({"file": "Bump.sol", "start": line * 10, "end": line * 10 + 5, "line": line, "column": 1})
    }

    fn feature(name: &str, line: u32, detail: &str, creation: bool) -> Value {
        json!({"feature": name, "span": span(line), "detail": detail, "creation_only": creation})
    }

    fn with(edit: impl FnOnce(&mut Value)) -> SourceFacts {
        let mut v = serde_json::to_value(facts()).unwrap();
        edit(&mut v);
        serde_json::from_value(v).unwrap()
    }

    fn line(facts: &SourceFacts, opts: &Options) -> String {
        match blocked(facts, &iface(), opts) {
            Some(b) => Outcome::Blocked(b).line(),
            None => "none".into(),
        }
    }

    /// A closure run drops the `imports` feature and nothing else: not a feature of a similar
    /// name, not the imported code's own features.
    #[test]
    fn closure_runs_drop_only_imports() {
        let mut f = with(|v| {
            v["features"] = json!([
                feature(IMPORTS, 4, "the source imports other files", false),
                feature("imports ", 5, "a feature of another name", false),
                feature("external call", 12, "I(a).h()", false),
            ]);
        });
        f.loops.clear();
        f.recursion.clear();
        let closure = Options { closure: true, ..Options::default() };
        assert_data_eq!(
            [line(&f, &Options::default()), line(&f, &closure)].join("\n"),
            str![[r#"
BLOCKED: external call (1x, first line 12: I(a).h()); imports (1x, first line 4: the source imports other files); imports  (1x, first line 5: a feature of another name)
BLOCKED: external call (1x, first line 12: I(a).h()); imports  (1x, first line 5: a feature of another name)
"#]]
        );
        f.features.retain(|x| x.feature == IMPORTS);
        assert_data_eq!(line(&f, &closure), str!["none"]);
    }

    #[test]
    fn measured_recursion_is_admitted_and_the_counted_loop_blocks() {
        assert_data_eq!(
            line(&facts(), &Options::default()),
            str![
                "BLOCKED: loop (1x, first line 7: bump: a counted for loop, the source erasure's shape (eraseLoopStmt; bodyRuns_of_eraseLoop): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet)"
            ]
        );
        let opts = Options { invariants: true, ..Options::default() };
        assert!(line(&facts(), &opts).ends_with("; the supplied invariants file is not consumed)"));
    }

    #[test]
    fn features_in_blocked_order() {
        let f = with(|v| {
            v["features"] = json!([
                feature("environment", 2, "block.timestamp", false),
                feature("value transfer", 3, "function f is payable", false),
                feature(
                    "inline assembly",
                    4,
                    "assembly blocks have no SolidCore source semantics here",
                    false
                ),
                feature("external call", 5, "a.call()", false),
                feature("external call", 6, "b.call()", false),
                feature("recursion", 9, "f calls itself", false),
            ]);
            v["recursion"] = json!([
                {"functions": ["Bump.a", "Bump.b"], "decreases": null, "span": span(8)},
                {"functions": ["Bump.sum"], "decreases": null, "span": span(15)},
            ]);
            v["loops"][0]["kind"] = json!("doWhile");
        });
        assert_data_eq!(
            line(&f, &Options::default()),
            str![
                "BLOCKED: external call (2x, first line 5: a.call()); inline assembly (1x, first line 4: assembly blocks have no SolidCore source semantics here); value transfer (1x, first line 3: function f is payable); loop (1x, first line 7: bump: outside the source erasure's counted loop: a do-while loop: the erasure covers counted for loops only); recursion (3x, first line 8: unsupported: a and b can call each other (only one function calling itself, with @custom:decreases, has cut points)); environment (1x, first line 2: block.timestamp)"
            ]
        );
        let env = envelope(&f, &iface(), &Options::default());
        let rec: Vec<_> = env
            .reasons
            .iter()
            .filter(|r| r.reason.feature == "recursion")
            .map(|r| r.reason.detail.as_str())
            .collect();
        assert_data_eq!(
            rec.join("\n"),
            str![[r#"
unsupported: a and b can call each other (only one function calling itself, with @custom:decreases, has cut points)
unsupported: sum can call itself (no @custom:decreases measure for its recursive call sites)
unsupported: a call through an internal function value, so the call graph is not known to be acyclic
"#]]
        );
    }

    #[test]
    fn translation_defers_loops_and_assembly_but_not_external_calls() {
        let mut f = with(|v| {
            v["features"] = json!([feature("inline assembly", 4, "Yul", false)]);
            v["loops"][0]["kind"] = json!("doWhile");
        });
        let env = envelope(&f, &iface(), &Options::default());
        assert_eq!(env.blocked_for_translation(), None);
        let release = Outcome::Blocked(env.blocked().unwrap());
        assert_data_eq!(
            release.line(),
            str![
                "BLOCKED: inline assembly (1x, first line 4: Yul); loop (1x, first line 7: bump: outside the source erasure's counted loop: a do-while loop: the erasure covers counted for loops only)"
            ]
        );
        f.features
            .push(serde_json::from_value(feature("external call", 5, "a.call()", false)).unwrap());
        let env = envelope(&f, &iface(), &Options::default());
        let input = Outcome::Blocked(env.blocked_for_translation().unwrap());
        assert_data_eq!(input.line(), str!["BLOCKED: external call (1x, first line 5: a.call())"]);
    }

    #[test]
    fn loop_refusals() {
        let refused = |edit: &dyn Fn(&mut Value)| {
            let f = with(|v| edit(v));
            envelope(&f, &iface(), &Options::default()).reasons[0].reason.detail.clone()
        };
        assert_data_eq!(
            refused(&|v| v["loops"][0]["counter"]["cmp"] = json!("le")),
            str![
                "bump: outside the source erasure's counted loop: the loop's condition is `<=`, not `counter < bound`"
            ]
        );
        assert_data_eq!(
            refused(&|v| v["loops"][0]["function"] = json!("Bump.helper")),
            str![
                "helper: outside the source erasure's counted loop: a loop in internal function helper: the erasure covers a loop in an external function's own body, not in a callee"
            ]
        );
        assert_data_eq!(
            refused(&|v| {
                let l = v["loops"][0].clone();
                v["loops"] = json!([l.clone(), l]);
            }),
            str![
                "bump: outside the source erasure's counted loop: 2 loops in bump: the cut certificate covers one loop per function"
            ]
        );
        // A loop of an internal function that shares the external one's name: no external
        // function's definition holds it.
        let mut internal = iface();
        internal.functions[0].span.end = 110;
        let f = facts();
        assert_data_eq!(
            envelope(&f, &internal, &Options::default()).reasons[0].reason.detail.clone(),
            str![
                "bump: outside the source erasure's counted loop: a loop in internal function bump: the erasure covers a loop in an external function's own body, not in a callee"
            ]
        );
        // An overload's loop is not a second loop of this function: bump(bytes32) holds the
        // second loop.
        let two = with(|v| {
            let mut l = v["loops"][0].clone();
            l["span"] =
                json!({"file": "Bump.sol", "start": 520, "end": 560, "line": 30, "column": 9});
            v["loops"] = json!([v["loops"][0].clone(), l]);
        });
        let mut overloads = iface();
        let mut overload = overloads.functions[0].clone();
        overload.signature = "bump(bytes32)".into();
        overload.selector = 9;
        (overload.span.start, overload.span.end) = (500, 600);
        overloads.functions.push(overload);
        let reasons = envelope(&two, &overloads, &Options::default()).reasons;
        assert!(reasons.iter().all(|r| !r.reason.detail.contains("2 loops")), "{reasons:?}");
        assert_data_eq!(
            refused(&|v| {
                v["loops"][0]["kind"] = json!("while");
                v["loops"][0]["counter"] = Value::Null;
            }),
            str![
                "bump: a while loop, the while route's shape (eraseWhile through an invariant; bodyRuns_of_eraseWhile): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet"
            ]
        );
    }

    #[test]
    fn iteration_refusals() {
        let refused = |edit: &dyn Fn(&mut Value)| {
            let f = with(|v| edit(v));
            envelope(&f, &iface(), &Options::default()).reasons[0].reason.detail.clone()
        };
        let lines = [
            refused(&|v| v["loops"][0]["body"] = json!(["mapping write", "break"])),
            refused(&|v| v["loops"][0]["body"] = json!(["require"])),
            refused(&|v| v["loops"][0]["body"] = json!(["assert"])),
            refused(&|v| v["loops"][0]["body"] = json!(["log"])),
            refused(&|v| v["loops"][0]["counter"]["step"] = json!("decrement")),
            refused(&|v| v["loops"][0]["function"] = json!("Bump.constructor")),
            {
                let mut f = facts();
                let mut inner = f.loops[0].clone();
                inner.depth = 1;
                inner.parent = Some(0);
                inner.span.start = 130;
                inner.span.end = 170;
                inner.span.line = 8;
                f.loops.push(inner);
                envelope(&f, &iface(), &Options::default()).reasons[0].reason.detail.clone()
            },
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
bump: outside the source erasure's counted loop: the loop writes a mapping or array element: an iteration may write constant slots only
bump: outside the source erasure's counted loop: require in the loop: an iteration may only fail with Panic(0x11)
bump: outside the source erasure's counted loop: assert in the loop: it fails with Panic(0x01), and an iteration may only fail with Panic(0x11)
bump: outside the source erasure's counted loop: the loop emits a log: an iteration may only add one to words
bump: outside the source erasure's counted loop: a decrement in the loop: an iteration may only add one to words
constructor: outside the source erasure's counted loop: a loop in the constructor: the erasure covers a loop in an external function's own body
bump: outside the source erasure's counted loop: a nested loop: the erasure covers one loop, whose body has none
"#]]
        );
    }

    #[test]
    fn closed_trip_counts_unroll() {
        let f = with(|v| v["loops"][0]["trip_count"] = json!("4"));
        let env = envelope(&f, &iface(), &Options::default());
        assert!(env.reasons.is_empty());
        assert_eq!(env.unrolled.len(), 1);
        assert_eq!(env.unrolled[0].function, "bump");
        assert_data_eq!(
            serde_json::to_string(&routes(&f, &iface(), &env).unwrap()).unwrap(),
            str![[
                r#"[{"function":"Bump.bump","selector":1,"route":{"unrolled":{"loop":0,"iterations":"4"}}}]"#
            ]]
        );
        // The lifecycle tier unrolls nothing: the loop blocks (`lifecycle_blocks_every_loop`).
        let env = envelope(&f, &iface(), &Options { lifecycle: true, ..Options::default() });
        assert!(env.unrolled.is_empty());
        assert_eq!(env.reasons[0].reason.location, "line 7");
    }

    /// The lifecycle tier states the creation, and nothing shows that creation does not run a loop
    /// runtime runs (the constructor may call its function): every loop blocks there, never left
    /// OPEN, the runtime one as the creation-only one.
    #[test]
    fn lifecycle_blocks_every_loop() {
        let lifecycle = Options { lifecycle: true, ..Options::default() };
        let mut f = facts();
        f.recursion.clear();
        f.features.retain(|x| x.feature != "recursion");
        let runtime = line(&f, &lifecycle);
        f.loops[0].creation_only = true;
        let creation = line(&f, &lifecycle);
        assert_data_eq!(
            [runtime, creation].join("\n"),
            str![[r#"
BLOCKED: loop (1x, first line 7: bump: a counted for loop, the source erasure's shape (eraseLoopStmt; bodyRuns_of_eraseLoop): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet)
BLOCKED: loop (1x, first line 7: bump: a counted for loop, the source erasure's shape (eraseLoopStmt; bodyRuns_of_eraseLoop): the loop cut hook generates its source premises and obligations, and the published statement does not apply them yet)
"#]]
        );
    }

    /// A spec clause that reads the environment blocks only a tier whose specification is the
    /// NatSpec; the environment read of the code blocks every tier.
    #[test]
    fn spec_clauses_block_only_spec_tiers() {
        use solar_certify_schema::{interface::Span, source::Feature};
        let mut f = facts();
        f.loops.clear();
        f.recursion.clear();
        let span = Span { file: "Bump.sol".into(), start: 20, end: 30, line: 3, column: 5 };
        let feature = |detail: &str| Feature {
            feature: "environment".into(),
            span: span.clone(),
            detail: detail.into(),
            creation_only: false,
        };
        let clause = feature(
            "a spec clause reads the environment (block.timestamp), which the statement fixes: /// @custom:requires block.timestamp > 0",
        );
        let code = feature("gasleft is outside the source semantics' environment");
        f.features = vec![clause];
        let spec = Options { natspec: true, ..Options::default() };
        let mut lines = vec![line(&f, &Options::default()), line(&f, &spec)];
        f.features.push(code);
        lines.extend([line(&f, &Options::default()), line(&f, &spec)]);
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
none
BLOCKED: environment (1x, first line 3: a spec clause reads the environment (block.timestamp), which the statement fixes: /// @custom:requires block.timestamp > 0)
BLOCKED: environment (1x, first line 3: gasleft is outside the source semantics' environment)
BLOCKED: environment (2x, first line 3: a spec clause reads the environment (block.timestamp), which the statement fixes: /// @custom:requires block.timestamp > 0)
"#]]
        );
    }

    /// The facts' refusal of a constructor parameter from solc's type holds even when the ABI's
    /// word reads as one the interface accepts (`constructor(D value)` is an `address` there):
    /// no word parameters are bound, and the refusal is a creation reason as the interface's own,
    /// which takes the runtime tier and blocks a tier with a specification.
    #[test]
    fn the_facts_constructor_refusals_block() {
        use solar_certify_schema::{
            interface::{Constructor, Span},
            source::Feature,
        };
        let mut i = iface();
        i.constructor = Some(Constructor {
            inputs: vec![Param {
                name: "value".into(),
                abi_type: "address".into(),
                words: Some(vec![WordType::Uint { bits: 160 }]),
            }],
            payable: false,
            natspec: vec![],
        });
        let mut f = facts();
        f.loops.clear();
        f.recursion.clear();
        let span = Span { file: "Bump.sol".into(), start: 40, end: 70, line: 4, column: 5 };
        f.features = vec![Feature {
            feature: CTOR_PARAMS.into(),
            span,
            detail: "parameter value of type contract D: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet".into(),
            creation_only: true,
        }];
        let env = envelope(&f, &i, &Options::default());
        assert_eq!(env.ctor, None);
        assert!(constructor_widths(&env).is_empty());
        let spec = Options { natspec: true, ..Options::default() };
        assert_data_eq!(
            [env.runtime.unwrap_or_default().join("\n"), line_with(&f, &i, &spec)].join("\n"),
            str![[r#"
constructor parameters (): parameter value of type contract D: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet
BLOCKED: constructor parameters (1x, first parameter value of type contract D: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet)
"#]]
        );
    }

    fn line_with(facts: &SourceFacts, iface: &Interface, opts: &Options) -> String {
        match blocked(facts, iface, opts) {
            Some(b) => Outcome::Blocked(b).line(),
            None => "none".into(),
        }
    }

    #[test]
    fn loop_routes() {
        let f = facts();
        let env = envelope(&f, &iface(), &Options::default());
        assert_data_eq!(
            serde_json::to_string(&routes(&f, &iface(), &env).unwrap()).unwrap(),
            str![[r#"[{"function":"Bump.bump","selector":1,"route":{"loopErasure":{"loop":0}}}]"#]]
        );
        let f = with(|v| {
            v["loops"][0]["kind"] = json!("while");
            v["loops"][0]["counter"] = Value::Null;
        });
        assert_data_eq!(
            serde_json::to_string(&routes(&f, &iface(), &env).unwrap()).unwrap(),
            str![[r#"[{"function":"Bump.bump","selector":1,"route":{"while":{"loop":0}}}]"#]]
        );
        let f = with(|v| v["loops"][0]["kind"] = json!("doWhile"));
        assert!(routes(&f, &iface(), &env).unwrap().is_empty());
    }

    #[test]
    fn a_loop_routes_only_the_function_that_holds_it() {
        let f = with(|v| v["loops"][0]["trip_count"] = json!("4"));
        let env = envelope(&f, &iface(), &Options::default());
        // An override whose definition does not hold the loop takes no route from it.
        let mut moved = iface();
        moved.functions[0].span.start = 300;
        moved.functions[0].span.end = 400;
        assert!(routes(&f, &moved, &env).unwrap().is_empty());
        let mut other = iface();
        other.functions[0].span.file = "Other.sol".into();
        assert!(routes(&f, &other, &env).unwrap().is_empty());
        // Two overloads of the loop's function: the one whose definition holds the loop routes it,
        // under its selector, and the other takes no route from it.
        let mut two = iface();
        let mut overload = two.functions[0].clone();
        overload.signature = "bump(bytes32)".into();
        overload.selector = 9;
        (overload.span.start, overload.span.end) = (500, 600);
        two.functions.push(overload);
        assert_data_eq!(
            serde_json::to_string(&routes(&f, &two, &env).unwrap()).unwrap(),
            str![[
                r#"[{"function":"Bump.bump","selector":1,"route":{"unrolled":{"loop":0,"iterations":"4"}}}]"#
            ]]
        );
        // The other way round: bump(bytes32)'s definition holds the loop.
        let n = two.functions.len() - 1;
        (two.functions[0].span.start, two.functions[0].span.end) = (500, 600);
        (two.functions[n].span.start, two.functions[n].span.end) = (100, 200);
        assert_data_eq!(
            serde_json::to_string(&routes(&f, &two, &env).unwrap()).unwrap(),
            str![[
                r#"[{"function":"Bump.bump","selector":9,"route":{"unrolled":{"loop":0,"iterations":"4"}}}]"#
            ]]
        );
        // An internal function that shares the external one's name holds no routed loop.
        let mut internal = iface();
        internal.functions[0].span.end = 110;
        assert!(routes(&f, &internal, &env).unwrap().is_empty());
    }

    /// A loop a base declares and the contract inherits: the facts name it `Base.bump`, the route
    /// names it by the contract's label, `Child.bump`, as the checker looks it up, and a
    /// candidate built from the route passes the schema's loop check against the same facts and
    /// interface.
    #[test]
    fn an_inherited_loop_routes_under_the_contract_s_label() {
        let f = with(|v| {
            v["contract"] = json!("Child");
            v["loops"][0]["function"] = json!("Base.bump");
            v["loops"][0]["trip_count"] = json!("4");
        });
        let mut child = iface();
        child.contract = "Child".into();
        for g in &mut child.functions {
            g.declared_in = "Base".into();
        }
        let env = envelope(&f, &child, &Options::default());
        let routes = routes(&f, &child, &env).unwrap();
        assert_data_eq!(
            serde_json::to_string(&routes).unwrap(),
            str![[
                r#"[{"function":"Child.bump","selector":1,"route":{"unrolled":{"loop":0,"iterations":"4"}}}]"#
            ]]
        );
        let r = &routes[0];
        let Route::Unrolled { r#loop, .. } = &r.route else { panic!("{r:?}") };
        let check = solar_certify_schema::source::check_loop_ref(
            &f,
            &child,
            Some(&r.function),
            Some(r.selector),
            *r#loop,
        );
        assert_eq!(check.unwrap().function, "Base.bump");
    }

    /// Child declares g, whose loop its facts list first, and inherits Base's f, whose loop they
    /// list second; Base's own facts list only f's loop, at index 0.
    fn child_and_base() -> (SourceFacts, SourceFacts, Interface) {
        let f_loop = |function: &str| {
            json!({"function": function, "kind": "for", "depth": 0, "parent": null,
                "creation_only": false, "counter": null, "trip_count": "4", "body": [],
                "exits": [], "invariants": [],
                "span": {"file": "Bump.sol", "start": 120, "end": 180, "line": 7, "column": 9}})
        };
        let mut g_loop = f_loop("Child.g");
        g_loop["span"] =
            json!({"file": "Bump.sol", "start": 520, "end": 560, "line": 30, "column": 9});
        let child = with(|v| {
            v["contract"] = json!("Child");
            v["loops"] = json!([g_loop, f_loop("Base.f")]);
        });
        let base = with(|v| {
            v["contract"] = json!("Base");
            v["loops"] = json!([f_loop("Base.f")]);
        });
        let mut i = iface();
        i.contract = "Child".into();
        i.functions.truncate(1);
        let mut f = i.functions[0].clone();
        (f.name, f.signature, f.declared_in) = ("f".into(), "f(uint256)".into(), "Base".into());
        let mut g = f.clone();
        (g.name, g.signature, g.declared_in, g.selector) =
            ("g".into(), "g(uint256)".into(), "Child".into(), 7);
        (g.span.start, g.span.end) = (500, 600);
        i.functions = vec![f, g];
        (child, base, i)
    }

    /// Base's facts paired with Child's interface join nothing: the routes and the envelope
    /// refuse them before reading any loop index, and Child's own facts route both loops.
    #[test]
    fn facts_of_another_contract_are_refused() {
        let (child, base, i) = child_and_base();
        let env = envelope(&child, &i, &Options::default());
        assert_data_eq!(
            serde_json::to_string(&routes(&child, &i, &env).unwrap()).unwrap(),
            str![[
                r#"[{"function":"Child.f","selector":1,"route":{"unrolled":{"loop":1,"iterations":"4"}}},{"function":"Child.g","selector":7,"route":{"unrolled":{"loop":0,"iterations":"4"}}}]"#
            ]]
        );
        assert_data_eq!(
            routes(&base, &i, &env).unwrap_err(),
            str![
                "the source facts are Base's and the interface Child's: they describe two contracts"
            ]
        );
        let mixed = envelope(&base, &i, &Options::default());
        assert_data_eq!(
            mixed.reasons[0].reason.detail.clone(),
            str![
                "the source facts are Base's and the interface Child's: they describe two contracts"
            ]
        );
        assert!(mixed.blocked().is_some());
        let check = |facts: &SourceFacts, index| {
            solar_certify_schema::source::check_loop_ref(facts, &i, Some("Child.f"), Some(1), index)
                .map(|l| l.function.clone())
        };
        assert_eq!(check(&child, 1).unwrap(), "Base.f");
        assert!(check(&child, 0).is_err());
        assert_data_eq!(
            check(&base, 0).unwrap_err(),
            str![
                "the source facts are Base's and the interface Child's: they describe two contracts"
            ]
        );
    }

    /// An overridden base definition's loop that neither of two active overloads holds routes
    /// neither, and the overloads are not refused for it.
    #[test]
    fn a_base_loop_no_active_overload_holds_takes_no_route() {
        let f = with(|v| v["loops"][0]["trip_count"] = json!("4"));
        let env = envelope(&f, &iface(), &Options::default());
        let mut neither = iface();
        let mut overload = neither.functions[0].clone();
        overload.signature = "bump(bytes32)".into();
        overload.selector = 9;
        overload.span.start = 500;
        overload.span.end = 600;
        neither.functions.push(overload);
        neither.functions[0].span.start = 300;
        neither.functions[0].span.end = 400;
        assert!(routes(&f, &neither, &env).unwrap().is_empty());
    }

    #[test]
    fn creation_only_reasons_take_the_runtime_tier() {
        let f = with(|v| {
            v["loops"][0]["creation_only"] = json!(true);
            v["features"] = json!([feature("value transfer", 3, "constructor  is payable", true)]);
        });
        let env = envelope(&f, &iface(), &Options::default());
        assert!(env.blocked().is_none());
        assert_eq!(env.ctor_loops.len(), 1);
        assert_data_eq!(
            env.runtime.unwrap().join("\n"),
            str!["value transfer (line 3): constructor  is payable"]
        );
        // A specification keeps them blocking.
        let opts = Options { natspec: true, ..Options::default() };
        assert_data_eq!(
            line(&f, &opts),
            str!["BLOCKED: value transfer (1x, first line 3: constructor  is payable)"]
        );
    }

    #[test]
    fn no_functions() {
        let mut i = iface();
        i.functions.clear();
        let f = with(|v| v["loops"] = json!([]));
        assert_data_eq!(
            Outcome::Blocked(blocked(&f, &i, &Options::default()).unwrap()).line(),
            str!["BLOCKED: no functions (1x, first the contract has no external functions)"]
        );
    }

    fn param(name: &str, ty: &str, words: Value) -> Param {
        serde_json::from_value(json!({"name": name, "abi_type": ty, "words": words})).unwrap()
    }

    #[test]
    fn constructor_words() {
        let ok = ctor_word_params(&[
            param("a", "uint256", json!([{"uint": {"bits": 256}}])),
            param("", "uint8", json!([{"uint": {"bits": 8}}])),
            param("o", "address", json!([{"uint": {"bits": 160}}])),
        ])
        .unwrap();
        let widths: Vec<_> =
            ok.iter().map(|w| format!("{} {} {}", w.name, w.ty, w.width)).collect();
        assert_data_eq!(widths.join(", "), str!["a uint256 256, _ uint8 8, o address 160"]);
        let why = ctor_word_params(&[
            param("s", "string", Value::Null),
            param("xs", "uint256[]", Value::Null),
            param("ys", "uint256[2]", json!([{"uint": {"bits": 256}}, {"uint": {"bits": 256}}])),
            param("t", "(uint256,bool)", json!([{"uint": {"bits": 256}}, "bool"])),
            param("b", "bool", json!(["bool"])),
            param("e", "uint8", json!([{"enum": {"count": 3}}])),
            param("u", "uint256", json!([{"uint": {"bits": 256}}])),
        ])
        .unwrap_err();
        assert_data_eq!(
            why.join("\n"),
            str![[r#"
parameter s of type string: a dynamic constructor argument; the deployment is stated for static word arguments only
parameter xs of type uint256[]: a dynamic constructor argument; the deployment is stated for static word arguments only
parameter ys of type uint256[2]: a static array, not one static word (only uintN and address words are bound for every argument)
parameter t of type (uint256,bool): a struct argument, not one static word (only uintN and address words are bound for every argument)
parameter b of type bool: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); bool, intN and bytesN are not yet
parameter e of type uint8: only uintN and address words are bound for every argument (Verify/Generic/CtorWords.lean, bindArgs_words); enums, contract and function types are not yet
"#]]
        );
    }

    #[test]
    fn constructor_parameters_and_immutables() {
        let mut i = iface();
        i.constructor = Some(
            serde_json::from_value(json!({
                "inputs": [{"name": "a", "abi_type": "uint64", "words": [{"uint": {"bits": 64}}]}],
                "payable": false,
                "natspec": [],
            }))
            .unwrap(),
        );
        let f = with(|v| v["loops"] = json!([]));
        let env = envelope(&f, &i, &Options::default());
        assert!(env.blocked().is_none());
        assert_eq!(constructor_widths(&env), vec![64]);
        i.immutables = vec![
            serde_json::from_value(json!({"id": 3, "name": "owner", "abi_type": "address"}))
                .unwrap(),
        ];
        assert_data_eq!(
            Outcome::Blocked(blocked(&f, &i, &Options::default()).unwrap()).line(),
            str![
                "BLOCKED: constructor parameters (1x, first immutable owner with constructor arguments: the runtime bytes the constructor deploys depend on the arguments, and the statement binds one runtime bytecode)"
            ]
        );
        let ordinary = envelope(&f, &i, &Options::default());
        assert!(ordinary.blocked_for_translation().is_some());
        let linked = envelope_for(&f, &i, &Options::default(), true);
        assert_eq!(linked.blocked(), ordinary.blocked());
        assert!(linked.blocked_for_translation().is_none());
        assert_eq!(constructor_widths(&linked), vec![64]);

        // The lifecycle tier states the creation itself: no word parameters, no widths.
        let env = envelope(&f, &i, &Options { lifecycle: true, ..Options::default() });
        assert!(constructor_widths(&env).is_empty());
    }

    fn scan(hex: &str) -> String {
        match scan_bytecode(hex) {
            Ok(found) => {
                found.iter().map(|(op, pc)| format!("{op}@{pc}")).collect::<Vec<_>>().join(" ")
            }
            Err(e) => e,
        }
    }

    #[test]
    fn bytecode_scan() {
        // test_generic.py BytecodeScan: PUSH20 <placeholder> DELEGATECALL.
        let lib = format!("73__{d}{}{d}__f4", "ab".repeat(17), d = '$');
        assert_data_eq!(scan(&lib), str!["unlinked library@1 DELEGATECALL@21"]);
        assert_data_eq!(scan("6001600201f1"), str!["CALL@5"]);
        // Push data is skipped, INVALID ends the code, the first pc of each opcode is kept.
        assert_data_eq!(scan("61f1f15a5afef1"), str!["GAS@3"]);
        assert_data_eq!(scan("6080604052"), str![]);
        assert_data_eq!(
            scan("6g"),
            str!["the runtime bytecode is not hex: invalid character 'g' at position 1"]
        );
        assert_data_eq!(
            Outcome::Blocked(bytecode_blocked(&lib).unwrap().unwrap()).line(),
            str![
                "BLOCKED: bytecode (1x, first pc 21: the runtime bytecode has DELEGATECALL); unlinked library (1x, first byte 1: the runtime bytecode has an unlinked library placeholder)"
            ]
        );
        assert!(bytecode_blocked("00").unwrap().is_none());
    }

    const NAME: &str = "meter_ca0b7786";
    const CONTRACT: &str = "Meter";

    fn bound() -> String {
        format!(
            "Certified/{NAME}/Source.lean is the front end's AST of {CONTRACT} in Certified/{NAME}/{NAME}.sol (solc 0.8.35)"
        )
    }

    // test_generic.py full_record.
    fn full_record() -> Value {
        json!({
            "final": {"statement": "x"},
            "source_ast": bound(),
            "statuses": {
                "equivalence": "proved", "termination": "proved", "resources": "proved",
                "spec": "none", "source": bound(), "provenance": "clean", "strongest": false,
            },
            "replay": {"closure": 10, "replayed_count": 10, "trusted_count": 0, "unaccounted": []},
            "end_to_end_statement": {"T": "∀ s, P s"},
        })
    }

    fn check(rec: &Value, tier: Tier) -> Strict {
        strict(rec, NAME, CONTRACT, tier, "0.8.35")
    }

    #[test]
    fn strict_source_bound() {
        let s = check(&full_record(), Tier::Compiled);
        assert!(s.holds);
        assert!(s.components["source_bound"]);
        let other_contract = bound().replace("AST of Meter", "AST of Gate");
        let other_file = bound().replace("Source.lean", "Src.lean");
        let cases: [(&str, Option<String>, Option<String>); 6] = [
            ("empty", Some(String::new()), Some(bound())),
            ("unknown", Some("unknown".into()), Some("unknown".into())),
            ("missing", None, None),
            ("other contract", Some(other_contract.clone()), Some(other_contract)),
            ("other file", Some(other_file.clone()), Some(other_file)),
            ("record disagrees", Some(bound()), Some(String::new())),
        ];
        for (label, src, ast) in cases {
            let mut rec = full_record();
            match src {
                Some(s) => rec["statuses"]["source"] = json!(s),
                None => {
                    rec["statuses"].as_object_mut().unwrap().remove("source");
                }
            }
            rec["source_ast"] = json!(ast);
            let s = check(&rec, Tier::Compiled);
            assert!(!s.components["source_bound"], "{label}");
            assert!(!s.holds, "{label}");
        }
    }

    #[test]
    fn strict_tiers() {
        let rec = full_record();
        let s = check(&rec, Tier::Certified);
        assert_data_eq!(
            strict_outcome(NAME, Tier::Certified, &s, "r/record.json").line(),
            str![
                "REJECTED: strict tier: meter_ca0b7786 reached compiled, below the requested tier certified (false: spec, strongest)"
            ]
        );
        assert_data_eq!(
            strict_outcome(NAME, Tier::Compiled, &check(&rec, Tier::Compiled), "r/record.json")
                .line(),
            str!["COMPILED: meter_ca0b7786: the requested tier holds (record r/record.json)"]
        );
        let mut rec = full_record();
        rec["statuses"]["spec"] = json!("proved: by SpecConnect");
        rec["statuses"]["strongest"] = json!(true);
        let s = check(&rec, Tier::Certified);
        assert!(s.holds);
        assert_eq!(reached_tier(&s.components), "certified");
        rec["statuses"]["strongest"] = json!("true");
        assert_eq!(reached_tier(&check(&rec, Tier::Functional).components), "functional");
        // Replay accounting: a trusted constant, a partial replay, an empty closure.
        for (k, v) in [
            ("trusted_count", json!(1)),
            ("replayed_count", json!(9)),
            ("closure", json!(0)),
            ("unaccounted", json!(["c"])),
        ] {
            let mut rec = full_record();
            rec["replay"][k] = v;
            assert!(!check(&rec, Tier::Compiled).components["replay_full"], "{k}");
        }
        let mut rec = full_record();
        rec["statuses"]["equivalence"] = json!("open");
        assert_eq!(reached_tier(&check(&rec, Tier::Compiled).components), "none");
    }

    #[test]
    fn record_fields() {
        let rec = full_record();
        let s = check(&rec, Tier::Certified);
        assert_data_eq!(
            serde_json::to_string(&strict_record_fields(&rec, Tier::Certified, &s)).unwrap(),
            str![[
                r#"{"final":{"statement":"x"},"published_statement":{"T":"∀ s, P s"},"strict":{"components":{"equivalence":true,"provenance_clean":true,"published_statement":true,"replay_full":true,"resources":true,"source_bound":true,"spec":false,"strongest":false,"termination":true},"holds":false,"tier":"certified"},"tier_reached":"compiled"}"#
            ]]
        );
        let inputs = RunInputs {
            name: NAME.into(),
            tier: Tier::Compiled,
            source: "/w/Meter.sol".into(),
            source_sha256: "ab".into(),
            natspec: false,
            invariants: None,
            options: ["-Ogas", "--evm-version", "osaka"].map(String::from).into(),
            solc: ("0.8.35".into(), "/opt/solc".into(), "cd".into()),
        };
        assert_data_eq!(
            serde_json::to_string(&generic_record_fields(&inputs)).unwrap(),
            str![[
                r#"{"invariants":{"file":null,"sha256":null},"options":["-Ogas","--evm-version","osaka"],"requested_tier":"compiled","schema":"solar-certify-generic/1","solc":{"path":"/opt/solc","sha256":"cd","version":"0.8.35"},"source":{"file":"/w/Meter.sol","sha256":"ab"},"spec":{"kind":"none","sha256":null}}"#
            ]]
        );
    }

    /// The record states the options the run compiled with, not the defaults.
    #[test]
    fn the_record_states_the_options_used() {
        let inputs = RunInputs {
            name: NAME.into(),
            tier: Tier::Compiled,
            source: "/w/Meter.sol".into(),
            source_sha256: "ab".into(),
            natspec: false,
            invariants: None,
            options: ["-Osize", "--evm-version", "prague"].map(String::from).into(),
            solc: ("0.8.35".into(), "/opt/solc".into(), "cd".into()),
        };
        assert_data_eq!(
            serde_json::to_string(&generic_record_fields(&inputs)["options"]).unwrap(),
            str![[r#"["-Osize","--evm-version","prague"]"#]]
        );
    }

    // test_any_caller.py.
    const SENDER_CORE: &str = r#"{ functions := [{ name := "who", body := SolidCore.Solidity.Source.Stmt.block [SolidCore.Solidity.Source.Stmt.returnValues [SolidCore.Solidity.Source.Expr.caller]] }] }"#;
    const PLAIN_CORE: &str = r#"{ functions := [{ name := "num", body := SolidCore.Solidity.Source.Stmt.block [SolidCore.Solidity.Source.Stmt.returnValues [SolidCore.Solidity.Source.Expr.word 7]] }] }"#;
    const DIFFER: &str = "trees differ: source (Tree.halt true [OByte.byteOf (WExpr.caller) 0]) MIR (Tree.halt true [OByte.byteOf (WExpr.lit 8192) 0])";

    fn probe(core: &str, sym: &[(&str, &str)]) -> BTreeMap<String, String> {
        let mut res = BTreeMap::from([("core".to_string(), core.to_string())]);
        for (sig, v) in sym {
            res.insert(format!("fn {sig}"), "agree".into());
            res.insert(format!("sym fn {sig}"), (*v).into());
        }
        res
    }

    fn sigs(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn caller_routes() {
        let r = caller_route(&probe(SENDER_CORE, &[("who()", "agree")]), &sigs(&["who()"]));
        assert_eq!(r, (Caller::Any, vec![]));
        // No msg.sender: the fixed route, whatever the check for every caller says.
        let r = caller_route(
            &probe(PLAIN_CORE, &[("num()", "source tree undefined (erasure)")]),
            &sigs(&["num()"]),
        );
        assert_eq!(r, (Caller::Fixed, vec![]));
        // A constant sender: refused by name.
        let (c, reasons) =
            caller_route(&probe(SENDER_CORE, &[("who()", DIFFER)]), &sigs(&["who()"]));
        assert_eq!(c, Caller::Fixed);
        assert_data_eq!(
            Outcome::Blocked(group(&reasons)).line(),
            str![
                "BLOCKED: msg.sender (1x, first who(): who(): the generic check for every caller refuses it (trees differ: source (Tree.halt true [OByte.byteOf (WExpr.caller) 0]) MIR (Tree.halt true [OByte.byteOf (WExpr.lit 8192) 0])); a contract that reads msg.sender needs the check for every caller)"
            ]
        );
        // Only the refused function is named.
        let (_, reasons) = caller_route(
            &probe(SENDER_CORE, &[("who()", DIFFER), ("num()", "agree")]),
            &sigs(&["who()", "num()"]),
        );
        assert_eq!(reasons.iter().map(|r| r.location.as_str()).collect::<Vec<_>>(), ["who()"]);
        // No verdict: refused, never assumed.
        let mut res = probe(SENDER_CORE, &[]);
        res.insert("fn who()".into(), "agree".into());
        let (_, reasons) = caller_route(&res, &sigs(&["who()"]));
        assert!(reasons[0].detail.contains("(no verdict)"));
        // The short spelling, and names that are not msg.sender.
        let short = SENDER_CORE.replace("SolidCore.Solidity.Source.Expr.caller", "Expr.caller");
        assert!(reads_sender(&short));
        let field = PLAIN_CORE
            .replace(r#"name := "num""#, r#"name := "caller", caller := 1, Foo.Expr.callerX := 2"#);
        assert!(!reads_sender(&field));
        assert!(!reads_sender("Foo.Expr.caller"));
        assert!(!reads_sender("XSolidCore.Solidity.Source.Expr.caller"));
        assert_eq!(
            caller_route(&probe(&field, &[("num()", DIFFER)]), &sigs(&["num()"])).0,
            Caller::Fixed
        );
    }

    #[test]
    fn decided_routes() {
        let agree = probe(SENDER_CORE, &[("who()", "agree")]);
        let s = sigs(&["who()"]);
        let note = |res: &BTreeMap<String, String>, inputs, ctx: Result<String, String>| {
            let d = decide_route(res, &s, inputs, || ctx);
            format!("{:?} {:?} {} {}", d.caller, d.any_gas, d.reasons.len(), d.note)
        };
        let w = RouteInputs { witness: true, ..RouteInputs::default() };
        let gaps = Err("the checker with contexts leaves blocks [3] unchecked".to_string());
        let lines = [
            note(&agree, w, Ok("200".into())),
            note(&agree, w, gaps),
            note(&agree, RouteInputs::default(), Ok("1".into())),
            note(&agree, RouteInputs { probe_refused: true, ..w }, Ok("1".into())),
            note(&agree, RouteInputs { ctor: true, ..w }, Ok("1".into())),
            note(&agree, RouteInputs { runtime: true, ..w }, Ok("1".into())),
            note(&probe(SENDER_CORE, &[("who()", DIFFER)]), w, Ok("1".into())),
            note(&probe(PLAIN_CORE, &[("who()", DIFFER)]), w, Ok("1".into())),
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
Any Some("200") 0 caller route: any (gas bound of the checker with contexts: 200)
Fixed None 0 caller route: the fixed caller 0x2000 (the checker with contexts leaves blocks [3] unchecked)
Fixed None 0 caller route: the fixed caller 0x2000 (no specification, so no published Expected statement to add it to)
Fixed None 0 caller route: the fixed caller 0x2000 (the probe refused)
Fixed None 0 caller route: the fixed caller 0x2000 (constructor arguments are stated on the fixed caller)
Fixed None 0 caller route: the fixed caller 0x2000 (runtime-only tier: the constructor is neither run nor certified; SolidCore's runtime dispatcher, Generic.Loop.solidCoreRuntime, runs calls from it, from any storage; deployment outside the statement)
Fixed None 1 caller route: BLOCKED (msg.sender)
Fixed None 0 caller route: the fixed caller 0x2000 (the check for every caller refuses it)
"#]]
        );
    }

    #[test]
    fn defer_only_direct_self_calls() {
        let single = with(|v| {
            v["loops"] = json!([]);
            v["features"] = json!([]);
            v["recursion"] = json!([
                {"functions": ["C.run"], "decreases": null, "span": span(8)},
            ]);
        });
        let env = envelope(&single, &iface(), &Options::default());
        assert_data_eq!(
            Outcome::Blocked(env.blocked().unwrap()).line(),
            str![
                "BLOCKED: recursion (1x, first line 8: unsupported: run can call itself (no @custom:decreases measure for its recursive call sites))"
            ]
        );
        assert_eq!(env.blocked_for_translation(), None);

        let mixed = with(|v| {
            v["loops"] = json!([]);
            v["features"] = json!([feature("recursion", 11, "indirect", false)]);
            v["recursion"] = json!([
                {"functions": ["C.run"], "decreases": null, "span": span(8)},
                {"functions": ["C.g", "C.h"], "decreases": null, "span": span(9)},
            ]);
        });
        let env = envelope(&mixed, &iface(), &Options::default());
        assert_data_eq!(
            Outcome::Blocked(env.blocked_for_translation().unwrap()).line(),
            str![
                "BLOCKED: recursion (2x, first line 9: unsupported: g and h can call each other (only one function calling itself, with @custom:decreases, has cut points))"
            ]
        );
    }
}
