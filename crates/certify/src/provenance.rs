//! The provenance of a run's inputs: the solar binary and the commit it reports, whether its
//! compiler sources are this checkout's, whether the checkouts are exactly their commits, the
//! binary's digest and the Lean toolchain's digest.
//!
//! Every doubt that does not stop the run is a caveat ([`Caveats`]); the strings are the ones the
//! run's record has always carried.

use crate::{
    Error, Result,
    pins::{Env, die, git, git_line, git_with_input, head5, realpath},
};
use sha2::Digest as _;
use solar_certify_schema::{Sha256, manifest::Compiler};
use std::{
    io::Read as _,
    os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _},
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
pub fn check_solar_binary(solar: &Path) -> Result<()> {
    let meta = std::fs::metadata(solar)
        .ok()
        .filter(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if meta.is_none() {
        return Err(die(format!("no solar binary at {}", solar.display())));
    }
    let mut magic = [0u8; 4];
    let read = std::fs::File::open(solar).and_then(|mut f| f.read_exact(&mut magic));
    if read.is_err() || magic != ELF_MAGIC {
        return Err(die(format!("{} is not an ELF executable", solar.display())));
    }
    Ok(())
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
pub fn solar_commit(solar: &Path, compiler: Option<&Compiler>) -> Result<String> {
    if let Some(commit) = compiler.and_then(|c| c.commit.as_deref()) {
        return Ok(commit.to_string());
    }
    let out = Command::new(solar)
        .arg("--version")
        .output()
        .map_err(|e| Error::io(format!("running {} --version", solar.display()), e))?;
    if !out.status.success() {
        return Err(die(format!("{} --version fails", solar.display())));
    }
    commit_from_version(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| {
        die(format!("cannot read the compiler commit from {} --version", solar.display()))
    })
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
    Ok(quiet(&["diff", "--quiet", "HEAD"])?
        && git(root, ["cat-file", "-e", &format!("{commit}^{{commit}}")])?.status.success()
        && quiet(&["diff", "--quiet", commit, "HEAD"])?)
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
        let others = git_ok(&top, &["ls-files", "--others", "-z"], None)?;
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

/// Checks that the toolchain at `dir` is the one `want` names: the recorded list (the bytes of
/// `toolchain.files`, named `files_label`) must hash to `want`, and so must the computed list. On
/// a mismatch the refusal names the added, missing and changed files. `save`, when given,
/// receives the computed list, also on success.
pub fn check_toolchain_digest(
    dir: &Path,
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
        dir.display()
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
/// its sibling `toolchain.files`.
pub fn check_toolchain(dir: &Path, record: &Path, save: Option<&Path>) -> Result<()> {
    let record_text = crate::util::read_to_string(record)?;
    let want = crate::pins::parse_toolchain_sha256(&record_text)?;
    let shown = record.display().to_string();
    let files = PathBuf::from(format!("{}.files", shown.strip_suffix(".sha256").unwrap_or(&shown)));
    let recorded = crate::util::read(&files)?;
    check_toolchain_digest(dir, &want, &shown, &recorded, &files.display().to_string(), save)
}
