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
//! control character, and its parent may not let another user rename it away.
//!
//! NOTE: a process of the driver's own user can still make a copy writable again, and an
//! ancestor of the store's parent that another user may rename is not checked; the store guards
//! against whoever controls the original, not against the driver's own user or the host's
//! administrators.

use crate::{Error, Result, util::HeldExe};
use std::{
    io::Write as _,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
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

/// The store's directory, a realpath.
#[derive(Debug)]
struct Root(PathBuf);

impl Store {
    /// A store in the new directory `dir`.
    pub fn new(dir: &Path) -> Result<Self> {
        searchable(dir)?;
        make_dir(dir)?;
        Self::adopt(dir)
    }

    /// A store in a new directory under `parent`, named `<prefix>.<pid>.<nanos>.<n>`.
    pub fn new_in(parent: &Path, prefix: &str) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        searchable(parent)?;
        for _ in 0..64 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = parent.join(format!("{prefix}.{}.{nanos}.{n}", std::process::id()));
            searchable(&dir)?;
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Self::adopt(&dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(Error::io(format!("making a store in {}", parent.display()), e));
                }
            }
        }
        Err(Error::refused(format!("no free store name in {}", parent.display())))
    }

    /// The store at `dir`, just made: a directory, not a link, of this process's user that no
    /// other user may enter, in a directory no other user may rename it out of.
    fn adopt(dir: &Path) -> Result<Self> {
        let root = std::fs::canonicalize(dir)
            .map_err(|e| Error::io(format!("resolving the store {}", dir.display()), e))?;
        // From here on, dropping the value removes the directory.
        let store = Self(Arc::new(Root(root.clone())));
        searchable(&root)?;
        let meta = std::fs::symlink_metadata(&root)
            .map_err(|e| Error::io(format!("reading the store {}", root.display()), e))?;
        let uid = nix::unistd::geteuid().as_raw();
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(Error::refused(format!(
                "the store {} is not a directory of this user that only it may enter",
                root.display()
            )));
        }
        if let Some(parent) = root.parent() {
            let p = std::fs::metadata(parent)
                .map_err(|e| Error::io(format!("reading {}", parent.display()), e))?;
            let foreign = p.uid() != uid && p.uid() != 0;
            let shared = p.mode() & 0o022 != 0 && p.mode() & 0o1000 == 0;
            if foreign || shared {
                return Err(Error::refused(format!(
                    "the store {} is in {}, where another user may rename it",
                    root.display(),
                    parent.display()
                )));
            }
        }
        Ok(store)
    }

    /// The store's directory, a realpath.
    pub fn root(&self) -> &Path {
        &self.0.0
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
    /// whose symbolic links all resolve inside the copy. The caller checks what the copy holds.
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
        writable(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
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
/// once, executable when the original is) and symbolic links whose target is relative and stays
/// inside `from` as written. Any other entry, and a link that is absolute or climbs out, is
/// refused.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
    if !meta.is_dir() {
        return Err(Error::refused(format!("{} is not a directory", from.display())));
    }
    copy_dir(from, to, 0)
}

/// Copies the directory `from`, `depth` levels below the copied tree's root, to the new
/// directory `to`.
fn copy_dir(from: &Path, to: &Path, depth: usize) -> Result<()> {
    make_dir(to)?;
    let entries =
        std::fs::read_dir(from).map_err(|e| Error::io(format!("listing {}", from.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("listing {}", from.display()), e))?;
        copy_entry(&entry.path(), &to.join(entry.file_name()), depth)?;
    }
    Ok(())
}

/// Copies the entry `from` of a directory `depth` levels below the copied tree's root to the
/// new path `to`, as [`copy_tree`] copies each entry.
pub fn copy_entry(from: &Path, to: &Path, depth: usize) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
    let kind = meta.file_type();
    if kind.is_dir() {
        copy_dir(from, to, depth + 1)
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
        if !stays_inside(&target, depth) {
            return Err(Error::refused(format!(
                "{} links to {}, outside the tree copied",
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

/// Whether the link target `target`, read in a directory `depth` levels below a tree's root,
/// is relative and never climbs above that root as written.
fn stays_inside(target: &Path, depth: usize) -> bool {
    let mut at = depth;
    for c in target.components() {
        match c {
            Component::Normal(_) => at += 1,
            Component::CurDir => {}
            Component::ParentDir => match at.checked_sub(1) {
                Some(up) => at = up,
                None => return false,
            },
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    !target.as_os_str().is_empty()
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

/// Makes `dir` and every directory under it writable by its owner again, following no link, so
/// it can be removed.
fn writable(dir: &Path) {
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|k| k.is_dir()) {
            writable(&entry.path());
        }
    }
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
        std::os::unix::fs::symlink("../data", src.join("bin/data")).unwrap();
        let store = Store::new(&tmp.path().join("store")).unwrap();
        let root = store.root().to_path_buf();
        let copy = store.tree(&src, "tree").unwrap();
        std::fs::write(src.join("data"), "changed").unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("bin/data")).unwrap(), "data");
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
        for (i, target) in ["/etc/passwd", "../../x", "../d/../../x", ""].into_iter().enumerate() {
            if target.is_empty() {
                continue;
            }
            let src = tmp.path().join(format!("src{i}"));
            std::fs::create_dir_all(src.join("d")).unwrap();
            std::os::unix::fs::symlink(target, src.join("d/link")).unwrap();
            let e = store.tree(&src, &format!("t{i}")).unwrap_err().to_string();
            assert!(e.contains("outside the tree copied"), "{target}: {e}");
        }
        // A link that climbs out only through another link is refused once resolved in the copy.
        let src = tmp.path().join("src-loop");
        std::fs::create_dir(&src).unwrap();
        std::os::unix::fs::symlink(".", src.join("d")).unwrap();
        std::os::unix::fs::symlink("d/d/..", src.join("up")).unwrap();
        let e = store.tree(&src, "loop").unwrap_err().to_string();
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
}
