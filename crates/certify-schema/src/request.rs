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
    /// The digest of the source's frozen import closure (`manifest::closure_sha256` of every
    /// file the compile read and its remappings), which the stage manifest's
    /// `source_closure_sha256` equals; `null` for a run of a single source without one.
    pub source_closure_sha256: Option<Sha256>,
    /// The run's documents: one `stage_manifest` (whose stages are relative to it), one
    /// `interface`, one `source_facts`, one `pins`, and, when the run has them, one
    /// `spec_export`, `loop_heads`, `asm_cert` and `loop_fuel` per loop function.
    pub documents: Vec<DocumentRef>,
    /// The constructor's argument words, for a constructor with parameters.
    pub constructor_args: Vec<Int>,
    /// Lean resource settings.
    pub lean: LeanOptions,
    /// Where Lean writes its `lean_report`, relative to the request.
    pub report: String,
    /// The succeeds-if witness the driver chose and validated.
    pub succeeds_witness: Option<SucceedsWitness>,
    /// The route each loop function takes.
    pub routes: Vec<FunctionRoute>,
    /// Whether the statement quantifies over every caller.
    pub any_caller: bool,
    /// The constructor's argument widths in bits, when it has word parameters.
    pub constructor_widths: Vec<u16>,
    /// The negative control this run is, if it is one.
    pub negative: Option<Negative>,
}

/// A call on which the source returns, which the statement's non-vacuity names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SucceedsWitness {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector.
    pub selector: u32,
    /// Its argument count.
    pub arity: u32,
    /// The argument words.
    pub args: Vec<Int>,
    /// The call's value.
    pub value: Int,
}

/// How a loop function is certified.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Route {
    /// No loop: the generic source check.
    Generic,
    /// A counted loop the source erasure covers.
    LoopErasure {
        /// The loop, by its index in `source_facts.loops`.
        r#loop: u32,
    },
    /// A `while` loop with its annotated invariant.
    While {
        /// The loop, by its index in `source_facts.loops`.
        r#loop: u32,
    },
    /// A loop with literal bounds, unrolled.
    Unrolled {
        /// The loop, by its index in `source_facts.loops`.
        r#loop: u32,
        /// Its trip count.
        iterations: Int,
    },
}

/// The route one function takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FunctionRoute {
    /// The function (`Contract.f`).
    pub function: String,
    /// Its selector.
    pub selector: u32,
    /// Its route.
    pub route: Route,
}

/// A negative control: an edited input that must be refused with the expected class.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Negative {
    /// The mutant's id in the mutant table.
    pub id: String,
    /// The class of refusal it must get (`TheoremResult::class`).
    pub expected_class: String,
}

/// A backend proof module the run composes with: its name, file and digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BackendModule {
    /// The Lean module name.
    pub name: String,
    /// Its file, relative to the document.
    pub path: String,
    /// Its SHA-256.
    pub sha256: Sha256,
}

/// The backend proof modules a run composes with its stages, and the EVM fork they are stated
/// for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BackendOutput {
    /// The EVM fork (`fusaka`...).
    pub fork: String,
    /// The modules, in build order.
    pub modules: Vec<BackendModule>,
}

/// The 2.0 and 2.1 shape of a [`CertifyRequest`], which has no `source_closure_sha256`.
pub mod v2_1 {
    use super::{FunctionRoute, LeanOptions, Negative, SucceedsWitness, Tier};
    use crate::{Int, request::DocumentRef};
    use serde::Deserialize;

    /// A [`super::CertifyRequest`] as 2.0 and 2.1 wrote it.
    #[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct CertifyRequest {
        pub name: String,
        pub contract: String,
        pub module: String,
        pub tier: Tier,
        pub source: crate::manifest::SourceFile,
        pub documents: Vec<DocumentRef>,
        pub constructor_args: Vec<Int>,
        pub lean: LeanOptions,
        pub report: String,
        pub succeeds_witness: Option<SucceedsWitness>,
        pub routes: Vec<FunctionRoute>,
        pub any_caller: bool,
        pub constructor_widths: Vec<u16>,
        pub negative: Option<Negative>,
    }

    /// The request as the current version states it: a run without a frozen closure.
    pub fn upgrade(r: CertifyRequest) -> super::CertifyRequest {
        super::CertifyRequest {
            name: r.name,
            contract: r.contract,
            module: r.module,
            tier: r.tier,
            source: r.source,
            source_closure_sha256: None,
            documents: r.documents,
            constructor_args: r.constructor_args,
            lean: r.lean,
            report: r.report,
            succeeds_witness: r.succeeds_witness,
            routes: r.routes,
            any_caller: r.any_caller,
            constructor_widths: r.constructor_widths,
            negative: r.negative,
        }
    }
}
