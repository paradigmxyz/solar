//! The deployment `check-final` bound an assumed storage invariant to: the `invariant_deployment`
//! probe of its report, Lean's `Certify.Audit.CheckFinal.InvariantDeployment`, field for field.
//!
//! check-final writes it only when the statement assumes a storage invariant and its gate bound
//! the invariant to the run: the run's creation bytes (`--init`), its constructor argument words,
//! the lifecycle statements that deploy with them, and each library declaration the invariant
//! rests on with the files of the module it comes from, as the library pins
//! (`CERTIFY_LIBRARY_PINS`, [`crate::library_pins`]) pin them, beside the SHA-256 of that pins
//! file. A report of a pin that does not bind the deployment carries none.
//!
//! Every level denies unknown fields, so a report of another shape does not read as one.

use crate::{Int, Sha256, library_pins::PinnedFile};
use serde::{Deserialize, Serialize};

/// The report's `invariant_deployment` probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InvariantDeployment {
    /// The SHA-256 of the creation bytes check-final read as `--init`.
    pub init_sha256: Sha256,
    /// How many creation bytes it read.
    pub init_bytes: u64,
    /// The constructor argument words the lifecycle statements deploy with, in decimal.
    pub ctor_args: Vec<Int>,
    /// Each lifecycle statement that binds the invariant: its creation code and its argument
    /// words.
    pub lifecycle: Vec<String>,
    /// Each library declaration the invariant rests on, with its module's pinned files.
    pub library: Vec<LibraryRow>,
    /// The SHA-256 of the pins file check-final read.
    pub library_pins_sha256: Sha256,
}

/// One library declaration bound to the pinned library: Lean's `LibraryTrust.Row`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LibraryRow {
    /// The declaration (`Verify.ShapeCleanHigh.CleanHigh`).
    pub name: String,
    /// The module that declares it (`Verify.ShapeCleanHigh`).
    pub module: String,
    /// That module's files, as check-final hashed them, in the pins' part order.
    pub files: Vec<PinnedFile>,
}
