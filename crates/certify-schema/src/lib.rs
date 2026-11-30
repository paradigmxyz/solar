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
//! value. Numbers that can exceed 2^53 never cross as JSON numbers: a 256-bit word is a
//! [`Word`] and an integer of the specification language an [`Int`], both strings.
//!
//! # Versioning
//!
//! [`VERSION`] is `major.minor`. A change that only adds (a new document kind, or a new
//! optional field that readers may ignore when absent) raises the minor version; any other change
//! raises the major one. A reader accepts a document whose major version is its own and whose
//! minor version is at most its own ([`Version::check`]), and rejects unknown fields, so a
//! document is never half read. `schema/solar-certify.schema.json` is the JSON Schema of this
//! crate's types, and `schema/versions.json` the SHA-256 of that file for every released
//! version: the crate's tests fail when the types change without a new version, so the
//! interchange never changes silently. See the crate's README.

#![cfg_attr(not(test), warn(unused_crate_dependencies))]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(test)]
use snapbox as _;

pub mod binding;
pub mod cert;
pub mod interface;
pub mod invariant;
pub mod lean;
pub mod loops;
pub mod manifest;
pub mod num;
pub mod pins;
pub mod request;
pub mod run;
pub mod source;
pub mod spec;
pub mod stage;

pub use num::{Hex, Int, Sha256, Word};

use serde::{Deserialize, Serialize, de::Error as _};
use std::{fmt, str::FromStr};

/// The schema's identifier, the `schema` field of every [`Envelope`].
pub const SCHEMA_ID: &str = "solar-certify";

/// The schema's version, which every document this crate writes carries.
pub const VERSION: Version = Version { major: 1, minor: 10 };

/// A schema version, written `"major.minor"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    /// Raised by any change that is not purely additive.
    pub major: u32,
    /// Raised by an addition: a new document kind or a new optional field.
    pub minor: u32,
}

impl Version {
    /// Whether a reader at version `self` can read a document at `doc`: the same major version
    /// and a minor version at most `self`'s.
    pub fn check(self, doc: Self) -> Result<(), VersionError> {
        if doc.major == self.major && doc.minor <= self.minor {
            Ok(())
        } else {
            Err(VersionError { reader: self, document: doc })
        }
    }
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

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Version {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Version".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A schema version, MAJOR.MINOR.",
            "type": "string",
            "pattern": "^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$"
        })
    }
}

/// A document a reader at [`VERSION`] cannot read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionError {
    /// The reader's version.
    pub reader: Version,
    /// The document's version.
    pub document: Version,
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{SCHEMA_ID} document version {} is not readable at version {} (same major, minor at most {})",
            self.document, self.reader, self.reader.minor
        )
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

            fn body(&self) -> serde_json::Result<serde_json::Value> {
                match self {
                    $(Self::$variant(b) => serde_json::to_value(b),)*
                }
            }

            fn from_body(kind: Kind, body: serde_json::Value) -> serde_json::Result<Self> {
                Ok(match kind {
                    $(Kind::$variant => Self::$variant(serde_json::from_value(body)?),)*
                })
            }
        }

        $(
            impl From<$ty> for Document {
                fn from(body: $ty) -> Self {
                    Self::$variant(body)
                }
            }
        )*

        /// The JSON Schema of every document: an [`Envelope`] whose `body` matches its `kind`.
        #[cfg(feature = "schema")]
        pub fn json_schema() -> schemars::Schema {
            let mut generator = schemars::SchemaGenerator::new(
                schemars::generate::SchemaSettings::draft2020_12(),
            );
            let version = generator.subschema_for::<Version>();
            let variants: Vec<serde_json::Value> = vec![$({
                let body = generator.subschema_for::<$ty>();
                serde_json::json!({
                    "type": "object",
                    "properties": {
                        "schema": { "const": SCHEMA_ID },
                        "version": version.clone(),
                        "kind": { "const": $name },
                        "body": body,
                    },
                    "required": ["schema", "version", "kind", "body"],
                    "additionalProperties": false,
                })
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
    /// Deprecated since 1.6 and never written: see `loop_fuel` ([`cert::FixedFuel`]).
    FixedFuel(cert::FixedFuel) = "fixed_fuel",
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
    /// What the driver asks Lean to prove (since 1.1) ([`request::CertifyRequest`]).
    CertifyRequest(request::CertifyRequest) = "certify_request",
    /// solc's compact AST of a source, from the pinned solc (since 1.2) ([`source::SolcAst`]).
    SolcAst(source::SolcAst) = "solc_ast",
    /// The binding gate's inventory (since 1.4) ([`binding::BindingInventory`]).
    BindingInventory(binding::BindingInventory) = "binding_inventory",
    /// The binding gate's report (since 1.4) ([`binding::BindingReport`]).
    BindingReport(binding::BindingReport) = "binding_report",
    /// Untrusted loop resource numbers the kernel re-checks, replacing `fixed_fuel` (since 1.6)
    /// ([`cert::LoopFuel`]).
    LoopFuel(cert::LoopFuel) = "loop_fuel",
    /// A loop function's invariant candidates (since 1.7) ([`invariant::LoopCandidate`]).
    LoopCandidate(invariant::LoopCandidate) = "loop_candidate",
    /// The backend proof modules a run composes with (since 1.8) ([`request::BackendOutput`]).
    BackendOutput(request::BackendOutput) = "backend_output",
    /// A loop function's cut-point leaves, from Lean, for invariant inference (since 1.10)
    /// ([`invariant::LoopLeaves`]).
    LoopLeaves(invariant::LoopLeaves) = "loop_leaves",
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One file of the interchange: the schema, its version, the document's kind and its body.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    /// The version the document was written at.
    pub version: Version,
    /// The document.
    pub document: Document,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEnvelope {
    schema: String,
    version: Version,
    kind: Kind,
    body: serde_json::Value,
}

/// Why a document could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// Not JSON, or not an envelope, or a body that does not match its kind.
    Json(serde_json::Error),
    /// Another schema's document.
    Schema(String),
    /// A version this reader cannot read.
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

impl From<serde_json::Error> for ReadError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl Envelope {
    /// A document at this crate's [`VERSION`].
    pub fn new(document: impl Into<Document>) -> Self {
        Self { version: VERSION, document: document.into() }
    }

    /// The document as pretty-printed JSON with a trailing newline, as files hold it: the
    /// envelope's fields in order, then the body with every object's keys sorted, whatever
    /// features serde_json is built with, so a document's bytes (and digest) depend on its
    /// content only.
    pub fn to_json(&self) -> String {
        let mut body = self.document.body().expect("a schema type always serializes");
        sort_keys(&mut body);
        let raw = RawEnvelope {
            schema: SCHEMA_ID.into(),
            version: self.version,
            kind: self.document.kind(),
            body,
        };
        let mut s = serde_json::to_string_pretty(&raw).expect("a JSON value always serializes");
        s.push('\n');
        s
    }

    /// The document as compact JSON with a trailing newline, keys ordered as [`Self::to_json`]
    /// orders them: for large documents such as stages.
    pub fn to_json_compact(&self) -> String {
        let pretty: serde_json::Value = serde_json::from_str(&self.to_json()).expect("valid JSON");
        let mut s = serde_json::to_string(&pretty).expect("a JSON value always serializes");
        s.push('\n');
        s
    }

    /// Reads a document at a version [`VERSION`] can read.
    pub fn from_json(text: &str) -> Result<Self, ReadError> {
        let raw: RawEnvelope = serde_json::from_str(text)?;
        if raw.schema != SCHEMA_ID {
            return Err(ReadError::Schema(raw.schema));
        }
        VERSION.check(raw.version).map_err(ReadError::Version)?;
        Ok(Self { version: raw.version, document: Document::from_body(raw.kind, raw.body)? })
    }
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

    /// Writes the body as a document at [`VERSION`].
    fn write(self) -> String {
        Envelope::new(self).to_json()
    }
}

macro_rules! bodies {
    ($($variant:ident($ty:ty),)*) => {$(
        impl Body for $ty {
            const KIND: Kind = Kind::$variant;

            fn from_document(document: Document) -> Option<Self> {
                match document {
                    Document::$variant(b) => Some(b),
                    _ => None,
                }
            }
        }
    )*};
}

bodies! {
    Stage(stage::Stage),
    StageManifest(manifest::StageManifest),
    Schedule(manifest::Schedule),
    Interface(interface::Interface),
    SpecExport(spec::SpecExport),
    LoopHeads(loops::LoopHeads),
    SourceFacts(source::SourceFacts),
    Pins(pins::Pins),
    AsmCert(cert::AsmCert),
    FixedFuel(cert::FixedFuel),
    LeanReport(lean::LeanReport),
    ReplayReceipt(lean::ReplayReceipt),
    Admission(run::Admission),
    Verdict(run::Verdict),
    Record(run::Record),
    RunManifest(run::RunManifest),
    CertifyRequest(request::CertifyRequest),
    SolcAst(source::SolcAst),
    BindingInventory(binding::BindingInventory),
    BindingReport(binding::BindingReport),
    LoopFuel(cert::LoopFuel),
    LoopCandidate(invariant::LoopCandidate),
    BackendOutput(request::BackendOutput),
    LoopLeaves(invariant::LoopLeaves),
}
