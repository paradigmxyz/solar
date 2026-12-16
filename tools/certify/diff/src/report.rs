//! The report `check` writes (`--out`): typed, written and read through serde only.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What a check concluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Agree,
    Diverge,
    Incomplete,
    Error,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Agree => "agree",
            Verdict::Diverge => "diverge",
            Verdict::Incomplete => "incomplete",
            Verdict::Error => "error",
        }
    }
}

/// Which pipeline compiled the solc leg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pipeline {
    Legacy,
    ViaIr,
}

/// How two legs differ on one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    SolcVsSolidcore,
    SolarVsSolidcore,
    SolcVsSolar,
    SolidcoreNoResult,
    SolidcoreRuntimeVsSolidcore,
}

/// A call as the report shows it: hex call data and value, storage as `slot:value` hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub calldata: String,
    pub value: String,
    pub storage: Vec<String>,
}

/// One call on which the legs differ, with each leg's observable rendered on one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Divergence {
    pub index: usize,
    pub function: String,
    pub kinds: Vec<Kind>,
    pub call: CallDoc,
    pub solc: String,
    pub solar: String,
    pub solidcore: String,
    pub solidcore_runtime: String,
}

/// A constructor that reverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reverted {
    Reverted,
}

/// A deployment's storage as `slot:value` hex, or `"reverted"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Deployed {
    Storage(Vec<String>),
    Reverted(Reverted),
}

/// One deployment on both EVM legs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployRun {
    pub args: String,
    pub solc: Deployed,
    pub solar: Deployed,
    pub divergences: Vec<Kind>,
}

/// What SolidCore's construction (with no arguments) did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConstructStatus {
    Returned,
    Failed,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deployment {
    pub solidcore: Option<Vec<String>>,
    pub solidcore_status: ConstructStatus,
    pub runs: Vec<DeployRun>,
    pub divergences: Vec<Kind>,
}

/// One external function's coverage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionDoc {
    pub signature: String,
    pub calls: usize,
    pub compared: usize,
    /// Why the generator builds no calls of it, if it builds none.
    pub uncovered: Option<String>,
}

/// The Lean leg's resources.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeanDoc {
    pub secs: f64,
    pub peak_rss_kb: Option<u64>,
    pub memory_cap_mb: u64,
    pub timeout_secs: u64,
    pub log: String,
}

/// One step of a targeted sequence, including the initial state and the agreed result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SequenceStep {
    pub function: String,
    pub call: CallDoc,
    pub expected: SequenceResult,
}

/// The reference observation checked by each leg.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SequenceResult {
    pub success: bool,
    pub output: String,
    pub logs: Vec<(Vec<String>, String)>,
    pub storage: Vec<String>,
}

/// A check that ran its legs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub engine: String,
    pub contract: String,
    pub source: PathBuf,
    pub source_sha256: String,
    pub solidcore_source: PathBuf,
    pub solc_sha256: String,
    pub solc_pipeline: Pipeline,
    pub solar_runtime_sha256: String,
    pub solar_runtime_overridden: bool,
    pub solar_deployed_runtime_matches: bool,
    pub seed: u64,
    pub fuel: u64,
    pub calls: usize,
    pub compared: usize,
    pub skipped_resource_limit: usize,
    /// Calls left uncounted because solc's bytecode stopped on a resource limit while the other
    /// legs agreed: no completed solc result, so no agreement.
    pub skipped_solc_resource_limit: usize,
    pub solc_resource_limited: usize,
    pub functions: Vec<FunctionDoc>,
    pub incomplete_functions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence: Vec<SequenceStep>,
    pub deployment: Deployment,
    pub divergences: Vec<Divergence>,
    pub lean: LeanDoc,
    pub verdict: Verdict,
}

/// A check that stopped before comparing: an error (exit 2), or the front end refusing the
/// contract (exit 3, with the functions it would have covered).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stopped {
    pub contract: String,
    pub source: PathBuf,
    pub verdict: Verdict,
    pub error: String,
    /// Always written, `null` for an error: the schema's interchange writes every field.
    pub functions: Option<Vec<String>>,
}

/// The document `--out` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Doc {
    Ran(Box<Report>),
    Stopped(Stopped),
}

impl Doc {
    pub fn verdict(&self) -> Verdict {
        match self {
            Doc::Ran(r) => r.verdict,
            Doc::Stopped(s) => s.verdict,
        }
    }
    pub fn contract(&self) -> &str {
        match self {
            Doc::Ran(r) => &r.contract,
            Doc::Stopped(s) => &s.contract,
        }
    }
    pub fn error(&self) -> Option<&str> {
        match self {
            Doc::Ran(_) => None,
            Doc::Stopped(s) => Some(&s.error),
        }
    }
    pub fn ran(&self) -> Option<&Report> {
        match self {
            Doc::Ran(r) => Some(r),
            Doc::Stopped(_) => None,
        }
    }
}
