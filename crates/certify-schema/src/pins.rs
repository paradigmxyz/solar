//! The pinned inputs of a run.

use crate::Sha256;
use serde::{Deserialize, Serialize};

/// A git repository at a commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GitPin {
    /// The repository's URL.
    pub repository: String,
    /// The commit, 40 hex digits.
    pub commit: String,
}

/// A binary built from a pinned commit and checked by digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BinaryPin {
    /// What it is, in words.
    pub about: String,
    /// The commit it is built from.
    pub commit: String,
    /// The binary's SHA-256.
    pub sha256: Sha256,
}

/// The pinned solc the front end and the source binding use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SolcPin {
    /// Its version (`0.8.35`).
    pub version: String,
    /// The binary's SHA-256.
    pub sha256: Sha256,
}

/// The Lean toolchain, by the digest of its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ToolchainPin {
    /// The `lean-toolchain` line (`leanprover/lean4:v4.35.0`).
    pub name: String,
    /// The SHA-256 of the sorted list of every file's SHA-256 and path.
    pub digest: Sha256,
}

/// A lake package at a revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PackagePin {
    /// Its name.
    pub name: String,
    /// Its revision.
    pub rev: String,
}

/// The pinned inputs of a run (`tools/certify/pins.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Pins {
    /// The solidity-lean commit the generated proofs are checked against.
    pub solidity_lean: GitPin,
    /// The spec exporter the loop routes use, when it is not this checkout's.
    pub solar_verify: Option<BinaryPin>,
    /// The pinned solc.
    pub solc: SolcPin,
    /// The Lean toolchain.
    pub toolchain: ToolchainPin,
    /// The lake packages, as solidity-lean's manifest pins them.
    pub packages: Vec<PackagePin>,
}
