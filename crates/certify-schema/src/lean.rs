//! What Lean reports back to the driver: the theorems of a generated module it checked, and the
//! kernel replay of a published theorem's closure.

use crate::Sha256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What became of one theorem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum TheoremStatus {
    /// The kernel accepted it, within the allowed axioms.
    Checked,
    /// It did not check.
    Failed,
    /// It was not attempted, for the reason given (outside the fragment).
    Refused,
    /// The kernel refuted it: a counterexample was checked.
    Refuted,
}

/// A Lean error position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LeanError {
    /// The file.
    pub file: String,
    /// The 1-based line.
    pub line: u32,
    /// The 0-based column.
    pub column: u32,
    /// The message.
    pub message: String,
}

/// One theorem's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TheoremResult {
    /// Its full name.
    pub name: String,
    /// What became of it.
    pub status: TheoremStatus,
    /// The axioms it depends on, sorted.
    pub axioms: Vec<String>,
    /// Its statement, pretty-printed, when it checked.
    pub statement: Option<String>,
    /// Why it was refused, failed or refuted.
    pub why: Option<String>,
    /// Where it failed.
    pub error: Option<LeanError>,
    /// The class of a refusal or failure, for comparing negative controls.
    pub class: Option<String>,
}

/// What Lean checked of one generated module (the `#certify` command's report).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LeanReport {
    /// The module.
    pub module: String,
    /// What wrote the report (`#certify`, `check_final`...).
    pub tool: String,
    /// Each theorem, in declaration order.
    pub theorems: Vec<TheoremResult>,
    /// Probe results the tool documents, by name; the driver records them as they are.
    #[serde(deserialize_with = "crate::strict::value_map")]
    pub probes: BTreeMap<String, serde_json::Value>,
}

/// One shard of a kernel replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ReplayShard {
    pub shard: u32,
    pub of: u32,
    pub proofs_checked: u64,
    pub proofs_sha256: Sha256,
    pub out_sha256: Sha256,
    pub exit: i32,
}

/// The checker that replayed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ReplayChecker {
    pub path: String,
    pub sha256: Sha256,
    pub tool: String,
    pub tool_sha256: Sha256,
    pub run: String,
    pub exit: i32,
}

/// The kernel replay of a theorem's whole constant closure, from an empty environment
/// (`replay_closure.lean`), accounted for across its shards: the record's `replay`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ReplayReceipt {
    /// The closure's size, in constants.
    pub closure: u64,
    /// The constants replayed; equal to `closure`.
    pub replayed_count: u64,
    /// The constants trusted without replay; always 0.
    pub trusted_count: u64,
    /// Those constants, by name; always empty.
    #[serde(deserialize_with = "crate::strict::map")]
    pub trusted: BTreeMap<String, String>,
    /// Constants no shard accounted for; always empty.
    pub unaccounted: Vec<String>,
    /// `constants`.
    pub unit: String,
    /// The theorem.
    pub theorem: String,
    /// The statement it must have.
    pub statement: String,
    /// The SHA-256 of the closure's plan.
    pub closure_sha256: Sha256,
    /// The closure's constants by kind.
    #[serde(deserialize_with = "crate::strict::map")]
    pub kinds: BTreeMap<String, u64>,
    /// The theorem proofs checked across all shards.
    pub theorem_proofs: u64,
    /// The closure's axioms, sorted.
    pub axioms: Vec<String>,
    /// The axioms allowed.
    pub axioms_allowed: Vec<String>,
    /// Whether `sorryAx` is in the closure.
    pub sorry_present: bool,
    /// Every constant and its kind.
    pub constants: Vec<(String, String)>,
    /// Each shard.
    pub shards: Vec<ReplayShard>,
    /// The checker.
    pub checker: ReplayChecker,
    /// The toolchain directory.
    pub toolchain: String,
}
