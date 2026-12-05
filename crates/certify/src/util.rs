//! Small helpers every module shares: digests, file reads and writes with context.

use crate::{Error, Result};
use sha2::{Digest, Sha256};
use solar_certify_schema::Sha256 as Sha256Hex;
use std::{
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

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
///
/// The bytes go to a new file beside `path`, created exclusively, which then replaces `path`: a
/// symbolic link at `path` is replaced, never followed, so a checkout that plants one where the
/// driver writes cannot point the write at another file. A regular file it replaces passes on its
/// permissions, as writing it in place would keep them.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(contents.as_ref())?;
            match path.symlink_metadata() {
                Ok(m) if m.is_file() => f.set_permissions(m.permissions()),
                _ => Ok(()),
            }
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Error::io(format!("writing {}", path.display()), e)
    })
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

    /// A link where the driver writes is replaced, and the file it named keeps its bytes.
    #[test]
    fn write_replaces_a_link_without_following_it() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        let out = dir.path().join("out.json");
        std::os::unix::fs::symlink(&victim, &out).unwrap();
        write(&out, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!out.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "new");
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["out.json", "victim"]);
        // A regular file keeps its permissions.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o751)).unwrap();
        write(&out, "again").unwrap();
        assert_eq!(out.metadata().unwrap().permissions().mode() & 0o777, 0o751);
    }
}
