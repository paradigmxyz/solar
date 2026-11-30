//! What the driver asks Lean to prove, and where Lean answers.
//!
//! The driver writes one [`CertifyRequest`] per run beside the documents it names. Lean's
//! `#certify` reads it, builds the statement and its proof as terms from those documents, and
//! writes a [`crate::lean::LeanReport`] where the request says. Nothing in a request is a
//! decision Lean would otherwise make: it holds the run's inputs, their digests (which Lean checks
//! before reading them) and what was asked.

use crate::{Int, Kind, Sha256};
use serde::{Deserialize, Serialize};

/// A document a request names, relative to the request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DocumentRef {
    /// Its kind.
    pub kind: Kind,
    /// Its path, relative to the request.
    pub path: String,
    /// The SHA-256 of its bytes, which the reader checks before reading it.
    pub sha256: Sha256,
}

/// The tier asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Equivalence with a gas bound, termination and resources, without a specification.
    Compiled,
    /// Equivalence, termination and the specification.
    Functional,
    /// Equivalence and termination of a contract that calls out (`Shapes.OpenFunctional`).
    OpenFunctional,
    /// Equivalence, termination, the specification and resources: the strongest.
    Certified,
    /// The creation and the runtime, for given constructor arguments.
    Lifecycle,
}

/// Lean resource settings for the run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LeanOptions {
    /// `maxHeartbeats` for the run's proofs.
    pub heartbeats: u64,
    /// `maxRecDepth`, when raised.
    pub max_rec_depth: Option<u64>,
}

/// What the driver asks Lean to prove.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CertifyRequest {
    /// The run's name (`entry_f4f02513`), the last component of its Lean modules.
    pub name: String,
    /// The contract.
    pub contract: String,
    /// The Lean module root of the run's declarations (`Certified.entry_f4f02513`).
    pub module: String,
    /// The tier asked for.
    pub tier: Tier,
    /// The source, relative to the request.
    pub source: crate::manifest::SourceFile,
    /// The run's documents: one `stage_manifest` (whose stages are relative to it), one
    /// `interface`, one `source_facts`, one `pins`, and, when the run has them, one
    /// `spec_export`, `loop_heads`, `asm_cert` and `fixed_fuel` per loop function.
    pub documents: Vec<DocumentRef>,
    /// The constructor's argument words, for a constructor with parameters.
    pub constructor_args: Vec<Int>,
    /// Lean resource settings.
    pub lean: LeanOptions,
    /// Where Lean writes its `lean_report`, relative to the request.
    pub report: String,
}
