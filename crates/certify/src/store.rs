//! Copies of the programs and trees the driver runs, made once and checked where only this
//! process's user writes.
//!
//! A check of a file or a directory at a path someone else controls says what was there when it
//! was read. A program started later through that path, or one that loads files from below it,
//! reads whatever is there then: a toolchain swapped under its directory, a binary rewritten in
//! place. So the driver copies each such input into a store, a new directory that only its own
//! user may enter, makes the copy read-only, checks the copy, and names only the copy from then
//! on. Changing the original afterwards changes nothing that runs.
//!
//! The store's path goes into search paths (`PATH`, `LEAN_PATH`), so it may hold no `:` and no
//! control character, and no directory above it may let another user rename what it holds: each
//! belongs to this user or to root and is writable by no one else, or is sticky. The store is
//! made and removed through descriptors held from its creation, never by its path again, so a
//! directory renamed above it afterwards cannot point the removal at another tree.
//!
//! A symbolic link in a copy must name a path down from its own directory, plain names only, so
//! resolving it, and every link it reaches, never leaves the copy, not even through a directory
//! outside it and back.
//!
//! NOTE: a process of the driver's own user can still make a copy writable again; the store
//! guards against whoever controls the original, not against the driver's own user or the host's
//! administrators.

use crate::{Error, Result, util::HeldExe};
use nix::{
    fcntl::OFlag,
    sys::stat::{FileStat, Mode},
};
use std::{
    ffi::{OsStr, OsString},
    io::Write as _,
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// A store: a directory of read-only copies, removed with everything in it when the last handle
/// to it is dropped.
#[derive(Clone, Debug)]
pub struct Store(Arc<Root>);

/// The store's directory: its realpath, and descriptors of it and of its parent held from its
/// creation, through which it is removed.
#[derive(Debug)]
struct Root {
    path: PathBuf,
    dir: OwnedFd,
    parent: OwnedFd,
    name: OsString,
}

impl Store {
    /// A store in the new directory `dir`.
    pub fn new(dir: &Path) -> Result<Self> {
        searchable(dir)?;
        let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
            return Err(Error::refused(format!("{} names no new directory", dir.display())));
        };
        let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
        let held = Parent::open(parent)?;
        held.make(name)
            .map_err(|e| Error::io(format!("making {}", dir.display()), e))
            .and_then(|made| made)
    }

    /// A store in a new directory under `parent`, named `<prefix>.<pid>.<nanos>.<n>`.
    pub fn new_in(parent: &Path, prefix: &str) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        searchable(parent)?;
        let held = Parent::open(parent)?;
        for _ in 0..64 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("{prefix}.{}.{nanos}.{n}", std::process::id());
            match held.make(OsStr::new(&name)) {
                Ok(made) => return made,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(Error::io(format!("making a store in {}", parent.display()), e));
                }
            }
        }
        Err(Error::refused(format!("no free store name in {}", parent.display())))
    }

    /// The store's directory, a realpath.
    pub fn root(&self) -> &Path {
        &self.0.path
    }

    /// The descriptor the store's directory is held open at from its creation.
    pub fn fd(&self) -> RawFd {
        self.0.dir.as_raw_fd()
    }

    /// The path below the store's directory that `path` names, relative to it: plain names
    /// only.
    pub fn relative(&self, path: &Path) -> Result<PathBuf> {
        let rel = path.strip_prefix(self.root()).ok().filter(|rel| descends(rel));
        rel.map(Path::to_path_buf).ok_or_else(|| {
            Error::refused(format!(
                "{} is not below the store {}",
                path.display(),
                self.root().display()
            ))
        })
    }

    /// The device and inode of the entry `rel` below the store, plain names only, reached from
    /// the held descriptor with `openat` and `fstatat` following no link, never by a path.
    pub fn entry_id(&self, rel: &Path) -> Result<(u64, u64)> {
        let shown = || self.root().join(rel).display().to_string();
        let (Some(name), true) = (rel.file_name(), descends(rel)) else {
            return Err(Error::refused(format!("{} is not below the store", rel.display())));
        };
        let mut held: Option<OwnedFd> = None;
        for dir in rel.parent().into_iter().flat_map(Path::components) {
            let at = held.as_ref().unwrap_or(&self.0.dir);
            let next = nix::fcntl::openat(
                at,
                dir.as_os_str(),
                OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            )
            .map_err(|e| Error::io(format!("opening {} in the store", shown()), e.into()))?;
            held = Some(next);
        }
        let at = held.as_ref().unwrap_or(&self.0.dir);
        let st = nix::sys::stat::fstatat(at, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
            .map_err(|e| Error::io(format!("reading {} in the store", shown()), e.into()))?;
        Ok((st.st_dev as u64, st.st_ino as u64))
    }

    /// A read-only executable copy of the file at `src`, read once, as the store's entry
    /// `name`, held open and checked through the descriptor to be the bytes read.
    pub fn file(&self, src: &Path, name: &str) -> Result<HeldExe> {
        let bytes = crate::util::read(src)?;
        let to = self.entry(name)?;
        write_new(&to, &bytes, 0o555)?;
        held_copy(&to, &bytes)
    }

    /// A read-only copy of the directory at `src` as the store's entry `name` ([`copy_tree`]),
    /// whose symbolic links all name paths down from their own directories and resolve inside
    /// the copy. The caller checks what the copy holds.
    pub fn tree(&self, src: &Path, name: &str) -> Result<PathBuf> {
        let to = self.entry(name)?;
        copy_tree(src, &to)?;
        seal(&to)?;
        links_inside(&to, &to)?;
        Ok(to)
    }

    /// A new directory as the store's entry `name`, for the caller to fill ([`copy_entry`],
    /// [`write_new`]) and then [`seal`].
    pub fn dir(&self, name: &str) -> Result<PathBuf> {
        let to = self.entry(name)?;
        make_dir(&to)?;
        Ok(to)
    }

    /// The path of the store's entry `name`, one plain path component.
    fn entry(&self, name: &str) -> Result<PathBuf> {
        let plain =
            matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
        if !plain || name.contains(['/', ':']) || name.chars().any(char::is_control) {
            return Err(Error::refused(format!("{name:?} is not a store entry name")));
        }
        Ok(self.root().join(name))
    }
}

impl PartialEq for Store {
    fn eq(&self, other: &Self) -> bool {
        self.root() == other.root()
    }
}

impl Eq for Store {}

impl Drop for Root {
    fn drop(&mut self) {
        // Everything below the held directory goes, then the directory itself, only while the
        // held parent's entry is still that directory.
        remove_below(&self.dir);
        let held = nix::sys::stat::fstat(&self.dir);
        let named = nix::sys::stat::fstatat(
            &self.parent,
            self.name.as_os_str(),
            nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
        );
        if let (Ok(held), Ok(named)) = (held, named)
            && same_file(&held, &named)
        {
            let _ = nix::unistd::unlinkat(
                &self.parent,
                self.name.as_os_str(),
                nix::unistd::UnlinkatFlags::RemoveDir,
            );
        }
    }
}

/// The directory a store is made in, held open and checked: it and every directory above it
/// belong to this user or to root and let no other user rename what they hold.
struct Parent {
    path: PathBuf,
    fd: OwnedFd,
}

impl Parent {
    /// The directory at `parent`, resolved to its realpath, opened and checked.
    fn open(parent: &Path) -> Result<Self> {
        let path = std::fs::canonicalize(parent)
            .map_err(|e| Error::io(format!("resolving {}", parent.display()), e))?;
        searchable(&path)?;
        let fd =
            open_dir(&path).map_err(|e| Error::io(format!("opening {}", path.display()), e))?;
        let held = nix::sys::stat::fstat(&fd)
            .map_err(|e| Error::io(format!("reading {}", path.display()), e.into()))?;
        let named = std::fs::symlink_metadata(&path)
            .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if (held.st_dev as u64, held.st_ino as u64) != (named.dev(), named.ino()) {
            return Err(Error::refused(format!("{} changed while opened", path.display())));
        }
        for dir in path.ancestors() {
            let meta = std::fs::symlink_metadata(dir)
                .map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
            if !keeps_entries(meta.uid(), meta.mode()) {
                return Err(Error::refused(format!(
                    "a store in {} is under {}, where another user may rename it",
                    path.display(),
                    dir.display()
                )));
            }
        }
        Ok(Self { path, fd })
    }

    /// The store in the new directory `name` of this one, made and opened through the held
    /// descriptor; the outer error is the making's own, for a caller trying another name.
    fn make(&self, name: &OsStr) -> std::io::Result<Result<Store>> {
        let dir = self.path.join(name);
        if let Err(e) = searchable(&dir) {
            return Ok(Err(e));
        }
        nix::sys::stat::mkdirat(&self.fd, name, Mode::from_bits_truncate(0o700))?;
        let fd = match nix::fcntl::openat(
            &self.fd,
            name,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(e) => {
                let _ =
                    nix::unistd::unlinkat(&self.fd, name, nix::unistd::UnlinkatFlags::RemoveDir);
                return Ok(Err(Error::io(format!("opening {}", dir.display()), e.into())));
            }
        };
        let parent = match self.fd.try_clone() {
            Ok(parent) => parent,
            Err(e) => {
                let _ =
                    nix::unistd::unlinkat(&self.fd, name, nix::unistd::UnlinkatFlags::RemoveDir);
                return Ok(Err(Error::io(format!("holding {}", self.path.display()), e)));
            }
        };
        // From here on, dropping the value removes the directory.
        let store = Store(Arc::new(Root { path: dir, dir: fd, parent, name: name.to_owned() }));
        Ok(store.check().map(|()| store))
    }
}

impl Store {
    /// Checks the directory just made: of this process's user, and only it may enter.
    fn check(&self) -> Result<()> {
        let st = nix::sys::stat::fstat(&self.0.dir).map_err(|e| {
            Error::io(format!("reading the store {}", self.root().display()), e.into())
        })?;
        let uid = nix::unistd::geteuid().as_raw();
        let dir = st.st_mode & libc::S_IFMT == libc::S_IFDIR;
        if !dir || st.st_uid != uid || st.st_mode & 0o077 != 0 {
            return Err(Error::refused(format!(
                "the store {} is not a directory of this user that only it may enter",
                self.root().display()
            )));
        }
        Ok(())
    }
}

/// Whether a directory of owner `uid` and mode `mode` lets no user but this one and root rename
/// what it holds: it is this user's or root's, and writable by no one else unless sticky.
fn keeps_entries(uid: u32, mode: u32) -> bool {
    let ours = uid != overflow_uid()
        && (uid == nix::unistd::geteuid().as_raw() || (uid == 0 && root_is_root()));
    let shared = mode & 0o022 != 0 && mode & 0o1000 == 0;
    ours && !shared
}

/// The owner a file reads as when its owner is not mapped into this process's user namespace
/// (the kernel's overflow uid). It never counts as this user or as root: Linux reports every
/// unmapped owner as that one uid, so it may be any user outside the namespace, and outside one it
/// is the real user `nobody`.
fn overflow_uid() -> u32 {
    static UID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *UID.get_or_init(|| {
        std::fs::read_to_string("/proc/sys/kernel/overflowuid")
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(65534)
    })
}

/// Whether an owner of uid 0 is the host's root: only when this process's user namespace maps
/// every uid to itself (`/proc/self/uid_map` the one line `0 0 4294967295`), which only the
/// initial namespace, or one its root made with the same ids, can. In any other namespace uid 0
/// is whoever made it, so its directories count as another user's, and a store there is refused.
fn root_is_root() -> bool {
    static ROOT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ROOT.get_or_init(|| {
        std::fs::read_to_string("/proc/self/uid_map")
            .is_ok_and(|map| map.split_whitespace().collect::<Vec<_>>() == ["0", "0", "4294967295"])
    })
}

/// The directory at `path`, opened following no link at its last component.
fn open_dir(path: &Path) -> std::io::Result<OwnedFd> {
    nix::fcntl::open(
        path,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(Into::into)
}

/// Whether two stats are of the same file.
fn same_file(a: &FileStat, b: &FileStat) -> bool {
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
}

/// Removes everything below the held directory `dir`, through descriptors only: each directory
/// is made writable by its owner, entered with `openat` following no link, emptied and unlinked
/// relative to the directory holding it.
fn remove_below(dir: &OwnedFd) {
    let _ = nix::sys::stat::fchmod(dir, Mode::from_bits_truncate(0o700));
    let Ok(mut list) = nix::dir::Dir::openat(
        dir,
        ".",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    ) else {
        return;
    };
    let names: Vec<std::ffi::CString> = list
        .iter()
        .flatten()
        .map(|e| e.file_name().to_owned())
        .filter(|n| n.as_bytes() != b"." && n.as_bytes() != b"..")
        .collect();
    for name in names {
        let Ok(st) =
            nix::sys::stat::fstatat(dir, name.as_c_str(), nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
        else {
            continue;
        };
        if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
            if let Ok(sub) = nix::fcntl::openat(
                dir,
                name.as_c_str(),
                OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            ) {
                remove_below(&sub);
            }
            let _ =
                nix::unistd::unlinkat(dir, name.as_c_str(), nix::unistd::UnlinkatFlags::RemoveDir);
        } else {
            let _ = nix::unistd::unlinkat(
                dir,
                name.as_c_str(),
                nix::unistd::UnlinkatFlags::NoRemoveDir,
            );
        }
    }
}

/// Refuses a path no search path (`PATH`, `LEAN_PATH`) can name: one that is not UTF-8 or
/// holds a `:` or a control character.
pub fn searchable(path: &Path) -> Result<()> {
    let ok = path.to_str().is_some_and(|s| !s.contains(':') && !s.chars().any(char::is_control));
    if !ok {
        return Err(Error::refused(format!(
            "{} cannot be named in a search path: it holds a ':' or a control character",
            path.display()
        )));
    }
    Ok(())
}

/// The file at `path`, held open, checked through the descriptor to hold `bytes`.
pub fn held_copy(path: &Path, bytes: &[u8]) -> Result<HeldExe> {
    let exe = HeldExe::open(path)?;
    if exe.sha256()? != crate::util::sha256(bytes) {
        return Err(Error::refused(format!("the copy {} is not the bytes read", path.display())));
    }
    Ok(exe)
}

/// Copies the directory `from` to the new directory `to`: directories, regular files (read
/// once, executable when the original is) and symbolic links whose target is a path down from
/// the link's own directory ([`descends`]). Any other entry, and any other link, is refused.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
    if !meta.is_dir() {
        return Err(Error::refused(format!("{} is not a directory", from.display())));
    }
    copy_dir(from, to)
}

/// Copies the directory `from` to the new directory `to`.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    make_dir(to)?;
    let entries =
        std::fs::read_dir(from).map_err(|e| Error::io(format!("listing {}", from.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("listing {}", from.display()), e))?;
        copy_entry(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Copies the entry `from` of a directory to the new path `to`, as [`copy_tree`] copies each
/// entry.
pub fn copy_entry(from: &Path, to: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
    let kind = meta.file_type();
    if kind.is_dir() {
        copy_dir(from, to)
    } else if kind.is_file() {
        let mut src = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(from)
            .map_err(|e| Error::io(format!("opening {}", from.display()), e))?;
        let mut dst = create_new(to)?;
        std::io::copy(&mut src, &mut dst)
            .map_err(|e| Error::io(format!("copying {}", from.display()), e))?;
        drop(dst);
        set_mode(to, if meta.mode() & 0o111 != 0 { 0o555 } else { 0o444 })
    } else if kind.is_symlink() {
        let target = std::fs::read_link(from)
            .map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
        if !descends(&target) {
            return Err(Error::refused(format!(
                "{} links to {}, which is not a path down from its own directory",
                from.display(),
                target.display()
            )));
        }
        std::os::unix::fs::symlink(&target, to)
            .map_err(|e| Error::io(format!("linking {}", to.display()), e))
    } else {
        Err(Error::refused(format!(
            "{} is not a directory, a regular file or a symbolic link",
            from.display()
        )))
    }
}

/// Whether the link target `target` is a path down from the link's own directory: plain names
/// only, no `.`, `..` or root. Resolving such a link, and any link it reaches, which is one too,
/// only ever enters directories below the link's own, so it never leaves the tree.
pub fn descends(target: &Path) -> bool {
    !target.as_os_str().is_empty() && target.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Writes `bytes` to the new file `to` and gives it `mode`.
pub fn write_new(to: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut f = create_new(to)?;
    f.write_all(bytes).map_err(|e| Error::io(format!("writing {}", to.display()), e))?;
    drop(f);
    set_mode(to, mode)
}

/// The new file `to`, open for writing, readable and writable by its owner alone.
fn create_new(to: &Path) -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(|e| Error::io(format!("creating {}", to.display()), e))
}

/// Makes the new directory `to`, which only its owner may enter until [`seal`]ed.
pub fn make_dir(to: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(to)
        .map_err(|e| Error::io(format!("making {}", to.display()), e))
}

/// Gives `path` the permission bits `mode`.
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|e| Error::io(format!("setting the mode of {}", path.display()), e))
}

/// Makes `dir` and every directory under it read-only (mode 0555), innermost first; the files
/// are read-only from their copy.
pub fn seal(dir: &Path) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| Error::io(format!("listing {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("listing {}", dir.display()), e))?;
        let kind =
            entry.file_type().map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        if kind.is_dir() {
            seal(&entry.path())?;
        }
    }
    set_mode(dir, 0o555)
}

/// Refuses a symbolic link under `dir` that does not resolve to a file or directory inside
/// `root`, a realpath: a link out would reach bytes nobody checked.
pub fn links_inside(root: &Path, dir: &Path) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| Error::io(format!("listing {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("listing {}", dir.display()), e))?;
        let path = entry.path();
        let kind =
            entry.file_type().map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if kind.is_dir() {
            links_inside(root, &path)?;
        } else if kind.is_symlink() {
            let inside = std::fs::canonicalize(&path).is_ok_and(|t| t.starts_with(root));
            if !inside {
                return Err(Error::refused(format!(
                    "{} links outside {}",
                    path.display(),
                    root.display()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o777
    }

    #[test]
    fn copies_a_tree_read_only_and_removes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join("bin")).unwrap();
        std::fs::write(src.join("bin/tool"), "tool").unwrap();
        set_mode(&src.join("bin/tool"), 0o755).unwrap();
        std::fs::write(src.join("data"), "data").unwrap();
        std::os::unix::fs::symlink("data", src.join("link")).unwrap();
        let store = Store::new(&tmp.path().join("store")).unwrap();
        let root = store.root().to_path_buf();
        let copy = store.tree(&src, "tree").unwrap();
        std::fs::write(src.join("data"), "changed").unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("link")).unwrap(), "data");
        let modes = [&copy, &copy.join("bin"), &copy.join("bin/tool"), &copy.join("data")];
        assert_eq!(modes.map(|p| mode(p)), [0o555, 0o555, 0o555, 0o444]);
        assert_eq!(mode(&root), 0o700);
        let other = store.clone();
        drop(store);
        assert!(root.exists(), "a clone keeps the store");
        drop(other);
        assert!(!root.exists());
    }

    #[test]
    fn refuses_a_link_out_of_the_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new_in(tmp.path(), "s").unwrap();
        // Any link that is not plain names down from its own directory, even one that stays
        // inside the tree as written.
        for (i, target) in ["/etc/passwd", "../../x", "../d/../../x", "..", ".", "./x", "x/../x"]
            .into_iter()
            .enumerate()
        {
            let src = tmp.path().join(format!("src{i}"));
            std::fs::create_dir_all(src.join("d")).unwrap();
            std::os::unix::fs::symlink(target, src.join("d/link")).unwrap();
            let e = store.tree(&src, &format!("t{i}")).unwrap_err().to_string();
            assert!(e.contains("is not a path down from its own directory"), "{target}: {e}");
        }
        // A link down to nothing is refused once resolved in the copy.
        let src = tmp.path().join("src-dangling");
        std::fs::create_dir(&src).unwrap();
        std::os::unix::fs::symlink("missing", src.join("d")).unwrap();
        let e = store.tree(&src, "dangling").unwrap_err().to_string();
        assert!(e.contains("links outside"), "{e}");
        // So is any entry that is not a directory, a file or a link.
        let src = tmp.path().join("src-fifo");
        std::fs::create_dir(&src).unwrap();
        nix::unistd::mkfifo(&src.join("fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();
        let e = store.tree(&src, "fifo").unwrap_err().to_string();
        assert!(e.contains("is not a directory, a regular file or a symbolic link"), "{e}");
    }

    #[test]
    fn refuses_a_path_no_search_path_can_name() {
        let tmp = tempfile::tempdir().unwrap();
        let colon = tmp.path().join("a:b");
        std::fs::create_dir(&colon).unwrap();
        for bad in [colon.join("store"), tmp.path().join("new\nline")] {
            let e = Store::new(&bad).unwrap_err().to_string();
            assert!(e.contains("cannot be named in a search path"), "{e}");
            assert!(!bad.exists());
        }
        assert!(Store::new_in(&colon, "s").is_err());
        // Nor one reached through a link whose own name is fine.
        let link = tmp.path().join("plain");
        std::os::unix::fs::symlink(&colon, &link).unwrap();
        let e = Store::new_in(&link, "s").unwrap_err().to_string();
        assert!(e.contains("cannot be named in a search path"), "{e}");
        let store = Store::new_in(tmp.path(), "s").unwrap();
        for name in ["", ".", "..", "a/b", "a:b"] {
            assert!(store.dir(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn refuses_a_parent_another_user_may_write() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        set_mode(&shared, 0o777).unwrap();
        let e = Store::new_in(&shared, "s").unwrap_err().to_string();
        assert!(e.contains("where another user may rename it"), "{e}");
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0, "the refused store is removed");
        set_mode(&shared, 0o1777).unwrap();
        Store::new_in(&shared, "s").unwrap();
    }

    #[test]
    fn refuses_a_link_chain_that_leaves_the_copy() {
        // `d/x` names the copy's root and `d/y` goes through it to the directory above the copy
        // and back in by the copy's own name: inside as written and once resolved, but read
        // through a directory outside the copy.
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new_in(tmp.path(), "s").unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join("d")).unwrap();
        std::fs::write(src.join("f"), "f").unwrap();
        std::os::unix::fs::symlink("..", src.join("d/x")).unwrap();
        std::os::unix::fs::symlink("x/../t/f", src.join("d/y")).unwrap();
        let e = store.tree(&src, "t").unwrap_err().to_string();
        assert!(e.contains("is not a path down from its own directory"), "{e}");
    }

    #[test]
    fn removes_the_store_it_made_not_what_its_path_names_later() {
        // The store's grandparent is renamed and another tree put at its path: removing the
        // store removes the directory made, and leaves the tree now at its old path alone.
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("a/b");
        std::fs::create_dir_all(&parent).unwrap();
        let store = Store::new_in(&parent, "s").unwrap();
        let root = store.root().to_path_buf();
        std::fs::write(root.join("own"), "own").unwrap();
        let name = root.file_name().unwrap().to_owned();
        std::fs::rename(tmp.path().join("a"), tmp.path().join("moved")).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("canary"), "canary").unwrap();
        drop(store);
        assert!(root.join("canary").exists(), "removed what the path names now");
        assert!(!tmp.path().join("moved/b").join(name).exists(), "left the store made");
    }

    #[test]
    fn refuses_an_ancestor_another_user_may_write() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("shared");
        std::fs::create_dir_all(shared.join("inner")).unwrap();
        set_mode(&shared, 0o777).unwrap();
        let e = Store::new_in(&shared.join("inner"), "s").unwrap_err().to_string();
        assert!(e.contains("where another user may rename it"), "{e}");
        assert_eq!(std::fs::read_dir(shared.join("inner")).unwrap().count(), 0);
        set_mode(&shared, 0o1777).unwrap();
        Store::new_in(&shared.join("inner"), "s").unwrap();
    }

    #[test]
    fn runs_the_copy_of_a_file_rewritten_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("tool");
        std::fs::write(&src, "first").unwrap();
        let store = Store::new_in(tmp.path(), "s").unwrap();
        let exe = store.file(&src, "tool").unwrap();
        std::fs::write(&src, "second").unwrap();
        assert_eq!(exe.sha256().unwrap(), crate::util::sha256(b"first"));
        assert_eq!(exe.path(), store.root().join("tool"));
        assert_eq!(mode(exe.path()), 0o555);
        assert!(store.file(&src, "tool").is_err(), "an entry is made once");
    }

    /// The child half of [`refuses_an_unmapped_owner_in_a_partial_namespace`]: run only by that
    /// test, in a user namespace that maps only this user, where it tries a store under the
    /// directory it is given.
    #[test]
    fn partial_namespace_child() {
        let Some(dir) = std::env::var_os("CERTIFY_STORE_PARTIAL_DIR") else { return };
        match Store::new_in(Path::new(&dir), "s") {
            Ok(store) => println!("MADE {}", store.root().display()),
            Err(e) => println!("REFUSED {e}"),
        }
    }

    #[test]
    fn refuses_an_unmapped_owner_in_a_partial_namespace() {
        if let Err(e) = crate::sandbox::check_userns() {
            eprintln!("skipped: {e}");
            return;
        }
        use std::os::unix::process::CommandExt;
        let tmp = tempfile::tempdir().unwrap();
        let uid = nix::unistd::geteuid().as_raw();
        let map = format!("{uid} {uid} 1\n");
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "store::tests::partial_namespace_child", "--nocapture"])
            .env("CERTIFY_STORE_PARTIAL_DIR", tmp.path())
            .env("RUST_TEST_THREADS", "1");
        // In the child, a user namespace mapping only this user: every directory of another user
        // above the store, root's included, reads as the overflow owner.
        // SAFETY: unshare, open, write and close are async-signal-safe, and the map is made before
        // the fork.
        unsafe {
            cmd.pre_exec(move || {
                if libc::unshare(libc::CLONE_NEWUSER) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let fd =
                    libc::open(c"/proc/self/uid_map".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if fd < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let n = libc::write(fd, map.as_ptr().cast(), map.len());
                libc::close(fd);
                if n != map.len() as isize {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
        let at = stdout.find("MADE ").or_else(|| stdout.find("REFUSED "));
        let at = at.unwrap_or_else(|| panic!("the child ran no check: {stdout}"));
        let line = stdout[at..].lines().next().unwrap_or_default();
        assert!(line.contains("where another user may rename it"), "{line}");
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}
