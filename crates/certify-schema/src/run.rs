//! What a run of the driver produces: its admission into a memory-capped cgroup, its verdict,
//! its record and its receipt manifest.

use crate::{Hex, Sha256, lean::ReplayReceipt};
use serde::{
    Deserialize, Serialize,
    de::{self, Error as _, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt, marker::PhantomData};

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
/// as it is in `rest`. Every typed field is required, and no key may appear twice, among the
/// typed fields or the rest.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    pub statuses: BTreeMap<String, serde_json::Value>,
    /// Each end-to-end theorem's full statement.
    pub end_to_end_statement: BTreeMap<String, Option<String>>,
    /// The kernel replay of the published theorem's closure.
    pub replay: Option<ReplayReceipt>,
    /// The SHA-256 of the stage manifest the run checked.
    pub stage_manifest_sha256: Option<Sha256>,
    /// What the claim leaves out or depends on, in words.
    pub caveats: Vec<String>,
    /// Everything else the route records.
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

impl<'de> Deserialize<'de> for Record {
    /// Read field by field rather than with `#[serde(flatten)]`, which would read the typed
    /// fields from a buffer that accepts any shape.
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(RecordVisitor)
    }
}

struct RecordVisitor;

impl<'de> Visitor<'de> for RecordVisitor {
    type Value = Record;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a record")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Record, A::Error> {
        fn once<T, E: de::Error>(slot: &mut Option<T>, key: &str, value: T) -> Result<(), E> {
            match slot.replace(value) {
                None => Ok(()),
                Some(_) => Err(E::custom(format_args!("duplicate key `{key}`"))),
            }
        }
        fn need<T, E: de::Error>(slot: Option<T>, key: &'static str) -> Result<T, E> {
            slot.ok_or_else(|| E::missing_field(key))
        }

        let mut name = None;
        let mut contract = None;
        let mut status = None;
        let mut statuses = None;
        let mut end_to_end_statement = None;
        let mut replay = None;
        let mut stage_manifest_sha256 = None;
        let mut caveats = None;
        let mut rest = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "name" => once(&mut name, &key, map.next_value()?)?,
                "contract" => once(&mut contract, &key, map.next_value()?)?,
                "status" => once(&mut status, &key, map.next_value()?)?,
                "statuses" => {
                    once(&mut statuses, &key, map.next_value_seed(crate::strict::ValueMapSeed)?)?
                }
                "end_to_end_statement" => once(
                    &mut end_to_end_statement,
                    &key,
                    map.next_value_seed(crate::strict::MapSeed(PhantomData))?,
                )?,
                "replay" => once(&mut replay, &key, map.next_value()?)?,
                "stage_manifest_sha256" => {
                    once(&mut stage_manifest_sha256, &key, map.next_value()?)?
                }
                "caveats" => once(&mut caveats, &key, map.next_value()?)?,
                _ => {
                    let value = map.next_value_seed(crate::strict::StrictValue)?;
                    if rest.insert(key.clone(), value).is_some() {
                        return Err(A::Error::custom(format_args!("duplicate key `{key}`")));
                    }
                }
            }
        }
        Ok(Record {
            name: need(name, "name")?,
            contract: need(contract, "contract")?,
            status: need(status, "status")?,
            statuses: need(statuses, "statuses")?,
            end_to_end_statement: need(end_to_end_statement, "end_to_end_statement")?,
            replay: need(replay, "replay")?,
            stage_manifest_sha256: need(stage_manifest_sha256, "stage_manifest_sha256")?,
            caveats: need(caveats, "caveats")?,
            rest,
        })
    }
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
