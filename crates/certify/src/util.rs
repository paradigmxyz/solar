//! Small helpers every module shares: digests, file reads and writes with context.

use crate::{Error, Result};
use sha2::{Digest, Sha256};
use solar_certify_schema::Sha256 as Sha256Hex;
use std::path::Path;

/// The SHA-256 of `bytes`, as 64 lowercase hex digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// The SHA-256 of `bytes` as the schema's type.
pub fn sha256(bytes: &[u8]) -> Sha256Hex {
    sha256_hex(bytes).parse().expect("64 lowercase hex digits")
}

/// The SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Result<Sha256Hex> {
    Ok(sha256(&read(path)?))
}

/// Reads a file, naming it on error.
pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::io(format!("reading {}", path.display()), e))
}

/// Reads a UTF-8 file, naming it on error.
pub fn read_to_string(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| Error::io(format!("reading {}", path.display()), e))
}

/// Writes a file, creating its parent directories, naming it on error.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
    }
    std::fs::write(path, contents).map_err(|e| Error::io(format!("writing {}", path.display()), e))
}

/// Creates a directory and its parents, naming it on error.
pub fn create_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| Error::io(format!("creating {}", path.display()), e))
}

/// Keccak-256 of `bytes`, as 64 lowercase hex digits.
pub fn keccak256_hex(bytes: &[u8]) -> String {
    alloy_primitives::hex::encode(alloy_primitives::keccak256(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            keccak256_hex(b""),
            "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
        );
    }
}
