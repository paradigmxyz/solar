//! What each SSA term at every loop head denotes (solar-verify's `--emit-loop-heads`).

use crate::{Int, Sha256, interface::Span};
use serde::{Deserialize, Serialize};

/// A term at a loop head: an SSA symbol, or an SMT-LIB term when it is not one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum HeadTerm {
    /// The SSA symbol (`count@7`).
    Ssa(String),
    /// An SMT-LIB term, compared as text only.
    Term(String),
}

/// What a loop variable is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[allow(missing_docs)]
pub enum VarKind {
    Storage,
    Transient,
    Ghost,
    Model,
    Param,
    Return,
    Local,
}

/// A variable at a loop head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HeadVar {
    /// Its name.
    pub name: String,
    /// What it is.
    pub kind: VarKind,
    /// Whether the loop's verification havocs it.
    pub havocked: bool,
    /// Its SMT sort (`Int`...).
    pub sort: String,
    /// Its term at the head.
    pub head: HeadTerm,
    /// Its term on entry.
    pub entry: HeadTerm,
    /// Its length at the head, for an array.
    pub head_length: Option<HeadTerm>,
    /// Its length on entry, for an array.
    pub entry_length: Option<HeadTerm>,
    /// Its slot, for a storage variable.
    pub slot: Option<Int>,
    /// Its byte offset in the slot, for a storage variable.
    pub offset: Option<u32>,
    /// Its storage type, for a storage variable.
    #[serde(rename = "type")]
    pub ty: Option<String>,
}

/// One loop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Loop {
    /// Where the loop is.
    pub span: Span,
    /// Its occurrence among loops at that position (after inlining).
    pub occurrence: u32,
    /// Its variables.
    pub vars: Vec<HeadVar>,
}

/// One function's loops.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FunctionHeads {
    /// `Contract.function`.
    pub function: String,
    /// Its verification status.
    pub status: String,
    /// Its loops.
    pub loops: Vec<Loop>,
    /// What failed to verify, if anything.
    pub failures: Vec<String>,
}

/// The options the manifest was built with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct HeadOptions {
    pub strict: bool,
    pub infer: bool,
    pub infer_absint: bool,
    pub infer_bound_measures: bool,
    pub only: Option<String>,
    pub dry_run: bool,
}

/// What each SSA term at every loop head denotes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoopHeads {
    /// The source.
    pub source: crate::manifest::SourceFile,
    /// The compiler version the manifest's storage layout is from.
    pub compiler: String,
    /// The options.
    pub options: HeadOptions,
    /// Every function with its loops.
    pub functions: Vec<FunctionHeads>,
    /// The digest of the solar-verify binary that wrote it, when it knows it.
    pub exporter_sha256: Option<Sha256>,
}
