//! Specifications applied to a pinned source tree: only NatSpec lines are added in front of the
//! targets a spec file names.

use crate::{Sha256, manifest::SourceFile};
use serde::{Deserialize, Serialize};

/// What a spec file's section targets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Target {
    /// `== contract C`.
    Contract {
        /// The contract.
        contract: String,
    },
    /// `== function C.f[(types)]`.
    Function {
        /// The contract.
        contract: String,
        /// The function.
        function: String,
        /// Its parameter types, when the section names them.
        params: Option<Vec<String>>,
    },
    /// `== statement C.f[(types)] /regex/[#n]`.
    Statement {
        /// The contract.
        contract: String,
        /// The function.
        function: String,
        /// Its parameter types, when the section names them.
        params: Option<Vec<String>>,
        /// The regular expression the statement matches.
        regex: String,
        /// Which match, 1-based, when the section names one.
        nth: Option<u32>,
    },
}

/// One section applied: its target, where it matched (exactly one place) and the lines added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Application {
    /// The spec file, as `SpecApplication::specs` names it.
    pub spec: String,
    /// The section's 1-based line in it.
    pub spec_line: u32,
    /// The target.
    pub target: Target,
    /// The source file it matched, relative to the tree.
    pub file: String,
    /// The 1-based line, in the original file, the lines were added in front of.
    pub line: u32,
    /// The NatSpec lines added, `@define` shorthands expanded, without the `///` prefix.
    pub tags: Vec<String>,
}

/// A source tree with specifications applied (`solar-certify spec-apply`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpecApplication {
    /// Every file of the original tree, relative to it, with its digest.
    pub sources: Vec<SourceFile>,
    /// The digest of the original tree: `manifest::closure_sha256` of `sources` with no
    /// remappings.
    pub sources_sha256: Sha256,
    /// The spec files, with their digests.
    pub specs: Vec<SourceFile>,
    /// Every file of the applied tree, relative to it, with its digest.
    pub outputs: Vec<SourceFile>,
    /// The digest of the applied tree, as `sources_sha256`.
    pub outputs_sha256: Sha256,
    /// Every section applied, in spec order.
    pub applications: Vec<Application>,
    /// Whether the applied tree differs from the original only by added `///` lines, as checked
    /// byte for byte.
    pub only_natspec_added: bool,
}
