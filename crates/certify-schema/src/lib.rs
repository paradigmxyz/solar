//! The versioned JSON interchange of solar's certification.
//!
//! Everything solar's exporters hand to Lean, and everything the certification driver reads back,
//! crosses as one of the [`Document`]s here, never as text another program scrapes. Each file is
//! an [`Envelope`]: the schema's identifier, its [`Version`], the document's [`Kind`] and its
//! body.
//!
//! The types that mirror a Lean inductive (the backend stages in [`stage`], the specification in
//! [`spec`]) use the JSON that Lean's `deriving ToJson, FromJson` writes and reads for it: a
//! constructor without fields is its name as a string, one with fields is an object with the
//! constructor's name as its only key and an object of its named fields as the value, a structure
//! is an object of its fields, a pair is a two-element array and `Option` is `null` or the
//! value. A product of three or more components is right-nested pairs, as Lean's `α × β × γ` is
//! `α × (β × γ)`: `[a, [b, c]]`. Numbers that can exceed 2^53 never cross as JSON numbers: a
//! 256-bit word is a [`Word`] and an integer of the specification language an [`Int`], both
//! strings.
//!
//! # Reading
//!
//! Readers are strict ([`strict`]): a document with a key twice, a struct written as an array, a
//! constructor in another shape than the one above, a missing field or an unknown one is refused,
//! so a document is never half read.
//!
//! # Versioning
//!
//! [`VERSION`] is `major.minor`. A reader decodes a document with the decoder [`DECODERS`] lists
//! for its kind at exactly its version; a document at a version without its own decoder is
//! refused, never read as another version. A release that changes a kind's wire shape adds a
//! decoder for that kind at the new version and keeps the earlier ones, each reading its own
//! version's shape. A change that only adds (a new kind, a new field) raises the minor version;
//! any other change raises the major one. Versions before 2.0 were unreleased drafts on
//! development branches and are not readable.
//!
//! A writer writes each document at the lowest version that states it ([`Document::version`]):
//! 2.7 only adds the kind `creation_code`, so a document that is none and names none is written
//! at [`BASE_VERSION`], as readers of that version read it.
//!
//! `schema/solar-certify.schema.json` is the JSON Schema of this crate's types, a byte copy of
//! `schema/history/<VERSION>.schema.json`, and `schema/versions.json` the SHA-256 of the history
//! file of every released version: the crate's tests fail when the types change without a new
//! version, or when a released version's schema changes. See the crate's README.

#![cfg_attr(not(test), warn(unused_crate_dependencies))]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(test)]
use snapbox as _;

pub mod binding;
pub mod cert;
pub mod closure;
pub mod creation;
pub mod differential;
pub mod interface;
pub mod invariant;
pub mod invariant_deployment;
pub mod lean;
pub mod library_pins;
pub mod loops;
pub mod manifest;
pub mod num;
pub mod pins;
pub mod request;
pub mod run;
pub mod source;
pub mod spec;
pub mod spec_apply;
pub mod stage;
pub mod strict;

pub use num::{Hex, Int, Sha256, Word};

use serde::{
    Deserialize, Serialize,
    de::{self, Error as _, MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{fmt, str::FromStr};

/// The schema's identifier, the `schema` field of every [`Envelope`].
pub const SCHEMA_ID: &str = "solar-certify";

/// The schema's version: the version of this crate's types, which every kind reads at.
pub const VERSION: Version = V2_7;

/// The version a document is written at when nothing in it needs a later one
/// ([`Document::version`]). 2.7 adds only the kind `creation_code`, so every other document is
/// written as 2.6 wrote it, which readers of 2.6 read.
pub const BASE_VERSION: Version = V2_6;

/// A schema version, written `"major.minor"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    /// Raised by any change that is not purely additive.
    pub major: u32,
    /// Raised by an addition: a new document kind or a new field.
    pub minor: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || format!("version {s:?} is not MAJOR.MINOR");
        let (major, minor) = s.split_once('.').ok_or_else(bad)?;
        let part = |p: &str| -> Result<u32, String> {
            if p.is_empty()
                || (p.len() > 1 && p.starts_with('0'))
                || !p.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(bad());
            }
            p.parse().map_err(|_| bad())
        };
        Ok(Self { major: part(major)?, minor: part(minor)? })
    }
}

impl Serialize for Version {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(D::Error::custom)
    }
}

/// A document of a kind at a version this reader has no decoder for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionError {
    /// The document's kind.
    pub kind: Kind,
    /// The document's version.
    pub version: Version,
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{SCHEMA_ID} has no decoder for a {} document at version {} (it reads one at",
            self.kind, self.version
        )?;
        for (i, v) in readable_versions(self.kind).enumerate() {
            write!(f, "{}{v}", if i == 0 { " " } else { ", " })?;
        }
        f.write_str(")")
    }
}

impl std::error::Error for VersionError {}

macro_rules! documents {
    ($($(#[$doc:meta])* $variant:ident($ty:ty) = $name:literal,)*) => {
        /// The kind of a document, the `kind` field of its [`Envelope`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        pub enum Kind {
            $($(#[$doc])* #[serde(rename = $name)] $variant,)*
        }

        impl Kind {
            /// Every kind, in the order they are declared.
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            /// The kind's name, as the `kind` field writes it.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }

        /// A document's body, by kind.
        #[derive(Clone, Debug, PartialEq)]
        #[allow(clippy::large_enum_variant)]
        pub enum Document {
            $($(#[$doc])* $variant($ty),)*
        }

        impl Document {
            /// The document's kind.
            pub const fn kind(&self) -> Kind {
                match self {
                    $(Self::$variant(_) => Kind::$variant,)*
                }
            }

            /// The version the document is written at: the lowest that states it. A
            /// `creation_code`, and a `certify_request` that names one, is written at 2.7, which
            /// adds the kind; every other document at [`BASE_VERSION`].
            pub fn version(&self) -> Version {
                match self {
                    Self::CreationCode(_) => V2_7,
                    Self::CertifyRequest(r)
                        if r.documents.iter().any(|d| d.kind == Kind::CreationCode) =>
                    {
                        V2_7
                    }
                    _ => BASE_VERSION,
                }
            }

            fn body(&self) -> serde_json::Result<serde_json::Value> {
                match self {
                    $(Self::$variant(b) => serde_json::to_value(b),)*
                }
            }
        }

        $(
            impl From<$ty> for Document {
                fn from(body: $ty) -> Self {
                    Self::$variant(body)
                }
            }

            impl Body for $ty {
                const KIND: Kind = Kind::$variant;

                fn from_document(document: Document) -> Option<Self> {
                    match document {
                        Document::$variant(b) => Some(b),
                        _ => None,
                    }
                }
            }
        )*

        /// The JSON Schema of every document at [`VERSION`]: an [`Envelope`] whose `body` matches
        /// its `kind`. Every property of every object is required.
        #[cfg(feature = "schema")]
        pub fn json_schema() -> schemars::Schema {
            let mut generator = schemars::SchemaGenerator::new(
                schemars::generate::SchemaSettings::draft2020_12(),
            );
            let variants: Vec<serde_json::Value> = vec![$({
                let body = generator.subschema_for::<$ty>();
                let mut variant = serde_json::json!({
                    "type": "object",
                    "properties": {
                        "schema": { "const": SCHEMA_ID },
                        "version": { "enum": written_versions(Kind::$variant) },
                        "kind": { "const": $name },
                        "body": body,
                    },
                    "additionalProperties": false,
                });
                if let Some(rules) = variant_rules(Kind::$variant) {
                    variant["allOf"] = serde_json::json!([rules]);
                }
                variant
            },)*];
            let mut root = schemars::json_schema!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "$id": "https://github.com/paradigmxyz/solar/blob/main/crates/certify-schema/schema/solar-certify.schema.json",
                "title": "solar-certify",
                "description": format!(
                    "The JSON interchange of solar's certification, version {VERSION}. Generated from crates/certify-schema; do not edit."
                ),
                "oneOf": variants,
            });
            let defs = generator.take_definitions(true);
            root.insert("$defs".into(), serde_json::Value::Object(defs));
            let mut value = root.to_value();
            require_every_property(&mut value);
            sort_keys(&mut value);
            schemars::Schema::try_from(value).expect("the schema is an object")
        }
    };
}

documents! {
    /// One backend stage: lowered MIR, scheduled EVM IR or EVM IR after a pass ([`stage::Stage`]).
    Stage(stage::Stage) = "stage",
    /// What binds a contract's stages to its source, compiler, options and bytecode
    /// ([`manifest::StageManifest`]).
    StageManifest(manifest::StageManifest) = "stage_manifest",
    /// Where stack scheduling put each MIR block and value ([`manifest::Schedule`]).
    Schedule(manifest::Schedule) = "schedule",
    /// A contract's external interface, linearization and NatSpec ([`interface::Interface`]).
    Interface(interface::Interface) = "interface",
    /// solar-verify's export of a source's specifications ([`spec::SpecExport`]).
    SpecExport(spec::SpecExport) = "spec_export",
    /// What each SSA term at every loop head denotes ([`loops::LoopHeads`]).
    LoopHeads(loops::LoopHeads) = "loop_heads",
    /// The source's loops, recursion and the features outside the certified subset
    /// ([`source::SourceFacts`]).
    SourceFacts(source::SourceFacts) = "source_facts",
    /// The pinned inputs of a run ([`pins::Pins`]).
    Pins(pins::Pins) = "pins",
    /// An untrusted assembly certificate the kernel re-checks ([`cert::AsmCert`]).
    AsmCert(cert::AsmCert) = "asm_cert",
    /// What Lean checked of a generated module ([`lean::LeanReport`]).
    LeanReport(lean::LeanReport) = "lean_report",
    /// The kernel replay of a theorem's closure ([`lean::ReplayReceipt`]).
    ReplayReceipt(lean::ReplayReceipt) = "replay_receipt",
    /// A memory-capped cgroup's admission ([`run::Admission`]).
    Admission(run::Admission) = "admission",
    /// A run's verdict ([`run::Verdict`]).
    Verdict(run::Verdict) = "verdict",
    /// A run's record ([`run::Record`]).
    Record(run::Record) = "record",
    /// A run's receipt manifest: what was run, on what, and the digests of its outputs
    /// ([`run::RunManifest`]).
    RunManifest(run::RunManifest) = "run_manifest",
    /// What the driver asks Lean to prove ([`request::CertifyRequest`]).
    CertifyRequest(request::CertifyRequest) = "certify_request",
    /// solc's compact AST of a source, from the pinned solc ([`source::SolcAst`]).
    SolcAst(source::SolcAst) = "solc_ast",
    /// The binding gate's inventory ([`binding::BindingInventory`]).
    BindingInventory(binding::BindingInventory) = "binding_inventory",
    /// The binding gate's report ([`binding::BindingReport`]).
    BindingReport(binding::BindingReport) = "binding_report",
    /// Untrusted loop resource numbers the kernel re-checks ([`cert::LoopFuel`]).
    LoopFuel(cert::LoopFuel) = "loop_fuel",
    /// A loop function's invariant candidates ([`invariant::LoopCandidate`]).
    LoopCandidate(invariant::LoopCandidate) = "loop_candidate",
    /// The backend proof modules a run composes with ([`request::BackendOutput`]).
    BackendOutput(request::BackendOutput) = "backend_output",
    /// A loop function's cut-point leaves, from Lean, for invariant inference
    /// ([`invariant::LoopLeaves`]).
    LoopLeaves(invariant::LoopLeaves) = "loop_leaves",
    /// Specifications applied to a pinned source tree ([`spec_apply::SpecApplication`]).
    SpecApplication(spec_apply::SpecApplication) = "spec_application",
    /// The differential harness's report of one contract
    /// ([`differential::SourceDifferential`]).
    SourceDifferential(differential::SourceDifferential) = "source_differential",
    /// A request's creation code and constructor arguments ([`creation::CreationCode`]).
    CreationCode(creation::CreationCode) = "creation_code",
}

/// The versions a document of `kind` is written at, as the JSON Schema of [`VERSION`] lists
/// them: a `creation_code` only at 2.7, every other kind at [`BASE_VERSION`] or 2.7.
#[cfg(feature = "schema")]
fn written_versions(kind: Kind) -> Vec<String> {
    match kind {
        Kind::CreationCode => vec![V2_7.to_string()],
        _ => vec![BASE_VERSION.to_string(), V2_7.to_string()],
    }
}

/// What a kind's documents must also hold that its body's type does not state, as JSON Schema:
/// a `certify_request` names at most one `creation_code`, and none at [`BASE_VERSION`], before
/// 2.7 adds the kind (as [`refuse_creation_code`] and [`rules`] refuse them).
#[cfg(feature = "schema")]
fn variant_rules(kind: Kind) -> Option<serde_json::Value> {
    let creation =
        serde_json::json!({ "properties": { "kind": { "const": Kind::CreationCode.name() } } });
    match kind {
        Kind::CertifyRequest => Some(serde_json::json!({
            "properties": { "body": { "properties": { "documents": {
                "contains": creation, "minContains": 0, "maxContains": 1,
            } } } },
            "if": { "properties": { "version": { "const": BASE_VERSION.to_string() } } },
            "then": { "properties": { "body": { "properties": { "documents": {
                "not": { "contains": creation },
            } } } } },
        })),
        _ => None,
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Reads a document's body, the JSON text of its envelope's `body`, as one version wrote it.
pub type Decoder = fn(&str) -> serde_json::Result<Document>;

/// The decoder of a version whose wire shape for `T` is this crate's.
fn decode<T: Body + de::DeserializeOwned>(body: &str) -> serde_json::Result<Document> {
    strict::from_str::<T>(body).map(Into::into)
}

/// A 2.0 `spec_export`, read as the current version states it ([`spec::v2_0::upgrade`]), or
/// refused with why it cannot be.
fn decode_spec_export_2_0(body: &str) -> serde_json::Result<Document> {
    let export = strict::from_str::<spec::v2_0::SpecExport>(body)?;
    let export = spec::v2_0::upgrade(export).map_err(|e| {
        serde_json::Error::custom(format_args!(
            "a version 2.0 spec_export that 2.1 cannot state: {e}"
        ))
    })?;
    Ok(export.into())
}

/// A 2.0 or 2.1 `pins`, read as 2.2 states it ([`pins::v2_1::upgrade`]), or refused with why
/// it cannot be.
fn decode_pins_2_1(body: &str) -> serde_json::Result<Document> {
    let pins = strict::from_str::<pins::v2_1::Pins>(body)?;
    let pins = pins::v2_1::upgrade(pins).map_err(|e| {
        serde_json::Error::custom(format_args!("a version 2.1 pins that 2.2 cannot state: {e}"))
    })?;
    Ok(pins.into())
}

/// A 2.0, 2.1 or 2.2 `certify_request`, read as the current version states it
/// ([`request::v2_1::upgrade`]): a run without a frozen source closure, refused as the
/// current version is when its Lean budget is not one a part may run with, and when it names a
/// `creation_code`, which 2.7 adds.
fn decode_certify_request_2_1(body: &str, version: Version) -> serde_json::Result<Document> {
    refuse_creation_code(request::v2_1::upgrade(strict::from_str(body)?), version)
}

/// A `certify_request` at the current version, refused when its Lean budget is not one a part
/// may run with ([`request::LeanOptions::validate`]) or when it names more than one
/// `creation_code`.
fn decode_certify_request(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<request::CertifyRequest>(body)?.into())
}

/// A 2.6 `certify_request`: the current shape, refused as the current version is when its
/// Lean budget is not one a part may run with, and when it names a `creation_code`, which 2.7
/// adds.
fn decode_certify_request_2_6(body: &str) -> serde_json::Result<Document> {
    refuse_creation_code(strict::from_str(body)?, V2_6)
}

/// `request`, of `version` before 2.7, refused when it names a `creation_code`, which 2.7 adds,
/// and as the current version refuses it ([`rules`]).
fn refuse_creation_code(
    request: request::CertifyRequest,
    version: Version,
) -> serde_json::Result<Document> {
    if request.documents.iter().any(|d| d.kind == Kind::CreationCode) {
        return Err(serde_json::Error::custom(format_args!(
            "a version {version} certify_request names a creation_code document, which version 2.7 adds"
        )));
    }
    checked(request.into())
}

/// A `creation_code`, refused when it does not hold by itself
/// ([`creation::CreationCode::validate`]).
fn decode_creation_code(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<creation::CreationCode>(body)?.into())
}

/// A 2.3, 2.4 or 2.5 `certify_request`, read as the current version states it
/// ([`request::v2_5::upgrade`]): no module with a budget of its own, refused as the current
/// version is when its Lean budget is not one a part may run with, and when it names a
/// `creation_code`, which 2.7 adds.
fn decode_certify_request_2_5(body: &str, version: Version) -> serde_json::Result<Document> {
    refuse_creation_code(request::v2_5::upgrade(strict::from_str(body)?), version)
}

/// A 2.0, 2.1 or 2.2 `record`, read as the current version states it ([`run::v2_1::upgrade`]): a
/// run without a frozen source closure.
fn decode_record_2_1(body: &str) -> serde_json::Result<Document> {
    Ok(run::v2_1::upgrade(strict::from_str(body)?).into())
}

/// A `source_facts` at the current version, refused when it does not hold for its loops
/// ([`source::SourceFacts::validate`]).
fn decode_source_facts(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<source::SourceFacts>(body)?.into())
}

/// A 2.0, 2.1 or 2.2 `source_facts`, read as the current version states it
/// ([`source::v2_1::upgrade`]): one without loops; one with loops is refused, with why.
fn decode_source_facts_2_1(body: &str, version: Version) -> serde_json::Result<Document> {
    let facts = strict::from_str::<source::v2_1::SourceFacts>(body)?;
    let facts = source::v2_1::upgrade(facts).map_err(|e| {
        serde_json::Error::custom(format_args!(
            "a version {version} source_facts that the current version cannot state: {e}"
        ))
    })?;
    Ok(facts.into())
}

/// A `spec_export` at the current version, refused when its closure does not hold
/// ([`spec::SpecClosure::validate`]).
fn decode_spec_export(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<spec::SpecExport>(body)?.into())
}

/// A `spec_export` of 2.1 to 2.3, read as the current version states it
/// ([`spec::v2_3::upgrade`]): an export of one file.
fn decode_spec_export_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(spec::v2_3::upgrade(strict::from_str(body)?).into())
}

/// A `loop_heads` at the current version, refused when its closure does not hold
/// ([`spec::SpecClosure::validate`]).
fn decode_loop_heads(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<loops::LoopHeads>(body)?.into())
}

/// A `loop_heads` of 2.0 to 2.3, read as the current version states it
/// ([`loops::v2_3::upgrade`]): the heads of one file.
fn decode_loop_heads_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(loops::v2_3::upgrade(strict::from_str(body)?).into())
}

/// A `source_differential`: a check that ran or one that stopped, each read strictly
/// ([`differential::SourceDifferential::read`]).
fn decode_source_differential(body: &str) -> serde_json::Result<Document> {
    differential::SourceDifferential::read(body).map(Into::into)
}

/// A `solc_ast` at the current version, refused when its closure does not hold
/// ([`source::SolcAst::validate`]).
fn decode_solc_ast(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<source::SolcAst>(body)?.into())
}

/// A 2.3 document of a kind whose words may use `BinOp::Mod` (`loop_leaves`, `loop_candidate`):
/// one that uses it is refused, since 2.4 adds it.
fn refuse_mod<T: de::DeserializeOwned + Body + UsesBinOp>(
    body: &str,
    kind: Kind,
) -> serde_json::Result<Document> {
    let doc = strict::from_str::<T>(body)?;
    if doc.uses(invariant::BinOp::Mod) {
        return Err(serde_json::Error::custom(format_args!(
            "a version 2.3 {kind} uses the word operation mod, which version 2.4 adds"
        )));
    }
    Ok(doc.into())
}

/// A document whose words can use a `BinOp`.
trait UsesBinOp {
    fn uses(&self, op: invariant::BinOp) -> bool;
}

impl UsesBinOp for invariant::LoopLeaves {
    fn uses(&self, op: invariant::BinOp) -> bool {
        Self::uses(self, op)
    }
}

impl UsesBinOp for invariant::LoopCandidate {
    fn uses(&self, op: invariant::BinOp) -> bool {
        Self::uses(self, op)
    }
}

/// A `solc_ast` of a version before the closure, read as the current version states it
/// ([`source::v2_3::upgrade`]): a run of one source.
fn decode_solc_ast_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(source::v2_3::upgrade(strict::from_str(body)?).into())
}

/// A 2.0, 2.1 or 2.2 document of a shape `T` that names no loop (`loop_leaves`, `loop_candidate`):
/// read, to refuse a malformed one as such, then refused, since only the contract's source facts
/// and routes can tell which loop it is about.
fn refuse_unnamed_loop<T: de::DeserializeOwned>(
    body: &str,
    kind: Kind,
    version: Version,
) -> serde_json::Result<Document> {
    strict::from_str::<T>(body)?;
    Err(serde_json::Error::custom(format_args!(
        "a version {version} {kind} names no loop, and the current version names it by its index in the contract's source_facts.loops; write it again"
    )))
}

/// A `lean_report` at the current version, refused when its companions or capabilities do not
/// hold ([`lean::LeanReport::validate`]).
fn decode_lean_report(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<lean::LeanReport>(body)?.into())
}

/// A `lean_report` of 2.0 to 2.3, read as the current version states it
/// ([`lean::v2_3::upgrade_report`]): no companion and no capability; one with a class 2.4 adds
/// is refused, with why.
fn decode_lean_report_2_3(body: &str, version: Version) -> serde_json::Result<Document> {
    let report = strict::from_str::<lean::v2_3::LeanReport>(body)?;
    let report = lean::v2_3::upgrade_report(report).map_err(|e| {
        serde_json::Error::custom(format_args!(
            "a version {version} lean_report that the current version cannot state: {e}"
        ))
    })?;
    Ok(report.into())
}

/// A `replay_receipt` at the current version, refused when it binds no statement digest
/// (`statement_sha256` is `null`); only one of 2.0 to 2.3 reads without it.
fn decode_replay_receipt(body: &str) -> serde_json::Result<Document> {
    let receipt = strict::from_str::<lean::ReplayReceipt>(body)?;
    if receipt.statement_sha256.is_none() {
        return Err(serde_json::Error::custom(
            "a replay_receipt whose statement_sha256 is null: the replayed statement's digest is \
             required",
        ));
    }
    Ok(receipt.into())
}

/// A `replay_receipt` of 2.0 to 2.3, read as the current version states it
/// ([`lean::v2_3::upgrade_receipt`]): a replay of the theorem alone.
fn decode_replay_receipt_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(lean::v2_3::upgrade_receipt(strict::from_str(body)?).into())
}

/// An `asm_cert` at the current version, refused when the fields its route reads do not hold
/// ([`cert::AsmCert::validate`]).
fn decode_asm_cert(body: &str) -> serde_json::Result<Document> {
    checked(strict::from_str::<cert::AsmCert>(body)?.into())
}

/// A document at the current version, refused when the rules its decoder checks beyond its shape
/// do not hold ([`rules`]).
fn checked(document: Document) -> serde_json::Result<Document> {
    rules(&document).map_err(serde_json::Error::custom)?;
    Ok(document)
}

/// Whether a document holds the rules the current version's decoder of its kind checks beyond
/// its shape, or why not, in the words that decoder refuses it with: a `source_facts`'s loops, a
/// `spec_export`'s and a `loop_heads`' closure, a `solc_ast`'s closure, a `lean_report`'s
/// companions and capabilities, an `asm_cert`'s route fields, a `certify_request`'s Lean budget
/// and its one `creation_code` at most, a `source_differential`'s report and a
/// `creation_code`'s digest. [`Envelope::try_to_json`] refuses what it refuses, so that
/// what is written reads back.
fn rules(document: &Document) -> Result<(), String> {
    let (what, why) = match document {
        Document::SourceFacts(d) => ("a source_facts whose loops do not hold", d.validate()),
        Document::SpecExport(d) => (
            "a spec_export whose closure does not hold",
            d.closure.as_ref().map_or(Ok(()), spec::SpecClosure::validate),
        ),
        Document::LoopHeads(d) => (
            "a loop_heads whose closure does not hold",
            d.closure.as_ref().map_or(Ok(()), spec::SpecClosure::validate),
        ),
        Document::SolcAst(d) => ("a solc_ast whose closure does not hold", d.validate()),
        Document::LeanReport(d) => {
            ("a lean_report whose companions or capabilities do not hold", d.validate())
        }
        Document::AsmCert(d) => ("an asm_cert whose route's fields do not hold", d.validate()),
        Document::CertifyRequest(d) => {
            d.lean.validate().map_err(|e| {
                format!("a certify_request whose Lean budget a part may not run with: {e}")
            })?;
            let creation = d.documents.iter().filter(|d| d.kind == Kind::CreationCode).count();
            if creation > 1 {
                return Err(format!(
                    "a certify_request names {creation} creation_code documents; it names at most one"
                ));
            }
            return Ok(());
        }
        Document::CreationCode(d) => return d.validate(),
        Document::SourceDifferential(d) => {
            return match d {
                differential::SourceDifferential::Ran(r) => r.validate(),
                differential::SourceDifferential::Stopped(s) => s.validate(),
            };
        }
        _ => return Ok(()),
    };
    why.map_err(|e| format!("{what}: {}", e.join("; ")))
}

/// An `asm_cert` of 2.0 to 2.4, read as the current version states it
/// ([`cert::v2_4::upgrade`]): without a memory bound; one of route `runContexts`,
/// `knownContexts` or `boundedMemory` is refused, since 2.5 adds them.
fn decode_asm_cert_2_4(body: &str, version: Version) -> serde_json::Result<Document> {
    let doc = strict::from_str::<cert::v2_4::AsmCert>(body)?;
    let added =
        [cert::AsmRoute::RunContexts, cert::AsmRoute::KnownContexts, cert::AsmRoute::BoundedMemory];
    if added.contains(&doc.route) {
        return Err(serde_json::Error::custom(format_args!(
            "a version {version} asm_cert has the route {}, which version 2.5 adds",
            doc.route.name()
        )));
    }
    Ok(cert::v2_4::upgrade(doc).into())
}

/// A 2.3 `record`, read as the current version states it ([`run::v2_3::upgrade_record`]): its
/// replay covered the theorem alone.
fn decode_record_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(run::v2_3::upgrade_record(strict::from_str(body)?).into())
}

/// A `run_manifest` of 2.0 to 2.3, read as the current version states it
/// ([`run::v2_3::upgrade_manifest`]): its replay covered the theorem alone.
fn decode_run_manifest_2_3(body: &str) -> serde_json::Result<Document> {
    Ok(run::v2_3::upgrade_manifest(strict::from_str(body)?).into())
}

const V2_0: Version = Version { major: 2, minor: 0 };
const V2_1: Version = Version { major: 2, minor: 1 };
const V2_2: Version = Version { major: 2, minor: 2 };
const V2_3: Version = Version { major: 2, minor: 3 };
const V2_4: Version = Version { major: 2, minor: 4 };
const V2_5: Version = Version { major: 2, minor: 5 };
const V2_6: Version = Version { major: 2, minor: 6 };
const V2_7: Version = Version { major: 2, minor: 7 };

/// Every document this crate reads: its kind, the version it was written at, and the decoder of
/// that version's wire shape. A version is read only by its own row; a kind at a version without
/// a row is refused.
///
/// 2.7 added the kind `creation_code` ([`creation::CreationCode`]), read only at 2.7, which a
/// 2.7 `certify_request` may name once; a 2.0 to 2.6 request that names one is refused. Every
/// kind's 2.6 shape is its 2.7 shape, so a document that is no `creation_code` and names none is
/// still written at 2.6 ([`Document::version`]).
///
/// 2.6 added `certify_request`'s `lean.budgets`, each module's own Lean budget, which a 2.6
/// request requires (with every value within its cap, [`request::LeanOptions::validate`]) and a
/// 2.0 to 2.5 one reads as `{}`; a 2.0 to 2.5 one that names it is refused. Every other kind's
/// 2.5 shape is its 2.6 shape.
///
/// 2.5 added `asm_cert`'s routes `runContexts`, `knownContexts` and `boundedMemory`, for which
/// a 2.0 to 2.4 `asm_cert` is refused, and its `mem`, the memory bound of `boundedMemory`, which
/// a 2.0 to 2.4 one reads as null. Every other kind's 2.4 shape is its 2.5 shape.
///
/// 2.4 added the `closure` of `solc_ast` (the closure's listing and every unit's AST),
/// `spec_export` and `loop_heads` (the files the export read), which a 2.0 to 2.3 one reads as
/// null, the tree words' `BinOp::Mod`, for which a 2.3 `loop_leaves` or `loop_candidate` that
/// uses it is refused, the kind `source_differential`, read only at 2.4, and the non-vacuity
/// fields: `lean_report`'s `capabilities` and each theorem's `companion_of`, and the
/// `companion` of a `replay_receipt` and of the replay a `record` or `run_manifest` holds,
/// which a 2.0 to 2.3 one reads as empty and null; a 2.0 to 2.3 `lean_report` whose theorem has
/// a class 2.4 adds (`nonvacuity_missing`, `nonvacuity_failed`) is refused. The same replays
/// add `statement_sha256`, the replayed statement's digest, which a 2.4 `replay_receipt`
/// requires and a 2.0 to 2.3 one reads as null. Every other kind's 2.3 shape is its 2.4 shape.
///
/// 2.3 added `certify_request`'s and `record`'s `source_closure_sha256`, which a 2.0, 2.1 or 2.2
/// one reads as null (a run without a frozen closure), each `source_facts` loop's `parent` and
/// `exits`, and the `loop` that `loop_leaves` and `loop_candidate` are about: at 2.0, 2.1 and 2.2 a
/// `source_facts` without loops reads as 2.3 states it, and any other document of these kinds is
/// refused, with why. Every other kind's 2.2 shape is its 2.3 shape. 2.2 added `pins`'
/// `PackagePin::sha256`, so a 2.0 or 2.1 `pins` reads only when it pins no package; every other
/// kind's 2.1 shape is its 2.2 shape. 2.1 added `spec_export`'s `ContractExport.ghost_sets` and
/// `FnFacts.unclassified`, and moved the ghost assignments out of the bundle; every other kind's
/// 2.0 shape is its 2.1 shape.
pub const DECODERS: &[(Kind, Version, Decoder)] = &[
    (Kind::Stage, V2_7, decode::<stage::Stage>),
    (Kind::StageManifest, V2_7, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_7, decode::<manifest::Schedule>),
    (Kind::Interface, V2_7, decode::<interface::Interface>),
    (Kind::SpecExport, V2_7, decode_spec_export),
    (Kind::LoopHeads, V2_7, decode_loop_heads),
    (Kind::SourceFacts, V2_7, decode_source_facts),
    (Kind::Pins, V2_7, decode::<pins::Pins>),
    (Kind::AsmCert, V2_7, decode_asm_cert),
    (Kind::LeanReport, V2_7, decode_lean_report),
    (Kind::ReplayReceipt, V2_7, decode_replay_receipt),
    (Kind::Admission, V2_7, decode::<run::Admission>),
    (Kind::Verdict, V2_7, decode::<run::Verdict>),
    (Kind::Record, V2_7, decode::<run::Record>),
    (Kind::RunManifest, V2_7, decode::<run::RunManifest>),
    (Kind::CertifyRequest, V2_7, decode_certify_request),
    (Kind::SolcAst, V2_7, decode_solc_ast),
    (Kind::BindingInventory, V2_7, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_7, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_7, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_7, decode::<invariant::LoopCandidate>),
    (Kind::BackendOutput, V2_7, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_7, decode::<invariant::LoopLeaves>),
    (Kind::SpecApplication, V2_7, decode::<spec_apply::SpecApplication>),
    (Kind::SourceDifferential, V2_7, decode_source_differential),
    (Kind::CreationCode, V2_7, decode_creation_code),
    (Kind::Stage, V2_6, decode::<stage::Stage>),
    (Kind::StageManifest, V2_6, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_6, decode::<manifest::Schedule>),
    (Kind::Interface, V2_6, decode::<interface::Interface>),
    (Kind::SpecExport, V2_6, decode_spec_export),
    (Kind::LoopHeads, V2_6, decode_loop_heads),
    (Kind::SourceFacts, V2_6, decode_source_facts),
    (Kind::Pins, V2_6, decode::<pins::Pins>),
    (Kind::AsmCert, V2_6, decode_asm_cert),
    (Kind::LeanReport, V2_6, decode_lean_report),
    (Kind::ReplayReceipt, V2_6, decode_replay_receipt),
    (Kind::Admission, V2_6, decode::<run::Admission>),
    (Kind::Verdict, V2_6, decode::<run::Verdict>),
    (Kind::Record, V2_6, decode::<run::Record>),
    (Kind::RunManifest, V2_6, decode::<run::RunManifest>),
    (Kind::CertifyRequest, V2_6, decode_certify_request_2_6),
    (Kind::SolcAst, V2_6, decode_solc_ast),
    (Kind::BindingInventory, V2_6, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_6, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_6, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_6, decode::<invariant::LoopCandidate>),
    (Kind::BackendOutput, V2_6, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_6, decode::<invariant::LoopLeaves>),
    (Kind::SpecApplication, V2_6, decode::<spec_apply::SpecApplication>),
    (Kind::SourceDifferential, V2_6, decode_source_differential),
    (Kind::Stage, V2_5, decode::<stage::Stage>),
    (Kind::StageManifest, V2_5, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_5, decode::<manifest::Schedule>),
    (Kind::Interface, V2_5, decode::<interface::Interface>),
    (Kind::SpecExport, V2_5, decode_spec_export),
    (Kind::LoopHeads, V2_5, decode_loop_heads),
    (Kind::SourceFacts, V2_5, decode_source_facts),
    (Kind::Pins, V2_5, decode::<pins::Pins>),
    (Kind::AsmCert, V2_5, decode_asm_cert),
    (Kind::LeanReport, V2_5, decode_lean_report),
    (Kind::ReplayReceipt, V2_5, decode_replay_receipt),
    (Kind::Admission, V2_5, decode::<run::Admission>),
    (Kind::Verdict, V2_5, decode::<run::Verdict>),
    (Kind::Record, V2_5, decode::<run::Record>),
    (Kind::RunManifest, V2_5, decode::<run::RunManifest>),
    (Kind::CertifyRequest, V2_5, |b| decode_certify_request_2_5(b, V2_5)),
    (Kind::SolcAst, V2_5, decode_solc_ast),
    (Kind::BindingInventory, V2_5, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_5, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_5, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_5, decode::<invariant::LoopCandidate>),
    (Kind::BackendOutput, V2_5, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_5, decode::<invariant::LoopLeaves>),
    (Kind::SpecApplication, V2_5, decode::<spec_apply::SpecApplication>),
    (Kind::SourceDifferential, V2_5, decode_source_differential),
    (Kind::Stage, V2_4, decode::<stage::Stage>),
    (Kind::StageManifest, V2_4, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_4, decode::<manifest::Schedule>),
    (Kind::Interface, V2_4, decode::<interface::Interface>),
    (Kind::SpecExport, V2_4, decode_spec_export),
    (Kind::LoopHeads, V2_4, decode_loop_heads),
    (Kind::SourceFacts, V2_4, decode_source_facts),
    (Kind::Pins, V2_4, decode::<pins::Pins>),
    (Kind::AsmCert, V2_4, |b| decode_asm_cert_2_4(b, V2_4)),
    (Kind::LeanReport, V2_4, decode_lean_report),
    (Kind::ReplayReceipt, V2_4, decode_replay_receipt),
    (Kind::Admission, V2_4, decode::<run::Admission>),
    (Kind::Verdict, V2_4, decode::<run::Verdict>),
    (Kind::Record, V2_4, decode::<run::Record>),
    (Kind::RunManifest, V2_4, decode::<run::RunManifest>),
    (Kind::CertifyRequest, V2_4, |b| decode_certify_request_2_5(b, V2_4)),
    (Kind::SolcAst, V2_4, decode_solc_ast),
    (Kind::BindingInventory, V2_4, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_4, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_4, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_4, decode::<invariant::LoopCandidate>),
    (Kind::BackendOutput, V2_4, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_4, decode::<invariant::LoopLeaves>),
    (Kind::SpecApplication, V2_4, decode::<spec_apply::SpecApplication>),
    (Kind::SourceDifferential, V2_4, decode_source_differential),
    (Kind::Stage, V2_3, decode::<stage::Stage>),
    (Kind::StageManifest, V2_3, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_3, decode::<manifest::Schedule>),
    (Kind::Interface, V2_3, decode::<interface::Interface>),
    (Kind::SpecExport, V2_3, decode_spec_export_2_3),
    (Kind::LoopHeads, V2_3, decode_loop_heads_2_3),
    (Kind::SourceFacts, V2_3, decode_source_facts),
    (Kind::Pins, V2_3, decode::<pins::Pins>),
    (Kind::AsmCert, V2_3, |b| decode_asm_cert_2_4(b, V2_3)),
    (Kind::LeanReport, V2_3, |b| decode_lean_report_2_3(b, V2_3)),
    (Kind::ReplayReceipt, V2_3, decode_replay_receipt_2_3),
    (Kind::Admission, V2_3, decode::<run::Admission>),
    (Kind::Verdict, V2_3, decode::<run::Verdict>),
    (Kind::Record, V2_3, decode_record_2_3),
    (Kind::RunManifest, V2_3, decode_run_manifest_2_3),
    (Kind::CertifyRequest, V2_3, |b| decode_certify_request_2_5(b, V2_3)),
    (Kind::SolcAst, V2_3, decode_solc_ast_2_3),
    (Kind::BindingInventory, V2_3, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_3, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_3, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_3, |b| refuse_mod::<invariant::LoopCandidate>(b, Kind::LoopCandidate)),
    (Kind::BackendOutput, V2_3, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_3, |b| refuse_mod::<invariant::LoopLeaves>(b, Kind::LoopLeaves)),
    (Kind::SpecApplication, V2_3, decode::<spec_apply::SpecApplication>),
    (Kind::Stage, V2_2, decode::<stage::Stage>),
    (Kind::StageManifest, V2_2, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_2, decode::<manifest::Schedule>),
    (Kind::Interface, V2_2, decode::<interface::Interface>),
    (Kind::SpecExport, V2_2, decode_spec_export_2_3),
    (Kind::LoopHeads, V2_2, decode_loop_heads_2_3),
    (Kind::SourceFacts, V2_2, |b| decode_source_facts_2_1(b, V2_2)),
    (Kind::Pins, V2_2, decode::<pins::Pins>),
    (Kind::AsmCert, V2_2, |b| decode_asm_cert_2_4(b, V2_2)),
    (Kind::LeanReport, V2_2, |b| decode_lean_report_2_3(b, V2_2)),
    (Kind::ReplayReceipt, V2_2, decode_replay_receipt_2_3),
    (Kind::Admission, V2_2, decode::<run::Admission>),
    (Kind::Verdict, V2_2, decode::<run::Verdict>),
    (Kind::Record, V2_2, decode_record_2_1),
    (Kind::RunManifest, V2_2, decode_run_manifest_2_3),
    (Kind::CertifyRequest, V2_2, |b| decode_certify_request_2_1(b, V2_2)),
    (Kind::SolcAst, V2_2, decode_solc_ast_2_3),
    (Kind::BindingInventory, V2_2, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_2, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_2, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_2, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopCandidate>(b, Kind::LoopCandidate, V2_2)
    }),
    (Kind::BackendOutput, V2_2, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_2, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopLeaves>(b, Kind::LoopLeaves, V2_2)
    }),
    (Kind::SpecApplication, V2_2, decode::<spec_apply::SpecApplication>),
    (Kind::Stage, V2_1, decode::<stage::Stage>),
    (Kind::StageManifest, V2_1, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_1, decode::<manifest::Schedule>),
    (Kind::Interface, V2_1, decode::<interface::Interface>),
    (Kind::SpecExport, V2_1, decode_spec_export_2_3),
    (Kind::LoopHeads, V2_1, decode_loop_heads_2_3),
    (Kind::SourceFacts, V2_1, |b| decode_source_facts_2_1(b, V2_1)),
    (Kind::Pins, V2_1, decode_pins_2_1),
    (Kind::AsmCert, V2_1, |b| decode_asm_cert_2_4(b, V2_1)),
    (Kind::LeanReport, V2_1, |b| decode_lean_report_2_3(b, V2_1)),
    (Kind::ReplayReceipt, V2_1, decode_replay_receipt_2_3),
    (Kind::Admission, V2_1, decode::<run::Admission>),
    (Kind::Verdict, V2_1, decode::<run::Verdict>),
    (Kind::Record, V2_1, decode_record_2_1),
    (Kind::RunManifest, V2_1, decode_run_manifest_2_3),
    (Kind::CertifyRequest, V2_1, |b| decode_certify_request_2_1(b, V2_1)),
    (Kind::SolcAst, V2_1, decode_solc_ast_2_3),
    (Kind::BindingInventory, V2_1, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_1, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_1, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_1, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopCandidate>(b, Kind::LoopCandidate, V2_1)
    }),
    (Kind::BackendOutput, V2_1, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_1, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopLeaves>(b, Kind::LoopLeaves, V2_1)
    }),
    (Kind::SpecApplication, V2_1, decode::<spec_apply::SpecApplication>),
    (Kind::Stage, V2_0, decode::<stage::Stage>),
    (Kind::StageManifest, V2_0, decode::<manifest::StageManifest>),
    (Kind::Schedule, V2_0, decode::<manifest::Schedule>),
    (Kind::Interface, V2_0, decode::<interface::Interface>),
    (Kind::SpecExport, V2_0, decode_spec_export_2_0),
    (Kind::LoopHeads, V2_0, decode_loop_heads_2_3),
    (Kind::SourceFacts, V2_0, |b| decode_source_facts_2_1(b, V2_0)),
    (Kind::Pins, V2_0, decode_pins_2_1),
    (Kind::AsmCert, V2_0, |b| decode_asm_cert_2_4(b, V2_0)),
    (Kind::LeanReport, V2_0, |b| decode_lean_report_2_3(b, V2_0)),
    (Kind::ReplayReceipt, V2_0, decode_replay_receipt_2_3),
    (Kind::Admission, V2_0, decode::<run::Admission>),
    (Kind::Verdict, V2_0, decode::<run::Verdict>),
    (Kind::Record, V2_0, decode_record_2_1),
    (Kind::RunManifest, V2_0, decode_run_manifest_2_3),
    (Kind::CertifyRequest, V2_0, |b| decode_certify_request_2_1(b, V2_0)),
    (Kind::SolcAst, V2_0, decode_solc_ast_2_3),
    (Kind::BindingInventory, V2_0, decode::<binding::BindingInventory>),
    (Kind::BindingReport, V2_0, decode::<binding::BindingReport>),
    (Kind::LoopFuel, V2_0, decode::<cert::LoopFuel>),
    (Kind::LoopCandidate, V2_0, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopCandidate>(b, Kind::LoopCandidate, V2_0)
    }),
    (Kind::BackendOutput, V2_0, decode::<request::BackendOutput>),
    (Kind::LoopLeaves, V2_0, |b| {
        refuse_unnamed_loop::<invariant::v2_1::LoopLeaves>(b, Kind::LoopLeaves, V2_0)
    }),
    (Kind::SpecApplication, V2_0, decode::<spec_apply::SpecApplication>),
];

/// The decoder of `kind` at exactly `version`, if this crate has one.
pub fn decoder(kind: Kind, version: Version) -> Option<Decoder> {
    DECODERS.iter().find(|(k, v, _)| *k == kind && *v == version).map(|(_, _, d)| *d)
}

/// The versions this crate reads `kind` at, in the order [`DECODERS`] lists them.
pub fn readable_versions(kind: Kind) -> impl Iterator<Item = Version> {
    DECODERS.iter().filter(move |(k, _, _)| *k == kind).map(|(_, v, _)| *v)
}

/// One file of the interchange: the schema, its version, the document's kind and its body.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    /// The version the document was written at. [`Envelope::to_json`] writes the document's own
    /// version ([`Document::version`]), but for a `replay_receipt` without a statement digest,
    /// which it writes at this version when that is one before the digest.
    pub version: Version,
    /// The document.
    pub document: Document,
}

/// An envelope as written: its fields in order, the body's keys sorted.
#[derive(Serialize)]
struct WriteEnvelope {
    schema: &'static str,
    version: Version,
    kind: Kind,
    body: serde_json::Value,
}

/// An envelope as read, its body left as text for the decoder of its kind and version.
struct ReadEnvelope<'a> {
    schema: String,
    version: Version,
    kind: Kind,
    body: &'a RawValue,
}

impl<'a> ReadEnvelope<'a> {
    const FIELDS: &'static [&'static str] = &["schema", "version", "kind", "body"];

    fn read(text: &'a str) -> serde_json::Result<Self> {
        let mut de = serde_json::Deserializer::from_str(text);
        let envelope = de::Deserializer::deserialize_map(&mut de, EnvelopeVisitor)?;
        de.end()?;
        Ok(envelope)
    }
}

struct EnvelopeVisitor;

impl<'de> Visitor<'de> for EnvelopeVisitor {
    type Value = ReadEnvelope<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a {SCHEMA_ID} envelope")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        fn once<T, E: de::Error>(slot: &mut Option<T>, key: &str, value: T) -> Result<(), E> {
            match slot.replace(value) {
                None => Ok(()),
                Some(_) => Err(E::custom(format_args!("duplicate key `{key}`"))),
            }
        }
        fn strict<'de, T: Deserialize<'de>, A: MapAccess<'de>>(map: &mut A) -> Result<T, A::Error> {
            struct Seed<T>(std::marker::PhantomData<T>);
            impl<'de, T: Deserialize<'de>> de::DeserializeSeed<'de> for Seed<T> {
                type Value = T;
                fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
                    T::deserialize(strict::Strict(d))
                }
            }
            map.next_value_seed(Seed(std::marker::PhantomData))
        }

        let (mut schema, mut version, mut kind, mut body) = (None, None, None, None);
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "schema" => once(&mut schema, &key, strict(&mut map)?)?,
                "version" => once(&mut version, &key, strict(&mut map)?)?,
                "kind" => once(&mut kind, &key, strict(&mut map)?)?,
                "body" => once(&mut body, &key, map.next_value::<&'de RawValue>()?)?,
                _ => return Err(A::Error::unknown_field(&key, ReadEnvelope::FIELDS)),
            }
        }
        Ok(ReadEnvelope {
            schema: schema.ok_or_else(|| A::Error::missing_field("schema"))?,
            version: version.ok_or_else(|| A::Error::missing_field("version"))?,
            kind: kind.ok_or_else(|| A::Error::missing_field("kind"))?,
            body: body.ok_or_else(|| A::Error::missing_field("body"))?,
        })
    }
}

/// Why a document could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// Not JSON, not an envelope, or a body that does not match its kind at its version.
    Json(serde_json::Error),
    /// Another schema's document.
    Schema(String),
    /// A kind at a version this reader has no decoder for.
    Version(VersionError),
    /// A document of another kind than the one asked for.
    Kind {
        /// The kind asked for.
        expected: Kind,
        /// The document's kind.
        found: Kind,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "not a {SCHEMA_ID} document: {e}"),
            Self::Schema(s) => write!(f, "a document of schema {s:?}, not {SCHEMA_ID:?}"),
            Self::Version(e) => e.fmt(f),
            Self::Kind { expected, found } => write!(f, "a {found} document, not {expected}"),
        }
    }
}

impl std::error::Error for ReadError {}

/// A document [`Envelope::try_to_json`] refuses to write: no version it writes states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteError {
    /// The document's kind.
    pub kind: Kind,
    /// The envelope's version.
    pub version: Version,
    /// Why no version states it.
    pub why: String,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a {} at version {} is not written: {}", self.kind, self.version, self.why)
    }
}

impl std::error::Error for WriteError {}

impl From<serde_json::Error> for ReadError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl Envelope {
    /// A document at the version it is written at ([`Document::version`]).
    pub fn new(document: impl Into<Document>) -> Self {
        let document = document.into();
        Self { version: document.version(), document }
    }

    /// The document as [`Self::try_to_json`] writes it.
    ///
    /// # Panics
    ///
    /// When [`Self::try_to_json`] refuses the document.
    pub fn to_json(&self) -> String {
        self.try_to_json().unwrap_or_else(|e| panic!("{e}"))
    }

    /// The document as [`Self::try_to_json_compact`] writes it.
    ///
    /// # Panics
    ///
    /// When [`Self::try_to_json_compact`] refuses the document.
    pub fn to_json_compact(&self) -> String {
        self.try_to_json_compact().unwrap_or_else(|e| panic!("{e}"))
    }

    /// The document as pretty-printed JSON with a trailing newline, as files hold it: the
    /// envelope's fields in order, then the body with every object's keys sorted, whatever
    /// features serde_json is built with, so a document's bytes (and digest) depend on its content
    /// only.
    ///
    /// It is written at its version ([`Document::version`]), but for a `replay_receipt` without a
    /// statement digest, which only a version before 2.4 states: one read at such a version is
    /// written at it, in its shape, so it reads back as itself; one at 2.4 or with what that
    /// version cannot state (a `companion`) is refused ([`WriteError`]). A document that the
    /// decoder of its kind would refuse beyond its shape (an `asm_cert` whose route's fields do not
    /// hold, say) is refused the same way, with the reason that decoder gives.
    pub fn try_to_json(&self) -> Result<String, WriteError> {
        let mut s = serde_json::to_string_pretty(&self.write_envelope()?)
            .expect("a JSON value always serializes");
        s.push('\n');
        Ok(s)
    }

    /// The document as compact JSON with a trailing newline, at the version and keys ordered as
    /// [`Self::try_to_json`] writes them (the envelope's in its fixed order, the body's sorted):
    /// for large documents such as stages.
    pub fn try_to_json_compact(&self) -> Result<String, WriteError> {
        let mut s =
            serde_json::to_string(&self.write_envelope()?).expect("a JSON value always serializes");
        s.push('\n');
        Ok(s)
    }

    fn write_envelope(&self) -> Result<WriteEnvelope, WriteError> {
        let kind = self.document.kind();
        let (version, mut body) = match &self.document {
            // A receipt without a statement digest: only a version before 2.4 states it.
            Document::ReplayReceipt(r) if r.statement_sha256.is_none() => {
                let refused = |why: String| WriteError { kind, version: self.version, why };
                if self.version >= V2_4 || decoder(kind, self.version).is_none() {
                    return Err(refused(format!(
                        "it binds no statement digest, which a replay_receipt at {V2_4} or later \
                         requires, and is not of a version before it"
                    )));
                }
                let old = lean::v2_3::downgrade_receipt(r.clone()).map_err(refused)?;
                (self.version, serde_json::to_value(old).expect("a schema type always serializes"))
            }
            document => {
                rules(document).map_err(|why| WriteError { kind, version: self.version, why })?;
                (document.version(), document.body().expect("a schema type always serializes"))
            }
        };
        sort_keys(&mut body);
        Ok(WriteEnvelope { schema: SCHEMA_ID, version, kind, body })
    }

    /// Reads a document with the decoder of its kind at its version ([`DECODERS`]), strictly.
    pub fn from_json(text: &str) -> Result<Self, ReadError> {
        let raw = ReadEnvelope::read(text)?;
        if raw.schema != SCHEMA_ID {
            return Err(ReadError::Schema(raw.schema));
        }
        let decode = decoder(raw.kind, raw.version)
            .ok_or(ReadError::Version(VersionError { kind: raw.kind, version: raw.version }))?;
        Ok(Self { version: raw.version, document: decode(raw.body.get())? })
    }
}

/// The text of `schema/solar-certify.schema.json`: [`json_schema`] pretty-printed with every
/// object's keys sorted and a trailing newline.
#[cfg(feature = "schema")]
pub fn json_schema_text() -> String {
    let mut value = json_schema().to_value();
    sort_keys(&mut value);
    let mut s = serde_json::to_string_pretty(&value).expect("a JSON value always serializes");
    s.push('\n');
    s
}

/// Sorts every object's keys, recursively.
pub fn sort_keys(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<_> = std::mem::take(map).into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, mut v) in entries {
                sort_keys(&mut v);
                map.insert(k, v);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(sort_keys),
        _ => {}
    }
}

/// Marks every property of every object schema required: the interchange writes every field,
/// and readers refuse a document without one.
#[cfg(feature = "schema")]
fn require_every_property(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::Object(properties)) = map.get("properties") {
                let mut names: Vec<String> = properties.keys().cloned().collect();
                names.sort();
                map.insert("required".into(), names.into());
                if let Some(serde_json::Value::Object(properties)) = map.get_mut("properties") {
                    properties.values_mut().for_each(require_every_property);
                }
            }
            for (key, v) in map.iter_mut() {
                if key != "properties" {
                    require_every_property(v);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(require_every_property),
        _ => {}
    }
}

/// A document's body type, with its [`Kind`].
pub trait Body: Sized + Into<Document> {
    /// The kind of documents with this body.
    const KIND: Kind;

    /// The body of `document` when it is of this kind.
    fn from_document(document: Document) -> Option<Self>;

    /// Reads a document of this kind.
    fn read(text: &str) -> Result<Self, ReadError> {
        let envelope = Envelope::from_json(text)?;
        let found = envelope.document.kind();
        Self::from_document(envelope.document)
            .ok_or(ReadError::Kind { expected: Self::KIND, found })
    }

    /// Writes the body as a document at its version ([`Document::version`], [`Envelope::to_json`]).
    ///
    /// # Panics
    ///
    /// When [`Envelope::try_to_json`] refuses it: a `replay_receipt` without a statement digest,
    /// or a document its reader would refuse. A writer of a document built from its input uses
    /// [`Body::try_write`].
    fn write(self) -> String {
        Envelope::new(self).to_json()
    }

    /// Writes the body as a document at its version ([`Document::version`],
    /// [`Envelope::try_to_json`]), or why no
    /// version it writes states it.
    fn try_write(self) -> Result<String, WriteError> {
        Envelope::new(self).try_to_json()
    }
}
