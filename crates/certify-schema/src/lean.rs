//! What Lean reports back to the driver: the theorems of a generated module it checked, and the
//! kernel replay of a published theorem's closure. [`v2_3`] reads the shapes of versions 2.0 to
//! 2.3, which name no non-vacuity companion and no capability, and whose replay binds no
//! statement digest.

use crate::Sha256;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The capability a report names when the tool that wrote it checks each headline theorem's
/// non-vacuity companion with it (`check_final`'s).
pub const NONVACUITY: &str = "nonvacuity";

/// The classes version 2.4 adds (solidity-lean `Certify/Class.lean`): a headline theorem without
/// its non-vacuity companion, and a companion that does not check.
pub const NONVACUITY_CLASSES: [&str; 2] = ["nonvacuity_missing", "nonvacuity_failed"];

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
    /// The full name of the headline theorem this result is the non-vacuity companion of
    /// (`Certified.NAME.Final.final` on `Certified.NAME.Final.satisfiable`), or `null` when it
    /// is no companion.
    pub companion_of: Option<String>,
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
    /// What the tool checks beyond the theorems' own statements ([`NONVACUITY`]: each headline
    /// theorem's companion), each once; an open list, carried as written, empty when none.
    pub capabilities: Vec<String>,
}

impl LeanReport {
    /// Whether the report's companions and capabilities hold: every `companion_of` names a
    /// theorem of the report that is no companion itself, no headline theorem has two companions,
    /// and no capability is listed twice. Returns every reason it does not.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut why = Vec::new();
        let mut capabilities = BTreeSet::new();
        for c in &self.capabilities {
            if !capabilities.insert(c.as_str()) {
                why.push(format!("capability {c} is listed twice"));
            }
        }
        let mut companions: BTreeMap<&str, &str> = BTreeMap::new();
        for t in &self.theorems {
            let Some(headline) = &t.companion_of else { continue };
            match self.theorems.iter().find(|h| h.name == *headline) {
                None => why.push(format!(
                    "{} is the companion of {headline}, which the report does not hold",
                    t.name
                )),
                Some(h) if h.companion_of.is_some() => why.push(format!(
                    "{} is the companion of {headline}, which is itself a companion",
                    t.name
                )),
                Some(_) => {}
            }
            if let Some(first) = companions.insert(headline, &t.name) {
                why.push(format!("{headline} has two companions, {first} and {}", t.name));
            }
        }
        if why.is_empty() { Ok(()) } else { Err(why) }
    }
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
    /// The SHA-256 of the canonical printing of `statement`'s value, as Lean's statement dump
    /// prints it: what binds the replay to the statement the run checked. Always written, and
    /// required at the current version, whose reader refuses `null`; only a receipt read from a
    /// version before it, which bound no digest, holds `null`.
    pub statement_sha256: Option<Sha256>,
    /// The full name of `theorem`'s non-vacuity companion when the replay covered it together
    /// with `theorem`, or `null` when it covered `theorem` alone.
    pub companion: Option<String>,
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

/// The `lean_report` and `replay_receipt` shapes of versions 2.0 to 2.3, which name no
/// non-vacuity companion and no capability, and their reading as the current ones.
pub mod v2_3 {
    use super::{LeanError, NONVACUITY_CLASSES, ReplayChecker, ReplayShard, TheoremStatus};
    use crate::Sha256;
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;

    /// `TheoremResult` at 2.3: without `companion_of`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct TheoremResult {
        pub name: String,
        pub status: TheoremStatus,
        pub axioms: Vec<String>,
        pub statement: Option<String>,
        pub why: Option<String>,
        pub error: Option<LeanError>,
        pub class: Option<String>,
    }

    /// `LeanReport` at 2.3: without `capabilities`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct LeanReport {
        pub module: String,
        pub tool: String,
        pub theorems: Vec<TheoremResult>,
        #[serde(deserialize_with = "crate::strict::value_map")]
        pub probes: BTreeMap<String, serde_json::Value>,
    }

    /// `ReplayReceipt` at 2.3: without `statement_sha256` and `companion`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct ReplayReceipt {
        pub closure: u64,
        pub replayed_count: u64,
        pub trusted_count: u64,
        #[serde(deserialize_with = "crate::strict::map")]
        pub trusted: BTreeMap<String, String>,
        pub unaccounted: Vec<String>,
        pub unit: String,
        pub theorem: String,
        pub statement: String,
        pub closure_sha256: Sha256,
        #[serde(deserialize_with = "crate::strict::map")]
        pub kinds: BTreeMap<String, u64>,
        pub theorem_proofs: u64,
        pub axioms: Vec<String>,
        pub axioms_allowed: Vec<String>,
        pub sorry_present: bool,
        pub constants: Vec<(String, String)>,
        pub shards: Vec<ReplayShard>,
        pub checker: ReplayChecker,
        pub toolchain: String,
    }

    /// The report as the current version states it, with no companion and no capability; one
    /// with a class 2.4 adds ([`NONVACUITY_CLASSES`]) is refused, with why.
    pub fn upgrade_report(old: LeanReport) -> Result<super::LeanReport, String> {
        let LeanReport { module, tool, theorems, probes } = old;
        let theorems = theorems
            .into_iter()
            .map(|t| {
                let TheoremResult { name, status, axioms, statement, why, error, class } = t;
                if let Some(c) = class.as_deref().filter(|c| NONVACUITY_CLASSES.contains(c)) {
                    return Err(format!("{name} has the class {c}, which version 2.4 adds"));
                }
                Ok(super::TheoremResult {
                    name,
                    status,
                    axioms,
                    statement,
                    why,
                    error,
                    class,
                    companion_of: None,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(super::LeanReport { module, tool, theorems, probes, capabilities: vec![] })
    }

    /// The receipt as the current version states it: a replay of the theorem alone, binding no
    /// statement digest.
    pub fn upgrade_receipt(old: ReplayReceipt) -> super::ReplayReceipt {
        let ReplayReceipt {
            closure,
            replayed_count,
            trusted_count,
            trusted,
            unaccounted,
            unit,
            theorem,
            statement,
            closure_sha256,
            kinds,
            theorem_proofs,
            axioms,
            axioms_allowed,
            sorry_present,
            constants,
            shards,
            checker,
            toolchain,
        } = old;
        super::ReplayReceipt {
            closure,
            replayed_count,
            trusted_count,
            trusted,
            unaccounted,
            unit,
            theorem,
            statement,
            statement_sha256: None,
            companion: None,
            closure_sha256,
            kinds,
            theorem_proofs,
            axioms,
            axioms_allowed,
            sorry_present,
            constants,
            shards,
            checker,
            toolchain,
        }
    }

    /// The receipt in this shape, which [`upgrade_receipt`] reads back as it is: refused, with
    /// why, when it binds a statement digest or names a companion, which this shape cannot state.
    pub fn downgrade_receipt(new: super::ReplayReceipt) -> Result<ReplayReceipt, String> {
        let super::ReplayReceipt {
            closure,
            replayed_count,
            trusted_count,
            trusted,
            unaccounted,
            unit,
            theorem,
            statement,
            statement_sha256,
            companion,
            closure_sha256,
            kinds,
            theorem_proofs,
            axioms,
            axioms_allowed,
            sorry_present,
            constants,
            shards,
            checker,
            toolchain,
        } = new;
        if let Some(digest) = statement_sha256 {
            return Err(format!(
                "it binds the statement digest {digest}, which 2.3 does not state"
            ));
        }
        if let Some(companion) = companion {
            return Err(format!("it names the companion {companion}, which 2.3 does not state"));
        }
        Ok(ReplayReceipt {
            closure,
            replayed_count,
            trusted_count,
            trusted,
            unaccounted,
            unit,
            theorem,
            statement,
            closure_sha256,
            kinds,
            theorem_proofs,
            axioms,
            axioms_allowed,
            sorry_present,
            constants,
            shards,
            checker,
            toolchain,
        })
    }
}
