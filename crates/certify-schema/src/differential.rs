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
//! The reader refuses a report the harness cannot write, each check following one of its paths
//! or comparisons ([`Report::validate`]). A check that ran made at least one deployment solc's
//! creation code returned on (the harness stops with an error otherwise); its rows are rows the
//! harness's runs produce (deployments, functions, and diverging calls of their functions whose
//! legs are rendered as the harness renders them); every summary field (call counts, incomplete
//! functions, solc's resource limits, each row's divergence kinds, the deployment's divergences)
//! is what those rows show; and its verdict is what they conclude ([`Report::shown_verdict`]). A
//! check that stopped compared nothing, so concludes only incomplete or error
//! ([`StoppedVerdict`]): an error lists no functions, and the front end's refusal lists those it
//! would have covered ([`Stopped::validate`]). The harness's own report keeps one verdict type
//! for both shapes.

use alloy_primitives::{U256, hex, keccak256};
use generator::{Deploy, Param, Rng, Start};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod generator;

/// How the harness renders a SolidCore leg that gave no result.
pub const NO_RESULT: &str = "no result (SolidCore's Source.run is none)";

/// How the harness's rendering of a leg stopped on a resource limit starts.
pub const RESOURCE_LIMIT: &str = "resource limit (";

/// The EVM halts the harness counts as resource limits (`evm.rs` `run`).
const RESOURCE_HALTS: [&str; 3] = ["OutOfGas", "StackOverflow", "CallTooDeep"];

/// The most lines of Lean's log a report keeps.
const LOG_LINES: usize = 12;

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

    /// Refuses a report the harness cannot write: one whose rows are not rows the harness's runs
    /// produce, whose summary fields are not what its rows show, or whose verdict is not
    /// [`Report::shown_verdict`]. What the harness generates and reads from Lean is regenerated
    /// and read with its own code (`generator`, which `tools/certify/diff` includes); the rest
    /// follows its comparisons (`tools/certify/diff/src/main.rs` `check_inner` and
    /// `compare_call`, `evm.rs`, `obs.rs` and `lean.rs`):
    ///
    /// - the SHA-256 digests (source, solc, solar's runtime): 64 lowercase hex digits; the Lean
    ///   leg's wall time not negative and its log at most 12 nonblank lines without result or
    ///   resident-memory lines;
    /// - deployments: arguments other than the constructor trials the generator makes from the seed
    ///   for some constructor of their words (one run with `0x` without constructor parameters);
    ///   solc's deployment returned on none (the harness stops with an error then); a storage
    ///   (solc's, solar's and SolidCore's construction) not rendered as a map without zero slots,
    ///   in slot order;
    /// - Lean's records, the log's lines through `END`, other than the harness's reader of them
    ///   accepts with the constructor words of the deployments solc's returned on (none without
    ///   constructor parameters); SolidCore's construction without arguments (status and storage)
    ///   other than the `DEPLOY` record, with storage exactly when it returned;
    /// - a deployment run's divergences other than what it shows against SolidCore's construction
    ///   on its arguments ([`DeployRun::shown_kinds`]), and the deployment's divergences other than
    ///   its runs' in order;
    /// - functions: one listed twice, one compared on more calls than generated for it, one the
    ///   generator builds no calls of with calls, and one whose `uncovered` reason is not the
    ///   generator's for its signature;
    /// - `calls` and `compared` other than the sums of the functions', and `compared`,
    ///   `skipped_resource_limit` and `skipped_solc_resource_limit` not summing to `calls` (each
    ///   call is exactly one of them, so a resource stop changes what was compared, never what was
    ///   generated); `incomplete_functions` other than the functions with no call compared;
    /// - each function's calls other than those the generator makes of it from the seed on the
    ///   deployments solc returned on, one more per deployment when it is payable, after the
    ///   constructor's trials took some number of draws the constructor allows (the report shows
    ///   neither which functions are payable nor the types of the constructor's parameters past
    ///   those its trials vary, which only take draws);
    /// - a diverging call out of index order or past `calls`, of no listed function, more diverging
    ///   calls of a function than it compared, or other than the call the generator makes at its
    ///   index: its function, call data, value and starting storage (within a sequence, a later
    ///   call's storage only when the call before it diverges too, as the later ones carry solc's
    ///   earlier results);
    /// - a diverging call's legs: solc's and solar's are EVM runs, so never without a result,
    ///   solar's never stopped on a resource limit (such a call is not compared) and solc's only on
    ///   a halt the harness counts as one; SolidCore's two never stop on a resource limit; a leg
    ///   that finished is rendered as the harness renders an observation, and one that failed kept
    ///   the call's starting storage and logged nothing; its kinds what those legs show
    ///   ([`Divergence::shown_kinds`]);
    /// - a SolidCore result on a call on a deployment whose construction Lean shows gave none (the
    ///   statement's source side constructs first, solidity-lean `Source.result?` and
    ///   `resultFromArgs?`), and more calls on such deployments than the diverging calls and those
    ///   skipped for solar's resource limit hold;
    /// - `solc_resource_limited` below the calls the rows show solc stopping on (the skipped ones
    ///   and the diverging calls whose solc leg stopped) or above those it could be (those plus the
    ///   calls skipped for solar's leg).
    ///
    /// What the report cannot show is not checked: whether the digests are those of the files,
    /// the names, the pipeline and fuel, which functions are payable beyond what their counts
    /// say, which agreeing calls were made (only diverging ones are listed), a sequence call's
    /// starting storage after its first when the call before it agreed, whether solar's deployment
    /// left the runtime (`solar_deployed_runtime_matches`, whose runtimes the report does not
    /// hold), and the Lean leg's other resources and the lines of its log after `END` (its standard
    /// error).
    pub fn validate(&self) -> Result<(), String> {
        for (name, digest) in [
            ("source_sha256", &self.source_sha256),
            ("solc_sha256", &self.solc_sha256),
            ("solar_runtime_sha256", &self.solar_runtime_sha256),
        ] {
            if digest.len() != 64 || !digest.bytes().all(is_lower_hex) {
                return Err(format!("{name} {digest:?} is not 64 lowercase hex digits"));
            }
        }
        self.lean.validate()?;

        // Deployments: one per constructor argument list, the harness stopping unless solc's
        // returned on one.
        let deployment = &self.deployment;
        let runs = &deployment.runs;
        let mut args = vec![];
        for (i, run) in runs.iter().enumerate() {
            let Some(bytes) = prefixed_bytes(&run.args) else {
                return Err(format!(
                    "deployment run {i}'s args {:?} are not 0x and lowercase hex of whole bytes",
                    run.args
                ));
            };
            args.push(bytes);
        }
        let Some(first) = args.first() else {
            return Err("a check that ran has no deployment".into());
        };
        let runtime_route = first.is_empty();
        if runtime_route && runs.len() != 1 {
            return Err(format!(
                "a constructor without arguments is deployed once, not {} times",
                runs.len()
            ));
        }
        // The constructor's trials: the lists the generator makes from the seed for some
        // constructor of these words, each such constructor fixing the draws they took.
        let draws = generator::constructor_draws(self.seed, &args)?;
        for (i, run) in runs.iter().enumerate() {
            for (leg, deployed) in [("solc", &run.solc), ("solar", &run.solar)] {
                if let Deployed::Storage(s) = deployed
                    && storage(s.iter().map(String::as_str)).is_none()
                {
                    return Err(format!(
                        "deployment run {i}'s {leg} storage {s:?} is not a map without zero \
                         slots in slot order"
                    ));
                }
            }
        }
        let deployed: Vec<(usize, BTreeMap<U256, U256>)> = runs
            .iter()
            .enumerate()
            .filter_map(|(i, run)| match &run.solc {
                Deployed::Storage(s) => storage(s.iter().map(String::as_str)).map(|m| (i, m)),
                Deployed::Reverted(_) => None,
            })
            .collect();
        if deployed.is_empty() {
            return Err("solc's deployment returned on no run, so no call was made".into());
        }
        if deployment.solidcore.is_some()
            != (deployment.solidcore_status == ConstructStatus::Returned)
        {
            return Err(format!(
                "SolidCore's construction is {:?} but its storage is {:?}",
                deployment.solidcore_status, deployment.solidcore
            ));
        }
        if let Some(s) = &deployment.solidcore
            && storage(s.iter().map(String::as_str)).is_none()
        {
            return Err(format!(
                "SolidCore's construction storage {s:?} is not a map without zero slots in slot \
                 order"
            ));
        }
        // SolidCore's constructions as Lean printed them, read by the harness's reader: the one
        // without arguments, then one per argument list solc's deployment returned on, in run
        // order, and none without constructor parameters.
        let key = |i: usize| -> String {
            generator::ctor_key(&args[i].chunks(32).map(U256::from_be_slice).collect::<Vec<_>>())
        };
        let keys: Vec<String> =
            if runtime_route { vec![] } else { deployed.iter().map(|(i, _)| key(*i)).collect() };
        let (construction, with_args) = self.lean.records(&keys)?;
        let status = match &construction {
            Deploy::Returned(_) => ConstructStatus::Returned,
            Deploy::Failed => ConstructStatus::Failed,
            Deploy::NoResult => ConstructStatus::None,
        };
        let shown_storage =
            deployment.solidcore.as_ref().and_then(|s| storage(s.iter().map(String::as_str)));
        if deployment.solidcore_status != status || shown_storage.as_ref() != construction.storage()
        {
            return Err(format!(
                "SolidCore's construction {:?} with storage {:?} is not the one Lean's log shows",
                deployment.solidcore_status, deployment.solidcore
            ));
        }
        let construction_of = |i: usize| -> &Deploy {
            if runtime_route { &construction } else { &with_args[&key(i)] }
        };
        for (i, run) in runs.iter().enumerate() {
            let solidcore = match run.solc {
                Deployed::Storage(_) => construction_of(i).storage(),
                Deployed::Reverted(_) => None,
            };
            if !run.shown_kinds(solidcore) {
                return Err(format!(
                    "deployment run {i}'s divergences {:?} are not what it shows",
                    run.divergences
                ));
            }
        }
        let shown: Vec<DivergenceKind> =
            runs.iter().flat_map(|run| run.divergences.iter().copied()).collect();
        if deployment.divergences != shown {
            return Err(format!(
                "deployment divergences {:?} are not its runs' {shown:?}",
                deployment.divergences
            ));
        }

        // Functions, and the call counts they sum to, each found by its signature.
        let mut by_signature = BTreeMap::new();
        for f in &self.functions {
            if by_signature.insert(f.signature.as_str(), f).is_some() {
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
                "incomplete functions {} are not the functions with no call compared {}",
                brief(&self.incomplete_functions),
                brief(&uncompared)
            ));
        }

        // Diverging calls.
        let mut per_function = BTreeMap::<&str, u64>::new();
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
            let sequence = d.function.strip_suffix(" (sequence)");
            let function = sequence.unwrap_or(&d.function);
            let Some(f) = by_signature.get(function) else {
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
            let start = d
                .call
                .starting_storage()
                .map_err(|e| format!("divergence {i}'s call is no call of {function}: {e}"))?;
            for (leg, rendered, evm) in [
                ("solc", &d.solc, true),
                ("solar", &d.solar, true),
                ("solidcore", &d.solidcore, false),
                ("solidcore_runtime", &d.solidcore_runtime, false),
            ] {
                let shown = Leg::read(rendered, &start, evm)
                    .ok_or_else(|| format!("divergence {i}'s {leg} leg {rendered:?} is no leg"))?;
                let possible = match shown {
                    Leg::NoResult => !evm,
                    Leg::Resource => leg == "solc",
                    Leg::Done => true,
                };
                if !possible {
                    return Err(format!(
                        "divergence {i}'s {leg} leg {rendered:?} is not one the harness compares"
                    ));
                }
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

        // Every call the generator makes from the seed: each function's calls, each diverging
        // call, and SolidCore's result on each only where its deployment's construction gave one.
        let constructions: Vec<&Deploy> =
            deployed.iter().map(|(i, _)| construction_of(*i)).collect();
        let storages: Vec<&BTreeMap<U256, U256>> = deployed.iter().map(|(_, m)| m).collect();
        self.regenerate(&draws, &storages, &constructions)?;

        let shown = self.shown_verdict();
        if self.verdict != shown {
            return Err(format!(
                "a check that ran whose verdict is {:?} where what it shows concludes {shown:?}",
                self.verdict
            ));
        }
        Ok(())
    }

    /// The parameters the generator builds of each function from its signature
    /// ([`generator::signature_params`]), `None` for one it builds no calls of, refusing a
    /// function whose `uncovered` reason is not the generator's.
    fn function_params(&self) -> Result<Vec<Option<Vec<Param>>>, String> {
        self.functions
            .iter()
            .map(|f| match (generator::signature_params(&f.signature), &f.uncovered) {
                (Ok(params), None) => Ok(Some(params)),
                (Err(why), Some(uncovered)) if why == *uncovered => Ok(None),
                (made, _) => Err(format!(
                    "function {} records uncovered {:?}, where the generator {}",
                    f.signature,
                    f.uncovered,
                    match made {
                        Ok(_) => "builds its calls".to_string(),
                        Err(why) => format!("builds none: {why}"),
                    }
                )),
            })
            .collect()
    }

    /// Refuses calls other than those the generator makes from the seed, after the
    /// constructor's trials took one of `draws`, on the deployments solc's bytecode returned on
    /// (each by the storage it left, `storages`, and SolidCore's construction for it,
    /// `constructions`).
    fn regenerate(
        &self,
        draws: &BTreeSet<u64>,
        storages: &[&BTreeMap<U256, U256>],
        constructions: &[&Deploy],
    ) -> Result<(), String> {
        let params = self.function_params()?;
        // Counts no number of draws can give are refused before any call is built: each
        // function's within what the generator can make of its parameters, and all of them
        // within what it makes in one check.
        for (f, p) in self.functions.iter().zip(&params) {
            let (fewest, most) = generator::call_bounds(p.as_deref(), storages.len());
            if !(fewest..=most).contains(&f.calls) {
                return Err(format!(
                    "function {} has {} calls, where the generator makes {fewest} to {most} of \
                     it on {} deployments",
                    f.signature,
                    f.calls,
                    storages.len()
                ));
            }
        }
        let counted: u64 = self.functions.iter().map(|f| f.calls).sum();
        generator::admit(draws.len(), storages, self.functions.len(), counted)?;
        let fixed = self.fixed(storages, counted);
        let mut carried = BTreeMap::new();
        // The refusal from the furthest stage, the counts then the calls, kept compact and
        // rendered once.
        let mut furthest: Option<Mismatch> = None;
        for &taken in draws {
            match self.regenerate_after(
                taken,
                &params,
                storages,
                constructions,
                &fixed,
                &mut carried,
            ) {
                Ok(()) => return Ok(()),
                Err(m) => {
                    if furthest.as_ref().is_none_or(|f| m.stage() > f.stage()) {
                        furthest = Some(m);
                    }
                }
            }
        }
        Err(furthest.map_or_else(
            || "the constructor's trials took no number of draws".into(),
            |m| self.show(&m, constructions),
        ))
    }

    /// What regenerating needs that no number of draws changes ([`Fixed`]), made once, in time
    /// in proportion to the report.
    fn fixed(&self, storages: &[&BTreeMap<U256, U256>], counted: u64) -> Fixed {
        let deployed: Vec<Vec<(U256, U256)>> =
            storages.iter().map(|s| s.iter().map(|(k, v)| (*k, *v)).collect()).collect();
        let rendered = deployed.iter().map(|s| render(s)).collect();
        let selectors = self
            .functions
            .iter()
            .map(|f| {
                let mut selector = [0; 4];
                selector.copy_from_slice(&keccak256(f.signature.as_bytes())[..4]);
                selector
            })
            .collect();
        let by_signature: BTreeMap<&str, usize> =
            self.functions.iter().enumerate().map(|(n, f)| (f.signature.as_str(), n)).collect();
        // Each distinct starting storage the rows show, named by its first row.
        let mut first_shown = HashMap::<&[String], usize>::new();
        let rows = self
            .divergences
            .iter()
            .enumerate()
            .map(|(i, d)| Row {
                single: by_signature.get(d.function.as_str()).copied(),
                sequence: d
                    .function
                    .strip_suffix(" (sequence)")
                    .and_then(|f| by_signature.get(f).copied()),
                storage: *first_shown.entry(&d.call.storage).or_insert(i),
            })
            .collect();
        let shown = self.divergences.iter().map(|d| d.index).collect();
        Fixed { deployed, rendered, selectors, rows, shown, counted }
    }

    /// The refusal `m` as a reader shows it, each row of the report shortened to what [`clip`]
    /// and [`brief`] keep of it.
    fn show(&self, m: &Mismatch, constructions: &[&Deploy]) -> String {
        match m {
            Mismatch::Schedule(e) | Mismatch::Carried(e) => e.clone(),
            Mismatch::Count { f, singles, sequences } => {
                let f = &self.functions[*f];
                format!(
                    "function {} has {} calls, where the generator makes {singles} single calls \
                     (one more per deployment when it is payable) and {sequences} in sequences \
                     from seed {}",
                    cut(&f.signature),
                    f.calls,
                    self.seed
                )
            }
            Mismatch::Past { i, made } => format!(
                "divergence {i}'s index {} is past the {made} calls the generator makes",
                self.divergences[*i].index
            ),
            Mismatch::Call { i, function, sequence, call } => {
                let d = &self.divergences[*i];
                format!(
                    "divergence {i} is the call {} {}, not the call {}{} {call} the generator \
                     makes at {} from seed {}",
                    cut(&d.function),
                    brief_call(&d.call.calldata, &d.call.value, &brief(&d.call.storage)),
                    cut(&self.functions[*function].signature),
                    if *sequence { " (sequence)" } else { "" },
                    d.index,
                    self.seed
                )
            }
            Mismatch::Result { i, deployment } => format!(
                "divergence {i}'s SolidCore leg {} is a result on a deployment whose construction \
                 Lean shows as {}, which gives none",
                clip(&self.divergences[*i].solidcore),
                cut(&format!("{:?}", constructions[*deployment]))
            ),
            Mismatch::Unshown(unshown) => format!(
                "{unshown} calls on deployments whose construction gave SolidCore no result are \
                 neither diverging calls nor among the {} skipped for solar's resource limit",
                self.skipped_resource_limit
            ),
        }
    }

    /// [`Report::regenerate`] after the constructor's trials took `taken` draws. The report does
    /// not say which functions are payable: a payable one has one more call per deployment, so
    /// each function's count says whether it is.
    ///
    /// Its work is what [`generator::admit`] charges each number of draws, at a constant cost
    /// per step: two schedules, and their calls counted by function; for each diverging call
    /// (no more than the calls), its function, selector and value looked up, at most
    /// [`generator::MAX_WORDS`] argument words encoded, and those compared to the row's (fields
    /// of unequal length compare at once); each starting storage of the schedule rendered and
    /// compared to a row's once, after which each row showing the same storage compares in
    /// constant time; and the calls on deployments with no SolidCore construction counted. What
    /// the draws do not change is made once for all of them: each row's function, each
    /// selector, which rows show the same storage, the diverging calls' indices ([`Fixed`]), and
    /// what a sequence call carries from the diverging call before it and whether its row shows
    /// that (`carried`).
    fn regenerate_after(
        &self,
        taken: u64,
        params: &[Option<Vec<Param>>],
        storages: &[&BTreeMap<U256, U256>],
        constructions: &[&Deploy],
        fixed: &Fixed,
        carried: &mut BTreeMap<(usize, usize), Result<Carried, String>>,
    ) -> Result<(), Mismatch> {
        // No schedule matching the counts makes more calls than they add up to.
        let limit = usize::try_from(fixed.counted).unwrap_or(usize::MAX);
        let plan = |payable: &[bool]| {
            let functions: Vec<(Option<&[Param]>, bool)> =
                params.iter().zip(payable).map(|(p, pay)| (p.as_deref(), *pay)).collect();
            let mut rng = Rng(self.seed);
            rng.skip(taken);
            generator::schedule(&functions, storages, limit, &mut rng).map_err(Mismatch::Schedule)
        };
        let plain = plan(&vec![false; params.len()])?;
        let mut made = vec![(0u64, 0u64); params.len()];
        for (n, call) in plain.calls.iter().enumerate() {
            let m = &mut made[call.function];
            if n < plain.singles {
                m.0 += 1;
            } else {
                m.1 += 1;
            }
        }
        let per_deployment = storages.len() as u64;
        let mut payable = vec![];
        for (n, (f, &(singles, sequences))) in self.functions.iter().zip(&made).enumerate() {
            match f.calls.checked_sub(singles + sequences) {
                Some(0) => payable.push(false),
                Some(extra) if extra == per_deployment && singles > 0 => payable.push(true),
                _ => return Err(Mismatch::Count { f: n, singles, sequences }),
            }
        }
        let schedule = if payable.contains(&true) { plan(&payable)? } else { plain };

        // Each starting storage of this schedule rendered once, by where it is held, and the
        // storage a row shows that equals it, by the row that first shows that storage.
        let mut starts: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut equal: BTreeMap<Held, usize> = BTreeMap::new();
        for (i, (d, row)) in self.divergences.iter().zip(&fixed.rows).enumerate() {
            let Some(call) = usize::try_from(d.index).ok().and_then(|n| schedule.calls.get(n))
            else {
                return Err(Mismatch::Past { i, made: schedule.calls.len() });
            };
            let sequence = matches!(call.start, Start::Sequence(_));
            let function = if sequence { row.sequence } else { row.single };
            // A sequence carries the storage solc's earlier calls left: a call after its first
            // starts from what the call before it left, which the report shows only when that
            // call diverges too; else nothing shows where it starts, and its row's storage is
            // not checked.
            let before = i.checked_sub(1).map(|p| &self.divergences[p]);
            let start = match &call.start {
                Start::Given(s) => {
                    let at = s.as_ptr() as usize;
                    Shown::Held(Held::Given(at), starts.entry(at).or_insert_with(|| render(s)))
                }
                Start::Sequence(0) => {
                    Shown::Held(Held::Deployed(call.deployment), &fixed.rendered[call.deployment])
                }
                Start::Sequence(_) => match before.filter(|p| p.index + 1 == d.index) {
                    Some(p) => Shown::Carried(
                        carried
                            .entry((i, call.deployment))
                            .or_insert_with(|| {
                                let left = p.carried(&fixed.deployed[call.deployment])?;
                                Ok(Carried { equal: d.call.storage == left, brief: brief(&left) })
                            })
                            .as_ref()
                            .map_err(|e| Mismatch::Carried(e.clone()))?,
                    ),
                    None => Shown::Unknown,
                },
            };
            let storage_equal = match start {
                Shown::Held(held, storage) => match equal.get(&held) {
                    Some(shown) => *shown == row.storage,
                    None => {
                        let same = d.call.storage == storage;
                        if same {
                            equal.insert(held, row.storage);
                        }
                        same
                    }
                },
                Shown::Carried(c) => c.equal,
                Shown::Unknown => true,
            };
            let mut data = fixed.selectors[call.function].to_vec();
            data.extend(generator::encode(&call.args));
            let calldata = format!("0x{}", hex::encode(&data));
            let value = format!("{:x}", call.value);
            if function != Some(call.function)
                || d.call.calldata != calldata
                || d.call.value != value
                || !storage_equal
            {
                let storage = match start {
                    Shown::Held(_, storage) => brief(storage),
                    Shown::Carried(c) => c.brief.clone(),
                    Shown::Unknown => brief(&d.call.storage),
                };
                let generated = brief_call(&calldata, &value, &storage);
                return Err(Mismatch::Call {
                    i,
                    function: call.function,
                    sequence,
                    call: generated,
                });
            }
            // The statement's source side constructs first and has no result when that gives
            // none (solidity-lean `Source.result?` and `resultFromArgs?`).
            if constructions[call.deployment].storage().is_none() && d.solidcore != NO_RESULT {
                return Err(Mismatch::Result { i, deployment: call.deployment });
            }
        }
        // Each call on such a deployment differs from solc's and solar's, unless solar's
        // stopped on a resource limit and it is not compared.
        let unshown = schedule
            .calls
            .iter()
            .enumerate()
            .filter(|(n, c)| {
                constructions[c.deployment].storage().is_none()
                    && !fixed.shown.contains(&(*n as u64))
            })
            .count() as u64;
        if unshown > self.skipped_resource_limit {
            return Err(Mismatch::Unshown(unshown));
        }
        Ok(())
    }
}

impl Divergence {
    /// The starting storage the next call of a sequence has after this one, which starts on a
    /// deployment that left `deployed`, as the harness renders it: the storage solc's bytecode left
    /// when it returned, with each slot of `deployed` it left zero written as zero, else this
    /// call's own starting storage (`main.rs` `check_inner`).
    fn carried(&self, deployed: &[(U256, U256)]) -> Result<Vec<String>, String> {
        let Some(rest) = self.solc.strip_prefix("returned out=") else {
            return Ok(self.call.storage.clone());
        };
        let left = rest
            .split_once("] storage={")
            .and_then(|(_, entries)| entries.strip_suffix('}'))
            .and_then(|entries| {
                if entries.is_empty() { Some(BTreeMap::new()) } else { storage(entries.split(',')) }
            })
            .ok_or_else(|| format!("solc's leg {} shows no storage", clip(&self.solc)))?;
        let zeroed =
            deployed.iter().filter(|(k, _)| !left.contains_key(k)).map(|(k, _)| (*k, U256::ZERO));
        Ok(left
            .iter()
            .map(|(k, v)| (*k, *v))
            .chain(zeroed)
            .map(|(k, v)| format!("{k:x}:{v:x}"))
            .collect())
    }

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
    /// Whether this run's divergences are what it shows, given the storage of SolidCore's
    /// construction on the same arguments when it returned (`solidcore`): only solc-vs-solar
    /// then solc-vs-solidcore, each at most once; solc-vs-solar exactly when solc's and solar's
    /// deployments differ, so never when both reverted (the harness compares whether each
    /// returned and its storage, and a reverted deployment keeps the empty storage it started
    /// from); solc-vs-solidcore never when solc's reverted, and otherwise exactly when solc's
    /// storage is not that construction's. solc's and solar's storage are compared as rendered,
    /// which [`Report::validate`] holds to the harness's one rendering of each map.
    pub fn shown_kinds(&self, solidcore: Option<&BTreeMap<U256, U256>>) -> bool {
        use DivergenceKind::{SolcVsSolar, SolcVsSolidcore};
        let (solar, solidcore_kind) = match self.divergences[..] {
            [] => (false, false),
            [SolcVsSolar] => (true, false),
            [SolcVsSolidcore] => (false, true),
            [SolcVsSolar, SolcVsSolidcore] => (true, true),
            _ => return false,
        };
        let solar_ok = solar == (self.solc != self.solar);
        let solidcore_ok = match &self.solc {
            Deployed::Reverted(_) => !solidcore_kind,
            Deployed::Storage(s) => {
                solidcore_kind == (storage(s.iter().map(String::as_str)).as_ref() != solidcore)
            }
        };
        solar_ok && solidcore_ok
    }
}

impl SourceDifferential {
    /// Reads a report from its JSON text: a check that ran, else one that stopped, each read
    /// strictly ([`crate::strict`]), refused with both reasons when it is neither. Either is
    /// refused when the harness cannot write it ([`Report::validate`], [`Stopped::validate`]).
    pub fn read(text: &str) -> serde_json::Result<Self> {
        let ran = match crate::strict::from_str::<Report>(text) {
            Ok(r) => {
                r.validate().map_err(<serde_json::Error as serde::de::Error>::custom)?;
                return Ok(Self::Ran(Box::new(r)));
            }
            Err(e) => e,
        };
        let stopped = match crate::strict::from_str::<Stopped>(text) {
            Ok(s) => {
                s.validate().map_err(<serde_json::Error as serde::de::Error>::custom)?;
                return Ok(Self::Stopped(s));
            }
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

impl CallDoc {
    /// The starting storage the call shows, as a map without zero slots: storage of words, each
    /// slot once.
    fn starting_storage(&self) -> Result<BTreeMap<U256, U256>, String> {
        let mut slots = BTreeSet::new();
        let mut start = BTreeMap::new();
        for entry in &self.storage {
            let Some((slot, value)) =
                entry.split_once(':').and_then(|(k, v)| Some((word(k)?, word(v)?)))
            else {
                return Err(format!("storage entry {entry:?} is not slot:value words"));
            };
            if !slots.insert(slot) {
                return Err(format!("storage slot {slot:x} is set twice"));
            }
            if !value.is_zero() {
                start.insert(slot, value);
            }
        }
        Ok(start)
    }
}

impl LeanDoc {
    /// Refuses resources the harness cannot measure: a negative wall time, or a log other than
    /// at most 12 nonblank lines of Lean's output without its per-call result lines and its
    /// resident-memory line.
    fn validate(&self) -> Result<(), String> {
        if self.secs.is_nan() || self.secs < 0.0 {
            return Err(format!("the Lean leg's wall time {} is negative", self.secs));
        }
        let lines: Vec<&str> =
            if self.log.is_empty() { vec![] } else { self.log.split('\n').collect() };
        let kept = |l: &&str| {
            !l.trim().is_empty()
                && !l.trim_start().starts_with("R ")
                && !l.contains("Maximum resident")
        };
        if lines.len() > LOG_LINES || !lines.iter().all(kept) {
            return Err(format!(
                "the Lean leg's log {:?} is not the harness's tail of it",
                self.log
            ));
        }
        Ok(())
    }

    /// SolidCore's constructions as the harness reads Lean's records
    /// ([`generator::parse_records`]) from the log's lines through `END`: Lean's standard output
    /// without its per-call result lines (the lines after it are its standard error, and the log
    /// is never cut before them, keeping at most five records), with the constructor words
    /// `ctors` asked for. Returns the construction without arguments and each with arguments, by
    /// their words.
    fn records(&self, ctors: &[String]) -> Result<(Deploy, BTreeMap<String, Deploy>), String> {
        let refused = |why: String| {
            format!(
                "the Lean leg's log {:?} is not Lean's records as the harness reads them: {why}",
                self.log
            )
        };
        let lines: Vec<&str> = self.log.split('\n').collect();
        let end = lines.iter().position(|l| *l == "END").ok_or_else(|| refused("no END".into()))?;
        let records = generator::parse_records(&lines[..=end].join("\n"), ctors, 0, |i, _| {
            Err(format!("it keeps result {i}"))
        })
        .map_err(refused)?;
        if !records.ended {
            return Err(refused("Lean stopped before END".into()));
        }
        if let Some(w) = ctors.iter().find(|w| !records.deploy_args.contains_key(*w)) {
            return Err(refused(format!("Lean printed no deployment with words {w}")));
        }
        let deploy = records.deploy.ok_or_else(|| refused("Lean printed no deployment".into()))?;
        Ok((deploy, records.deploy_args))
    }
}

impl Stopped {
    /// Refuses a check that stopped the harness cannot write. It stops in two ways: with an
    /// error and no functions (exit 2), or with the front end refusing the contract, as
    /// incomplete with the functions it would have covered, each once (exit 3).
    pub fn validate(&self) -> Result<(), String> {
        match (self.verdict, &self.functions) {
            (StoppedVerdict::Error, None) => Ok(()),
            (StoppedVerdict::Incomplete, Some(functions)) => {
                let mut seen = BTreeSet::new();
                match functions.iter().find(|f| !seen.insert(f.as_str())) {
                    Some(f) => Err(format!("function {f} is listed twice")),
                    None => Ok(()),
                }
            }
            (verdict, functions) => Err(format!(
                "a check that stopped as {verdict:?} with functions {functions:?}: an error lists \
                 none, and the front end's refusal lists them"
            )),
        }
    }
}

/// A leg of a diverging call, as the harness renders it (`obs.rs` `Outcome::render`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leg {
    /// SolidCore gave no result ([`NO_RESULT`]).
    NoResult,
    /// The EVM stopped on a resource limit: out of gas, or past the stack or call depth.
    Resource,
    /// The leg finished with an observation.
    Done,
}

impl Leg {
    /// Reads a leg rendered exactly as the harness renders one, on a call from `start`: an
    /// observation's words and bytes lowercase hex as the harness writes them, its storage a map
    /// without zero slots in slot order, at most four topics per log on an EVM leg (`evm`), and
    /// a failed call's logs none and its storage `start` (`evm.rs` `run`, `lean.rs` `result`).
    fn read(s: &str, start: &BTreeMap<U256, U256>, evm: bool) -> Option<Self> {
        if s == NO_RESULT {
            return Some(Self::NoResult);
        }
        if let Some(halt) = s.strip_prefix(RESOURCE_LIMIT) {
            let halt = halt.strip_suffix(')')?;
            return RESOURCE_HALTS.iter().any(|h| halt.contains(h)).then_some(Self::Resource);
        }
        let (success, rest) = match s.strip_prefix("returned out=") {
            Some(rest) => (true, rest),
            None => (false, s.strip_prefix("failed out=")?),
        };
        let (output, rest) = rest.split_once(" logs=[")?;
        prefixed_bytes(output)?;
        let (logs, rest) = rest.split_once("] storage={")?;
        let entries = rest.strip_suffix('}')?;
        let mut topics = vec![];
        if !logs.is_empty() {
            for log in logs.split(';') {
                let (t, data) = log.split_once('/')?;
                bytes(data)?;
                let n = if t.is_empty() {
                    0
                } else {
                    t.split(',').map(word).collect::<Option<Vec<_>>>()?.len()
                };
                topics.push(n);
            }
        }
        let storage =
            if entries.is_empty() { BTreeMap::new() } else { storage(entries.split(','))? };
        let kept = success || (topics.is_empty() && storage == *start);
        (kept && !(evm && topics.iter().any(|n| *n > 4))).then_some(Self::Done)
    }
}

/// Whether `b` is a lowercase hex digit.
fn is_lower_hex(b: u8) -> bool {
    matches!(b, b'0'..=b'9' | b'a'..=b'f')
}

/// A word as the harness renders one: lowercase hex without leading zeros (`0` for zero), at
/// most 64 digits.
fn word(s: &str) -> Option<U256> {
    let canonical = !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(is_lower_hex)
        && (s == "0" || !s.starts_with('0'));
    if canonical { U256::from_str_radix(s, 16).ok() } else { None }
}

/// Bytes as lowercase hex of whole bytes, without a prefix.
fn bytes(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(is_lower_hex) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Bytes as `0x` and lowercase hex of whole bytes.
fn prefixed_bytes(s: &str) -> Option<Vec<u8>> {
    bytes(s.strip_prefix("0x")?)
}

/// A storage map as the harness renders one: `slot:value` words in increasing slot order, each
/// value nonzero (zero slots are left out).
fn storage<'a>(entries: impl IntoIterator<Item = &'a str>) -> Option<BTreeMap<U256, U256>> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let (slot, value) = entry.split_once(':')?;
        let (slot, value) = (word(slot)?, word(value)?);
        if value.is_zero() || map.last_key_value().is_some_and(|(last, _)| *last >= slot) {
            return None;
        }
        map.insert(slot, value);
    }
    Some(map)
}

/// What [`Report::regenerate`] makes once for every number of draws.
struct Fixed {
    /// Each deployment's storage, as pairs and as the harness renders it.
    deployed: Vec<Vec<(U256, U256)>>,
    rendered: Vec<Vec<String>>,
    /// Each function's selector.
    selectors: Vec<[u8; 4]>,
    /// Each diverging call's function and storage.
    rows: Vec<Row>,
    /// The diverging calls' indices.
    shown: BTreeSet<u64>,
    /// The calls the functions' counts add up to.
    counted: u64,
}

/// A diverging call as regenerating matches it, whatever the draws.
struct Row {
    /// The function it names as a single call, and as a sequence call (with " (sequence)").
    single: Option<usize>,
    sequence: Option<usize>,
    /// The first row showing the starting storage it shows.
    storage: usize,
}

/// A starting storage of a schedule, by where it is held.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    /// The schedule's storage at this address.
    Given(usize),
    /// This deployment's own storage.
    Deployed(usize),
}

/// Where a diverging call starts, as its row can be checked against.
#[derive(Clone, Copy)]
enum Shown<'a> {
    /// A starting storage of the schedule, rendered.
    Held(Held, &'a [String]),
    /// What it carries from the diverging call before it.
    Carried(&'a Carried),
    /// Nothing shows where it starts: the call before it did not diverge.
    Unknown,
}

/// What a sequence call carries from the diverging call before it, as checked against its row.
struct Carried {
    /// Whether the row shows it.
    equal: bool,
    /// It, as [`brief`] shows it.
    brief: String,
}

/// Why one number of draws does not regenerate the report's calls, holding only what is small
/// ([`Report::show`] renders the one refused with): rendering a row takes as long as the row,
/// which the bound on regenerating does not count.
enum Mismatch {
    /// The generator makes no schedule for the counts.
    Schedule(String),
    /// Function `f`'s calls are not the `singles` and `sequences` the generator makes of it.
    Count { f: usize, singles: u64, sequences: u64 },
    /// Divergence `i`'s index is past the `made` calls.
    Past { i: usize, made: usize },
    /// Divergence `i` is not the call the generator makes at its index, of `function` (in a
    /// sequence when `sequence`), `call` ([`brief_call`]).
    Call { i: usize, function: usize, sequence: bool, call: String },
    /// The storage a sequence call carries from the diverging call before it.
    Carried(String),
    /// Divergence `i` has a SolidCore result on `deployment`, whose construction gives none.
    Result { i: usize, deployment: usize },
    /// The calls on deployments without a SolidCore construction no row or count holds.
    Unshown(u64),
}

impl Mismatch {
    /// How far regenerating got: the counts (0), then the calls (1).
    fn stage(&self) -> u8 {
        match self {
            Self::Schedule(_) | Self::Count { .. } => 0,
            _ => 1,
        }
    }
}

/// The bytes of a row's field a refusal shows.
const CLIPPED: usize = 96;

/// The entries of a list a refusal shows.
const BRIEF: usize = 4;

/// `s` quoted, cut after [`CLIPPED`] bytes with how long it is.
fn clip(s: &str) -> String {
    if s.len() <= CLIPPED {
        return format!("{s:?}");
    }
    format!("{:?}.. ({} bytes)", &s[..s.floor_char_boundary(CLIPPED)], s.len())
}

/// `s` cut after [`CLIPPED`] bytes with how long it is.
fn cut(s: &str) -> String {
    if s.len() <= CLIPPED {
        return s.to_string();
    }
    format!("{}.. ({} bytes)", &s[..s.floor_char_boundary(CLIPPED)], s.len())
}

/// The first [`BRIEF`] of `entries`, each clipped, with how many more there are.
fn brief(entries: &[impl AsRef<str>]) -> String {
    let shown: Vec<String> = entries.iter().take(BRIEF).map(|e| clip(e.as_ref())).collect();
    match entries.len().checked_sub(BRIEF).filter(|n| *n > 0) {
        Some(more) => format!("[{}, .. {more} more]", shown.join(", ")),
        None => format!("[{}]", shown.join(", ")),
    }
}

/// A call as a refusal shows it: its call data and value, briefly, and its starting storage
/// already shown by [`brief`].
fn brief_call(calldata: &str, value: &str, storage: &str) -> String {
    format!(
        "CallDoc {{ calldata: {}, value: {}, storage: {storage} }}",
        clip(calldata),
        clip(value)
    )
}

/// Storage as the harness renders it, `slot:value` hex.
fn render(s: &[(U256, U256)]) -> Vec<String> {
    s.iter().map(|(k, v)| format!("{k:x}:{v:x}")).collect()
}
