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
//! The reader holds a check that ran to its rows, as the harness derives its report from them
//! ([`Report::validate`]): every summary field (call counts, incomplete functions, solc's
//! resource limits, each row's divergence kinds, the deployment's divergences) must be what the
//! function, diverging-call and deployment rows show, and its verdict what those rows conclude
//! ([`Report::shown_verdict`]). A check that stopped compared nothing, so concludes only
//! incomplete or error ([`StoppedVerdict`]). The harness's own report keeps one verdict type for
//! both shapes.

use serde::{Deserialize, Serialize};

/// How the harness renders a SolidCore leg that gave no result.
pub const NO_RESULT: &str = "no result (SolidCore's Source.run is none)";

/// How the harness's rendering of a leg stopped on a resource limit starts.
pub const RESOURCE_LIMIT: &str = "resource limit (";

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
    /// What the harness concludes from the report's rows: diverge when a diverging call or a
    /// deployment run records a divergence, else incomplete when some function had no call
    /// compared or no call was compared at all, else agree. A check that ran never concludes
    /// error. It reads only rows; [`Report::validate`] first holds every summary field to them.
    pub fn shown_verdict(&self) -> Verdict {
        if !self.divergences.is_empty()
            || self.deployment.runs.iter().any(|run| !run.divergences.is_empty())
        {
            Verdict::Diverge
        } else if self.functions.iter().any(|f| f.compared == 0)
            || self.functions.iter().all(|f| f.compared == 0)
        {
            Verdict::Incomplete
        } else {
            Verdict::Agree
        }
    }

    /// Refuses a report whose summary fields are not what its rows show, as the harness derives
    /// them, and then a verdict other than [`Report::shown_verdict`]:
    ///
    /// - a deployment's arguments that are not `0x` and lowercase hex of whole bytes
    ///   ([`DeployRun::args`]);
    /// - functions: one listed twice, one compared on more calls than generated for it, or one the
    ///   generator builds no calls of ([`FunctionDoc::uncovered`]) with calls;
    /// - `calls` and `compared` other than the sums of the functions', and `compared`,
    ///   `skipped_resource_limit` and `skipped_solc_resource_limit` not summing to `calls` (each
    ///   call is exactly one of them);
    /// - `incomplete_functions` other than the functions with no call compared;
    /// - a diverging call out of index order or past `calls`, of no listed function, more diverging
    ///   calls of a function than it compared, one whose solar leg stopped on a resource limit
    ///   (such a call is not compared), or one whose kinds are not what its rendered legs show
    ///   ([`Divergence::shown_kinds`]);
    /// - `solc_resource_limited` below the calls the rows show solc stopping on (the skipped ones
    ///   and the diverging calls whose solc leg stopped) or above those it could be (those plus the
    ///   calls skipped for solar's leg);
    /// - a deployment run whose divergences are not what it shows ([`DeployRun::shown_kinds`]), the
    ///   deployment's divergences other than its runs' in order, and SolidCore's construction
    ///   storage present exactly when its status is not `returned`.
    ///
    /// What the rows cannot show is not checked: the source, solc and runtime digests, the
    /// pipeline, the seed and fuel, whether solar's deployment left the runtime
    /// (`solar_deployed_runtime_matches`, whose runtimes the report does not hold), the Lean
    /// leg's resources, and, with constructor arguments, whether solc's deployment matched
    /// SolidCore's construction on them (the report holds only the construction without them).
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

        // Functions, and the call counts they sum to.
        let mut seen = std::collections::BTreeSet::new();
        for f in &self.functions {
            if !seen.insert(f.signature.as_str()) {
                return Err(format!("function {} is listed twice", f.signature));
            }
            if f.compared > f.calls {
                return Err(format!(
                    "function {} compares {} of {} calls",
                    f.signature, f.compared, f.calls
                ));
            }
            if f.uncovered.is_some() && f.calls != 0 {
                return Err(format!("uncovered function {} has {} calls", f.signature, f.calls));
            }
        }
        let sum = |count: fn(&FunctionDoc) -> u64| -> u128 {
            self.functions.iter().map(|f| u128::from(count(f))).sum()
        };
        let (calls, compared) = (sum(|f| f.calls), sum(|f| f.compared));
        if u128::from(self.calls) != calls {
            return Err(format!("calls {} are not its functions' {calls}", self.calls));
        }
        if u128::from(self.compared) != compared {
            return Err(format!("compared {} is not its functions' {compared}", self.compared));
        }
        let skipped = u128::from(self.skipped_resource_limit);
        let skipped_solc = u128::from(self.skipped_solc_resource_limit);
        if compared + skipped + skipped_solc != calls {
            return Err(format!(
                "compared {compared} and skipped {skipped} and {skipped_solc} are not its calls \
                 {calls}"
            ));
        }
        let uncompared: Vec<&str> = self
            .functions
            .iter()
            .filter(|f| f.compared == 0)
            .map(|f| f.signature.as_str())
            .collect();
        if self.incomplete_functions.iter().map(String::as_str).ne(uncompared.iter().copied()) {
            return Err(format!(
                "incomplete functions {:?} are not the functions with no call compared \
                 {uncompared:?}",
                self.incomplete_functions
            ));
        }

        // Diverging calls.
        let runtime_route = self.deployment.runs.iter().all(|run| run.args == "0x");
        let mut per_function = std::collections::BTreeMap::<&str, u64>::new();
        let mut solc_stopped = 0u128;
        for (i, d) in self.divergences.iter().enumerate() {
            let after = i.checked_sub(1).map(|p| self.divergences[p].index);
            if after.is_some_and(|p| d.index <= p) || d.index >= self.calls {
                return Err(format!(
                    "divergence {i}'s index {} is not after the previous one and below the calls \
                     {}",
                    d.index, self.calls
                ));
            }
            let function = d.function.strip_suffix(" (sequence)").unwrap_or(&d.function);
            let Some(f) = self.functions.iter().find(|f| f.signature == function) else {
                return Err(format!("divergence {i} calls {}, which is no function", d.function));
            };
            let n = per_function.entry(function).or_default();
            *n += 1;
            if *n > f.compared {
                return Err(format!(
                    "function {function} has {n} diverging calls but {} compared",
                    f.compared
                ));
            }
            if d.solar.starts_with(RESOURCE_LIMIT) {
                return Err(format!(
                    "divergence {i}: solar's leg stopped on a resource limit, so the call is not \
                     compared"
                ));
            }
            solc_stopped += u128::from(d.solc.starts_with(RESOURCE_LIMIT));
            let shown = d.shown_kinds(runtime_route);
            if shown.is_empty() || d.kinds != shown {
                return Err(format!(
                    "divergence {i}'s kinds {:?} are not what its legs show {shown:?}",
                    d.kinds
                ));
            }
        }
        let (low, high) = (skipped_solc + solc_stopped, skipped_solc + solc_stopped + skipped);
        if !(low..=high).contains(&u128::from(self.solc_resource_limited)) {
            return Err(format!(
                "solc_resource_limited {} is not between {low} and {high}",
                self.solc_resource_limited
            ));
        }

        // Deployments.
        let deployment = &self.deployment;
        if deployment.solidcore.is_some()
            != (deployment.solidcore_status == ConstructStatus::Returned)
        {
            return Err(format!(
                "SolidCore's construction is {:?} but its storage is {:?}",
                deployment.solidcore_status, deployment.solidcore
            ));
        }
        for (i, run) in deployment.runs.iter().enumerate() {
            if !run.shown_kinds(deployment.solidcore.as_deref()) {
                return Err(format!(
                    "deployment run {i}'s divergences {:?} are not what it shows",
                    run.divergences
                ));
            }
        }
        let runs: Vec<DivergenceKind> =
            deployment.runs.iter().flat_map(|run| run.divergences.iter().copied()).collect();
        if deployment.divergences != runs {
            return Err(format!(
                "deployment divergences {:?} are not its runs' {runs:?}",
                deployment.divergences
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

impl Divergence {
    /// The kinds the harness records for this call from its rendered legs, in its order: with no
    /// SolidCore result only that, else solc's (when it finished) and solar's leg against
    /// SolidCore's; solc's leg against solar's when solc's finished; and, on the runtime route
    /// (no constructor arguments), SolidCore's runtime semantics against its source semantics. A
    /// leg's rendering is exactly what it observed, so equal renderings are equal observations.
    pub fn shown_kinds(&self, runtime_route: bool) -> Vec<DivergenceKind> {
        let solc_done = !self.solc.starts_with(RESOURCE_LIMIT);
        let mut kinds = vec![];
        if self.solidcore == NO_RESULT {
            kinds.push(DivergenceKind::SolidcoreNoResult);
        } else {
            if solc_done && self.solc != self.solidcore {
                kinds.push(DivergenceKind::SolcVsSolidcore);
            }
            if self.solar != self.solidcore {
                kinds.push(DivergenceKind::SolarVsSolidcore);
            }
        }
        if solc_done && self.solc != self.solar {
            kinds.push(DivergenceKind::SolcVsSolar);
        }
        if runtime_route && self.solidcore_runtime != self.solidcore {
            kinds.push(DivergenceKind::SolidcoreRuntimeVsSolidcore);
        }
        kinds
    }
}

impl DeployRun {
    /// Whether this run's divergences are what it shows, given SolidCore's construction without
    /// arguments (`solidcore`): only solc-vs-solar then solc-vs-solidcore, each at most once;
    /// solc-vs-solar exactly when solc's and solar's deployments differ (either way when both
    /// reverted, whose storage the report does not show); solc-vs-solidcore never when solc's
    /// reverted, and without constructor arguments exactly when solc's storage is not that
    /// construction's.
    pub fn shown_kinds(&self, solidcore: Option<&[String]>) -> bool {
        use DivergenceKind::{SolcVsSolar, SolcVsSolidcore};
        let (solar, solidcore_kind) = match self.divergences[..] {
            [] => (false, false),
            [SolcVsSolar] => (true, false),
            [SolcVsSolidcore] => (false, true),
            [SolcVsSolar, SolcVsSolidcore] => (true, true),
            _ => return false,
        };
        let solar_ok = match (&self.solc, &self.solar) {
            (Deployed::Reverted(_), Deployed::Reverted(_)) => true,
            (a, b) => solar == (a != b),
        };
        let solidcore_ok = match &self.solc {
            Deployed::Reverted(_) => !solidcore_kind,
            Deployed::Storage(s) if self.args == "0x" => {
                solidcore_kind == (solidcore != Some(&s[..]))
            }
            Deployed::Storage(_) => true,
        };
        solar_ok && solidcore_ok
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
