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

/// A lake package at a revision, and the digest of its files there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PackagePin {
    /// Its name.
    pub name: String,
    /// Its revision.
    pub rev: String,
    /// The SHA-256 of the tree of `rev` as git stores it, every object checked to hash to its
    /// ID: of each entry's path, kind (a file, an executable file, a symbolic link or a submodule)
    /// and content digest (a link's target; a submodule's recorded commit), sorted by path, as the
    /// driver's `package_digest` computes it. Added in 2.2.
    pub sha256: Sha256,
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

/// `pins` at 2.0 and 2.1, whose packages carry no digest. [`v2_1::upgrade`] reads one that pins
/// no package as 2.2 states it, and refuses one that does: 2.2 cannot state a package without
/// its digest, and regenerating the pins is the only way to one.
pub mod v2_1 {
    use super::{BinaryPin, GitPin, SolcPin, ToolchainPin};
    use serde::{Deserialize, Serialize};

    /// `PackagePin` at 2.1: without `sha256`.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct PackagePin {
        /// Its name.
        pub name: String,
        /// Its revision.
        pub rev: String,
    }

    /// `Pins` at 2.1.
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Pins {
        /// The solidity-lean commit.
        pub solidity_lean: GitPin,
        /// The loop routes' spec exporter.
        pub solar_verify: Option<BinaryPin>,
        /// The pinned solc.
        pub solc: SolcPin,
        /// The Lean toolchain.
        pub toolchain: ToolchainPin,
        /// The lake packages, without their digests.
        pub packages: Vec<PackagePin>,
    }

    /// The 2.1 `pins` as 2.2 states it, or why it cannot be: a package without its digest.
    pub fn upgrade(pins: Pins) -> Result<super::Pins, String> {
        if let Some(p) = pins.packages.first() {
            return Err(format!(
                "package {} has no sha256 (and {} packages in all); regenerate the pins",
                p.name,
                pins.packages.len()
            ));
        }
        Ok(super::Pins {
            solidity_lean: pins.solidity_lean,
            solar_verify: pins.solar_verify,
            solc: pins.solc,
            toolchain: pins.toolchain,
            packages: Vec::new(),
        })
    }
}
