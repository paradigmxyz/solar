//! The pins of a run's library build (`library_pins.json`): what Lean's `certify pin-library`
//! writes after the library build a run imports, and its `check-final` reads from the file
//! `CERTIFY_LIBRARY_PINS` names to bind a storage invariant's library declarations to that
//! build.
//!
//! Its kind is `certify_library_pins_v2` (version 1 pinned the `.olean` alone): for every module
//! of the import closure outside the toolchain, every file Lean loads for it ([`PARTS`]: the
//! `.olean`, a module system's `.olean.server` and `.olean.private`, the `.ir.sig` and the
//! `.ir`), each with its SHA-256. It is Lean's `Certify.Audit.LibraryTrust.Pins`, field for
//! field, outside the versioned envelope: the document carries its own kind.
//!
//! [`LibraryPins::read`] reads it strictly (a key twice, a missing or an unknown field, a digest
//! that is not 64 lowercase hex digits are refused) and refuses pins of another kind, an empty
//! pin set, a module pinned twice or without its `.olean`, a part Lean never loads and a part
//! pinned twice in one module.

use crate::Sha256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The kind of the pins this version reads.
pub const KIND: &str = "certify_library_pins_v2";

/// The files Lean may load for a module, by part, in the order `certify pin-library` lists them.
pub const PARTS: [&str; 5] = ["olean", "olean.server", "olean.private", "ir.sig", "ir"];

/// `library_pins.json`: every module of the library build's import closure outside the
/// toolchain, with its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LibraryPins {
    /// [`KIND`].
    pub kind: String,
    /// The pinned modules, imports first.
    pub modules: Vec<Pin>,
}

/// One pinned module: its name and the files Lean loads for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The module (`Verify.ShapeCleanHigh`).
    pub module: String,
    /// Its files, in [`PARTS`] order.
    pub files: Vec<PinnedFile>,
}

/// One file Lean loads for a module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PinnedFile {
    /// Its part, one of [`PARTS`].
    pub part: String,
    /// Its SHA-256.
    pub sha256: Sha256,
}

impl LibraryPins {
    /// Reads `library_pins.json` strictly, then refuses what [`LibraryPins::validate`] refuses.
    pub fn read(text: &str) -> Result<Self, String> {
        let pins: Self = crate::strict::from_str(text).map_err(|e| format!("library pins: {e}"))?;
        pins.validate()?;
        Ok(pins)
    }

    /// Refused unless the pins are [`KIND`]'s, pin at least one module, each module once and with
    /// its `.olean`, and in each module only parts Lean loads ([`PARTS`]), each once.
    pub fn validate(&self) -> Result<(), String> {
        if self.kind != KIND {
            return Err(format!("library pins: the kind is {:?}, not {KIND:?}", self.kind));
        }
        if self.modules.is_empty() {
            return Err("library pins: no module is pinned".into());
        }
        let mut modules = BTreeSet::new();
        for pin in &self.modules {
            let m = &pin.module;
            if !modules.insert(m.as_str()) {
                return Err(format!("library pins: {m} is pinned twice"));
            }
            let mut parts = BTreeSet::new();
            for f in &pin.files {
                if !PARTS.contains(&f.part.as_str()) {
                    return Err(format!(
                        "library pins: {m} pins the part {:?}, which Lean never loads",
                        f.part
                    ));
                }
                if !parts.insert(f.part.as_str()) {
                    return Err(format!("library pins: {m} pins its {} twice", f.part));
                }
            }
            if !parts.contains("olean") {
                return Err(format!("library pins: {m} pins no olean"));
            }
        }
        Ok(())
    }
}

/// What a run records of the library pins it sealed: the file, relative to the run's directory,
/// the SHA-256 of its bytes and how many modules it pins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LibraryPinsDigest {
    /// The pins file, relative to the run's directory (`library_pins.json`).
    pub path: String,
    /// The SHA-256 of its bytes, as `check-final` reports it.
    pub sha256: Sha256,
    /// How many modules it pins.
    pub modules: u64,
}
