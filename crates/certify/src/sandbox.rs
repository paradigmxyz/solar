//! Process isolation for steps that may run code of an untrusted Lean module, and the check of
//! the package build directory around them.
//!
//! On Linux, `sandboxed` makes a [`Command`] enter, before it executes, new user and mount
//! namespaces (and optionally a PID namespace it is killed with), mapped to the caller's uid and
//! gid, where the mounts of a [`SandboxConfig`] are made in order: read-only and writable bind
//! mounts and fresh temporary directories; the command then executes as the caller's uid in a
//! further user namespace, with no capability to change those mounts (`drop_privileges`).
//! [`SandboxConfig::home`] is `tools/certify/sandbox.sh`'s isolation and
//! [`SandboxConfig::lean_iso`] `tools/certify/lean_iso.sh`'s. [`BuildSnapshot`] is
//! `tools/certify/guard_build.py`'s `snap` and `check`: the files of a build tree before a step,
//! and which of them the step was allowed to change.

use crate::{Error, Result, util};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(not(target_os = "linux"))]
use std::process::Child;

/// The temporary directories every sandbox gets fresh, when they exist.
pub const TEMP_DIRS: [&str; 4] = ["/tmp", "/dev/shm", "/var/tmp", "/run/user"];

/// One mount a sandbox makes, in its namespace only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mount {
    /// `path` bound onto itself and remounted read-only or writable.
    Bind {
        /// The directory.
        path: PathBuf,
        /// Whether it stays writable.
        writable: bool,
        /// Whether it is remounted `nosuid,nodev` too.
        hardened: bool,
    },
    /// A fresh tmpfs over `path`, skipped when `path` is not a directory.
    Tmpfs(PathBuf),
    /// A bind mount that keeps submounts visible and makes the whole tree read-only.
    ReadOnlyTree(PathBuf),
}

/// What a sandbox isolates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxConfig {
    /// The mounts, made in order.
    pub mounts: Vec<Mount>,
    /// Whether the command runs as the first process of its own PID namespace, with a fresh
    /// `/proc`, and is killed when the process that waits for it dies.
    pub pid_namespace: bool,
    /// The directory the command starts in, entered once the mounts are made; the command's
    /// own current directory, or the caller's, when unset.
    pub cwd: Option<PathBuf>,
}

impl SandboxConfig {
    /// `sandbox.sh`: all of `home` is read-only but `rw`, with fresh temporary directories, in
    /// its own PID namespace.
    pub fn home(home: impl Into<PathBuf>, rw: impl Into<PathBuf>) -> Self {
        let mut mounts = vec![Mount::Bind { path: home.into(), writable: false, hardened: false }];
        mounts.extend(TEMP_DIRS.iter().map(|t| Mount::Tmpfs(PathBuf::from(t))));
        mounts.push(Mount::Bind { path: rw.into(), writable: true, hardened: false });
        Self { mounts, pid_namespace: true, cwd: None }
    }

    /// [`Self::home`] for the caller's `HOME`; refuses when it is unset.
    pub fn home_from_env(rw: impl Into<PathBuf>) -> Result<Self> {
        match std::env::var_os("HOME") {
            Some(home) if !home.is_empty() => Ok(Self::home(home, rw)),
            _ => {
                Err(Error::refused("HOME is not set, so the sandbox has no home to make read-only"))
            }
        }
    }

    /// `lean_iso.sh`: `ro` is read-only and `scratch` writable, both `nosuid,nodev`, with fresh
    /// temporary directories, in its own PID namespace.
    pub fn lean_iso(ro: impl Into<PathBuf>, scratch: impl Into<PathBuf>) -> Self {
        let mut mounts = vec![
            Mount::Bind { path: ro.into(), writable: false, hardened: true },
            Mount::Bind { path: scratch.into(), writable: true, hardened: true },
        ];
        mounts.extend(TEMP_DIRS.iter().map(|t| Mount::Tmpfs(PathBuf::from(t))));
        Self { mounts, pid_namespace: true, cwd: None }
    }

    /// Keep the checkouts and source snapshot read-only. Bind temporary directories
    /// in place so that a checkout or scratch directory under one stays visible.
    /// Use with `spawn_offline` to prevent access to sockets on those mounts.
    #[cfg(not(target_os = "macos"))]
    pub fn differential(lean: &Path, solar: &Path, scratch: &Path, work: &Path) -> Result<Self> {
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).ok_or_else(|| {
            Error::refused("HOME is not set, so the sandbox has no home to make read-only")
        })?;
        let mut protected = [Path::new(&home), lean, solar, scratch]
            .into_iter()
            .chain(TEMP_DIRS.into_iter().map(Path::new).filter(|path| path.is_dir()))
            .map(|path| {
                path.canonicalize()
                    .map_err(|e| Error::io(format!("locating {}", path.display()), e))
            })
            .collect::<Result<Vec<_>>>()?;
        // Mount a parent before its children, then reopen only the output directory.
        protected.sort_unstable_by(|a, b| {
            a.components().count().cmp(&b.components().count()).then_with(|| a.cmp(b))
        });
        protected.dedup();
        let mut mounts: Vec<_> = protected.into_iter().map(Mount::ReadOnlyTree).collect();
        let work = work
            .canonicalize()
            .map_err(|e| Error::io("locating writable differential work directory", e))?;
        mounts.push(Mount::Bind { path: work.clone(), writable: true, hardened: false });
        Ok(Self { mounts, pid_namespace: true, cwd: Some(work) })
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{check_userns, sandboxed, spawn};

#[cfg(target_os = "linux")]
pub(crate) use linux::spawn_offline;

/// Refuse to start a proof process on a host without the certification sandbox.
#[cfg(not(target_os = "linux"))]
pub fn spawn(_cmd: &mut Command, _cfg: &SandboxConfig) -> Result<Child> {
    Err(crate::linux_required())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn spawn_offline(cmd: &mut Command, cfg: &SandboxConfig) -> Result<Child> {
    spawn(cmd, cfg)
}

/// The arguments of a sandboxed lean with its outputs redirected to a scratch directory, and
/// where each output goes once it succeeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoArgs {
    /// The arguments to run lean with.
    pub args: Vec<OsString>,
    /// Where each output `scratch/outN` is moved, by `N`.
    pub moves: Vec<PathBuf>,
}

/// Rewrites lean's output arguments (`-o`, `-i`, `-c`, `-b`) to files in `scratch`, as
/// `lean_iso.sh` does; any other spelling of an output argument refuses with exit status 2.
pub fn iso_args(args: &[OsString], scratch: &Path) -> Result<IsoArgs> {
    let refuse = |message: String| Error::Refused { message, exit: 2 };
    let mut out = IsoArgs { args: Vec::with_capacity(args.len()), moves: Vec::new() };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let b = arg.as_bytes();
        if matches!(b, b"-o" | b"-i" | b"-c" | b"-b") {
            let path = it.next().ok_or_else(|| {
                refuse(format!("lean_iso: {} needs a path", arg.to_string_lossy()))
            })?;
            out.args.push(arg.clone());
            out.args.push(scratch.join(format!("out{}", out.moves.len())).into());
            out.moves.push(PathBuf::from(path));
        } else if (b.len() > 2 && matches!(&b[..2], b"-o" | b"-i" | b"-c" | b"-b"))
            || ["--o=", "--i=", "--c=", "--bc=", "--olean=", "--ilean="]
                .iter()
                .any(|p| b.starts_with(p.as_bytes()))
        {
            return Err(refuse(format!(
                "lean_iso: unsupported output argument {}",
                arg.to_string_lossy()
            )));
        } else {
            out.args.push(arg.clone());
        }
    }
    Ok(out)
}

/// Moves each output lean wrote in `scratch` to where it was asked for. An output lean did not
/// write is skipped; one that is not a regular file refuses, since a link could point at a file a
/// later step may change.
pub fn move_outputs(scratch: &Path, moves: &[PathBuf]) -> Result<()> {
    for (n, to) in moves.iter().enumerate() {
        let from = scratch.join(format!("out{n}"));
        let Ok(meta) = std::fs::symlink_metadata(&from) else { continue };
        if !meta.file_type().is_file() {
            return Err(Error::refused(format!("lean_iso: output {n} is not a regular file")));
        }
        if let Some(parent) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::io(format!("creating {}", parent.display()), e))?;
        }
        if std::fs::rename(&from, to).is_err() {
            std::fs::copy(&from, to).map_err(|e| {
                Error::io(format!("moving {} to {}", from.display(), to.display()), e)
            })?;
            std::fs::remove_file(&from)
                .map_err(|e| Error::io(format!("removing {}", from.display()), e))?;
        }
    }
    Ok(())
}

/// `tools/certify/lean_iso.sh`: the lean of a sandboxed build's sysroot ([`sysroot`]), which lake
/// runs for every module it compiles. Runs the toolchain's lean (`CERTIFY_REAL_LEAN`) with
/// `args` in a further sandbox ([`SandboxConfig::lean_iso`]) where `CERTIFY_ISO_RO` (the
/// package's build directory) is read-only but a fresh scratch directory under `CERTIFY_ISO_DIR`,
/// its outputs redirected there ([`iso_args`]) and, once it succeeds, moved to where they were
/// asked for ([`move_outputs`]), with `LEAN_NUM_THREADS` set to `CERTIFY_LEAN_THREADS` (default
/// 1). A module's code then never writes any file but its own outputs, whatever else the build
/// directory holds, and cannot change the mounts it runs under (`drop_privileges`). Returns
/// lean's exit status, or 128 + the signal that ended it.
pub fn lean_iso(args: &[OsString]) -> Result<i32> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| Error::Refused { message: format!("lean_iso: {k} is not set"), exit: 2 })
    };
    let real = var("CERTIFY_REAL_LEAN")?;
    let iso = var("CERTIFY_ISO_DIR")?;
    let ro = var("CERTIFY_ISO_RO")?;
    std::fs::create_dir_all(&iso)
        .map_err(|e| Error::io(format!("creating {}", iso.display()), e))?;
    let scratch = Scratch::new(&iso)?;
    let iso_args = iso_args(args, &scratch.0)?;
    let threads = std::env::var("CERTIFY_LEAN_THREADS").ok().filter(|t| !t.is_empty());
    let mut cmd = Command::new(&real);
    cmd.args(&iso_args.args).env("LEAN_NUM_THREADS", threads.as_deref().unwrap_or("1"));
    let status = spawn(&mut cmd, &SandboxConfig::lean_iso(&ro, &scratch.0))?
        .wait()
        .map_err(|e| Error::io(format!("waiting for {}", real.display()), e))?;
    use std::os::unix::process::ExitStatusExt;
    let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    if code != 0 {
        return Ok(code);
    }
    move_outputs(&scratch.0, &iso_args.moves)?;
    Ok(0)
}

/// A fresh directory under a parent, removed with everything in it when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        for n in 0u32.. {
            let dir = parent.join(format!("lean.{}.{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(Error::io(format!("creating {}", dir.display()), e)),
            }
        }
        unreachable!("a free scratch directory name")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `tools/certify/sysroot.sh`: the bin directory of a copy of the toolchain `toolchain`'s
/// executables, made afresh under `out`, which every build puts first on `PATH` and whose `lake`
/// it runs. Its `lean` runs `exe lean-iso -- ARGS` ([`lean_iso`]); its `lake` is a copy of the
/// toolchain's, since lake runs the lean beside its own executable; every other entry of the
/// toolchain and of its `bin` is a link to it. Returns `out/bin`.
pub fn sysroot(toolchain: &Path, out: &Path, exe: &Path) -> Result<PathBuf> {
    let exe_text = exe.to_str().filter(|s| !s.contains('\'')).ok_or_else(|| {
        Error::refused(format!("sysroot: {} cannot be named in a shell script", exe.display()))
    })?;
    let io = |what: &str, p: &Path| {
        let shown = format!("sysroot: {what} {}", p.display());
        move |e: io::Error| Error::io(shown, e)
    };
    match std::fs::symlink_metadata(out) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(out).map_err(io("removing", out))?,
        Ok(_) => std::fs::remove_file(out).map_err(io("removing", out))?,
        Err(_) => {}
    }
    let bin = out.join("bin");
    std::fs::create_dir_all(&bin).map_err(io("creating", &bin))?;
    let entries = |dir: &Path| -> Result<Vec<std::fs::DirEntry>> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .map_err(io("reading", dir))?
            .collect::<io::Result<_>>()
            .map_err(io("reading", dir))?;
        v.sort_by_key(|e| e.file_name());
        Ok(v)
    };
    for e in entries(toolchain)? {
        if e.file_name() != "bin" {
            let link = out.join(e.file_name());
            std::os::unix::fs::symlink(e.path(), &link).map_err(io("linking", &link))?;
        }
    }
    for e in entries(&toolchain.join("bin"))? {
        let to = bin.join(e.file_name());
        match e.file_name().to_str() {
            Some("lean") => {}
            Some("lake") => {
                std::fs::copy(e.path(), &to).map_err(io("copying", &to))?;
            }
            _ => std::os::unix::fs::symlink(e.path(), &to).map_err(io("linking", &to))?,
        }
    }
    let lean = bin.join("lean");
    util::write(&lean, format!("#!/bin/sh\nexec '{exe_text}' lean-iso -- \"$@\"\n"))?;
    use std::os::unix::fs::PermissionsExt;
    for f in [&lean, &bin.join("lake")] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755))
            .map_err(io("making executable", f))?;
    }
    Ok(bin)
}

/// The files a module's build leaves, by extension, which a failed check removes.
pub const BUILD_EXTENSIONS: [&str; 7] =
    [".olean", ".ilean", ".trace", ".c", ".olean.hash", ".ilean.hash", ".c.hash"];

/// How many changed files a failed check names.
const NAMED: usize = 20;

/// The files of a package build directory and their SHA-256 (a symbolic link as `link:TARGET`),
/// by path, taken before a sandboxed step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildSnapshot {
    /// The build's library directory (`.lake/build/lib/lean`).
    pub lib: PathBuf,
    /// Each file under it, by its path (`lib` joined with its relative path).
    pub files: BTreeMap<String, String>,
}

/// The module a build file belongs to: its path under `lib` up to the first dot of its name, with
/// dots for slashes (`Foo/Bar.olean.hash` is `Foo.Bar`).
pub fn module_of(lib: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(lib).unwrap_or(path);
    let name = rel.file_name().map(OsStr::to_string_lossy).unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    let mut parts: Vec<String> = rel
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.push(stem.to_owned());
    parts.join(".")
}

/// Records every file under `dir` into `out`. A link to a directory is not followed or recorded.
fn scan(dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(format!("reading {}", dir.display()), e))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if meta.is_dir() {
            scan(&path, out)?;
        } else if meta.file_type().is_symlink() {
            if path.is_dir() {
                continue;
            }
            let target = std::fs::read_link(&path)
                .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
            out.insert(
                path.to_string_lossy().into_owned(),
                format!("link:{}", target.to_string_lossy()),
            );
        } else {
            out.insert(path.to_string_lossy().into_owned(), util::sha256_hex(&util::read(&path)?));
        }
    }
    Ok(())
}

/// Reads an allow list: one module per line, as the driver writes it before the step.
pub fn read_allow(path: &Path) -> Result<BTreeSet<String>> {
    Ok(util::read_to_string(path)?.split_whitespace().map(str::to_owned).collect())
}

impl BuildSnapshot {
    /// Takes a snapshot of the files under `lib`.
    pub fn take(lib: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        scan(lib, &mut files)?;
        Ok(Self { lib: lib.to_owned(), files })
    }

    /// The snapshot as `guard_build.py snap` writes it: `<digest> <path>` lines, sorted by path.
    pub fn to_text(&self) -> String {
        self.files.iter().map(|(p, h)| format!("{h} {p}\n")).collect()
    }

    /// Reads a snapshot [`Self::to_text`] wrote.
    pub fn parse(lib: &Path, text: &str) -> Result<Self> {
        let mut files = BTreeMap::new();
        for line in text.lines() {
            let (h, p) = line
                .split_once(' ')
                .ok_or_else(|| Error::Other(format!("malformed build snapshot line: {line}")))?;
            files.insert(p.to_owned(), h.to_owned());
        }
        Ok(Self { lib: lib.to_owned(), files })
    }

    /// Checks the build directory after the step: every file that is new, changed or gone since
    /// the snapshot must belong to a module in `allowed`, and none may now be a link. On failure
    /// the files of every changed module are removed (so that the next build compiles them again
    /// from their sources), and the refusal names the first changed files.
    pub fn check(&self, allowed: &BTreeSet<String>) -> Result<()> {
        let after = Self::take(&self.lib)?;
        let paths: BTreeSet<&String> = self.files.keys().chain(after.files.keys()).collect();
        let bad: Vec<&String> = paths
            .into_iter()
            .filter(|p| {
                let (b, a) = (self.files.get(*p), after.files.get(*p));
                b != a
                    && (!allowed.contains(&module_of(&self.lib, Path::new(p)))
                        || a.is_some_and(|h| h.starts_with("link:")))
            })
            .collect();
        if bad.is_empty() {
            return Ok(());
        }
        let message = bad
            .iter()
            .take(NAMED)
            .map(|p| format!("guard_build: changed outside the modules this step may build: {p}"))
            .collect::<Vec<_>>()
            .join("\n");
        for p in &bad {
            let p = Path::new(p);
            let name = p.file_name().map(OsStr::to_string_lossy).unwrap_or_default();
            let stem = name.split('.').next().unwrap_or_default();
            let dir = p.parent().unwrap_or(Path::new(""));
            for ext in BUILD_EXTENSIONS {
                let _ = std::fs::remove_file(dir.join(format!("{stem}{ext}")));
            }
        }
        Err(Error::refused(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use std::fmt::Write as _;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn configs() {
        let out = format!(
            "{:?}\n{:?}\n",
            SandboxConfig::home("/h", "/h/build"),
            SandboxConfig::lean_iso("/h/build", "/h/build/iso/lean.1")
        );
        assert_data_eq!(
            out,
            str![[r#"
SandboxConfig { mounts: [Bind { path: "/h", writable: false, hardened: false }, Tmpfs("/tmp"), Tmpfs("/dev/shm"), Tmpfs("/var/tmp"), Tmpfs("/run/user"), Bind { path: "/h/build", writable: true, hardened: false }], pid_namespace: true, cwd: None }
SandboxConfig { mounts: [Bind { path: "/h/build", writable: false, hardened: true }, Bind { path: "/h/build/iso/lean.1", writable: true, hardened: true }, Tmpfs("/tmp"), Tmpfs("/dev/shm"), Tmpfs("/var/tmp"), Tmpfs("/run/user")], pid_namespace: true, cwd: None }

"#]]
        );
        let old = std::env::var_os("HOME");
        assert!(
            SandboxConfig::home_from_env("/x").is_ok()
                == old.as_ref().is_some_and(|h| !h.is_empty())
        );
    }

    #[test]
    fn iso_arguments() {
        let scratch = Path::new("/s");
        let mut out = String::new();
        for args in [
            &["A.lean", "-o", "/b/A.olean", "-i", "/b/A.ilean", "-c", "/b/A.c", "-R", "."][..],
            &["-b", "/b/A.bc"],
            &["A.lean", "-o"],
            &["-o/b/A.olean"],
            &["--olean=/b/A.olean"],
            &["--bc=x"],
            &["-R", "-Dx=1", "--json"],
        ] {
            match iso_args(&os(args), scratch) {
                Ok(r) => writeln!(out, "{args:?} -> {:?} moves {:?}", r.args, r.moves),
                Err(e) => writeln!(out, "{args:?} -> exit {}: {e}", e.exit()),
            }
            .unwrap();
        }
        assert_data_eq!(
            out,
            str![[r#"
["A.lean", "-o", "/b/A.olean", "-i", "/b/A.ilean", "-c", "/b/A.c", "-R", "."] -> ["A.lean", "-o", "/s/out0", "-i", "/s/out1", "-c", "/s/out2", "-R", "."] moves ["/b/A.olean", "/b/A.ilean", "/b/A.c"]
["-b", "/b/A.bc"] -> ["-b", "/s/out0"] moves ["/b/A.bc"]
["A.lean", "-o"] -> exit 2: lean_iso: -o needs a path
["-o/b/A.olean"] -> exit 2: lean_iso: unsupported output argument -o/b/A.olean
["--olean=/b/A.olean"] -> exit 2: lean_iso: unsupported output argument --olean=/b/A.olean
["--bc=x"] -> exit 2: lean_iso: unsupported output argument --bc=x
["-R", "-Dx=1", "--json"] -> ["-R", "-Dx=1", "--json"] moves []

"#]]
        );
    }

    #[test]
    fn outputs_move() {
        let tmp = tempfile::tempdir().unwrap();
        let scratch = tmp.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        std::fs::write(scratch.join("out0"), "olean").unwrap();
        let moves = vec![tmp.path().join("b/A.olean"), tmp.path().join("b/A.ilean")];
        move_outputs(&scratch, &moves).unwrap();
        assert_eq!(util::read_to_string(&moves[0]).unwrap(), "olean");
        assert!(!moves[1].exists());
        std::os::unix::fs::symlink("/etc/hostname", scratch.join("out1")).unwrap();
        let e = move_outputs(&scratch, &moves).unwrap_err();
        assert_data_eq!(e.to_string(), str!["lean_iso: output 1 is not a regular file"]);
    }

    #[test]
    fn modules() {
        let lib = Path::new("/l/lib/lean");
        let out: Vec<String> = ["Foo.olean", "Foo/Bar.olean.hash", "Foo/Bar/Baz.c", "X"]
            .iter()
            .map(|p| module_of(lib, &lib.join(p)))
            .collect();
        assert_eq!(out, ["Foo", "Foo.Bar", "Foo.Bar.Baz", "X"]);
    }

    /// A fresh copy of the build tree fixture.
    fn build_fixture() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sandbox/lib");
        let lib = tmp.path().join("lib");
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    copy(&e.path(), &to.join(e.file_name()));
                } else {
                    std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
                }
            }
        }
        copy(&src, &lib);
        (tmp, lib)
    }

    #[test]
    fn build_snapshot_text() {
        let (tmp, lib) = build_fixture();
        let snap = BuildSnapshot::take(&lib).unwrap();
        let text = snap.to_text();
        assert_eq!(BuildSnapshot::parse(&lib, &text).unwrap(), snap);
        assert_data_eq!(
            text.replace(&tmp.path().display().to_string(), "[ROOT]"),
            str![[r#"
22f62e5b338b8cf38d8246cfed30228278688c7b4c27aa217e031ca28702b6a0 [ROOT]/lib/Baz.ilean
98d9981e7ac85f54e58d480131e60150526f46e8f9221b972d5340cc7be911d3 [ROOT]/lib/Baz.olean
717bd74dea7e13126be4ffe98bdb43fc7366c8b9c15b7eeb68295aaa5209523a [ROOT]/lib/Baz.trace
94f5fb45e8ab78fa25cc2add83276801a301289c10c4de2d2a59c6fda32c3402 [ROOT]/lib/Foo.ilean
93aef8f9eacdac3dc0cec4d6fb25f2957f964fd02b8193f46bb264e10d744b80 [ROOT]/lib/Foo.olean
1c8fdac62c84fcf138bebb6bd5f759022b7ae4dc9aea2b1ed8b25bd6f83e00dd [ROOT]/lib/Foo.trace
592d794877d5a222cb35ca89a23f5cc2a803c04393a73e26e65e4277611e007b [ROOT]/lib/Foo/Bar.ilean
f8252f290db43a0a41c32598afac91ebbbbfbf65f41f07161c30cbb95d40280d [ROOT]/lib/Foo/Bar.olean
c5755ac8f9a288073a09268a23748a94e4108cdc269954bbd7c6000f91f85959 [ROOT]/lib/Foo/Bar.olean.hash

"#]]
        );
        assert!(BuildSnapshot::parse(&lib, "nospace\n").is_err());
    }

    #[test]
    fn build_checks() {
        let allowed: BTreeSet<String> = ["Foo.Bar".to_owned()].into();
        let mut out = String::new();
        let case = |out: &mut String, name: &str, change: &dyn Fn(&Path)| {
            let (tmp, lib) = build_fixture();
            let snap = BuildSnapshot::take(&lib).unwrap();
            change(&lib);
            let r = snap.check(&allowed);
            let mut left: Vec<String> = BuildSnapshot::take(&lib)
                .unwrap()
                .files
                .into_keys()
                .map(|p| p.trim_start_matches(&format!("{}/", lib.display())).to_owned())
                .collect();
            left.sort();
            let r = match r {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("exit {}: {e}", e.exit()),
            };
            writeln!(out, "{name}: {r}\n  left: {}", left.join(" ")).unwrap();
            *out = out.replace(&tmp.path().display().to_string(), "[ROOT]");
        };
        case(&mut out, "nothing changed", &|_| {});
        case(&mut out, "an allowed module rebuilt", &|l| {
            std::fs::write(l.join("Foo/Bar.olean"), "new").unwrap();
            std::fs::write(l.join("Foo/Bar.trace"), "new").unwrap();
        });
        case(&mut out, "another module changed", &|l| {
            std::fs::write(l.join("Baz.olean"), "new").unwrap()
        });
        case(&mut out, "another module gone", &|l| {
            std::fs::remove_file(l.join("Foo.ilean")).unwrap()
        });
        case(&mut out, "a new module", &|l| std::fs::write(l.join("Qux.olean"), "new").unwrap());
        case(&mut out, "a link in an allowed module", &|l| {
            std::fs::remove_file(l.join("Foo/Bar.olean")).unwrap();
            std::os::unix::fs::symlink("../Baz.olean", l.join("Foo/Bar.olean")).unwrap();
        });
        case(&mut out, "a link to a directory", &|l| {
            std::os::unix::fs::symlink("Foo", l.join("Dir")).unwrap();
        });
        assert_data_eq!(
            out,
            str![[r#"
nothing changed: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
an allowed module rebuilt: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash Foo/Bar.trace
another module changed: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Baz.olean
  left: Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
another module gone: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Foo.ilean
  left: Baz.ilean Baz.olean Baz.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
a new module: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Qux.olean
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash
a link in an allowed module: exit 1: guard_build: changed outside the modules this step may build: [ROOT]/lib/Foo/Bar.olean
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace
a link to a directory: ok
  left: Baz.ilean Baz.olean Baz.trace Foo.ilean Foo.olean Foo.trace Foo/Bar.ilean Foo/Bar.olean Foo/Bar.olean.hash

"#]]
        );
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;
        use std::{
            process::Stdio,
            time::{Duration, Instant},
        };

        /// Whether this host lets the tests enter user namespaces.
        fn userns() -> bool {
            match check_userns() {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("skipped: {e}");
                    false
                }
            }
        }

        #[test]
        fn read_only_home() {
            if !userns() {
                return;
            }
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().join("home");
            let rw = home.join("build");
            std::fs::create_dir_all(&rw).unwrap();
            let cfg = SandboxConfig {
                mounts: vec![
                    Mount::Bind { path: home.clone(), writable: false, hardened: false },
                    Mount::Bind { path: rw.clone(), writable: true, hardened: true },
                ],
                pid_namespace: true,
                cwd: Some(rw.clone()),
            };
            let status = |args: &[&Path]| {
                let mut cmd = Command::new("touch");
                cmd.args(args).stderr(Stdio::null());
                spawn(&mut cmd, &cfg).unwrap().wait().unwrap().success()
            };
            assert!(!status(&[&home.join("x")]));
            assert!(status(&[&rw.join("y"), Path::new("relative")]));
            assert!(!home.join("x").exists());
            assert!(rw.join("y").exists() && rw.join("relative").exists());

            // The command is the first process of its PID namespace, with its own /proc.
            let out = Command::new("readlink").arg("/proc/self").output_sandboxed(&cfg);
            assert_eq!(out.trim(), "1");
        }

        #[test]
        fn spawn_returns_while_the_command_runs() {
            if !userns() {
                return;
            }
            let tmp = tempfile::tempdir().unwrap();
            let cfg = SandboxConfig {
                mounts: vec![Mount::Bind {
                    path: tmp.path().to_owned(),
                    writable: false,
                    hardened: false,
                }],
                pid_namespace: true,
                cwd: None,
            };
            let start = Instant::now();
            let mut child = spawn(Command::new("sleep").arg("2"), &cfg).unwrap();
            assert!(start.elapsed() < Duration::from_millis(1500));
            assert!(child.wait().unwrap().success());
            let mut missing = Command::new("/nonexistent/program");
            let e = spawn(&mut missing, &cfg).unwrap_err();
            assert_data_eq!(
                e.to_string(),
                str![
                    "cannot start /nonexistent/program in the sandbox: No such file or directory (os error 2)"
                ]
            );
            let mut fails = Command::new("false");
            assert_eq!(spawn(&mut fails, &cfg).unwrap().wait().unwrap().code(), Some(1));
        }

        #[test]
        fn home_sandbox_has_fresh_temporary_directories() {
            if !userns() {
                return;
            }
            // Outside /tmp, which the sandbox replaces.
            let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
            let tmp = tempfile::tempdir_in(target).unwrap();
            let home = tmp.path().to_owned();
            let rw = home.join("build");
            std::fs::create_dir_all(&rw).unwrap();
            let mut cfg = SandboxConfig::home(&home, &rw);
            cfg.cwd = Some(rw.clone());
            let marker = format!("/tmp/certify-sandbox-{}", std::process::id());
            let run = |args: &[&OsStr]| {
                let mut cmd = Command::new("touch");
                cmd.args(args).stderr(Stdio::null());
                spawn(&mut cmd, &cfg).unwrap().wait().unwrap().success()
            };
            assert!(run(&[OsStr::new(&marker), OsStr::new("out")]));
            assert!(!Path::new(&marker).exists());
            assert!(rw.join("out").exists());
            assert!(!run(&[home.join("x").as_os_str()]));
            assert!(!home.join("x").exists());
        }

        #[test]
        fn a_sandboxed_command_cannot_remount() {
            if !userns() {
                return;
            }
            // Outside /tmp, which the sandbox replaces.
            let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
            let tmp = tempfile::tempdir_in(target).unwrap();
            let home = tmp.path().to_owned();
            let rw = home.join("build");
            std::fs::create_dir_all(&rw).unwrap();
            let mut cfg = SandboxConfig::home(&home, &rw);
            cfg.cwd = Some(rw.clone());
            // The read-only home remounted writable, by the command and from a namespace of its
            // own; the build directory remounted read-only and written.
            let h = home.display();
            let script = format!(
                "mount -o remount,bind,rw '{h}' 2>/dev/null; touch '{h}/x' 2>/dev/null
                unshare -r -m sh -c \"mount -o remount,bind,rw '{h}' && touch '{h}/y'\" 2>/dev/null
                umount '{h}/build' 2>/dev/null; mount -o remount,bind,ro '{h}/build' 2>/dev/null
                id -u > out"
            );
            let status = Command::new("sh").args(["-c", &script]).output_sandboxed(&cfg);
            assert_eq!(status, "");
            assert!(!home.join("x").exists() && !home.join("y").exists());
            // SAFETY: getuid cannot fail.
            let uid = unsafe { libc::getuid() };
            assert_eq!(util::read_to_string(&rw.join("out")).unwrap().trim(), uid.to_string());
        }

        trait OutputSandboxed {
            fn output_sandboxed(&mut self, cfg: &SandboxConfig) -> String;
        }

        impl OutputSandboxed for Command {
            fn output_sandboxed(&mut self, cfg: &SandboxConfig) -> String {
                self.stdout(Stdio::piped());
                let child = spawn(self, cfg).unwrap();
                let out = child.wait_with_output().unwrap();
                String::from_utf8(out.stdout).unwrap()
            }
        }
    }
}
