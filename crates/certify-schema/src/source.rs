//! The source's loops, recursion and the features outside the certified subset, from solar's
//! front end (replacing the driver's walks of solc's AST).

use crate::{Int, interface::Span};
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
