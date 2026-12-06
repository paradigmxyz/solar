//! The provenance of a run's inputs: the solar binary and the commit it reports, whether its
//! compiler sources are this checkout's, whether the checkouts are exactly their commits, the
//! binary's digest and the Lean toolchain's digest.
//!
//! Every doubt that does not stop the run is a caveat ([`Caveats`]); the strings are the ones the
//! run's record has always carried.

use crate::{
    Error, Result,
    pins::{Env, die, git, git_line, git_with_input, head5, realpath},
    store::Store,
    util::HeldExe,
};
use sha2::Digest as _;
use solar_certify_schema::{Sha256, manifest::Compiler};
use std::{
    io::Read as _,
    os::unix::{
        ffi::OsStrExt as _,
        fs::{FileExt as _, PermissionsExt as _},
    },
    path::{Path, PathBuf},
    process::Command,
};

/// The first four bytes of an ELF executable.
pub const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];

/// The paths of the solar checkout whose committed state the run's provenance covers: the driver
/// and the compiler sources.
pub const SOLAR_TREE_PREFIXES: [&str; 5] =
    ["scripts", "tools/certify", "crates", "Cargo.toml", "Cargo.lock"];

/// The compiler sources a solar binary must have been built from.
pub const COMPILER_SOURCES: [&str; 3] = ["crates", "Cargo.toml", "Cargo.lock"];

/// The caveat of a run whose starting build directory was kept.
pub const CLEAN_BUILD_CAVEAT: &str = "provenance: the starting build directory is trusted, not rebuilt from source (CERTIFY_CLEAN_BUILD=1)";

/// The caveats about a run's provenance, with the exact words of the run's record.
#[derive(Clone, Copy, Debug)]
pub struct Caveats;

impl Caveats {
    /// The builds ran through `CERTIFY_WRAP`.
    pub fn wrap(wrap: &str) -> String {
        format!("provenance: the builds ran through CERTIFY_WRAP={wrap}")
    }

    /// solar was built from other compiler sources (`CERTIFY_ALLOW_FOREIGN_SOLAR=1`).
    pub fn foreign_solar(commit: &str) -> String {
        format!("solar {commit}, not built from this checkout's compiler sources")
    }

    /// The solidity-lean checkout differs from its commit.
    pub fn solidity_lean_dirty(differences: &[String]) -> String {
        format!(
            "provenance: the solidity-lean checkout is not its commit: {}",
            head5(&differences.join("\n"), ';')
        )
    }

    /// The solar checkout differs from its commit `head`.
    pub fn solar_dirty(head: &str, differences: &[String]) -> String {
        format!(
            "provenance: the solar checkout (driver or compiler sources) is not its commit {head}: {}",
            head5(&differences.join("\n"), ';')
        )
    }

    /// The solar binary's digest against the runner's recorded `CERTIFY_SOLAR_SHA256`: a binary
    /// this run did not build (`SOLAR` or `CERTIFY_SKIP_BUILD`) is a caveat whatever its digest;
    /// one it built only when the recorded digest is set and differs.
    pub fn solar_digest(
        built_by_run: bool,
        sha256: &str,
        recorded: Option<&str>,
    ) -> Option<String> {
        if !built_by_run {
            Some(if recorded == Some(sha256) {
                format!(
                    "provenance: solar was not built by this run (its digest {sha256} is the runner's recorded CERTIFY_SOLAR_SHA256)"
                )
            } else {
                format!(
                    "provenance: solar was not built by this run and its digest {sha256} is not the recorded CERTIFY_SOLAR_SHA256"
                )
            })
        } else if recorded.is_some_and(|r| r != sha256) {
            Some(format!(
                "provenance: the solar this run built has digest {sha256}, not the recorded CERTIFY_SOLAR_SHA256"
            ))
        } else {
            None
        }
    }

    /// The starting build directory was kept (`CERTIFY_CLEAN_BUILD` is not `1`).
    pub fn clean_build(env: &Env) -> Option<String> {
        (!env.is_one("CERTIFY_CLEAN_BUILD")).then(|| CLEAN_BUILD_CAVEAT.to_string())
    }
}

// --- the solar binary ---

/// Checks that `solar` is an executable regular file and an ELF executable, never a script that
/// could answer `--version` for one binary and compile with another.
pub fn check_solar_binary(solar: &Path) -> Result<HeldExe> {
    let none = || die(format!("no solar binary at {}", solar.display()));
    let exe = HeldExe::open(solar).map_err(|_| none())?;
    let meta = exe.file().metadata().ok().filter(|m| m.permissions().mode() & 0o111 != 0);
    if meta.is_none() {
        return Err(none());
    }
    let mut magic = [0u8; 4];
    if exe.file().read_exact_at(&mut magic, 0).is_err() || magic != ELF_MAGIC {
        return Err(die(format!("{} is not an ELF executable", solar.display())));
    }
    Ok(exe)
}

/// The compiler commit `solar --version` reports: its `Commit SHA:` line when that holds a full
/// commit, else the 8 hex digits after the last `+commit.` of the first line that has them.
pub fn commit_from_version(version: &str) -> Option<String> {
    let full: Vec<&str> = version.lines().filter_map(|l| l.strip_prefix("Commit SHA: ")).collect();
    if let [one] = full[..]
        && crate::pins::is_commit(one)
    {
        return Some(one.to_string());
    }
    version.lines().find_map(|line| {
        line.match_indices("+commit.")
            .filter_map(|(i, m)| {
                let hex = line.get(i + m.len()..i + m.len() + 8)?;
                hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')).then(|| hex.to_string())
            })
            .last()
    })
}

/// The commit the solar binary was built from: the stage manifest's `compiler.commit` when it
/// names one, else what `solar --version` reports.
pub fn solar_commit(solar: &HeldExe, compiler: Option<&Compiler>) -> Result<String> {
    if let Some(commit) = compiler.and_then(|c| c.commit.as_deref()) {
        return Ok(commit.to_string());
    }
    let shown = solar.path().display();
    let out = crate::util::retry_busy(|| solar.command().arg("--version").output())
        .map_err(|e| Error::io(format!("running {shown} --version"), e))?;
    if !out.status.success() {
        return Err(die(format!("{shown} --version fails")));
    }
    commit_from_version(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| die(format!("cannot read the compiler commit from {shown} --version")))
}

/// Whether the compiler sources of the solar checkout `root` are committed and the same at
/// `commit` as at HEAD.
pub fn compiler_sources_match(root: &Path, commit: &str) -> Result<bool> {
    let quiet = |args: &[&str]| -> Result<bool> {
        let mut all: Vec<&str> = args.to_vec();
        all.push("--");
        all.extend(COMPILER_SOURCES);
        Ok(git(root, &all)?.status.success())
    };
    Ok(quiet(&["diff", "--quiet", "--ignore-submodules=all", "HEAD"])?
        && git(root, ["cat-file", "-e", &format!("{commit}^{{commit}}")])?.status.success()
        && quiet(&["diff", "--quiet", "--ignore-submodules=none", commit, "HEAD"])?)
}

/// Refuses a solar built from other compiler sources than this checkout's committed ones, unless
/// `CERTIFY_ALLOW_FOREIGN_SOLAR=1` accepts it with the caveat it returns.
pub fn check_foreign_solar(
    root: &Path,
    solar: &Path,
    commit: &str,
    env: &Env,
) -> Result<Option<String>> {
    if compiler_sources_match(root, commit)? {
        return Ok(None);
    }
    if !env.is_one("CERTIFY_ALLOW_FOREIGN_SOLAR") {
        return Err(die(format!(
            "{} reports commit {commit}, whose compiler sources are not this checkout's committed ones (touch crates/config/build.rs and rebuild, or CERTIFY_ALLOW_FOREIGN_SOLAR=1)",
            solar.display()
        )));
    }
    Ok(Some(Caveats::foreign_solar(commit)))
}

/// The SHA-256 of a file, read in chunks.
pub fn sha256_file_streaming(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n =
            file.read(&mut buf).map_err(|e| Error::io(format!("reading {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// --- clean trees ---

/// What [`clean_tree`] compares.
#[derive(Default)]
pub struct CleanTree<'a> {
    /// Paths the driver writes, never reported (relative to the checkout).
    pub allow: Option<&'a dyn Fn(&str) -> bool>,
    /// Only these paths, each of which must be a committed, unchanged file.
    pub paths: Option<Vec<String>>,
    /// Only paths under these.
    pub prefixes: Vec<String>,
}

impl std::fmt::Debug for CleanTree<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CleanTree")
            .field("allow", &self.allow.is_some())
            .field("paths", &self.paths)
            .field("prefixes", &self.prefixes)
            .finish()
    }
}

/// Whether `path` is an output the driver writes under `Certified/NAME/` (which the solidity-lean
/// checkout's provenance does not count).
pub fn is_generated_output(path: &str) -> bool {
    // As a search for the pattern anchored at both ends, whose `$` also matches before a final
    // newline and whose `.*` matches no newline.
    let path = path.strip_suffix('\n').unwrap_or(path);
    if path.contains('\n') {
        return false;
    }
    let Some(rest) = path.strip_prefix("Certified/") else { return false };
    let Some((name, file)) = rest.split_once('/') else { return false };
    let mut n = name.bytes();
    if !matches!(n.next(), Some(b'a'..=b'z'))
        || !n.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return false;
    }
    matches!(
        file,
        "Statement.lean"
            | "Final.lean"
            | "Satisfiable.lean"
            | "Companion.lean"
            | "Headline.lean"
            | "record.json"
            | "options"
            | "loops"
            | ".compile.log"
            | "Shape.lean"
            | "VC.lean"
            | "Discharge.lean"
            | "SpecConnect.lean"
    ) || ["VC/", "Discharge/", "gen/", "Proofs/"].iter().any(|p| file.starts_with(p))
}

fn lines_z(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&b| b == 0).filter(|r| !r.is_empty())
}

fn git_ok(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let out = git_with_input(dir, args, input)?;
    if !out.status.success() {
        return Err(Error::Other(format!(
            "git {} in {} fails: {}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}

fn utf8(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes)
        .map_err(|_| Error::Other("git printed a path that is not UTF-8".into()))
}

/// The differences between the working tree of the git checkout `top` and the tree of its HEAD,
/// one line each, empty for a clean tree. Replacement objects are off, replace refs and grafts are
/// reported, the index is never trusted: every file HEAD records is hashed from the working tree
/// (`git hash-object --no-filters`), and index flags, mode changes, untracked and ignored files
/// (outside `.lake/` and `__pycache__/`) count too.
pub fn clean_tree(top: &Path, opts: &CleanTree<'_>) -> Result<Vec<String>> {
    let top = realpath(top).map_err(|e| Error::io(format!("resolving {}", top.display()), e))?;
    let shown = top.display().to_string();
    let toplevel = git_ok(&top, &["rev-parse", "--show-toplevel"], None)?;
    if realpath(utf8(&toplevel)?.trim()).ok().as_deref() != Some(top.as_path()) {
        return Err(Error::Other(format!("clean_tree: {shown} is not the top of a git checkout")));
    }
    let ok = |p: &str| opts.allow.is_some_and(|a| a(p));
    let inside = |p: &str| {
        opts.prefixes.is_empty()
            || opts
                .prefixes
                .iter()
                .any(|q| p == q || p.starts_with(&format!("{}/", q.trim_end_matches('/'))))
    };
    let mut bad = Vec::new();
    let refs = git_ok(&top, &["for-each-ref", "refs/replace/"], None)?;
    let refs = utf8(&refs)?;
    if !refs.trim().is_empty() {
        let names: Vec<&str> = refs.lines().filter_map(|l| l.split_whitespace().last()).collect();
        bad.push(format!("replace refs: {}", names.join(" ")));
    }
    let common = git_ok(&top, &["rev-parse", "--git-common-dir"], None)?;
    let common = PathBuf::from(utf8(&common)?.trim());
    let common = if common.is_absolute() { common } else { top.join(common) };
    let grafts = common.join("info").join("grafts");
    if grafts.exists() {
        bad.push(format!("grafts file {}", grafts.display()));
    }
    // HEAD's tree: path -> (mode, blob).
    let mut tree = std::collections::BTreeMap::new();
    let listing = git_ok(&top, &["ls-tree", "-r", "-z", "--full-tree", "HEAD"], None)?;
    for rec in lines_z(&listing) {
        let rec = utf8(rec)?;
        let Some((meta, path)) = rec.split_once('\t') else {
            return Err(Error::Other(format!("git ls-tree printed {rec:?}")));
        };
        let meta: Vec<&str> = meta.split_whitespace().collect();
        let [mode, _kind, oid] = meta[..] else {
            return Err(Error::Other(format!("git ls-tree printed {rec:?}")));
        };
        tree.insert(path.to_string(), (mode.to_string(), oid.to_string()));
    }
    let want: Vec<String> = match &opts.paths {
        Some(paths) => paths.clone(),
        None => tree.keys().filter(|p| inside(p)).cloned().collect(),
    };
    let flags = git_ok(&top, &["ls-files", "-v", "-z"], None)?;
    for rec in lines_z(&flags) {
        let tag = rec[0];
        if (tag.is_ascii_lowercase() || tag == b'S') && rec.len() > 2 {
            let p = utf8(&rec[2..])?;
            let considered = match &opts.paths {
                Some(paths) => paths.iter().any(|q| q == p),
                None => inside(p),
            };
            if considered && !ok(p) {
                bad.push(format!("index flag {}: {p}", tag as char));
            }
        }
    }
    // Every stage of every index entry: a path left unmerged counts, whatever its stages hold.
    let staged = git_ok(&top, &["ls-files", "--stage", "-z"], None)?;
    let staged = crate::pins::index_entries(&staged)
        .map_err(|e| Error::Other(format!("git ls-files --stage in {shown}: {e}")))?;
    let unmerged: std::collections::BTreeSet<&str> =
        staged.iter().filter(|e| e.stage != 0).map(|e| e.path.as_str()).collect();
    for p in unmerged {
        let considered = match &opts.paths {
            Some(paths) => paths.iter().any(|q| q == p),
            None => inside(p),
        };
        if considered && !ok(p) {
            bad.push(format!("unmerged in the index: {p}"));
        }
    }
    let mut files = Vec::new();
    for p in &want {
        let Some((mode, oid)) = tree.get(p) else {
            bad.push(format!("not committed: {p}"));
            continue;
        };
        if ok(p) && opts.paths.is_none() {
            continue;
        }
        let full = top.join(p);
        if mode == "160000" {
            let out = git(&full, ["rev-parse", "HEAD"])?;
            let sub = if out.status.success() {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            } else {
                String::new()
            };
            if &sub != oid {
                bad.push(format!("submodule not at its commit: {p}"));
            }
            continue;
        }
        let meta = std::fs::symlink_metadata(&full);
        if mode == "120000" {
            let same = match (
                meta.as_ref().map(|m| m.file_type().is_symlink()),
                std::fs::read_link(&full),
            ) {
                (Ok(true), Ok(target)) => {
                    let h = git_ok(
                        &top,
                        &["hash-object", "--stdin"],
                        Some(target.as_os_str().as_bytes()),
                    )?;
                    String::from_utf8_lossy(&h).trim() == oid
                }
                _ => false,
            };
            if !same {
                bad.push(format!("changed: {p}"));
            }
            continue;
        }
        let Some(meta) = meta.ok().filter(|m| m.file_type().is_file()) else {
            bad.push(format!("missing or not a regular file: {p}"));
            continue;
        };
        if (meta.permissions().mode() & 0o111 != 0) != (mode == "100755") {
            bad.push(format!("mode changed: {p}"));
        }
        files.push(p.clone());
    }
    if !files.is_empty() {
        let input: Vec<String> = files.iter().map(|p| top.join(p).display().to_string()).collect();
        let got = git_ok(
            &top,
            &["hash-object", "--no-filters", "--stdin-paths"],
            Some(input.join("\n").as_bytes()),
        )?;
        let got = String::from_utf8_lossy(&got);
        for (p, h) in files.iter().zip(got.split_whitespace()) {
            if tree.get(p).is_some_and(|(_, oid)| oid != h) {
                bad.push(format!("changed: {p}"));
            }
        }
    }
    if opts.paths.is_none() {
        // NOTE: only under the prefixes, when there are any: a solar checkout's ignored target
        // directory alone holds more than a hundred thousand files.
        let mut args = vec!["ls-files", "--others", "-z", "--"];
        args.extend(opts.prefixes.iter().map(String::as_str));
        let others = git_ok(&top, &args, None)?;
        for rec in lines_z(&others) {
            let p = utf8(rec)?;
            let slashed = format!("/{p}");
            if inside(p)
                && !slashed.contains("/.lake/")
                && !slashed.contains("/__pycache__/")
                && !ok(p)
            {
                bad.push(format!("untracked or ignored: {p}"));
            }
        }
    }
    Ok(bad)
}

/// The caveat about the solidity-lean checkout `dir`: any difference from its commit outside the
/// outputs the driver writes ([`is_generated_output`]).
pub fn solidity_lean_caveat(dir: &Path) -> Result<Option<String>> {
    let allow: &dyn Fn(&str) -> bool = &is_generated_output;
    let dirty = clean_tree(dir, &CleanTree { allow: Some(allow), ..Default::default() })?;
    Ok((!dirty.is_empty()).then(|| Caveats::solidity_lean_dirty(&dirty)))
}

/// The caveat about the solar checkout `root`: any difference from its commit in the driver or
/// the compiler sources ([`SOLAR_TREE_PREFIXES`]).
pub fn solar_checkout_caveat(root: &Path) -> Result<Option<String>> {
    let prefixes = SOLAR_TREE_PREFIXES.iter().map(|p| p.to_string()).collect();
    let dirty = clean_tree(root, &CleanTree { prefixes, ..Default::default() })?;
    if dirty.is_empty() {
        return Ok(None);
    }
    let head = git_line(root, &["rev-parse", "HEAD"], || {
        format!("cannot read the HEAD of {}", root.display())
    })?;
    Ok(Some(Caveats::solar_dirty(&head, &dirty)))
}

// --- the toolchain ---

fn sha256sum_line(hash: &str, path: &[u8]) -> Vec<u8> {
    // sha256sum escapes a name holding a backslash or a newline and marks its line with a
    // backslash.
    let mut line = Vec::with_capacity(path.len() + 68);
    if path.contains(&b'\\') || path.contains(&b'\n') {
        line.push(b'\\');
        line.extend_from_slice(hash.as_bytes());
        line.extend_from_slice(b"  ");
        for &b in path {
            match b {
                b'\\' => line.extend_from_slice(b"\\\\"),
                b'\n' => line.extend_from_slice(b"\\n"),
                b => line.push(b),
            }
        }
    } else {
        line.extend_from_slice(hash.as_bytes());
        line.extend_from_slice(b"  ");
        line.extend_from_slice(path);
    }
    line.push(b'\n');
    line
}

fn walk(dir: &Path, rel: &mut Vec<u8>, out: &mut Vec<(Vec<u8>, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let len = rel.len();
        rel.push(b'/');
        rel.extend_from_slice(entry.file_name().as_bytes());
        if kind.is_dir() {
            walk(&entry.path(), rel, out)?;
        } else if kind.is_file() {
            out.push((rel.clone(), entry.path()));
        }
        rel.truncate(len);
    }
    Ok(())
}

/// The toolchain's file list: one `SHA256  ./PATH` line per regular file under `dir` (symbolic
/// links are not followed), sorted bytewise by path, as `find . -type f | sort | xargs sha256sum`
/// prints it. Any error while listing or hashing fails as `cannot digest toolchain`.
pub fn toolchain_list(dir: &Path) -> Result<Vec<u8>> {
    let fail = |e: &dyn std::fmt::Display| Error::Other(format!("cannot digest toolchain: {e} "));
    let mut files = Vec::new();
    walk(dir, &mut b".".to_vec(), &mut files)
        .map_err(|e| fail(&format!("{}: {e}", dir.display())))?;
    files.sort();
    let mut list = Vec::new();
    for (rel, path) in files {
        let hash = sha256_file_streaming(&path).map_err(|e| fail(&e))?;
        list.extend(sha256sum_line(&hash, &rel));
    }
    Ok(list)
}

/// The toolchain's shape, what its file list leaves out: one `l ./PATH -> TARGET` line per symbolic
/// link under `dir` and one `x ./PATH` line per regular file with an execute bit, sorted bytewise
/// by path. A path or target holding a newline, a path holding `" -> "` and any entry that is not
/// a directory, a regular file or a link fail as `cannot digest toolchain`, as a listing error
/// does: the lines must say exactly what is there.
pub fn toolchain_shape(dir: &Path) -> Result<Vec<u8>> {
    let fail = |e: &dyn std::fmt::Display| Error::Other(format!("cannot digest toolchain: {e} "));
    let mut entries = Vec::new();
    shape_walk(dir, &mut b".".to_vec(), &mut entries)
        .map_err(|e| fail(&format!("{}: {e}", dir.display())))?;
    entries.sort();
    let mut shape = Vec::new();
    for (rel, line) in entries {
        if rel.contains(&b'\n') || rel.windows(4).any(|w| w == b" -> ") || line.contains(&b'\n') {
            return Err(fail(&format!(
                "{} has a name the shape cannot spell",
                String::from_utf8_lossy(&rel)
            )));
        }
        match line.as_slice() {
            [] => {
                shape.extend_from_slice(b"x ");
                shape.extend_from_slice(&rel);
            }
            target => {
                shape.extend_from_slice(b"l ");
                shape.extend_from_slice(&rel);
                shape.extend_from_slice(b" -> ");
                shape.extend_from_slice(target);
            }
        }
        shape.push(b'\n');
    }
    Ok(shape)
}

/// The links (with their targets) and executable regular files (with no target) under `dir`, by
/// path relative to the toolchain's root (`rel`).
fn shape_walk(
    dir: &Path,
    rel: &mut Vec<u8>,
    out: &mut Vec<(Vec<u8>, Vec<u8>)>,
) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let meta = std::fs::symlink_metadata(entry.path())?;
        let kind = meta.file_type();
        let len = rel.len();
        rel.push(b'/');
        rel.extend_from_slice(entry.file_name().as_bytes());
        if kind.is_dir() {
            shape_walk(&entry.path(), rel, out)?;
        } else if kind.is_symlink() {
            let target = std::fs::read_link(entry.path())?;
            out.push((rel.clone(), target.as_os_str().as_bytes().to_vec()));
        } else if kind.is_file() {
            if meta.mode() & 0o111 != 0 {
                out.push((rel.clone(), Vec::new()));
            }
        } else {
            return Err(std::io::Error::other(format!(
                "{} is not a directory, a regular file or a symbolic link",
                String::from_utf8_lossy(rel)
            )));
        }
        rel.truncate(len);
    }
    Ok(())
}

/// Checks that the toolchain at `dir`, shown as `shown`, has the shape ([`toolchain_shape`]) the
/// record `shape_record` (`toolchain.shape`, beside `toolchain.sha256`) holds, byte for byte: the
/// file list's digest says nothing of links or modes. On a mismatch the refusal names the lines
/// added and missing. `save`, when given, receives the computed shape, also on success.
pub fn check_toolchain_shape(
    dir: &Path,
    shown: &Path,
    shape_record: &Path,
    save: Option<&Path>,
) -> Result<()> {
    let shape = toolchain_shape(dir)?;
    if let Some(save) = save {
        crate::util::write(save, &shape)?;
    }
    let recorded = crate::util::read(shape_record)?;
    if recorded == shape {
        return Ok(());
    }
    let lines = |b: &[u8]| -> std::collections::BTreeSet<Vec<u8>> {
        b.split(|&c| c == b'\n').filter(|l| !l.is_empty()).map(<[u8]>::to_vec).collect()
    };
    let (want, got) = (lines(&recorded), lines(&shape));
    let mut out = vec![format!(
        "the toolchain at {} does not have the links and executable files {} records:",
        shown.display(),
        shape_record.display()
    )];
    let mut diffs: Vec<String> = got
        .difference(&want)
        .map(|l| format!("added: {}", String::from_utf8_lossy(l)))
        .chain(want.difference(&got).map(|l| format!("missing: {}", String::from_utf8_lossy(l))))
        .collect();
    diffs.sort();
    if diffs.is_empty() {
        diffs.push(format!("{} is not in the shape's own order", shape_record.display()));
    }
    out.extend(diffs.into_iter().take(50));
    Err(die(out.join("\n")))
}

fn parse_list(list: &[u8]) -> std::collections::BTreeMap<Vec<u8>, Vec<u8>> {
    // Paths start at column 67 of a sha256sum line: 64 hex digits and two spaces.
    list.split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| (l.get(66..).unwrap_or_default().to_vec(), l[..l.len().min(64)].to_vec()))
        .collect()
}

/// The files `computed` adds, misses and changes against the `recorded` list, one
/// `added: `/`missing: `/`changed: ` line each, sorted, with the counts.
pub fn toolchain_diff(recorded: &[u8], computed: &[u8]) -> (Vec<String>, String) {
    let (want, got) = (parse_list(recorded), parse_list(computed));
    let mut diffs = Vec::new();
    let (mut added, mut missing, mut changed) = (0, 0, 0);
    for (p, h) in &got {
        match want.get(p) {
            None => {
                added += 1;
                diffs.push(format!("added: {}", String::from_utf8_lossy(p)));
            }
            Some(w) if w != h => {
                changed += 1;
                diffs.push(format!("changed: {}", String::from_utf8_lossy(p)));
            }
            Some(_) => {}
        }
    }
    for p in want.keys().filter(|p| !got.contains_key(*p)) {
        missing += 1;
        diffs.push(format!("missing: {}", String::from_utf8_lossy(p)));
    }
    diffs.sort();
    (diffs, format!("{added} added, {missing} missing, {changed} changed"))
}

/// Checks that the toolchain at `dir`, shown as `shown`, is the one `want` names: the recorded
/// list (the bytes of `toolchain.files`, named `files_label`) must hash to `want`, and so must the
/// computed list. On a mismatch the refusal names the added, missing and changed files. `save`,
/// when given, receives the computed list, also on success.
pub fn check_toolchain_digest(
    dir: &Path,
    shown: &Path,
    want: &Sha256,
    record_label: &str,
    recorded: &[u8],
    files_label: &str,
    save: Option<&Path>,
) -> Result<()> {
    let list = toolchain_list(dir)?;
    if let Some(save) = save {
        crate::util::write(save, &list)?;
    }
    let want = want.to_string();
    if crate::util::sha256_hex(recorded) != want {
        return Err(die(format!(
            "the recorded toolchain list {files_label} does not hash to {record_label}'s digest"
        )));
    }
    let got = crate::util::sha256_hex(&list);
    if got == want {
        return Ok(());
    }
    let (diffs, counts) = toolchain_diff(recorded, &list);
    let mut lines = vec![format!(
        "the toolchain at {} is not the one {record_label} records (digest {got}, {counts}):",
        shown.display()
    )];
    if diffs.is_empty() {
        lines.push(String::new());
    }
    lines.extend(diffs.into_iter().take(50));
    if let Some(save) = save {
        lines.push(format!("computed list saved to {}", save.display()));
    }
    Err(die(lines.join("\n")))
}

/// [`check_toolchain_digest`] against the record `record` (`tools/certify/toolchain.sha256`) and
/// its sibling `toolchain.files`, then [`check_toolchain_shape`] against its sibling
/// `toolchain.shape` (the computed shape saved beside `save`, as `.shape`).
pub fn check_toolchain(dir: &Path, record: &Path, save: Option<&Path>) -> Result<()> {
    check_toolchain_shown(dir, dir, record, save)
}

/// [`check_toolchain`] of the toolchain at `dir`, named `shown` in a refusal.
fn check_toolchain_shown(
    dir: &Path,
    shown: &Path,
    record: &Path,
    save: Option<&Path>,
) -> Result<()> {
    let record_text = crate::util::read_to_string(record)?;
    let want = crate::pins::parse_toolchain_sha256(&record_text)?;
    let label = record.display().to_string();
    let files = PathBuf::from(format!("{}.files", label.strip_suffix(".sha256").unwrap_or(&label)));
    let recorded = crate::util::read(&files)?;
    let files = files.display().to_string();
    check_toolchain_digest(dir, shown, &want, &label, &recorded, &files, save)?;
    let shape = record.with_extension("shape");
    let save_shape = save.map(|s| s.with_extension("shape"));
    check_toolchain_shape(dir, shown, &shape, save_shape.as_deref())
}

/// Copies the toolchain at `dir` into `store` as its entry `toolchain` ([`Store::tree`]: every
/// symbolic link in the copy names a path down from its own directory) and returns the copy's
/// root once the copy has each of `bins` as an executable regular file under `bin` and is the
/// toolchain `record` records, file for file and link for link, with its execute bits
/// ([`check_toolchain`], the computed list saved to `save`). Every later step runs and
/// reads the copy, so changing the files at `dir` after the check changes nothing.
pub fn copy_toolchain(
    dir: &Path,
    record: &Path,
    store: &Store,
    save: Option<&Path>,
    bins: &[&str],
) -> Result<PathBuf> {
    let src = std::fs::canonicalize(dir)
        .map_err(|e| Error::io(format!("resolving the Lean toolchain {}", dir.display()), e))?;
    let copy = store.tree(&src, "toolchain")?;
    for b in bins {
        let executable = std::fs::metadata(copy.join("bin").join(b))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        if !executable {
            return Err(die(format!(
                "the toolchain at {} has no executable bin/{b}",
                src.display()
            )));
        }
    }
    check_toolchain_shown(&copy, &src, record, save)?;
    Ok(copy)
}

/// The toolchain of a run's Lean steps: a copy in `store` ([`copy_toolchain`]) of the directory
/// above the directory of the `lean` that `lake env which lean` names in the checkout `lean_dir`,
/// as `scripts/certify`'s `resolve_toolchain` finds it, which must be the toolchain `record`
/// (`tools/certify/toolchain.sha256`) records (the computed list kept in `receipts`), with
/// executable `bin/lean` and `bin/leanchecker`. The driver runs them, and gives them to the
/// checker, by absolute path in the copy, never as lake env finds them: lake env puts each
/// package's `.lake/build/bin` first on `PATH`, where a build could plant either.
pub fn resolve_toolchain(
    lake: &Path,
    lean_dir: &Path,
    record: &Path,
    receipts: &Path,
    store: &Store,
) -> Result<PathBuf> {
    let out = Command::new(lake)
        .args(["env", "which", "lean"])
        .current_dir(lean_dir)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| die(format!("cannot find the toolchain: running {}: {e}", lake.display())))?;
    let named = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let lean = (out.status.success() && !named.is_empty())
        .then(|| realpath(&named).ok())
        .flatten()
        .ok_or_else(|| die("cannot find the toolchain"))?;
    let dir = lean
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| die("cannot find the toolchain"))?;
    let save = receipts.join("toolchain.computed.files");
    copy_toolchain(&dir, record, store, Some(&save), &["lean", "leanchecker"])
}

// --- the lake packages ---

/// An entry [`package_digest`] hashes: its path below the package, its kind and its digest.
struct PackageFile {
    path: Vec<u8>,
    kind: u8,
    sha256: [u8; 32],
}

/// The objects `ids` of the git repository at `dir`, read with `git cat-file --batch`, each as
/// its type and bytes, in the order asked, once checked to hash to its ID: the SHA-1 of
/// `TYPE SIZE\0` and the bytes, or their SHA-256 for a 64-digit ID. A missing object, or one stored
/// under another object's ID (a replacement, a corrupt store), is refused.
fn verified_objects(dir: &Path, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>> {
    let shown = dir.display();
    let mut input = Vec::new();
    for id in ids {
        input.extend_from_slice(id.as_bytes());
        input.push(b'\n');
    }
    let out = git_with_input(dir, ["cat-file", "--batch"], Some(&input))?;
    if !out.status.success() {
        return Err(die(format!(
            "git cat-file --batch in {shown} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let short = || die(format!("git cat-file --batch in {shown} wrote less than it was asked"));
    let mut rest = out.stdout.as_slice();
    let mut objects = Vec::with_capacity(ids.len());
    for id in ids {
        let nl = rest.iter().position(|&b| b == b'\n').ok_or_else(short)?;
        let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        // <id> <type> <size>, or <id> missing
        let fields: Vec<&str> = header.split(' ').collect();
        let [got, ty, size] = fields[..] else {
            return Err(die(format!("object {id} is missing from {shown}")));
        };
        let size: usize = size.parse().map_err(|_| short())?;
        if got != id || rest.len() <= size || rest[size] != b'\n' {
            return Err(short());
        }
        let body = rest[..size].to_vec();
        rest = &rest[size + 1..];
        let mut object = format!("{ty} {size}\0").into_bytes();
        object.extend_from_slice(&body);
        let digest = if id.len() == 40 {
            alloy_primitives::hex::encode(sha1::Sha1::digest(&object))
        } else {
            alloy_primitives::hex::encode(sha2::Sha256::digest(&object))
        };
        if digest != *id {
            return Err(die(format!("the object stored as {id} in {shown} hashes to {digest}")));
        }
        objects.push((ty.to_string(), body));
    }
    Ok(objects)
}

/// A tree object's entry: its mode, its name and its object's ID as hex.
type TreeEntry = (Vec<u8>, Vec<u8>, String);

/// The entries of a tree object's bytes, each its mode, its name and its object's ID (raw IDs of
/// `id_len` bytes, written as hex). A name that is empty, `.`, `..` or holds a `/` is refused.
fn tree_entries(body: &[u8], id_len: usize) -> Result<Vec<TreeEntry>> {
    let bad = || die("a tree object of a lake package is malformed");
    let mut rest = body;
    let mut out = Vec::new();
    while !rest.is_empty() {
        // <mode> <name>\0<raw id>
        let sp = rest.iter().position(|&b| b == b' ').ok_or_else(bad)?;
        let nul = rest.iter().position(|&b| b == 0).ok_or_else(bad)?;
        if nul < sp || rest.len() < nul + 1 + id_len {
            return Err(bad());
        }
        let (mode, name) = (&rest[..sp], &rest[sp + 1..nul]);
        if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
            return Err(bad());
        }
        let id = alloy_primitives::hex::encode(&rest[nul + 1..nul + 1 + id_len]);
        out.push((mode.to_vec(), name.to_vec(), id));
        rest = &rest[nul + 1 + id_len..];
    }
    Ok(out)
}

/// The tree of the commit `rev` of the git repository at `dir`, read from its verified object
/// ([`verified_objects`]), and the length of the repository's raw object IDs.
fn commit_tree(dir: &Path, rev: &str) -> Result<(String, usize)> {
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    if !matches!(rev.len(), 40 | 64) || !rev.chars().all(hex) {
        return Err(die(format!("{rev} is not a full commit ID")));
    }
    let commit = verified_objects(dir, &[rev.to_string()])?.remove(0);
    let tree = (commit.0 == "commit")
        .then(|| String::from_utf8_lossy(&commit.1).lines().next().map(str::to_string))
        .flatten()
        .and_then(|l| l.strip_prefix("tree ").map(str::to_string))
        .ok_or_else(|| die(format!("{rev} in {} is not a commit with a tree", dir.display())))?;
    Ok((tree, rev.len() / 2))
}

/// The bytes of the file `path` (a file or an executable one) in the tree of the commit `rev` of
/// the git repository at `dir`, read through verified objects alone ([`verified_objects`]): the
/// commit, each tree on the path and the blob, each checked to hash to its ID before it is used.
pub fn verified_file(dir: &Path, rev: &str, path: &str) -> Result<Vec<u8>> {
    let refuse = |what: String| die(format!("{rev}:{path} in {}: {what}", dir.display()));
    let (mut id, id_len) = commit_tree(dir, rev)?;
    let names: Vec<&str> = path.split('/').collect();
    for (i, name) in names.iter().enumerate() {
        let (ty, body) = verified_objects(dir, std::slice::from_ref(&id))?.remove(0);
        if ty != "tree" {
            return Err(refuse(format!("{} is not a tree", names[..i].join("/"))));
        }
        let (mode, _, next) = tree_entries(&body, id_len)?
            .into_iter()
            .find(|(_, n, _)| n == name.as_bytes())
            .ok_or_else(|| refuse("no such file".into()))?;
        let last = i + 1 == names.len();
        let ok = if last { mode == b"100644" || mode == b"100755" } else { mode == b"40000" };
        if !ok {
            return Err(refuse(format!("{name} has mode {}", String::from_utf8_lossy(&mode))));
        }
        id = next;
    }
    let (ty, body) = verified_objects(dir, &[id])?.remove(0);
    if ty != "blob" {
        return Err(refuse("not a blob".into()));
    }
    Ok(body)
}

/// The digest a `PackagePin` pins: that of the tree of the commit `rev` as the package
/// checkout `dir`'s git objects store it, every object read checked to hash to its ID
/// ([`verified_objects`]), so no byte of the working tree enters it. It is the SHA-256 of every
/// entry below the tree, sorted bytewise by path, each as its path (its length as 8 big-endian
/// bytes, then its bytes), its kind (`f` a file, `x` an executable one, `l` a symbolic link, `g`
/// a submodule) and a SHA-256: of a file's bytes, of a link's target, of a submodule's recorded
/// commit ID as hex (the commit binds its files; lake clones a package without them), after the
/// domain `solar-certify package 2`, a zero byte and the count of entries as 8 big-endian bytes.
/// Any other mode is refused.
pub fn package_digest(dir: &Path, rev: &str) -> Result<Sha256> {
    let (tree, id_len) = commit_tree(dir, rev)?;
    let mut files = Vec::new();
    let mut blobs: Vec<(Vec<u8>, u8, String)> = Vec::new();
    let mut level = vec![(Vec::new(), tree)];
    while !level.is_empty() {
        let ids: Vec<String> = level.iter().map(|(_, id)| id.clone()).collect();
        let mut next = Vec::new();
        for ((prefix, _), (ty, body)) in level.iter().zip(verified_objects(dir, &ids)?) {
            if ty != "tree" {
                return Err(die(
                    "a tree entry of a lake package names an object that is not a tree",
                ));
            }
            for (mode, name, id) in tree_entries(&body, id_len)? {
                let mut path = prefix.clone();
                if !path.is_empty() {
                    path.push(b'/');
                }
                path.extend_from_slice(&name);
                match &mode[..] {
                    b"40000" => next.push((path, id)),
                    b"100644" => blobs.push((path, b'f', id)),
                    b"100755" => blobs.push((path, b'x', id)),
                    b"120000" => blobs.push((path, b'l', id)),
                    b"160000" => {
                        let sha256 = sha2::Sha256::digest(id.as_bytes()).into();
                        files.push(PackageFile { path, kind: b'g', sha256 });
                    }
                    m => {
                        return Err(die(format!(
                            "a lake package's tree has an entry of mode {}",
                            String::from_utf8_lossy(m)
                        )));
                    }
                }
            }
        }
        level = next;
    }
    // NOTE: in bounded batches, so that one git process never holds a whole package's bytes.
    for chunk in blobs.chunks(1024) {
        let ids: Vec<String> = chunk.iter().map(|(_, _, id)| id.clone()).collect();
        for ((path, kind, _), (ty, body)) in chunk.iter().zip(verified_objects(dir, &ids)?) {
            if ty != "blob" {
                return Err(die(
                    "a file entry of a lake package names an object that is not a blob",
                ));
            }
            let sha256 = sha2::Sha256::digest(&body).into();
            files.push(PackageFile { path: path.clone(), kind: *kind, sha256 });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut h = sha2::Sha256::new();
    h.update(b"solar-certify package 2\x00");
    h.update((files.len() as u64).to_be_bytes());
    for f in &files {
        h.update((f.path.len() as u64).to_be_bytes());
        h.update(&f.path);
        h.update([f.kind]);
        h.update(f.sha256);
    }
    Ok(Sha256(h.finalize().into()))
}

/// The lake package checkout `dir` (`name`'s), checked as a pin needs it: its `HEAD` is `rev`,
/// its working tree is exactly that commit ([`clean_tree`]: no edited, missing or untracked file,
/// ignored ones included, outside `.lake`; a submodule is left empty, as lake's clone leaves it,
/// or at its commit), and the digest of that commit's objects ([`package_digest`]) is returned:
/// what the working tree holds never enters it.
pub fn package_state(dir: &Path, name: &str, rev: &str) -> Result<Sha256> {
    let shown = dir.display();
    let refuse = |what: String| die(format!("lake package {name} at {shown}: {what}"));
    let meta = std::fs::symlink_metadata(dir).map_err(|_| refuse("missing".into()))?;
    if !meta.is_dir() {
        return Err(refuse("not a directory".into()));
    }
    // NOTE: without its own .git, git would answer for the checkout around the package.
    if std::fs::symlink_metadata(dir.join(".git")).is_err() {
        return Err(refuse("not a git checkout".into()));
    }
    let head = git_line(dir, &["rev-parse", "--verify", "HEAD^{commit}"], || {
        format!("lake package {name} at {shown}: not a git checkout with a HEAD")
    })?;
    if head != rev {
        return Err(refuse(format!("checked out at {head}, not the pinned {rev}")));
    }
    let mut dirty = clean_tree(dir, &CleanTree::default())
        .map_err(|e| refuse(format!("cannot compare it with {rev}: {e}")))?;
    // NOTE: lake clones a package without its submodules, which stay empty directories.
    dirty.retain(|d| {
        let empty = |p: &str| std::fs::read_dir(dir.join(p)).is_ok_and(|mut e| e.next().is_none());
        !d.strip_prefix("submodule not at its commit: ").is_some_and(empty)
    });
    if !dirty.is_empty() {
        return Err(refuse(format!("not its commit: {}", dirty.join("; "))));
    }
    package_digest(dir, rev)
}

/// The spec exporter's binary and tree, as `tools/certify/solar-verify.pin` names them.
///
/// NOTE: the `pins` document's `BinaryPin` has no fields for them yet, so they are read from
/// `solar-verify.pin` itself until a schema minor version adds them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolarVerifyPaths {
    /// The read-only copy of the binary (`CERTIFY_SPEC_VERIFY_BINARY`, else `binary` relative to
    /// the checkout).
    pub binary: PathBuf,
    /// The tree it was built in (`CERTIFY_SPEC_VERIFY_TREE`, else `tree` relative to the
    /// checkout).
    pub tree: PathBuf,
}

/// Reads `solar-verify.pin`'s `binary` and `tree` and checks the binary's SHA-256 against the
/// pin's `sha256`; returns the paths.
pub fn check_solar_verify(root: &Path, env: &Env) -> Result<SolarVerifyPaths> {
    let path = root.join(crate::pins::SOLAR_VERIFY_PIN_PATH);
    let text = crate::util::read_to_string(&path)?;
    let pin = crate::pins::parse_solar_verify_pin(&text)?;
    let v: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("{}: not JSON: {e}", path.display())))?;
    let field = |k: &str| -> Result<String> {
        v.get(k).and_then(serde_json::Value::as_str).map(str::to_string).ok_or_else(|| {
            Error::Other(format!("{}: no string {k}", crate::pins::SOLAR_VERIFY_PIN_PATH))
        })
    };
    let pick = |var: &str, rel: String| env.get(var).map_or_else(|| root.join(&rel), PathBuf::from);
    let paths = SolarVerifyPaths {
        binary: pick("CERTIFY_SPEC_VERIFY_BINARY", field("binary")?),
        tree: pick("CERTIFY_SPEC_VERIFY_TREE", field("tree")?),
    };
    if !paths.binary.is_file() {
        return Err(die(format!("no solar-verify binary at {}", paths.binary.display())));
    }
    let digest = crate::util::sha256_file(&paths.binary)?;
    if digest != pin.sha256 {
        return Err(die(format!(
            "{} has SHA-256 {digest}, not the pinned {}",
            paths.binary.display(),
            pin.sha256
        )));
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provenance")
    }

    fn g(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn put(path: &Path, text: &[u8]) {
        crate::util::write(path, text).unwrap();
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn commit(repo: &Path) -> String {
        g(repo, &["add", "-A"]);
        g(repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        g(repo, &["rev-parse", "HEAD"])
    }

    fn repo() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let repo = realpath(tmp.path()).unwrap().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        g(&repo, &["init", "-q"]);
        (tmp, repo)
    }

    #[test]
    fn caveat_strings() {
        let sha = "ab".repeat(32);
        let lines = [
            Caveats::wrap("nice -n 5"),
            Caveats::foreign_solar("0123abcd"),
            Caveats::solidity_lean_dirty(&["changed: a".into(), "untracked or ignored: b".into()]),
            Caveats::solar_dirty(&"c".repeat(40), &["mode changed: x".into()]),
            Caveats::solar_digest(false, &sha, Some(&sha)).unwrap(),
            Caveats::solar_digest(false, &sha, None).unwrap(),
            Caveats::solar_digest(true, &sha, Some("other")).unwrap(),
            format!("{:?}", Caveats::solar_digest(true, &sha, Some(&sha))),
            format!("{:?}", Caveats::solar_digest(true, &sha, None)),
            Caveats::clean_build(&Env::default()).unwrap(),
            format!("{:?}", Caveats::clean_build(&Env::new([("CERTIFY_CLEAN_BUILD", "1")]))),
        ];
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
provenance: the builds ran through CERTIFY_WRAP=nice -n 5
solar 0123abcd, not built from this checkout's compiler sources
provenance: the solidity-lean checkout is not its commit: changed: a;untracked or ignored: b;
provenance: the solar checkout (driver or compiler sources) is not its commit cccccccccccccccccccccccccccccccccccccccc: mode changed: x;
provenance: solar was not built by this run (its digest abababababababababababababababababababababababababababababababab is the runner's recorded CERTIFY_SOLAR_SHA256)
provenance: solar was not built by this run and its digest abababababababababababababababababababababababababababababababab is not the recorded CERTIFY_SOLAR_SHA256
provenance: the solar this run built has digest abababababababababababababababababababababababababababababababab, not the recorded CERTIFY_SOLAR_SHA256
None
None
provenance: the starting build directory is trusted, not rebuilt from source (CERTIFY_CLEAN_BUILD=1)
None
"#]]
        );
    }

    #[test]
    fn commits_from_versions() {
        let full = "c".repeat(40);
        let cases = [
            format!("solar 0.3.1\nCommit SHA: {full}\n"),
            "0.8.39+commit.43f3cbb9.solar.0.3.1-dev\n".to_string(),
            "x+commit.11111111 y+commit.22222222\nz+commit.33333333\n".to_string(),
            format!("Commit SHA: {full}\nCommit SHA: {full}\nv+commit.44444444\n"),
            "Commit SHA: short\n+commit.4444\n".to_string(),
            "+commit.ABCDEF12\n".to_string(),
        ];
        let got: Vec<String> =
            cases.iter().map(|c| format!("{:?}", commit_from_version(c))).collect();
        snapbox::assert_data_eq!(
            got.join("\n"),
            snapbox::str![[r#"
Some("cccccccccccccccccccccccccccccccccccccccc")
Some("43f3cbb9")
Some("22222222")
Some("44444444")
None
None
"#]]
        );
    }

    #[test]
    fn solar_binaries() {
        let tmp = tempfile::tempdir().unwrap();
        let p = |n: &str| tmp.path().join(n);
        put(&p("elf"), b"\x7fELF\x02\x01\x01");
        chmod(&p("elf"), 0o755);
        put(&p("script"), b"#!/bin/false\n");
        chmod(&p("script"), 0o755);
        put(&p("plain"), b"\x7fELF");
        chmod(&p("plain"), 0o644);
        check_solar_binary(&p("elf")).unwrap();
        let errs: Vec<String> = ["script", "plain", "none"]
            .iter()
            .map(|n| check_solar_binary(&p(n)).unwrap_err().to_string())
            .map(|e| e.replace(tmp.path().to_str().unwrap(), "<tmp>"))
            .collect();
        snapbox::assert_data_eq!(
            errs.join("\n"),
            snapbox::str![[r#"
certify: error: <tmp>/script is not an ELF executable
certify: error: no solar binary at <tmp>/plain
certify: error: no solar binary at <tmp>/none
"#]]
        );
    }

    #[test]
    fn solar_commits() {
        let compiler = Compiler {
            version: "0.8.39+commit.43f3cbb9.solar.0.3.1-dev".into(),
            commit: Some("d".repeat(40)),
            tree_clean: true,
            binary_sha256: crate::util::sha256(b""),
            profile: "debug".into(),
        };
        assert_eq!(
            solar_commit(&HeldExe::open(Path::new("/bin/true")).unwrap(), Some(&compiler)).unwrap(),
            "d".repeat(40)
        );
        let errs = [
            solar_commit(&HeldExe::open(Path::new("/bin/false")).unwrap(), None)
                .unwrap_err()
                .to_string(),
            solar_commit(&HeldExe::open(Path::new("/bin/echo")).unwrap(), None)
                .unwrap_err()
                .to_string(),
        ];
        snapbox::assert_data_eq!(
            errs.join("\n"),
            snapbox::str![[r#"
certify: error: /bin/false --version fails
certify: error: cannot read the compiler commit from /bin/echo --version
"#]]
        );
    }

    #[test]
    fn foreign_compiler_sources() {
        let (_tmp, root) = repo();
        put(&root.join("crates/a/src/lib.rs"), b"one\n");
        put(&root.join("Cargo.toml"), b"[workspace]\n");
        put(&root.join("Cargo.lock"), b"\n");
        put(&root.join("README.md"), b"r\n");
        let first = commit(&root);
        let solar = Path::new("/bin/solar");
        let hatch = Env::new([("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")]);
        assert_eq!(check_foreign_solar(&root, solar, &first, &Env::default()).unwrap(), None);
        assert_eq!(check_foreign_solar(&root, solar, &first[..8], &Env::default()).unwrap(), None);
        put(&root.join("README.md"), b"other\n");
        let second = commit(&root);
        assert_eq!(check_foreign_solar(&root, solar, &first, &Env::default()).unwrap(), None);
        put(&root.join("crates/a/src/lib.rs"), b"two\n");
        let mut out = vec![
            check_foreign_solar(&root, solar, &second, &Env::default()).unwrap_err().to_string(),
        ];
        let third = commit(&root);
        out.push(check_foreign_solar(&root, solar, &second, &hatch).unwrap().unwrap());
        out.push(check_foreign_solar(&root, solar, "0badc0de", &hatch).unwrap().unwrap());
        assert_eq!(check_foreign_solar(&root, solar, &third, &Env::default()).unwrap(), None);
        let out: Vec<String> = out.iter().map(|l| l.replace(&second, "<second>")).collect();
        snapbox::assert_data_eq!(
            out.join("\n"),
            snapbox::str![[r#"
certify: error: /bin/solar reports commit <second>, whose compiler sources are not this checkout's committed ones (touch crates/config/build.rs and rebuild, or CERTIFY_ALLOW_FOREIGN_SOLAR=1)
solar <second>, not built from this checkout's compiler sources
solar 0badc0de, not built from this checkout's compiler sources
"#]]
        );
    }

    #[test]
    fn generated_outputs() {
        let yes = [
            "Certified/foo/Statement.lean",
            "Certified/foo/Satisfiable.lean",
            "Certified/foo/Companion.lean",
            "Certified/foo/Headline.lean",
            "Certified/foo_1/Proofs/A/B.lean",
            "Certified/f/VC/x",
            "Certified/f/.compile.log",
            "Certified/f/gen/x\n",
        ];
        let no = [
            "Certified/Foo/Final.lean",
            "Certified/foo/foo.sol",
            "Certified/foo/Proofs",
            "x/Certified/foo/Final.lean",
            "Certified/foo/gen/a\nb",
            "Certified//Final.lean",
            "Certified/foo/VC.leanx",
            "Certified/foo/Companion.leanx",
            "Certified/foo/Headline.leanx",
        ];
        for p in yes {
            assert!(is_generated_output(p), "{p:?}");
        }
        for p in no {
            assert!(!is_generated_output(p), "{p:?}");
        }
    }

    #[test]
    fn clean_trees() {
        let (_tmp, r) = repo();
        put(&r.join("a.txt"), b"a\n");
        put(&r.join("x.sh"), b"x\n");
        chmod(&r.join("x.sh"), 0o755);
        put(&r.join("sub/b.txt"), b"b\n");
        put(&r.join("sub/c.txt"), b"c\n");
        put(&r.join("Certified/foo/Final.lean"), b"f\n");
        put(&r.join(".gitignore"), b"*.log\n");
        symlink("a.txt", r.join("link")).unwrap();
        commit(&r);
        let none = CleanTree::default();
        assert_eq!(clean_tree(&r, &none).unwrap(), Vec::<String>::new());

        put(&r.join("a.txt"), b"changed\n");
        chmod(&r.join("x.sh"), 0o644);
        std::fs::remove_file(r.join("sub/b.txt")).unwrap();
        std::fs::remove_file(r.join("link")).unwrap();
        symlink("x.sh", r.join("link")).unwrap();
        put(&r.join("new.txt"), b"n\n");
        put(&r.join("z.log"), b"z\n");
        put(&r.join(".lake/build/out"), b"o\n");
        put(&r.join("sub/__pycache__/m.pyc"), b"p\n");
        put(&r.join("Certified/foo/Final.lean"), b"regenerated\n");
        put(&r.join("Certified/foo/Proofs/P.lean"), b"p\n");
        g(&r, &["update-index", "--assume-unchanged", "a.txt"]);
        g(&r, &["update-index", "--skip-worktree", "sub/c.txt"]);
        let mut out = vec!["-- everything".to_string()];
        out.extend(clean_tree(&r, &none).unwrap());
        out.push("-- the driver's outputs allowed".into());
        let allow: &dyn Fn(&str) -> bool = &is_generated_output;
        out.extend(
            clean_tree(&r, &CleanTree { allow: Some(allow), ..Default::default() }).unwrap(),
        );
        out.push("-- under sub/ only".into());
        out.extend(
            clean_tree(&r, &CleanTree { prefixes: vec!["sub/".into()], ..Default::default() })
                .unwrap(),
        );
        out.push("-- named paths".into());
        let paths = Some(vec!["sub/c.txt".to_string(), "Certified/foo/Proofs/P.lean".into()]);
        out.extend(clean_tree(&r, &CleanTree { paths, ..Default::default() }).unwrap());
        snapbox::assert_data_eq!(
            out.join("\n"),
            snapbox::str![[r#"
-- everything
index flag h: a.txt
index flag S: sub/c.txt
changed: link
missing or not a regular file: sub/b.txt
mode changed: x.sh
changed: Certified/foo/Final.lean
changed: a.txt
untracked or ignored: Certified/foo/Proofs/P.lean
untracked or ignored: new.txt
untracked or ignored: z.log
-- the driver's outputs allowed
index flag h: a.txt
index flag S: sub/c.txt
changed: link
missing or not a regular file: sub/b.txt
mode changed: x.sh
changed: a.txt
untracked or ignored: new.txt
untracked or ignored: z.log
-- under sub/ only
index flag S: sub/c.txt
missing or not a regular file: sub/b.txt
-- named paths
index flag S: sub/c.txt
not committed: Certified/foo/Proofs/P.lean
"#]]
        );

        let caveat = solidity_lean_caveat(&r).unwrap().unwrap();
        assert!(
            caveat.starts_with(
                "provenance: the solidity-lean checkout is not its commit: index flag h: a.txt;"
            ),
            "{caveat}"
        );
        assert!(solar_checkout_caveat(&r).unwrap().is_none());
        let sub = r.join("sub");
        let e = clean_tree(&sub, &none).unwrap_err().to_string();
        assert!(e.ends_with("is not the top of a git checkout"), "{e}");
    }

    #[test]
    fn replace_refs_and_grafts_are_reported() {
        let (_tmp, r) = repo();
        put(&r.join("a"), b"a\n");
        let first = commit(&r);
        put(&r.join("a"), b"b\n");
        let second = commit(&r);
        g(&r, &["replace", &second, &first]);
        put(&r.join(".git/info/grafts"), b"");
        let out: Vec<String> = clean_tree(&r, &CleanTree::default())
            .unwrap()
            .into_iter()
            .map(|l| l.replace(&second, "<second>").replace(r.to_str().unwrap(), "<repo>"))
            .collect();
        snapbox::assert_data_eq!(
            out.join("\n"),
            snapbox::str![[r#"
replace refs: refs/replace/<second>
grafts file <repo>/.git/info/grafts
"#]]
        );
    }

    #[test]
    fn the_recorded_toolchain_matches() {
        let f = fixtures();
        let list = toolchain_list(&f.join("toolchain")).unwrap();
        assert_eq!(list, crate::util::read(&f.join("toolchain.files")).unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let save = tmp.path().join("saved/toolchain.computed.files");
        check_toolchain(&f.join("toolchain"), &f.join("toolchain.sha256"), Some(&save)).unwrap();
        assert_eq!(crate::util::read(&save).unwrap(), list);
        assert_eq!(crate::util::read(&save.with_extension("shape")).unwrap(), b"x ./bin/lean\n");
    }

    fn copy_tree(from: &Path, to: &Path) {
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dest = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &dest);
            } else {
                put(&dest, &crate::util::read(&entry.path()).unwrap());
            }
        }
    }

    #[test]
    fn a_different_toolchain_is_named_file_by_file() {
        let f = fixtures();
        let tmp = tempfile::tempdir().unwrap();
        let tc = tmp.path().join("toolchain");
        copy_tree(&f.join("toolchain"), &tc);
        put(&tc.join("lib/lean/b.olean"), b"changed\n");
        put(&tc.join("lib/lean/Extra.olean"), b"extra\n");
        std::fs::remove_file(tc.join("lib/lean/A.olean")).unwrap();
        symlink("b.olean", tc.join("lib/lean/link.olean")).unwrap();
        let save = tmp.path().join("computed.files");
        let record = f.join("toolchain.sha256");
        let mut out = vec![check_toolchain(&tc, &record, Some(&save)).unwrap_err().to_string()];
        assert!(save.exists());
        put(&tmp.path().join("bad.sha256"), format!("{}\n", "0".repeat(64)).as_bytes());
        put(&tmp.path().join("bad.files"), b"");
        out.push(
            check_toolchain(&tc, &tmp.path().join("bad.sha256"), None).unwrap_err().to_string(),
        );
        let out = out
            .join("\n")
            .replace(tmp.path().to_str().unwrap(), "<tmp>")
            .replace(f.to_str().unwrap(), "<fixtures>");
        snapbox::assert_data_eq!(
            out,
            snapbox::str![[r#"
certify: error: the toolchain at <tmp>/toolchain is not the one <fixtures>/toolchain.sha256 records (digest 2d151f193ecf4f39c8200478d4d56b7c0d4f3577bf55de40e836509af10aa625, 1 added, 1 missing, 1 changed):
added: ./lib/lean/Extra.olean
changed: ./lib/lean/b.olean
missing: ./lib/lean/A.olean
computed list saved to <tmp>/computed.files
certify: error: the recorded toolchain list <tmp>/bad.files does not hash to <tmp>/bad.sha256's digest
"#]]
        );
        let e = toolchain_list(&tmp.path().join("absent")).unwrap_err().to_string();
        assert!(e.starts_with("cannot digest toolchain: "), "{e}");
    }
    #[test]
    fn solar_verify_pin_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("tools/certify")).unwrap();
        let bin = root.join("sv");
        std::fs::write(&bin, b"binary").unwrap();
        let sha = crate::util::sha256_hex(b"binary");
        let pin = format!(
            r#"{{"about":"a","commit":"47fd25590236c2bdfa9e9d91029f2d8f6c20c775","tree":".","binary":"sv","sha256":"{sha}"}}"#
        );
        std::fs::write(root.join(crate::pins::SOLAR_VERIFY_PIN_PATH), pin).unwrap();
        let paths = check_solar_verify(root, &Env::new::<&str, &str>([])).unwrap();
        assert_eq!(paths.binary, bin);
        std::fs::write(&bin, b"other").unwrap();
        let err = check_solar_verify(root, &Env::new::<&str, &str>([])).unwrap_err().to_string();
        assert!(err.ends_with(&format!("not the pinned {sha}")), "{err}");
    }

    #[test]
    fn the_toolchain_is_resolved_and_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let t = realpath(tmp.path()).unwrap();
        let tc = t.join("toolchain");
        copy_tree(&fixtures().join("toolchain"), &tc);
        for b in ["lean", "leanchecker"] {
            crate::util::write_executable(&tc.join("bin").join(b), b"#!/bin/sh\n", 0o755);
        }
        let record = |dir: &Path| {
            let list = toolchain_list(dir).unwrap();
            put(&t.join("record/toolchain.files"), &list);
            put(
                &t.join("record/toolchain.sha256"),
                format!("{}\n", crate::util::sha256_hex(&list)).as_bytes(),
            );
            put(&t.join("record/toolchain.shape"), &toolchain_shape(dir).unwrap());
            t.join("record/toolchain.sha256")
        };
        // A stand-in lake whose `env which lean` names the toolchain's lean through a link.
        std::os::unix::fs::symlink(tc.join("bin/lean"), t.join("lean-link")).unwrap();
        let lake = t.join("lake");
        let which = format!("#!/bin/sh\necho '{}'\n", t.join("lean-link").display());
        crate::util::write_executable(&lake, which, 0o755);
        let receipts = t.join("receipts");
        let rec = record(&tc);
        let resolve = |rec: &Path| {
            let store = Store::new_in(&t, "store").unwrap();
            resolve_toolchain(&lake, &t, rec, &receipts, &store).map(|dir| (dir, store))
        };
        let (copy, store) = resolve(&rec).unwrap();
        assert_eq!(copy, store.root().join("toolchain"));
        assert!(receipts.join("toolchain.computed.files").is_file());
        // The run uses the copy checked: rewriting the toolchain in place afterwards reaches
        // none of it.
        crate::util::write_executable(&tc.join("bin/lean"), b"#!/bin/sh\necho planted\n", 0o755);
        assert_eq!(crate::util::read(&copy.join("bin/lean")).unwrap(), b"#!/bin/sh\n");
        assert_eq!(
            toolchain_list(&copy).unwrap(),
            crate::util::read(&t.join("record/toolchain.files")).unwrap()
        );
        drop(store);
        assert!(!copy.exists(), "the store goes with its last handle");
        let mut out = Vec::new();
        out.push(resolve(&rec).unwrap_err().to_string());
        std::fs::remove_file(tc.join("bin/leanchecker")).unwrap();
        let rec = record(&tc);
        out.push(resolve(&rec).unwrap_err().to_string());
        crate::util::write_executable(&lake, b"#!/bin/sh\nexit 1\n", 0o755);
        out.push(resolve(&rec).unwrap_err().to_string());
        let out = out.join("\n").replace(t.to_str().unwrap(), "<tmp>");
        snapbox::assert_data_eq!(
            out,
            snapbox::str![[r#"
certify: error: the toolchain at <tmp>/toolchain is not the one <tmp>/record/toolchain.sha256 records (digest [..], 0 added, 0 missing, 1 changed):
changed: ./bin/lean
computed list saved to <tmp>/receipts/toolchain.computed.files
certify: error: the toolchain at <tmp>/toolchain has no executable bin/leanchecker
certify: error: cannot find the toolchain
"#]]
        );
    }

    #[test]
    fn an_unmerged_entry_is_not_clean() {
        // The working tree holds HEAD's bytes, but the index holds the path in conflict.
        let (_tmp, r) = repo();
        put(&r.join("a.txt"), b"a\n");
        let blob = g(&r, &["hash-object", "-w", "a.txt"]);
        commit(&r);
        let info = format!(
            "0 {}\ta.txt\n100644 {blob} 1\ta.txt\n100644 {blob} 2\ta.txt\n100644 {blob} 3\ta.txt\n",
            "0".repeat(40)
        );
        let mut child = Command::new("git")
            .arg("-C")
            .arg(&r)
            .args(["update-index", "--index-info"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write as _;
        child.stdin.take().unwrap().write_all(info.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(
            clean_tree(&r, &CleanTree::default()).unwrap(),
            ["unmerged in the index: a.txt"]
        );
    }

    #[test]
    fn a_tree_larger_than_a_pipe_holds() {
        // git hash-object --stdin-paths answers each path as it reads it: with more paths than a
        // pipe holds, the input and the output must move at once (a checkout of 4376 files hung).
        let (_tmp, r) = repo();
        for i in 0..5000 {
            put(&r.join(format!("crates/c{}/file-{i:05}.rs", i % 50)), format!("{i}\n").as_bytes());
        }
        commit(&r);
        put(&r.join("crates/c7/file-00007.rs"), b"changed\n");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(clean_tree(&r, &CleanTree::default()).map_err(|e| e.to_string()));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("clean_tree returns on a tree larger than a pipe holds");
        assert_eq!(got, Ok(vec!["changed: crates/c7/file-00007.rs".to_string()]));
    }

    /// A package checkout of one commit with a file, an executable, a link and a nested file.
    fn package() -> (tempfile::TempDir, PathBuf, String) {
        let (tmp, pkg) = repo();
        put(&pkg.join("a.txt"), b"a\n");
        put(&pkg.join("bin/x"), b"#!/bin/sh\n");
        chmod(&pkg.join("bin/x"), 0o755);
        symlink("a.txt", pkg.join("link")).unwrap();
        put(&pkg.join(".gitignore"), b"__pycache__/\n");
        let rev = commit(&pkg);
        (tmp, pkg, rev)
    }

    /// The digest is the commit's tree's: it is fixed by the files' paths, kinds and bytes alone.
    #[test]
    fn package_digest_of_a_tree() {
        let (_tmp, pkg, rev) = package();
        let digest = package_state(&pkg, "p", &rev).unwrap();
        snapbox::assert_data_eq!(
            digest.to_string(),
            snapbox::str!["4e4c2725c4202f8befb2874dae0fb812e97a8897235372eb914f7c611606aa25"]
        );
        assert!(package_state(&pkg, "p", &"0".repeat(40)).is_err());
    }

    /// A file git ignores in the checkout is not the revision's: its bytes never reach the digest.
    #[test]
    fn package_digest_skips_ignored_files() {
        let (_tmp, pkg, rev) = package();
        let clean = package_state(&pkg, "p", &rev).unwrap();
        put(&pkg.join("__pycache__/a.cpython-312.pyc"), b"planted");
        match package_state(&pkg, "p", &rev) {
            Ok(d) => assert_eq!(d, clean, "an ignored file changed the digest"),
            Err(e) => panic!("{e}"),
        }
    }

    /// An edit inside a submodule's working tree is not the revision's: the digest holds the
    /// submodule's recorded commit, never its files.
    #[test]
    fn package_digest_skips_submodule_edits() {
        let (_sub_tmp, sub) = repo();
        put(&sub.join("s.txt"), b"s\n");
        commit(&sub);
        let (_tmp, pkg, _) = package();
        let sub_url = sub.to_str().unwrap();
        g(
            &pkg,
            &["-c", "protocol.file.allow=always", "submodule", "add", "-q", sub_url, "third/sub"],
        );
        let rev = commit(&pkg);
        let clean = package_state(&pkg, "p", &rev).unwrap();
        put(&pkg.join("third/sub/s.txt"), b"edited\n");
        match package_state(&pkg, "p", &rev) {
            Ok(d) => assert_eq!(d, clean, "a submodule edit changed the digest"),
            Err(e) => panic!("{e}"),
        }
        // Lake's clone leaves the submodule empty: the same digest.
        std::fs::remove_dir_all(pkg.join("third/sub")).unwrap();
        std::fs::create_dir(pkg.join("third/sub")).unwrap();
        assert_eq!(package_state(&pkg, "p", &rev).unwrap(), clean);
    }

    /// An object replaced with another's bytes is refused or read as stored: never as the other.
    #[test]
    fn package_digest_reads_objects_as_stored() {
        let (_tmp, pkg, rev) = package();
        let clean = package_state(&pkg, "p", &rev).unwrap();
        let a = g(&pkg, &["rev-parse", "HEAD:a.txt"]);
        put(&pkg.join("other"), b"other\n");
        let b = g(&pkg, &["hash-object", "-w", "other"]);
        std::fs::remove_file(pkg.join("other")).unwrap();
        g(&pkg, &["replace", &a, &b]);
        match package_digest(&pkg, &rev) {
            Ok(d) => assert_eq!(d, clean),
            Err(e) => assert!(e.to_string().contains("hashes to"), "{e}"),
        }
    }
}
