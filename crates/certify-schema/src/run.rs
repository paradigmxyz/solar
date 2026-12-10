//! What a run of the driver produces: its admission into a memory-capped cgroup, its verdict,
//! its record and its receipt manifest.

use crate::{Hex, Sha256, lean::ReplayReceipt};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A memory-capped cgroup's admission: the run's processes are all in a cgroup whose memory is
/// capped, without swap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Admission {
    /// What ran in it (`certify`, `replay`...).
    pub unit: String,
    /// The cgroup v2 path.
    pub cgroup: String,
    /// Its `memory.max`, in bytes; never unlimited.
    pub memory_max: u64,
    /// Its `memory.swap.max`, in bytes; 0.
    pub swap_max: u64,
    /// The process the run started in it.
    pub pid: u32,
    /// The processes under it in one sample, all in the cgroup, when sampled.
    pub processes: Option<u32>,
    /// What `memory.peak` read when the run ended, if the kernel has it.
    pub memory_peak: Option<u64>,
}

/// A run's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    /// The strongest tier: equivalence, termination, the spec and resources, all proved.
    Certified,
    /// The requested tier below the strongest holds (`COMPILED`, `FUNCTIONAL`...: see `tier`).
    Tier,
    /// Some theorems checked, but not the requested tier.
    Checked,
    /// The source is outside the subset; nothing was claimed.
    Blocked,
    /// A check refused: the claim does not hold, or could not be shown.
    Rejected,
    /// A lifecycle the kernel does not support.
    Unsupported,
    /// Inputs prepared, no proof run.
    Prepared,
    /// The driver could not run.
    Error,
}

/// One feature that blocked a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Blocked {
    /// The feature.
    pub feature: String,
    /// How many times it appears.
    pub count: u32,
    /// Where it first appears (`function f`...).
    pub first: String,
    /// What it is there.
    pub detail: String,
}

/// A run's verdict. `line` is the driver's last line exactly as it prints it, and `exit` its exit
/// status: both are stable, and reproducing a result means reproducing them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// The outcome.
    pub status: Status,
    /// The tier reached, for `TIER` and `CERTIFIED` (`certified`, `compiled`, `functional`...).
    pub tier: Option<String>,
    /// The run's name (`entry_f4f02513`).
    pub name: String,
    /// The contract.
    pub contract: Option<String>,
    /// The published theorem, when there is one.
    pub theorem: Option<String>,
    /// Its statement, whitespace collapsed, when there is one.
    pub statement: Option<String>,
    /// What blocked the run, for `BLOCKED`.
    pub blocked: Vec<Blocked>,
    /// The record's path.
    pub record: Option<String>,
    /// The last line the driver printed.
    pub line: String,
    /// The driver's exit status.
    pub exit: i32,
}

/// A run's record: what was proved, of what, with which inputs. The fields the driver and
/// reviewers rely on are typed; the rest of the record, whose keys depend on the route, is kept
/// as it is in the nested object `rest`. Every field is required and no key may appear twice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The run's name.
    pub name: String,
    /// The contract.
    pub contract: String,
    /// The outcome.
    pub status: Status,
    /// Each status apart (`equivalence`, `termination`, `spec`, `resources`, `vacuity`,
    /// `assumptions`, `excluded`, `environment`, `provenance`, `replay`, `strongest`,
    /// `source`...).
    #[serde(deserialize_with = "crate::strict::value_map")]
    pub statuses: BTreeMap<String, serde_json::Value>,
    /// Each end-to-end theorem's full statement.
    #[serde(deserialize_with = "crate::strict::map")]
    pub end_to_end_statement: BTreeMap<String, Option<String>>,
    /// The kernel replay of the published theorem's closure.
    pub replay: Option<ReplayReceipt>,
    /// The SHA-256 of the stage manifest the run checked.
    pub stage_manifest_sha256: Option<Sha256>,
    /// The digest of the source's frozen import closure the run compiled, as its request carries
    /// it; `null` for a run of a single source without one.
    pub source_closure_sha256: Option<Sha256>,
    /// What the claim leaves out or depends on, in words.
    pub caveats: Vec<String>,
    /// Everything else the route records, nested under its own key so that no route key can
    /// shadow a typed field.
    #[serde(deserialize_with = "crate::strict::value_map")]
    pub rest: BTreeMap<String, serde_json::Value>,
}

/// The code a run certified with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Code {
    /// The solar commit.
    pub commit: String,
    /// Whether its worktree was clean.
    pub clean: bool,
    /// The solidity-lean commit, and the inputs commit on it, if any.
    pub solidity_lean: String,
    /// What it is, in words.
    pub about: String,
}

/// The digests that bind a run to its artifacts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Hashes {
    /// The source's SHA-256.
    pub source_sha256: Sha256,
    /// The runtime bytecode.
    pub runtime_hex: Hex,
    /// Its SHA-256.
    pub runtime_sha256: Sha256,
    /// The compiler's version string.
    pub compiler: String,
    /// The solar binary's SHA-256.
    pub solar_sha256: Sha256,
    /// The stage manifest's SHA-256.
    pub stage_manifest_sha256: Sha256,
    /// Each exported file's SHA-256, by name.
    #[serde(deserialize_with = "crate::strict::map")]
    pub exports: BTreeMap<String, Sha256>,
}

/// A run's receipt manifest (`MANIFEST.json`): what was run, on what, its verdict, and the digest
/// of every receipt it left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunManifest {
    /// The code.
    pub code: Code,
    /// The command line.
    pub command: Vec<String>,
    /// The environment variables that change what the driver does, as they were set.
    #[serde(deserialize_with = "crate::strict::map")]
    pub env: BTreeMap<String, String>,
    /// The solar options.
    pub options: Vec<String>,
    /// The source file.
    pub source: String,
    /// The verdict.
    pub verdict: Verdict,
    /// The record's SHA-256.
    pub record_sha256: Sha256,
    /// The digests that bind the run.
    pub hashes: Hashes,
    /// The kernel replay.
    pub replay: Option<ReplayReceipt>,
    /// The negative tests' outcome lines.
    pub negatives: Vec<String>,
    /// Each memory-capped unit the run admitted.
    pub admission: Vec<Admission>,
    /// Every receipt file, relative to the manifest, and its SHA-256.
    #[serde(deserialize_with = "crate::strict::map")]
    pub receipts: BTreeMap<String, Sha256>,
}

/// The 2.0 to 2.2 shape of a [`Record`], which has no `source_closure_sha256` and whose replay
/// names no companion.
pub mod v2_1 {
    use super::{BTreeMap, Sha256, Status};
    use crate::lean::v2_3::{ReplayReceipt, upgrade_receipt};
    use serde::Deserialize;

    /// A [`super::Record`] as 2.0 to 2.2 wrote it.
    #[derive(Clone, Debug, PartialEq, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct Record {
        pub name: String,
        pub contract: String,
        pub status: Status,
        #[serde(deserialize_with = "crate::strict::value_map")]
        pub statuses: BTreeMap<String, serde_json::Value>,
        #[serde(deserialize_with = "crate::strict::map")]
        pub end_to_end_statement: BTreeMap<String, Option<String>>,
        pub replay: Option<ReplayReceipt>,
        pub stage_manifest_sha256: Option<Sha256>,
        pub caveats: Vec<String>,
        #[serde(deserialize_with = "crate::strict::value_map")]
        pub rest: BTreeMap<String, serde_json::Value>,
    }

    /// The record as the current version states it: a run without a frozen closure, whose
    /// replay covered the theorem alone.
    pub fn upgrade(r: Record) -> super::Record {
        super::Record {
            name: r.name,
            contract: r.contract,
            status: r.status,
            statuses: r.statuses,
            end_to_end_statement: r.end_to_end_statement,
            replay: r.replay.map(upgrade_receipt),
            stage_manifest_sha256: r.stage_manifest_sha256,
            source_closure_sha256: None,
            caveats: r.caveats,
            rest: r.rest,
        }
    }
}

/// The 2.0 to 2.3 shape of a [`RunManifest`], and the 2.3 shape of a [`Record`]: their replay
/// names no companion.
pub mod v2_3 {
    use super::{Admission, BTreeMap, Code, Hashes, Sha256, Status, Verdict};
    use crate::lean::v2_3::{ReplayReceipt, upgrade_receipt};
    use serde::Deserialize;

    /// A [`super::Record`] as 2.3 wrote it.
    #[derive(Clone, Debug, PartialEq, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct Record {
        pub name: String,
        pub contract: String,
        pub status: Status,
        #[serde(deserialize_with = "crate::strict::value_map")]
        pub statuses: BTreeMap<String, serde_json::Value>,
        #[serde(deserialize_with = "crate::strict::map")]
        pub end_to_end_statement: BTreeMap<String, Option<String>>,
        pub replay: Option<ReplayReceipt>,
        pub stage_manifest_sha256: Option<Sha256>,
        pub source_closure_sha256: Option<Sha256>,
        pub caveats: Vec<String>,
        #[serde(deserialize_with = "crate::strict::value_map")]
        pub rest: BTreeMap<String, serde_json::Value>,
    }

    /// A [`super::RunManifest`] as 2.0 to 2.3 wrote it.
    #[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct RunManifest {
        pub code: Code,
        pub command: Vec<String>,
        #[serde(deserialize_with = "crate::strict::map")]
        pub env: BTreeMap<String, String>,
        pub options: Vec<String>,
        pub source: String,
        pub verdict: Verdict,
        pub record_sha256: Sha256,
        pub hashes: Hashes,
        pub replay: Option<ReplayReceipt>,
        pub negatives: Vec<String>,
        pub admission: Vec<Admission>,
        #[serde(deserialize_with = "crate::strict::map")]
        pub receipts: BTreeMap<String, Sha256>,
    }

    /// The record as the current version states it: its replay covered the theorem alone.
    pub fn upgrade_record(r: Record) -> super::Record {
        super::Record {
            name: r.name,
            contract: r.contract,
            status: r.status,
            statuses: r.statuses,
            end_to_end_statement: r.end_to_end_statement,
            replay: r.replay.map(upgrade_receipt),
            stage_manifest_sha256: r.stage_manifest_sha256,
            source_closure_sha256: r.source_closure_sha256,
            caveats: r.caveats,
            rest: r.rest,
        }
    }

    /// The manifest as the current version states it: its replay covered the theorem alone.
    pub fn upgrade_manifest(m: RunManifest) -> super::RunManifest {
        let RunManifest {
            code,
            command,
            env,
            options,
            source,
            verdict,
            record_sha256,
            hashes,
            replay,
            negatives,
            admission,
            receipts,
        } = m;
        super::RunManifest {
            code,
            command,
            env,
            options,
            source,
            verdict,
            record_sha256,
            hashes,
            replay: replay.map(upgrade_receipt),
            negatives,
            admission,
            receipts,
        }
    }
}
