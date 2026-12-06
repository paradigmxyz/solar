//! The source's loops, recursion and the features outside the certified subset, from solar's
//! front end (replacing the driver's walks of solc's AST).
//!
//! A loop names another loop by its index in its contract's [`SourceFacts::loops`]: its
//! [`SourceLoop::parent`], and the loop a `loop_leaves` or `loop_candidate` is about
//! ([`check_loop_ref`]). [`SourceFacts::validate`] checks what one document states of its loops,
//! and the decoder refuses a `source_facts` it does not hold for. [`v2_1`] reads the shape of
//! versions 2.0 and 2.1.

use crate::{
    Int,
    interface::{Function, Interface, Span},
};
use serde::{Deserialize, Serialize};

/// The kind of a loop statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum LoopKind {
    For,
    While,
    DoWhile,
}

/// A bound of a counted loop.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Bound {
    /// A literal.
    Literal(Int),
    /// The function's parameter with this index.
    Arg(u32),
    /// The storage word at this slot.
    Slot(Int),
    /// Anything else, in words.
    Other(String),
}

/// How a counted loop's counter steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum Step {
    /// `++` or `+= 1`.
    Increment,
    /// `--` or `-= 1`.
    Decrement,
}

/// The comparison that ends a counted loop, as `counter OP limit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum Cmp {
    Lt,
    Le,
    Ne,
    Gt,
    Ge,
}

/// A loop's counter, when it is a counted loop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Counter {
    /// The counter's name.
    pub var: String,
    /// Its width in bits.
    pub bits: u16,
    /// Its initial value.
    pub init: Bound,
    /// How it steps.
    pub step: Step,
    /// The comparison that keeps the loop running.
    pub cmp: Cmp,
    /// The limit it is compared with.
    pub limit: Bound,
    /// Whether the step is checked arithmetic (outside `unchecked`).
    pub checked: bool,
}

/// How a loop's own source leaves an iteration early, or the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ExitKind {
    /// `break`: out of the loop.
    Break,
    /// `continue`: on to the loop's next iteration.
    Continue,
    /// `return`: out of the function, and every loop around it.
    Return,
    /// `revert(...)` or `revert E(...)`: out of the call.
    Revert,
    /// `require(...)`: out of the call when its condition is false.
    Require,
    /// `assert(...)`: out of the call, with a panic, when its condition is false.
    Assert,
}

/// A statement or call that leaves a loop's iteration early, or the loop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopExit {
    /// What it is.
    pub kind: ExitKind,
    /// Where it is: the statement, or the call for `require`, `assert` and `revert(...)`.
    pub span: Span,
}

/// A loop statement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceLoop {
    /// The function, modifier or constructor it is in (`Contract.f`).
    pub function: String,
    /// Its kind.
    pub kind: LoopKind,
    /// Where it is.
    pub span: Span,
    /// How many loops enclose it.
    pub depth: u32,
    /// The innermost loop that encloses it, by its index in the same [`SourceFacts::loops`];
    /// `null` at depth 0. The parent is a loop of the same function listed before it, one level
    /// shallower, whose span holds this one's.
    pub parent: Option<u32>,
    /// Whether only creation runs it (constructor, a modifier on it, an internal function only
    /// it calls, or a state variable's initializer).
    pub creation_only: bool,
    /// Its counter, when it is a counted `for` loop.
    pub counter: Option<Counter>,
    /// Its trip count, when every bound is a literal.
    pub trip_count: Option<Int>,
    /// What its body contains that matters to the loop routes (`break`, `continue`,
    /// `return`, `revert`, `require`, `assert`, `log`, `delete`, `mapping write`...).
    pub body: Vec<String>,
    /// Where its own source (its condition, body and update) leaves an iteration early or the
    /// loop, in source order: every `break` and `continue` that belongs to this loop (not those
    /// of a loop nested in it, which leave only that one), and every `return`, `revert`,
    /// `require` and `assert`, nested loops included, since each of those leaves this loop too.
    /// Calls are not followed: an exit in a function the loop calls is not listed. Each starts
    /// after the one before, inside the loop's span.
    pub exits: Vec<LoopExit>,
    /// Its `@custom:invariant` annotations.
    pub invariants: Vec<String>,
}

/// A cycle of internal calls or modifier invocations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Recursion {
    /// The functions on the cycle, from the first reached.
    pub functions: Vec<String>,
    /// The `@custom:decreases` measure, if the first declares one.
    pub decreases: Option<String>,
    /// Where the cycle's first call is.
    pub span: Span,
}

/// A construct outside the certified subset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Feature {
    /// The feature, as the driver's `BLOCKED` line names it (`external call`,
    /// `contract creation`, `inline assembly`, `value transfer`, `loop`, `recursion`,
    /// `import`, `account read`...).
    pub feature: String,
    /// Where it is.
    pub span: Span,
    /// What exactly, in words.
    pub detail: String,
    /// Whether only creation reaches it.
    pub creation_only: bool,
}

/// The source's loops, recursion and features outside the certified subset, for one contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceFacts {
    /// The contract.
    pub contract: String,
    /// Its loops and those of the code it inlines.
    pub loops: Vec<SourceLoop>,
    /// Its recursion.
    pub recursion: Vec<Recursion>,
    /// Every feature outside the subset, in source order.
    pub features: Vec<Feature>,
}

impl SourceFacts {
    /// Checks what the document states of its loops, and returns every way it does not hold:
    /// each loop's span and each exit's is not empty, its exits are in source order inside its
    /// span, and its parent is `null` exactly at depth 0, else an earlier loop of the same
    /// function, one level shallower, whose span holds this loop's.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for (i, l) in self.loops.iter().enumerate() {
            let mut bad = |why: String| errors.push(format!("loop {i} ({}): {why}", l.function));
            if l.span.end <= l.span.start {
                bad(format!("its span {} is empty", show(&l.span)));
            }
            match (l.depth, l.parent) {
                (0, None) => {}
                (0, Some(p)) => bad(format!("at depth 0 it has a parent, loop {p}")),
                (d, None) => bad(format!("at depth {d} it has no parent")),
                (d, Some(p)) => match self.loops.get(p as usize) {
                    Some(_) if p as usize >= i => {
                        bad(format!("its parent, loop {p}, is not listed before it"))
                    }
                    None => bad(format!("its parent, loop {p}, is not a loop of the document")),
                    Some(q) => {
                        if q.function != l.function {
                            bad(format!("its parent, loop {p}, is in {}", q.function));
                        }
                        if q.depth.checked_add(1) != Some(d) {
                            bad(format!(
                                "its parent, loop {p}, is at depth {}, not {}",
                                q.depth,
                                d - 1
                            ));
                        }
                        if !holds(&q.span, &l.span) {
                            bad(format!(
                                "its parent, loop {p}, at {}, does not hold it",
                                show(&q.span)
                            ));
                        }
                    }
                },
            }
            for (k, e) in l.exits.iter().enumerate() {
                if e.span.end <= e.span.start {
                    bad(format!("exit {k}'s span {} is empty", show(&e.span)));
                }
                if !holds(&l.span, &e.span) {
                    bad(format!("exit {k}, at {}, is outside the loop", show(&e.span)));
                }
                if let Some(before) = k.checked_sub(1).map(|j| &l.exits[j])
                    && e.span.start <= before.span.start
                {
                    bad(format!(
                        "exit {k}, at {}, does not start after exit {}, at {}: exits are in source order",
                        show(&e.span),
                        k - 1,
                        show(&before.span)
                    ));
                }
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors) }
    }
}

/// The external function of `iface` that holds the loop `l`: the one of its name declared in its
/// contract (`l.function` is `Declaring.f`) whose definition's span holds the loop's, or `None`
/// for a loop in a modifier, a constructor, an internal function or an overridden definition. The
/// facts name a loop's function without its signature, so the interface's declaring contract and
/// span are what tell overloads apart and give the loop's selector.
pub fn loop_owner<'a>(iface: &'a Interface, l: &SourceLoop) -> Option<&'a Function> {
    let (contract, name) = l.function.rsplit_once('.').unwrap_or(("", &l.function));
    iface
        .functions
        .iter()
        .find(|f| f.name == name && f.declared_in == contract && holds(&f.span, &l.span))
}

/// The label a route, a `loop_leaves` or a `loop_candidate` gives the loop `l`'s function: the
/// interface's contract and the function's name (`Contract.f`, as the request's routes name it),
/// whichever base declares it; the source facts name it by its declaring contract.
pub fn loop_label(iface: &Interface, l: &SourceLoop) -> String {
    let name = l.function.rsplit_once('.').map_or(l.function.as_str(), |(_, n)| n);
    format!("{}.{name}", iface.contract)
}

/// Refuses `facts` and `iface` of two contracts: a loop's index, label and owner mean something
/// only against the interface of the contract whose source facts list it.
pub fn same_contract(facts: &SourceFacts, iface: &Interface) -> Result<(), String> {
    if facts.contract == iface.contract {
        return Ok(());
    }
    Err(format!(
        "the source facts are {}'s and the interface {}'s: they describe two contracts",
        facts.contract, iface.contract
    ))
}

/// The loop `index` names in `facts` ([`SourceFacts::loops`]), checked against the contract's
/// `iface`, which must be the same contract's ([`same_contract`]): when `function` is given it is the loop's label ([`loop_label`]), and when `selector`
/// is given the loop is in the external function of that selector ([`loop_owner`]), which tells
/// apart overloads that share a label. The check of a `loop_leaves`' or `loop_candidate`'s `loop`
/// against its contract's `source_facts` and `interface`.
pub fn check_loop_ref<'a>(
    facts: &'a SourceFacts,
    iface: &Interface,
    function: Option<&str>,
    selector: Option<u32>,
    index: u32,
) -> Result<&'a SourceLoop, String> {
    same_contract(facts, iface)?;
    let Some(l) = facts.loops.get(index as usize) else {
        return Err(format!(
            "loop {index} is not a loop of {}'s source_facts, which lists {}",
            facts.contract,
            facts.loops.len()
        ));
    };
    let label = loop_label(iface, l);
    if let Some(f) = function
        && label != f
    {
        return Err(format!(
            "loop {index} of {}'s source_facts is in {label} (declared as {}), not {f}",
            facts.contract, l.function
        ));
    }
    if let Some(sel) = selector {
        match loop_owner(iface, l) {
            Some(owner) if owner.selector == sel => {}
            Some(owner) => {
                return Err(format!(
                    "loop {index} of {}'s source_facts is in {} ({:#010x}), not {sel:#010x}",
                    facts.contract, owner.signature, owner.selector
                ));
            }
            None => {
                return Err(format!(
                    "loop {index} of {}'s source_facts is in {}, which no external function of selector {sel:#010x} holds",
                    facts.contract, l.function
                ));
            }
        }
    }
    Ok(l)
}

/// Whether `outer` holds `inner`: the same file, and `inner`'s bytes inside `outer`'s.
fn holds(outer: &Span, inner: &Span) -> bool {
    outer.file == inner.file && outer.start <= inner.start && inner.end <= outer.end
}

/// A span as `file:start..end`.
fn show(span: &Span) -> String {
    format!("{}:{}..{}", span.file, span.start, span.end)
}

/// solc's compact AST of a source, from the pinned solc.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SolcAst {
    /// The source.
    pub source: crate::manifest::SourceFile,
    /// The solc that wrote it, as the pins name it.
    pub solc: crate::pins::SolcPin,
    /// solc's `--ast-compact-json` output for the source, as solc wrote it.
    #[serde(deserialize_with = "crate::strict::value")]
    pub ast: serde_json::Value,
}

/// The shape of `source_facts` at versions 2.0 and 2.1, which name neither a loop's parent nor its
/// exits.
pub mod v2_1 {
    use super::{Counter, Feature, LoopKind, Recursion};
    use crate::interface::Span;
    use serde::{Deserialize, Serialize};

    /// `SourceLoop` at 2.1: without `parent` and `exits`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct SourceLoop {
        pub function: String,
        pub kind: LoopKind,
        pub span: Span,
        pub depth: u32,
        pub creation_only: bool,
        pub counter: Option<Counter>,
        pub trip_count: Option<crate::Int>,
        pub body: Vec<String>,
        pub invariants: Vec<String>,
    }

    /// `SourceFacts` at 2.1.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct SourceFacts {
        pub contract: String,
        pub loops: Vec<SourceLoop>,
        pub recursion: Vec<Recursion>,
        pub features: Vec<Feature>,
    }

    /// The document as the current version states it: one without loops is the same document;
    /// one with loops is refused, since 2.1 names no loop's exits, which only the source holds.
    pub fn upgrade(old: SourceFacts) -> Result<super::SourceFacts, String> {
        if !old.loops.is_empty() {
            return Err(format!(
                "{} lists {} loops, and names neither a loop's parent nor its exits; export the source facts again",
                old.contract,
                old.loops.len()
            ));
        }
        let SourceFacts { contract, loops: _, recursion, features } = old;
        Ok(super::SourceFacts { contract, loops: vec![], recursion, features })
    }
}
