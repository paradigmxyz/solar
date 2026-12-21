//! Small helpers every module shares: digests, file reads and writes with context.

use crate::{Error, Result};
use nix::{
    errno::Errno,
    fcntl::{AtFlags, OFlag, open, openat, renameat},
    sys::stat::{FileStat, Mode, fchmod, fstat, fstatat, mkdirat, stat},
    unistd::{UnlinkatFlags, geteuid, unlinkat},
};
use sha2::{Digest, Sha256};
use solar_certify_schema::Sha256 as Sha256Hex;
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    hash::BuildHasher,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::PermissionsExt,
    },
    path::{Component, Path, PathBuf},
    process::Command,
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
    fd: OwnedFd,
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
                Ok(Self { fd, path, shown })
            }
            _ => Err(Error::refused(format!(
                "{} names no open directory, so {} cannot be written through its handle",
                path.display(),
                shown.display()
            ))),
        }
    }

    /// Holds a copy of the descriptor `fd` this process inherited open at a directory (the step
    /// wrapper's run directory), shown as the path it names now; refuses anything else.
    pub fn inherited(fd: RawFd) -> Result<Self> {
        // SAFETY: fcntl on a descriptor; a new one is owned below.
        let dup = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        if dup < 0 {
            return Err(Error::refused(format!(
                "descriptor {fd} is not open: {}",
                std::io::Error::last_os_error()
            )));
        }
        // SAFETY: dup is a descriptor this function opened and nothing else owns.
        let dup = unsafe { OwnedFd::from_raw_fd(dup) };
        let st =
            fstat(&dup).map_err(|e| Error::io(format!("reading descriptor {fd}"), e.into()))?;
        if st.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(Error::refused(format!("descriptor {fd} is not an open directory")));
        }
        let shown = std::fs::read_link(format!("/proc/self/fd/{fd}"))
            .unwrap_or_else(|_| PathBuf::from(format!("descriptor {fd}")));
        Self::new(dup, shown)
    }

    /// Refuses unless the name the directory was opened under ([Self::shown]) still names it: the
    /// same device and inode. A process that cannot see the driver's (Lean in its sandbox) gets
    /// that name, so the driver checks it before such a process starts, after it ends and before
    /// it reports the directory to people.
    pub fn check_named(&self) -> Result<()> {
        let held = self.stat_held()?;
        match stat(&self.shown) {
            Ok(st) if same_file(&st, &held) => Ok(()),
            _ => Err(Error::refused(format!(
                "{} no longer names the directory the run opened: it was moved or replaced",
                self.shown.display()
            ))),
        }
    }

    /// Refuses unless `rel`, a plain relative path, is a regular file below the open directory
    /// whose SHA-256 is `digest`: read through the directory's handle, each component opened
    /// relative to the one before it without following a symbolic link, so a file put in its
    /// place since the run wrote it, whether a link or another file renamed over it, is refused.
    pub fn check_digest(&self, rel: &Path, digest: &Sha256Hex) -> Result<()> {
        let bytes = self.read(rel)?;
        if sha256(&bytes) != *digest {
            return Err(Error::refused(format!(
                "{} is not the file the run wrote: its contents changed",
                self.shown.join(rel).display()
            )));
        }
        Ok(())
    }

    /// The bytes of `rel`, a plain relative path to a regular file below the open directory,
    /// read through the directory's handle, each component opened relative to the one before it
    /// without following a symbolic link; refuses a link, a missing file or anything else.
    pub fn read(&self, rel: &Path) -> Result<Vec<u8>> {
        let rel = plain(rel, &self.shown)?;
        let refuse = |why: &str| {
            Error::refused(format!(
                "{} is not the file the run wrote: {why}",
                self.shown.join(&rel).display()
            ))
        };
        self.read_below(&rel).map_err(|e| match e {
            Errno::ELOOP => refuse("it is a symbolic link"),
            Errno::ENOENT => refuse("it is missing"),
            Errno::ENOTDIR => refuse("its path holds a symbolic link or a file"),
            Errno::EINVAL => refuse("it is not a regular file"),
            e => refuse(&format!("it cannot be read ({e})")),
        })
    }

    /// The bytes of the regular file `rel` (plain components) below the open directory, read
    /// without following a symbolic link at any component.
    fn read_below(&self, rel: &Path) -> std::result::Result<Vec<u8>, Errno> {
        let dirs = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
        let file = OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
        let mut names: Vec<&OsStr> = rel.iter().collect();
        let last = names.pop().ok_or(Errno::ENOENT)?;
        let mut dir: Option<OwnedFd> = None;
        for name in names {
            let next = match &dir {
                Some(d) => openat(d, name, dirs, Mode::empty())?,
                None => openat(&self.fd, name, dirs, Mode::empty())?,
            };
            dir = Some(next);
        }
        let fd = match &dir {
            Some(d) => openat(d, last, file, Mode::empty())?,
            None => openat(&self.fd, last, file, Mode::empty())?,
        };
        if fstat(&fd)?.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(Errno::EINVAL);
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .read_to_end(&mut bytes)
            .map_err(|e| Errno::from_raw(e.raw_os_error().unwrap_or(libc::EIO)))?;
        Ok(bytes)
    }

    /// `path`, a path below [Self::path] of plain components, relative to it.
    pub fn below(&self, path: &Path) -> Result<PathBuf> {
        let rel = path.strip_prefix(&self.path).map_err(|_| {
            Error::refused(format!("{} is not below {}", path.display(), self.shown.display()))
        })?;
        plain(rel, &self.shown)
    }

    /// The open directory's descriptor, for a child that copies or mounts it
    /// ([crate::sandbox::Mount::Sealed], [crate::sandbox::Mount::Held]).
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Makes the directory `name`, one plain component, in the open directory through its
    /// handle; one already there must be a directory, never a symbolic link.
    pub fn mkdir(&self, name: &str) -> Result<()> {
        let at = self.shown.join(name);
        one_name(name, &self.shown)?;
        match mkdirat(&self.fd, name, Mode::from_bits_truncate(0o700)) {
            Ok(()) | Err(Errno::EEXIST) => {}
            Err(e) => return Err(Error::io(format!("creating {}", at.display()), e.into())),
        }
        match fstatat(&self.fd, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(st) if st.st_mode & libc::S_IFMT == libc::S_IFDIR => Ok(()),
            _ => Err(Error::refused(format!("{} is not a directory", at.display()))),
        }
    }

    /// The regular file `name`, one plain component, in the open directory, opened for
    /// appending through its handle and made when it is missing; a symbolic link there is
    /// refused, never followed.
    pub fn open_append(&self, name: &str) -> Result<File> {
        let at = self.shown.join(name);
        one_name(name, &self.shown)?;
        let flags = OFlag::O_WRONLY
            | OFlag::O_APPEND
            | OFlag::O_CREAT
            | OFlag::O_NOFOLLOW
            | OFlag::O_CLOEXEC
            | OFlag::O_NONBLOCK;
        let fd = openat(&self.fd, name, flags, Mode::from_bits_truncate(0o600)).map_err(
            |e| match e {
                Errno::ELOOP => Error::refused(format!(
                    "{} is a symbolic link: a run's log is never followed elsewhere",
                    at.display()
                )),
                e => Error::io(format!("opening {}", at.display()), e.into()),
            },
        )?;
        let st =
            fstat(&fd).map_err(|e| Error::io(format!("opening {}", at.display()), e.into()))?;
        if st.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(Error::refused(format!("{} is not a regular file", at.display())));
        }
        Ok(File::from(fd))
    }

    /// The directory `name`, one plain component, in the open directory, opened through its
    /// handle without following a symbolic link and held open itself; a link or anything but a
    /// directory there is refused, never followed.
    pub fn open_dir(&self, name: &str) -> Result<Self> {
        let at = self.shown.join(name);
        one_name(name, &self.shown)?;
        let flags = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
        let fd = openat(&self.fd, name, flags, Mode::empty()).map_err(|e| match e {
            Errno::ELOOP | Errno::ENOTDIR => Error::refused(format!(
                "{} is a symbolic link or not a directory: a run's directories are never followed elsewhere",
                at.display()
            )),
            e => Error::io(format!("opening {}", at.display()), e.into()),
        })?;
        Self::new(fd, at)
    }

    /// Removes `name`, one plain component, from the open directory through its handle, a link
    /// itself rather than what it points at; one already missing is left so.
    pub fn remove(&self, name: &str) -> Result<()> {
        one_name(name, &self.shown)?;
        match unlinkat(&self.fd, name, UnlinkatFlags::NoRemoveDir) {
            Ok(()) | Err(Errno::ENOENT) => Ok(()),
            Err(e) => {
                Err(Error::io(format!("removing {}", self.shown.join(name).display()), e.into()))
            }
        }
    }

    /// Whether `name`, one plain component, is a regular file in the open directory, not a link.
    pub fn has_file(&self, name: &str) -> bool {
        fstatat(&self.fd, name, AtFlags::AT_SYMLINK_NOFOLLOW)
            .is_ok_and(|st| st.st_mode & libc::S_IFMT == libc::S_IFREG)
    }

    fn stat_held(&self) -> Result<FileStat> {
        fstat(&self.fd)
            .map_err(|e| Error::io(format!("reading {}", self.shown.display()), e.into()))
    }
}

/// `rel` when each of its components is a plain name; refuses otherwise.
fn plain(rel: &Path, under: &Path) -> Result<PathBuf> {
    if rel.components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(rel.to_path_buf())
    } else {
        Err(Error::refused(format!(
            "{} is not a plain relative path under {}",
            rel.display(),
            under.display()
        )))
    }
}

/// Refuses unless `name` is one plain path component.
fn one_name(name: &str, under: &Path) -> Result<()> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(Error::refused(format!("{name} is not a plain name in {}", under.display()))),
    }
}

fn same_file(a: &FileStat, b: &FileStat) -> bool {
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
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

/// A fresh private directory for one run: `NAME.<16 hex digits>`, made with mode 0700 below the
/// directory `rel` under "root" ([confined_dir]), which must be the driver's own and is made
/// unwritable by anyone else. The new directory is made and opened relative to that one's open
/// handle, never followed through a symbolic link, and held open ([HeldDir]); a name another
/// directory already holds is left alone and the next one tried.
pub fn private_run_dir(root: &Path, rel: &Path, name: &str) -> Result<HeldDir> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let runs = confined_dir(root, rel)?;
    let st = runs.stat_held()?;
    let me = geteuid().as_raw();
    if st.st_uid != me {
        return Err(Error::refused(format!(
            "{} is not the driver's own directory",
            runs.shown.display()
        )));
    }
    if st.st_mode & 0o022 != 0 {
        fchmod(&runs.fd, Mode::from_bits_truncate(st.st_mode & 0o755))
            .map_err(|e| Error::io(format!("restricting {}", runs.shown.display()), e.into()))?;
    }
    let flags = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC;
    for _ in 0..16 {
        let seed = (
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now(),
        );
        let fresh = format!(
            "{name}.{:016x}",
            std::collections::hash_map::RandomState::new().hash_one(seed)
        );
        let at = runs.shown.join(&fresh);
        match mkdirat(&runs.fd, fresh.as_str(), Mode::from_bits_truncate(0o700)) {
            Ok(()) => {}
            Err(Errno::EEXIST) => continue,
            Err(e) => return Err(Error::io(format!("creating {}", at.display()), e.into())),
        }
        let dir = openat(&runs.fd, fresh.as_str(), flags, Mode::empty())
            .map_err(|e| Error::io(format!("opening {}", at.display()), e.into()))?;
        let st =
            fstat(&dir).map_err(|e| Error::io(format!("reading {}", at.display()), e.into()))?;
        if st.st_uid != me || st.st_mode & 0o077 != 0 {
            return Err(Error::refused(format!("{} is not private to the driver", at.display())));
        }
        return HeldDir::new(dir, at);
    }
    Err(Error::refused(format!(
        "every name tried for a run directory under {} was taken",
        runs.shown.display()
    )))
}

/// Creates a directory and its parents, naming it on error.
pub fn create_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| Error::io(format!("creating {}", path.display()), e))
}

/// Keccak-256 of `bytes`, as 64 lowercase hex digits.
pub fn keccak256_hex(bytes: &[u8]) -> String {
    alloy_primitives::hex::encode(alloy_primitives::keccak256(bytes))
}

/// Writes the script `path` with mode `mode` through another process (`install`), so that no
/// descriptor of this one, which a test forking at the same time would inherit, ever holds it open
/// for writing; one that did would fail its exec with ETXTBSY.
#[cfg(test)]
pub(crate) fn write_executable(path: &Path, text: impl AsRef<[u8]>, mode: u32) {
    use std::io::Write;
    let mut source = tempfile::NamedTempFile::new().unwrap();
    source.write_all(text.as_ref()).unwrap();
    source.flush().unwrap();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    let installed = std::process::Command::new("install")
        .arg("-m")
        .arg(format!("{mode:o}"))
        .arg(source.path())
        .arg(path)
        .status()
        .unwrap();
    assert!(installed.success(), "install {}", path.display());
}

/// Runs `start` again, up to 20 times 10 ms apart, while it fails with `ETXTBSY`: a file this
/// process has just written stays busy for an instant while a child another thread forked still
/// holds the writing descriptor, until that child executes or exits.
pub fn retry_busy<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match start() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// An executable opened once and run only through its open descriptor, as `/proc/self/fd/N`
/// ([`crate::step::Step::exec_fd`]): the bytes that run are those of the file opened, whatever is
/// later renamed or linked at its path or at any of its parents, and its digest and status are
/// read through the same descriptor.
#[derive(Debug)]
pub struct HeldExe {
    file: File,
    path: PathBuf,
}

impl HeldExe {
    /// Opens the regular file at `path` for reading.
    pub fn open(path: &Path) -> Result<Self> {
        let file =
            File::open(path).map_err(|e| Error::io(format!("opening {}", path.display()), e))?;
        let held = Self { file, path: path.to_path_buf() };
        held.identity()?;
        Ok(held)
    }

    /// The path it was opened at, which names it in messages and as the program's `argv[0]`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The descriptor it is open at.
    pub fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// The SHA-256 of its bytes now, read through the descriptor.
    pub fn sha256(&self) -> Result<Sha256Hex> {
        use std::os::unix::fs::FileExt;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut at = 0u64;
        loop {
            let n = self
                .file
                .read_at(&mut buf, at)
                .map_err(|e| Error::io(format!("reading {}", self.path.display()), e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            at += n as u64;
        }
        Ok(Sha256Hex(hasher.finalize().into()))
    }

    /// What identifies the open file and its last change: its device, inode, size, and
    /// modification and status change times, read through the descriptor. A write or a mode
    /// change, even one undone, changes the status change time. It must be a regular file.
    pub fn identity(&self) -> Result<[i64; 7]> {
        let m = fstat(&self.file)
            .map_err(|e| Error::io(format!("reading {}", self.path.display()), e.into()))?;
        if m.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(Error::refused(format!("{} is not a regular file", self.path.display())));
        }
        Ok([
            m.st_dev as i64,
            m.st_ino as i64,
            m.st_size,
            m.st_mtime,
            m.st_mtime_nsec,
            m.st_ctime,
            m.st_ctime_nsec,
        ])
    }

    /// The open file, to read its status and bytes through the descriptor.
    pub fn file(&self) -> &File {
        &self.file
    }

    /// The command that runs it: `/proc/self/fd/N`, the descriptor the process inherits, so a
    /// script's interpreter can open it again, with its path only the program's `argv[0]`.
    pub fn command(&self) -> Command {
        use std::os::unix::process::CommandExt;
        let fd = self.fd();
        let mut cmd = Command::new(format!("/proc/self/fd/{fd}"));
        cmd.arg0(&self.path);
        // NOTE: only the started process clears close-on-exec, so no other child gets the
        // descriptor.
        // SAFETY: fcntl is async-signal-safe.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd
    }

    /// The same file named `path` in messages, for a test's arguments.
    #[cfg(test)]
    pub fn shown_as(self, path: impl Into<PathBuf>) -> Self {
        Self { file: self.file, path: path.into() }
    }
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

    /// Each run gets its own directory, private to the driver, under a root no one else may write.
    #[test]
    fn a_private_run_directory_is_fresh_and_private() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("runs")).unwrap();
        std::fs::set_permissions(root.join("runs"), std::fs::Permissions::from_mode(0o777))
            .unwrap();
        let a = private_run_dir(&root, Path::new("runs"), "counter").unwrap();
        let b = private_run_dir(&root, Path::new("runs"), "counter").unwrap();
        assert_ne!(a.shown(), b.shown());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!([mode(a.shown()), mode(&root.join("runs"))], [0o700, 0o755]);
        let name = a.shown().file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("counter.") && name.len() == "counter.".len() + 16, "{name}");
        a.check_named().unwrap();
        let held = a.path().join("stages/x.json");
        assert_eq!(a.below(&held).unwrap(), Path::new("stages/x.json"));
        assert!(a.below(Path::new("/etc/passwd")).is_err());
        // A linked root is refused.
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        assert!(private_run_dir(&root, Path::new("linked"), "counter").is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    /// A run directory moved after it was opened, with a link put where it was, no longer has its
    /// name: [HeldDir::check_named] refuses, even when the link's target holds a file of the same
    /// name.
    #[test]
    fn a_swapped_run_directory_is_no_longer_named() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let held = private_run_dir(&root, Path::new("runs"), "counter").unwrap();
        write(&held.path().join("certify_request.json"), "{}").unwrap();
        let shown = held.shown().to_path_buf();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("certify_request.json"), "planted").unwrap();
        std::fs::rename(&shown, root.join("moved")).unwrap();
        std::os::unix::fs::symlink(&outside, &shown).unwrap();
        assert!(held.check_named().is_err());
        assert_eq!(
            std::fs::read_to_string(outside.join("certify_request.json")).unwrap(),
            "planted"
        );
        assert_eq!(std::fs::read_to_string(root.join("moved/certify_request.json")).unwrap(), "{}");
    }

    /// A request is the one the run wrote only while its bytes are: one renamed over it, a link
    /// put in its place (even to a copy of the same bytes) or a link among its parents is refused.
    #[test]
    fn a_request_is_bound_to_its_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let held = private_run_dir(&root, Path::new("runs"), "counter").unwrap();
        let shown = held.shown().to_path_buf();
        let text = "{\"request\":1}";
        write(&held.path().join("certify_request.json"), text).unwrap();
        write(&held.path().join("sub/certify_request.json"), text).unwrap();
        let digest = sha256(text.as_bytes());
        let check = |rel: &str| {
            held.check_digest(Path::new(rel), &digest)
                .map_or_else(
                    |e| e.to_string().replace(root.to_str().unwrap(), "<tmp>"),
                    |()| "ok".into(),
                )
                .replace(shown.file_name().unwrap().to_str().unwrap(), "<run>")
        };
        let mut out = vec![check("certify_request.json"), check("sub/certify_request.json")];
        // Renamed over it.
        std::fs::write(root.join("other"), "{\"request\":2}").unwrap();
        std::fs::rename(root.join("other"), shown.join("certify_request.json")).unwrap();
        out.push(check("certify_request.json"));
        // A link to a copy of the same bytes.
        std::fs::write(root.join("copy"), text).unwrap();
        std::fs::remove_file(shown.join("certify_request.json")).unwrap();
        std::os::unix::fs::symlink(root.join("copy"), shown.join("certify_request.json")).unwrap();
        out.push(check("certify_request.json"));
        // A link among its parents.
        std::fs::rename(shown.join("sub"), root.join("sub")).unwrap();
        std::os::unix::fs::symlink(root.join("sub"), shown.join("sub")).unwrap();
        out.push(check("sub/certify_request.json"));
        out.extend([check("missing.json"), check("../x")]);
        assert_eq!(
            out.join("\n"),
            "ok
ok
<tmp>/runs/<run>/certify_request.json is not the file the run wrote: its contents changed
<tmp>/runs/<run>/certify_request.json is not the file the run wrote: it is a symbolic link
<tmp>/runs/<run>/sub/certify_request.json is not the file the run wrote: its path holds a symbolic link or a file
<tmp>/runs/<run>/missing.json is not the file the run wrote: it is missing
../x is not a plain relative path under <tmp>/runs/<run>"
        );
    }
}
