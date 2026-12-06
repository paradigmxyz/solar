//! The source differential's report (`source_differential`): the differential harness's
//! check of one contract, which runs every call it generates on solc's bytecode, solar's runtime
//! bytecode and SolidCore's semantics of the source, and compares what each observes.
//!
//! The types mirror the harness's own report (`tools/certify/diff/src/report.rs`) field for
//! field. Two things differ only in how they cross: counts are `u64` where the harness counts in
//! `usize`, and a check that stopped always writes `functions` (`null` when it has none), as
//! every field of the interchange is always written, where the harness leaves it out.
//!
//! A report is one of two shapes, told apart by their fields: a check that ran
//! ([`SourceDifferential::Ran`]) or one that stopped before comparing
//! ([`SourceDifferential::Stopped`]). [`SourceDifferential::read`] reads each shape strictly.
//!
//! The reader holds each verdict to what its report shows, as the harness concludes it: a check
//! that ran concludes what its divergences and coverage show ([`Report::shown_verdict`]), and a
//! check that stopped compared nothing, so concludes only incomplete or error
//! ([`StoppedVerdict`]). The harness's own report keeps one verdict type for both shapes.

use serde::{Deserialize, Serialize};

/// What a check concluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Every compared call agreed on every leg, and every function was compared.
    Agree,
    /// Some call or deployment differs between the legs.
    Diverge,
    /// The legs agreed where compared, but not everything was compared.
    Incomplete,
    /// The check failed.
    Error,
}

/// What a check that stopped concluded: never that the legs agree or diverge, since it compared
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StoppedVerdict {
    /// The front end refused the contract.
    Incomplete,
    /// The check failed.
    Error,
}

impl From<StoppedVerdict> for Verdict {
    fn from(v: StoppedVerdict) -> Self {
        match v {
            StoppedVerdict::Incomplete => Self::Incomplete,
            StoppedVerdict::Error => Self::Error,
        }
    }
}

/// Which pipeline compiled the solc leg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum Pipeline {
    /// The legacy code generator.
    Legacy,
    /// The IR pipeline (`--via-ir`).
    ViaIr,
}

/// How two legs differ on one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum DivergenceKind {
    /// solc's bytecode and SolidCore's semantics differ.
    SolcVsSolidcore,
    /// solar's runtime bytecode and SolidCore's semantics differ.
    SolarVsSolidcore,
    /// solc's and solar's bytecode differ.
    SolcVsSolar,
    /// SolidCore's semantics gave no result.
    SolidcoreNoResult,
    /// SolidCore's semantics of the runtime and of the source differ.
    SolidcoreRuntimeVsSolidcore,
}

/// A call as the report shows it: hex call data and value, storage as `slot:value` hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CallDoc {
    /// The call data, `0x` and hex.
    pub calldata: String,
    /// The value, hex.
    pub value: String,
    /// The storage before the call, `slot:value` hex.
    pub storage: Vec<String>,
}

/// One call on which the legs differ, with each leg's observable rendered on one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Divergence {
    /// The call's index among the generated calls.
    pub index: u64,
    /// The function it calls.
    pub function: String,
    /// How the legs differ.
    pub kinds: Vec<DivergenceKind>,
    /// The call.
    pub call: CallDoc,
    /// What solc's bytecode observed.
    pub solc: String,
    /// What solar's runtime bytecode observed.
    pub solar: String,
    /// What SolidCore's semantics of the source observed.
    pub solidcore: String,
    /// What SolidCore's semantics of the runtime observed.
    pub solidcore_runtime: String,
}

/// A constructor that reverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Reverted {
    /// `"reverted"`.
    Reverted,
}

/// A deployment's storage as `slot:value` hex, or `"reverted"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum Deployed {
    /// The storage after construction.
    Storage(Vec<String>),
    /// The constructor reverted.
    Reverted(Reverted),
}

/// One deployment on both EVM legs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeployRun {
    /// The constructor's arguments as the deployment ABI-encodes them, `0x` and lowercase hex of
    /// whole bytes: `"0x"` for a constructor without arguments.
    pub args: String,
    /// What solc's creation code left.
    pub solc: Deployed,
    /// What solar's creation code left.
    pub solar: Deployed,
    /// How the legs differ.
    pub divergences: Vec<DivergenceKind>,
}

/// What SolidCore's construction (with no arguments) did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ConstructStatus {
    /// It returned.
    Returned,
    /// It failed.
    Failed,
    /// It did not run.
    None,
}

/// The deployments: SolidCore's construction and each deployment on both EVM legs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Deployment {
    /// The storage SolidCore's construction left, `slot:value` hex, when it returned.
    pub solidcore: Option<Vec<String>>,
    /// What SolidCore's construction did.
    pub solidcore_status: ConstructStatus,
    /// Each deployment on both EVM legs.
    pub runs: Vec<DeployRun>,
    /// How the deployments differ.
    pub divergences: Vec<DivergenceKind>,
}

/// One external function's coverage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FunctionDoc {
    /// Its signature.
    pub signature: String,
    /// The calls generated for it.
    pub calls: u64,
    /// The calls compared on every leg.
    pub compared: u64,
    /// Why the generator builds no calls of it, if it builds none.
    pub uncovered: Option<String>,
}

/// The Lean leg's resources.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LeanDoc {
    /// Its wall time, in seconds.
    pub secs: f64,
    /// Its peak resident memory, in KB, when measured.
    pub peak_rss_kb: Option<u64>,
    /// Its memory cap, in MB.
    pub memory_cap_mb: u64,
    /// Its time limit, in seconds.
    pub timeout_secs: u64,
    /// Lean's log text: the lines it printed (at most 12, without its per-call result lines and
    /// its resident-memory line), not the name of a file.
    pub log: String,
}

/// A check that ran its legs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// The contract.
    pub contract: String,
    /// Its source.
    pub source: String,
    /// The source's SHA-256.
    pub source_sha256: String,
    /// The source SolidCore's leg read.
    pub solidcore_source: String,
    /// The SHA-256 of the solc that compiled the solc leg.
    pub solc_sha256: String,
    /// Its pipeline.
    pub solc_pipeline: Pipeline,
    /// The SHA-256 of the runtime bytecode the solar leg ran.
    pub solar_runtime_sha256: String,
    /// Whether that runtime was given, rather than compiled by the harness.
    pub solar_runtime_overridden: bool,
    /// Whether solar's deployment left that runtime.
    pub solar_deployed_runtime_matches: bool,
    /// The seed of the call generator.
    pub seed: u64,
    /// SolidCore's fuel.
    pub fuel: u64,
    /// The calls generated.
    pub calls: u64,
    /// The calls compared on every leg.
    pub compared: u64,
    /// The calls left uncompared because solar's runtime bytes stopped on a resource limit (solc's
    /// are counted in `skipped_solc_resource_limit` and `solc_resource_limited`).
    pub skipped_resource_limit: u64,
    /// Calls left uncounted because solc's bytecode stopped on a resource limit while the other
    /// legs agreed: no completed solc result, so no agreement.
    pub skipped_solc_resource_limit: u64,
    /// The calls on which solc's bytecode stopped on a resource limit.
    pub solc_resource_limited: u64,
    /// Each external function's coverage.
    pub functions: Vec<FunctionDoc>,
    /// The functions not compared on every call generated for them.
    pub incomplete_functions: Vec<String>,
    /// The deployments.
    pub deployment: Deployment,
    /// The calls on which the legs differ.
    pub divergences: Vec<Divergence>,
    /// The Lean leg's resources.
    pub lean: LeanDoc,
    /// What the check concluded.
    pub verdict: Verdict,
}

/// A check that stopped before comparing: an error (the harness's exit 2), or the front end
/// refusing the contract (exit 3, with the functions it would have covered).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Stopped {
    /// The contract.
    pub contract: String,
    /// Its source.
    pub source: String,
    /// What the check concluded: incomplete or error, never agree or diverge.
    pub verdict: StoppedVerdict,
    /// Why it stopped.
    pub error: String,
    /// The functions it would have covered, when the front end refused the contract.
    pub functions: Option<Vec<String>>,
}

/// The differential harness's report of one contract.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum SourceDifferential {
    /// A check that ran its legs.
    Ran(Box<Report>),
    /// A check that stopped before comparing.
    Stopped(Stopped),
}

impl Report {
    /// What the harness concludes from what the report shows: diverge when a call or a
    /// deployment differs, else incomplete when some function went uncompared or no call was
    /// compared, else agree. A check that ran never concludes error.
    pub fn shown_verdict(&self) -> Verdict {
        if !self.divergences.is_empty() || !self.deployment.divergences.is_empty() {
            Verdict::Diverge
        } else if !self.incomplete_functions.is_empty() || self.compared == 0 {
            Verdict::Incomplete
        } else {
            Verdict::Agree
        }
    }

    /// Refuses a deployment whose arguments are not `0x` and lowercase hex of whole bytes
    /// ([`DeployRun::args`]), incomplete functions other than those with no call compared, and a
    /// verdict other than the one the report shows ([`Report::shown_verdict`]).
    pub fn validate(&self) -> Result<(), String> {
        for (i, run) in self.deployment.runs.iter().enumerate() {
            let hex = run.args.strip_prefix("0x").filter(|h| {
                h.len() % 2 == 0 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
            if hex.is_none() {
                return Err(format!(
                    "deployment run {i}'s args {:?} are not 0x and lowercase hex of whole bytes",
                    run.args
                ));
            }
        }
        let uncompared: Vec<&str> = self
            .functions
            .iter()
            .filter(|f| f.compared == 0)
            .map(|f| f.signature.as_str())
            .collect();
        if self.incomplete_functions.iter().map(String::as_str).ne(uncompared.iter().copied()) {
            return Err(format!(
                "incomplete functions {:?} are not the functions with no call compared {uncompared:?}",
                self.incomplete_functions
            ));
        }
        let shown = self.shown_verdict();
        if self.verdict != shown {
            return Err(format!(
                "a check that ran whose verdict is {:?} where what it shows concludes {shown:?}",
                self.verdict
            ));
        }
        Ok(())
    }
}

impl SourceDifferential {
    /// Reads a report from its JSON text: a check that ran, else one that stopped, each read
    /// strictly ([`crate::strict`]), refused with both reasons when it is neither. A check that
    /// ran is refused when it does not hold ([`Report::validate`]).
    pub fn read(text: &str) -> serde_json::Result<Self> {
        let ran = match crate::strict::from_str::<Report>(text) {
            Ok(r) => {
                r.validate().map_err(<serde_json::Error as serde::de::Error>::custom)?;
                return Ok(Self::Ran(Box::new(r)));
            }
            Err(e) => e,
        };
        let stopped = match crate::strict::from_str::<Stopped>(text) {
            Ok(s) => return Ok(Self::Stopped(s)),
            Err(e) => e,
        };
        Err(<serde_json::Error as serde::de::Error>::custom(format_args!(
            "neither the report of a check that ran ({ran}) nor of one that stopped ({stopped})"
        )))
    }

    /// What the check concluded.
    pub fn verdict(&self) -> Verdict {
        match self {
            Self::Ran(r) => r.verdict,
            Self::Stopped(s) => s.verdict.into(),
        }
    }

    /// The contract.
    pub fn contract(&self) -> &str {
        match self {
            Self::Ran(r) => &r.contract,
            Self::Stopped(s) => &s.contract,
        }
    }
}
