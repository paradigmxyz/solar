//! Small helpers every module shares: digests, file reads and writes with context.

use crate::{Error, Result};
use nix::{
    errno::Errno,
    fcntl::{AtFlags, OFlag, open, openat, renameat},
    sys::stat::{Mode, fstat, fstatat, mkdirat, stat},
    unistd::{UnlinkatFlags, unlinkat},
};
use sha2::{Digest, Sha256};
use solar_certify_schema::Sha256 as Sha256Hex;
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::Write,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::PermissionsExt,
    },
    path::{Component, Path, PathBuf},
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
///
/// The new file is made, filled and renamed relative to one open handle on the parent directory,
/// so all three act in the same directory. A temporary name another file already holds is left
/// alone for the next one, and only the file this call created is removed when the write fails.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
    let Some(name) = path.file_name() else {
        return Err(Error::refused(format!("{} names no file to write", path.display())));
    };
    let fail = |e: std::io::Error| Error::io(format!("writing {}", path.display()), e);
    let flags = OFlag::O_DIRECTORY | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
    let dir = open(parent, flags, Mode::empty()).map_err(|e| fail(e.into()))?;
    let (tmp, file) = create_temp(&dir, name).map_err(fail)?;
    // NOTE: from here the temporary file is this call's own, the only file a failure removes.
    let written = fill(file, &dir, name, contents.as_ref())
        .and_then(|()| renameat(&dir, tmp.as_os_str(), &dir, name).map_err(Into::into));
    written.map_err(|e| {
        let _ = unlinkat(&dir, tmp.as_os_str(), UnlinkatFlags::NoRemoveDir);
        fail(e)
    })
}

/// Creates a temporary file for `name` in `dir` exclusively; a name another file holds is left
/// alone and the next one tried.
fn create_temp(dir: &OwnedFd, name: &OsStr) -> std::io::Result<(OsString, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let flags =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    for _ in 0..16 {
        let mut tmp = OsString::from(".");
        tmp.push(name);
        tmp.push(format!(".{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match openat(dir, tmp.as_os_str(), flags, Mode::from_bits_truncate(0o666)) {
            Ok(fd) => return Ok((tmp, File::from(fd))),
            Err(Errno::EEXIST) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "every temporary name tried was taken",
    ))
}

/// Writes `bytes` to the new file and gives it the permissions of the regular file `name` in
/// `dir` that it replaces.
fn fill(mut file: File, dir: &OwnedFd, name: &OsStr, bytes: &[u8]) -> std::io::Result<()> {
    file.write_all(bytes)?;
    match fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(st) if st.st_mode & libc::S_IFMT == libc::S_IFREG => {
            file.set_permissions(std::fs::Permissions::from_mode(st.st_mode & 0o7777))
        }
        _ => Ok(()),
    }
}

/// A directory the driver holds open, written through its handle rather than its name.
///
/// [Self::path] names the open handle itself, through `/proc/PID/fd/FD`: the kernel resolves it
/// to the directory that was opened, wherever it is now, never by the name it was opened under.
/// A checkout that renames the directory, or puts a symbolic link where it was, after it was
/// opened cannot point a write below it elsewhere. The name stays the driver's process's, so a
/// child the driver starts resolves it to the same directory while the driver waits for it, and
/// fails to resolve it when it cannot see the driver's processes.
#[derive(Debug)]
pub struct HeldDir {
    /// Open for as long as the path names it.
    _fd: OwnedFd,
    path: PathBuf,
    shown: PathBuf,
}

impl HeldDir {
    /// The path that names the open directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The name the directory was opened under, for people.
    pub fn shown(&self) -> &Path {
        &self.shown
    }

    /// Holds the open directory `fd`, opened as `shown`; refuses when `/proc` does not name it.
    fn new(fd: OwnedFd, shown: PathBuf) -> Result<Self> {
        let path = PathBuf::from(format!("/proc/{}/fd/{}", std::process::id(), fd.as_raw_fd()));
        let held =
            fstat(&fd).map_err(|e| Error::io(format!("opening {}", shown.display()), e.into()))?;
        match stat(&path) {
            Ok(st) if (st.st_dev, st.st_ino) == (held.st_dev, held.st_ino) => {
                Ok(Self { _fd: fd, path, shown })
            }
            _ => Err(Error::refused(format!(
                "{} names no open directory, so {} cannot be written through its handle",
                path.display(),
                shown.display()
            ))),
        }
    }
}

/// The directory `rel` under `root`, made where it is missing, held open. Each component of
/// `rel` must be a plain name, and is opened relative to the one before it without following a
/// symbolic link, so a checkout that links any of them elsewhere cannot point a write below it
/// outside `root`; every write below it then goes through the open directory ([HeldDir]), so
/// one that moves or links it afterwards cannot either.
pub fn confined_dir(root: &Path, rel: &Path) -> Result<HeldDir> {
    let flags = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
    let open_root = OFlag::O_DIRECTORY | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
    let mut dir = open(root, open_root, Mode::empty())
        .map_err(|e| Error::io(format!("opening {}", root.display()), e.into()))?;
    let mut at = root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(name) = component else {
            return Err(Error::refused(format!(
                "{} is not a plain relative path under {}",
                rel.display(),
                root.display()
            )));
        };
        at.push(name);
        let next = match openat(&dir, name, flags, Mode::empty()) {
            Err(Errno::ENOENT) => match mkdirat(&dir, name, Mode::from_bits_truncate(0o777)) {
                Ok(()) | Err(Errno::EEXIST) => openat(&dir, name, flags, Mode::empty()),
                Err(e) => Err(e),
            },
            opened => opened,
        };
        dir = next.map_err(|e| match e {
            Errno::ELOOP | Errno::ENOTDIR => Error::refused(format!(
                "{} is a symbolic link or not a directory: a run's directories must be plain directories of the checkout",
                at.display()
            )),
            e => Error::io(format!("opening {}", at.display()), e.into()),
        })?;
    }
    HeldDir::new(dir, at)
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

    /// A temporary name another file holds is never removed: the write leaves every such file as
    /// it was, whether it then succeeds under a later name or fails.
    #[test]
    fn a_taken_temporary_name_keeps_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        let taken: Vec<std::path::PathBuf> =
            (0..20_000).map(|n| dir.path().join(format!(".out.{pid}.{n}.tmp"))).collect();
        for t in &taken {
            std::fs::write(t, "keep").unwrap();
        }
        let _ = write(&dir.path().join("out"), "new");
        let lost: Vec<&std::path::PathBuf> = taken
            .iter()
            .filter(|t| std::fs::read(t).ok().as_deref() != Some(&b"keep"[..]))
            .collect();
        assert!(lost.is_empty(), "the write removed or changed {lost:?}");
    }

    /// The confined directory refuses a link at any of its components and writes nothing through
    /// it; plain components are made.
    #[test]
    fn a_confined_directory_refuses_links() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp = tmp.path().canonicalize().unwrap();
        let (root, outside) = (tmp.join("root"), tmp.join("outside"));
        std::fs::create_dir_all(root.join("up")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("up/run")).unwrap();
        let refused = |rel: &str| {
            confined_dir(&root, Path::new(rel))
                .unwrap_err()
                .to_string()
                .replace(tmp.to_str().unwrap(), "<tmp>")
        };
        assert_eq!(
            [refused("linked/run"), refused("up/run"), refused("up/../linked"), refused("/abs")]
                .join("
"),
            "<tmp>/root/linked is a symbolic link or not a directory: a run's directories must be plain directories of the checkout
<tmp>/root/up/run is a symbolic link or not a directory: a run's directories must be plain directories of the checkout
up/../linked is not a plain relative path under <tmp>/root
/abs is not a plain relative path under <tmp>/root"
        );
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert_eq!(confined_dir(&root, Path::new("a/b")).unwrap().shown(), root.join("a/b"));
        assert!(root.join("a/b").is_dir());
    }

    /// A held directory moved after it was opened, with a link to another directory put where it
    /// was, still takes every write below it, its own and a child's, and the link's target gets
    /// none.
    #[test]
    fn a_moved_and_linked_run_directory_keeps_its_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let tmp = tmp.path().canonicalize().unwrap();
        let (root, outside) = (tmp.join("root"), tmp.join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let held = confined_dir(&root, Path::new("up/run")).unwrap();
        let dir = held.path();
        std::fs::rename(root.join("up/run"), root.join("up/moved")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("up/run")).unwrap();
        write(&dir.join("solc_ast.json"), "ast").unwrap();
        write(&dir.join("stages/C/manifest.json"), "stages").unwrap();
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", "echo child > \"$1/child\"", "sh"])
            .arg(dir)
            .status()
            .unwrap();
        assert!(child.success());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let moved = root.join("up/moved");
        let read = |f: &str| std::fs::read_to_string(moved.join(f)).unwrap();
        assert_eq!(
            [read("solc_ast.json"), read("stages/C/manifest.json"), read("child")],
            ["ast", "stages", "child\n"]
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
