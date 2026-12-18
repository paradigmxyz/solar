//! The pinned inputs of a run and the solidity-lean checkout they pin.
//!
//! `tools/certify/pins.json` (a [`Pins`] document) gathers what a run is checked against: the
//! solidity-lean commit (`tools/certify/solidity-lean.rev`), the spec exporter binary
//! (`tools/certify/solar-verify.pin`), the solc and Lean toolchain solidity-lean uses, and the lake
//! packages its manifest pins. [`generate`] builds it from those files' contents, [`read_pins`]
//! reads and validates it and [`check_agrees`] checks it against the files it comes from.
//!
//! [`checkout`] finds the solidity-lean checkout a run uses: `SOLIDITY_LEAN_DIR` at the pin, or
//! with `CERTIFY_PIN_BASE` one clean inputs commit on the pin ([`check_inputs`]), else a checkout
//! the driver owns in `target/certify/solidity-lean`. The one change an inputs commit may make
//! outside its inputs directory is appending the driver's library stanza to `lakefile.lean`
//! ([`lakefile_lib`], [`lakefile_problem`]).

use crate::{Error, Result};
use solar_certify_schema::{
    Body,
    pins::{BinaryPin, GitPin, PackagePin, Pins, SolcPin, ToolchainPin},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// Where the pins live, relative to the solar checkout.
pub const PINS_PATH: &str = "tools/certify/pins.json";
/// The solidity-lean commit, relative to the solar checkout.
pub const REV_PATH: &str = "tools/certify/solidity-lean.rev";
/// The spec exporter's pin, relative to the solar checkout.
pub const SOLAR_VERIFY_PIN_PATH: &str = "tools/certify/solar-verify.pin";
/// The Lean toolchain's digest, relative to the solar checkout.
pub const TOOLCHAIN_SHA256_PATH: &str = "tools/certify/toolchain.sha256";
/// solidity-lean's repository.
pub const SOLIDITY_LEAN_URL: &str = "https://github.com/paradigmxyz/solidity-lean.git";
/// The checkout the driver owns, relative to the solar checkout.
pub const OWNED_CHECKOUT: &str = "target/certify/solidity-lean";
/// The directory every run's inputs live in, in solidity-lean.
pub const INPUTS_PREFIX: &str = "Certified/";

/// The environment variables the driver reads, as an explicit map so that tests are hermetic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    vars: BTreeMap<String, String>,
}

impl Env {
    /// The process's environment ([`Self::from_vars_os`]).
    pub fn from_process() -> Self {
        Self::from_vars_os(std::env::vars_os())
    }

    /// The environment of `vars`. A variable whose name is not UTF-8 is left out (the driver reads
    /// none such); one whose value is not UTF-8 is kept, lossily, so that it counts as set as the
    /// shell reads it (`GITHUB_ACTIONS`), equals no word and parses as nothing.
    pub fn from_vars_os(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self {
            vars: vars
                .into_iter()
                .filter_map(|(k, v)| {
                    Some((k.into_string().ok()?, v.to_string_lossy().into_owned()))
                })
                .collect(),
        }
    }

    /// An environment of the given variables only.
    pub fn new<K: Into<String>, V: Into<String>>(vars: impl IntoIterator<Item = (K, V)>) -> Self {
        Self { vars: vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect() }
    }

    /// Sets a variable.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.vars.insert(key.into(), value.into());
    }

    /// A variable's value when it is set and not empty (an empty value counts as unset, as in the
    /// shell's `:-` expansion).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    /// Whether the run is in CI: `CI=true` or any `GITHUB_ACTIONS`.
    pub fn is_ci(&self) -> bool {
        self.get("CI") == Some("true") || self.get("GITHUB_ACTIONS").is_some()
    }

    /// Whether `key` is exactly `1`.
    pub fn is_one(&self, key: &str) -> bool {
        self.get(key) == Some("1")
    }
}

/// The escape hatches for local work, refused in CI.
pub const HATCHES: [&str; 2] = ["CERTIFY_ALLOW_UNPINNED", "CERTIFY_ALLOW_FOREIGN_SOLAR"];

/// Refuses the escape hatches ([`HATCHES`]) in CI, with the driver's refusal line.
pub fn refuse_hatches_in_ci(env: &Env) -> Result<()> {
    if env.is_ci() {
        for var in HATCHES {
            if env.get(var).is_some() {
                return Err(Error::refused(format!("certify: error: {var} is refused in CI")));
            }
        }
    }
    Ok(())
}

/// A refusal printed as the driver's error line.
pub(crate) fn die(message: impl std::fmt::Display) -> Error {
    Error::refused(format!("certify: error: {message}"))
}

/// Whether `s` is a full commit: 40 lowercase hex digits.
pub fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_dotted_version(v: &str) -> bool {
    !v.is_empty() && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The commit `tools/certify/solidity-lean.rev` holds (its text without whitespace).
pub fn parse_rev(text: &str) -> Result<String> {
    let pin: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if !is_commit(&pin) {
        return Err(die("tools/certify/solidity-lean.rev does not hold a full commit sha"));
    }
    Ok(pin)
}

/// The SHA-256 `tools/certify/toolchain.sha256` holds.
pub fn parse_toolchain_sha256(text: &str) -> Result<solar_certify_schema::Sha256> {
    let digest: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    digest.parse().map_err(|_| {
        Error::Other(format!("{TOOLCHAIN_SHA256_PATH} does not hold a SHA-256: {digest:?}"))
    })
}

/// The spec exporter's pin from `tools/certify/solar-verify.pin`.
pub fn parse_solar_verify_pin(text: &str) -> Result<BinaryPin> {
    let bad = |what: &str| Error::Other(format!("{SOLAR_VERIFY_PIN_PATH}: {what}"));
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| bad(&format!("not JSON: {e}")))?;
    let field = |k: &str| {
        v.get(k).and_then(serde_json::Value::as_str).ok_or_else(|| bad(&format!("no string {k}")))
    };
    let commit = field("commit")?.to_string();
    if !is_commit(&commit) {
        return Err(bad("commit is not a full commit sha"));
    }
    let sha256 = field("sha256")?.parse().map_err(|_| bad("sha256 is not a SHA-256"))?;
    Ok(BinaryPin { about: field("about")?.to_string(), commit, sha256 })
}

/// The solc version and SHA-256 solidity-lean's `scripts/refinement/gen.sh` pins (its
/// `solc_version=` and `solc_sha256=` lines).
pub fn parse_solc(gen_sh: &str) -> Result<SolcPin> {
    let value = |key: &str| {
        gen_sh.lines().find_map(|l| l.trim().strip_prefix(key)).map(|v| v.trim().trim_matches('"'))
    };
    let version = value("solc_version=")
        .filter(|v| is_dotted_version(v))
        .ok_or_else(|| Error::Other("scripts/refinement/gen.sh names no solc_version".into()))?;
    let sha256 = value("solc_sha256=")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| Error::Other("scripts/refinement/gen.sh names no solc_sha256".into()))?;
    Ok(SolcPin { version: version.to_string(), sha256 })
}

/// The git packages solidity-lean's `lake-manifest.json` pins, each its name and revision, in its
/// order (path packages have no revision: they are part of the checkout).
pub fn parse_packages(lake_manifest: &str) -> Result<Vec<(String, String)>> {
    let bad = |what: String| Error::Other(format!("lake-manifest.json: {what}"));
    let v: serde_json::Value =
        serde_json::from_str(lake_manifest).map_err(|e| bad(format!("not JSON: {e}")))?;
    let packages =
        v.get("packages").and_then(|p| p.as_array()).ok_or_else(|| bad("no packages".into()))?;
    let mut out = Vec::new();
    for p in packages {
        let name = p
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or_else(|| bad("a package has no name".into()))?;
        match p.get("type").and_then(|t| t.as_str()) {
            Some("git") => {
                let rev = p
                    .get("rev")
                    .and_then(|r| r.as_str())
                    .filter(|r| is_commit(r))
                    .ok_or_else(|| bad(format!("package {name} has no full rev")))?;
                out.push((name.to_string(), rev.to_string()));
            }
            Some("path") => {}
            other => return Err(bad(format!("package {name} has type {other:?}"))),
        }
    }
    Ok(out)
}

/// The contents of the files the pins are made from.
#[derive(Clone, Copy, Debug)]
pub struct PinSources<'a> {
    /// `tools/certify/solidity-lean.rev`.
    pub solidity_lean_rev: &'a str,
    /// `tools/certify/solar-verify.pin`, when there is one.
    pub solar_verify_pin: Option<&'a str>,
    /// `tools/certify/toolchain.sha256`.
    pub toolchain_sha256: &'a str,
    /// solidity-lean's `scripts/refinement/gen.sh` at the pin.
    pub gen_sh: &'a str,
    /// solidity-lean's `lean-toolchain` at the pin.
    pub lean_toolchain: &'a str,
    /// solidity-lean's `lake-manifest.json` at the pin.
    pub lake_manifest: &'a str,
    /// Each package's digest ([`crate::provenance::package_digest`]), by name.
    pub package_digests: &'a BTreeMap<String, solar_certify_schema::Sha256>,
}

/// The pins made from their sources.
pub fn generate(sources: &PinSources<'_>) -> Result<Pins> {
    let name = sources.lean_toolchain.trim().to_string();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(Error::Other(format!("lean-toolchain is not one name: {name:?}")));
    }
    let pins = Pins {
        solidity_lean: GitPin {
            repository: SOLIDITY_LEAN_URL.to_string(),
            commit: parse_rev(sources.solidity_lean_rev)?,
        },
        solar_verify: sources.solar_verify_pin.map(parse_solar_verify_pin).transpose()?,
        solc: parse_solc(sources.gen_sh)?,
        toolchain: ToolchainPin { name, digest: parse_toolchain_sha256(sources.toolchain_sha256)? },
        packages: parse_packages(sources.lake_manifest)?
            .into_iter()
            .map(|(name, rev)| {
                let sha256 = *sources
                    .package_digests
                    .get(&name)
                    .ok_or_else(|| Error::Other(format!("lake package {name} has no digest")))?;
                Ok(PackagePin { name, rev, sha256 })
            })
            .collect::<Result<_>>()?,
    };
    validate(&pins)?;
    Ok(pins)
}

/// The pins made from the solar checkout at `root` and solidity-lean's files at the pinned commit
/// of the git checkout `solidity_lean` (read from its verified objects,
/// [`crate::provenance::verified_file`], whatever its worktree holds), and
/// the digest of each lake package its manifest pins, from its checkout
/// `solidity_lean/.lake/packages/NAME`, which must be exactly the pinned revision
/// ([`crate::provenance::package_state`]).
pub fn generate_from_checkout(root: &Path, solidity_lean: &Path) -> Result<Pins> {
    let rev = crate::util::read_to_string(&root.join(REV_PATH))?;
    let pin = parse_rev(&rev)?;
    let verify_path = root.join(SOLAR_VERIFY_PIN_PATH);
    let verify =
        if verify_path.exists() { Some(crate::util::read_to_string(&verify_path)?) } else { None };
    let toolchain = crate::util::read_to_string(&root.join(TOOLCHAIN_SHA256_PATH))?;
    // NOTE: every source is read through verified objects: the commit, each tree on its path and
    // its blob hash to their IDs, so no object stored under another's ID chooses a pin.
    let show = |path: &str| -> Result<String> {
        let bytes = crate::provenance::verified_file(solidity_lean, &pin, path)?;
        String::from_utf8(bytes).map_err(|_| Error::Other(format!("{pin}:{path} is not UTF-8")))
    };
    let gen_sh = show("scripts/refinement/gen.sh")?;
    let lean_toolchain = show("lean-toolchain")?;
    let lake_manifest = show("lake-manifest.json")?;
    let mut package_digests = BTreeMap::new();
    for (name, rev) in parse_packages(&lake_manifest)? {
        let dir = solidity_lean.join(".lake/packages").join(&name);
        let digest = crate::provenance::package_state(&dir, &name, &rev)?;
        package_digests.insert(name, digest);
    }
    generate(&PinSources {
        solidity_lean_rev: &rev,
        solar_verify_pin: verify.as_deref(),
        toolchain_sha256: &toolchain,
        gen_sh: &gen_sh,
        lean_toolchain: &lean_toolchain,
        lake_manifest: &lake_manifest,
        package_digests: &package_digests,
    })
}

/// Checks what the schema's types do not: full commits, a dotted solc version, a toolchain name,
/// and package names that are unique.
pub fn validate(pins: &Pins) -> Result<()> {
    let bad = |what: String| Err(Error::Other(format!("{PINS_PATH}: {what}")));
    if pins.solidity_lean.repository.is_empty() || !is_commit(&pins.solidity_lean.commit) {
        return bad("solidity_lean is not a repository at a full commit".into());
    }
    if let Some(v) = &pins.solar_verify
        && !is_commit(&v.commit)
    {
        return bad("solar_verify.commit is not a full commit".into());
    }
    if !is_dotted_version(&pins.solc.version) {
        return bad(format!("solc.version {:?} is not a dotted version", pins.solc.version));
    }
    if pins.toolchain.name.trim().is_empty() || pins.toolchain.name.contains(char::is_whitespace) {
        return bad("toolchain.name is not one name".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for p in &pins.packages {
        if !is_commit(&p.rev) {
            return bad(format!("package {} has no full rev", p.name));
        }
        if !seen.insert(&p.name) {
            return bad(format!("package {} is pinned twice", p.name));
        }
    }
    Ok(())
}

/// Reads and validates `tools/certify/pins.json` (or any pins document at `path`).
pub fn read_pins(path: &Path) -> Result<Pins> {
    let pins = Pins::read(&crate::util::read_to_string(path)?)?;
    validate(&pins)?;
    Ok(pins)
}

/// The canonical bytes of the pins document.
pub fn write_pins(pins: &Pins) -> Result<String> {
    Ok(pins.clone().try_write()?)
}

/// Checks that the pins agree with the solar checkout's `solidity-lean.rev`, `solar-verify.pin`
/// and `toolchain.sha256`, naming the first that does not.
pub fn check_agrees(pins: &Pins, root: &Path) -> Result<()> {
    let rev = parse_rev(&crate::util::read_to_string(&root.join(REV_PATH))?)?;
    if pins.solidity_lean.commit != rev {
        return Err(Error::Other(format!(
            "{PINS_PATH} pins solidity-lean {}, {REV_PATH} {rev}",
            pins.solidity_lean.commit
        )));
    }
    let verify_path = root.join(SOLAR_VERIFY_PIN_PATH);
    let verify = if verify_path.exists() {
        Some(parse_solar_verify_pin(&crate::util::read_to_string(&verify_path)?)?)
    } else {
        None
    };
    if pins.solar_verify != verify {
        return Err(Error::Other(format!("{PINS_PATH} and {SOLAR_VERIFY_PIN_PATH} disagree")));
    }
    let digest =
        parse_toolchain_sha256(&crate::util::read_to_string(&root.join(TOOLCHAIN_SHA256_PATH))?)?;
    if pins.toolchain.digest != digest {
        return Err(Error::Other(format!(
            "{PINS_PATH} pins toolchain {}, {TOOLCHAIN_SHA256_PATH} {digest}",
            pins.toolchain.digest
        )));
    }
    Ok(())
}

/// The canonical absolute path of `path`, its symbolic links resolved (the shell's `realpath`).
#[allow(clippy::disallowed_methods)]
pub(crate) fn realpath(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

// --- git ---

/// Where the system's git may be, in the order tried: the git that runs is never one found on the
/// caller's `PATH`.
const SYSTEM_GIT: [&str; 2] = ["/usr/bin/git", "/bin/git"];

/// The environment of every git command, the caller's dropped: no global or system configuration,
/// no replacement objects, no prompt, no transport (`GIT_ALLOW_PROTOCOL` names none, which
/// overrides any configuration) and, for a git that knows it, no lazy fetch.
const GIT_ENV: [(&str, &str); 13] = [
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/nonexistent"),
    ("LC_ALL", "C"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", "none"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
    ("GIT_ASKPASS", "/bin/false"),
];

/// The configuration every git command is given, over the repository's: no transport, hook, file
/// system monitor, signature check or recursion into submodules.
const GIT_CONFIG: [&str; 11] = [
    "protocol.allow=never",
    "protocol.file.allow=never",
    "protocol.ext.allow=never",
    "protocol.ssh.allow=never",
    "protocol.git.allow=never",
    "protocol.http.allow=never",
    "protocol.https.allow=never",
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "log.showSignature=false",
    "submodule.recurse=false",
];

/// The transports [`owned_checkout`] fetches the pin over: the `https` of [`SOLIDITY_LEAN_URL`]
/// and a local path's `file`.
const FETCH_PROTOCOLS: &str = "https:file";

/// The caller's variables a fetch keeps, so it reaches the remote through the caller's proxy and
/// certificate authorities.
const FETCH_VARS: [&str; 6] =
    ["https_proxy", "HTTPS_PROXY", "no_proxy", "NO_PROXY", "SSL_CERT_FILE", "SSL_CERT_DIR"];

/// `git -C dir` as every git command starts: the system's git ([`SYSTEM_GIT`]) with only
/// [`GIT_ENV`] and [`GIT_CONFIG`], so it reads the repository found at `dir` and its local
/// objects alone.
fn git_command(dir: &Path) -> Result<Command> {
    let git = SYSTEM_GIT
        .iter()
        .find(|g| Path::new(g).is_file())
        .ok_or_else(|| die(format!("no git in {}", SYSTEM_GIT.join(" or "))))?;
    let mut cmd = Command::new(git);
    cmd.env_clear().envs(GIT_ENV);
    for c in GIT_CONFIG {
        cmd.arg("-c").arg(c);
    }
    cmd.arg("-C").arg(dir);
    Ok(cmd)
}

/// Whether repository configuration `key` makes git fetch or run something when it reads: a
/// partial clone's promisor remote, which fetches a missing object, or a filter, diff driver or
/// external diff, which run a command on a file's contents.
fn starts_something(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let (section, rest) = key.split_once('.').unwrap_or((&key, ""));
    let (sub, name) = match rest.rsplit_once('.') {
        Some((_, name)) => (true, name),
        None => (false, rest),
    };
    match section {
        "extensions" => name == "partialclone",
        "remote" => sub && matches!(name, "promisor" | "partialclonefilter"),
        "filter" => sub && matches!(name, "clean" | "smudge" | "process"),
        "diff" => {
            if sub {
                matches!(name, "textconv" | "command")
            } else {
                name == "external"
            }
        }
        _ => false,
    }
}

/// Refuses the repository at `dir` when its own configuration, the files it includes and a
/// worktree's among it, sets a key that [`starts_something`]; a directory that holds no
/// repository passes. Returns git's output when it cannot list that configuration.
fn check_local_only(dir: &Path) -> Result<Option<Output>> {
    let out = git_command(dir)?
        .args(["config", "--list", "--show-scope", "-z"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::io("running git", e))?;
    if !out.status.success() {
        return Ok(Some(out));
    }
    // local\0core.bare\nfalse\0command\0core.fsmonitor\nfalse\0
    let fields: Vec<&[u8]> = out.stdout.split(|&b| b == 0).collect();
    let keys: Vec<String> = fields
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|[scope, _]| *scope != b"command")
        .map(|[_, entry]| {
            String::from_utf8_lossy(entry.split(|&b| b == b'\n').next().unwrap_or_default())
        })
        .filter(|k| starts_something(k))
        .map(|k| k.into_owned())
        .collect();
    if !keys.is_empty() {
        return Err(die(format!(
            "the git repository at {} sets {}: git would fetch or run a command reading it",
            dir.display(),
            keys.join(", ")
        )));
    }
    Ok(None)
}

/// Runs `git -C dir ARGS` on the repository found at `dir` and its local objects alone
/// ([`git_command`]), once its configuration is checked to fetch and run nothing
/// ([`check_local_only`]), returning its output whatever its status.
pub(crate) fn git<I, S>(dir: &Path, args: I) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git_with_input(dir, args, None)
}

/// [`git`] with `input` on its standard input.
pub(crate) fn git_with_input<I, S>(dir: &Path, args: I, input: Option<&[u8]>) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    if let Some(out) = check_local_only(dir)? {
        return Ok(out);
    }
    let mut cmd = git_command(dir)?;
    cmd.args(args);
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| Error::io("running git", e))?;
    let stdin = child.stdin.take();
    // NOTE: the input goes in on a thread of its own while this one reads the output: a command
    // that answers as it reads (git hash-object --stdin-paths) would otherwise fill its output
    // pipe and stop reading while the input still waits to be written.
    std::thread::scope(|s| {
        let writer =
            input.zip(stdin).map(|(input, mut stdin)| s.spawn(move || stdin.write_all(input)));
        let out = child.wait_with_output().map_err(|e| Error::io("running git", e))?;
        if let Some(writer) = writer {
            writer
                .join()
                .map_err(|_| Error::Other("the thread writing to git panicked".into()))?
                .map_err(|e| Error::io("writing to git", e))?;
        }
        Ok(out)
    })
}

/// The trimmed standard output of a git command that must succeed, or `what` as the refusal.
pub(crate) fn git_line(dir: &Path, args: &[&str], what: impl FnOnce() -> String) -> Result<String> {
    let out = git(dir, args)?;
    if !out.status.success() {
        return Err(die(what()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The first five lines of `text`, each followed by `sep` (the shell's `head -5 | tr '\n' SEP`).
pub(crate) fn head5(text: &str, sep: char) -> String {
    text.lines().take(5).map(|l| format!("{l}{sep}")).collect()
}

// --- the lakefile stanza ---

/// Whether `name` is in the driver's name grammar: `[a-z][a-z0-9_]*_[0-9a-f]{8}`. The one rule
/// for a run's name: the driver's `run` ([`crate::run::check_name`]), its library stanza
/// ([`lakefile_lib`]) and the inputs commits ([`name_of`]) all read it.
pub fn is_run_name(name: &str) -> bool {
    let b = name.as_bytes();
    let n = b.len();
    n >= 10
        && b[0].is_ascii_lowercase()
        && b[n - 9] == b'_'
        && b[n - 8..].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && b[1..n - 9].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Whether `contract` is a Solidity identifier: `[A-Za-z_$][A-Za-z0-9_$]*`.
pub fn is_contract_name(contract: &str) -> bool {
    let mut b = contract.bytes();
    matches!(b.next(), Some(c) if c.is_ascii_alphabetic() || c == b'_' || c == b'$')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
}

/// A string as Python's `repr` writes it, for messages that name a refused value.
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// [`is_run_name`], with the refusal that names the grammar.
pub fn check_name(name: &str) -> std::result::Result<(), String> {
    if is_run_name(name) {
        Ok(())
    } else {
        Err(format!(
            "{} is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)",
            py_repr(name)
        ))
    }
}

fn check_contract(contract: &str) -> std::result::Result<(), String> {
    if is_contract_name(contract) {
        Ok(())
    } else {
        Err(format!("{} is not a Solidity contract name", py_repr(contract)))
    }
}

fn stanza_head(name: &str) -> String {
    format!("\n-- {name}: the stages of Certified/{name}/{name}.sol's ")
}

fn stanza_tail(name: &str) -> String {
    format!(
        " and their kernel proofs, which\n-- solar's scripts/certify writes.\n{}",
        lean_lib_body_unchecked(name)
    )
}

fn lean_lib_body_unchecked(name: &str) -> String {
    format!(
        "lean_lib «{name}» where\n  srcDir := \"Certified\"\n  roots := #[`{name}.Proofs]\n  globs := #[.submodules `{name}]\n"
    )
}

/// The declaration of the driver's library for `name`, without its comment. Refuses a name
/// outside the driver's grammar.
pub fn lean_lib_body(name: &str) -> Result<String> {
    check_name(name).map_err(Error::Other)?;
    Ok(lean_lib_body_unchecked(name))
}

/// The library stanza the driver appends to `lakefile.lean` for `Certified/NAME` holding
/// `contract`. Refuses a name outside the driver's grammar and a contract that is not an
/// identifier.
pub fn lakefile_lib(name: &str, contract: &str) -> Result<String> {
    check_name(name).map_err(Error::Other)?;
    check_contract(contract).map_err(Error::Other)?;
    Ok(format!("{}{contract}{}", stanza_head(name), stanza_tail(name)))
}

/// Whether the lakefile `text` declares `lean_lib NAME`, as `lean_lib «NAME»` or `lean_lib NAME`
/// at the start of a line, followed by a space or the line's end.
pub fn lean_lib_declared(text: &str, name: &str) -> bool {
    let guillemets = format!("«{name}»");
    text.split('\n').any(|line| {
        let Some(rest) = line.strip_prefix("lean_lib ") else { return false };
        [guillemets.as_str(), name].iter().any(|n| {
            rest.strip_prefix(n).is_some_and(|after| after.is_empty() || after.starts_with(' '))
        })
    })
}

/// Why the lakefile bytes `head` are neither the lakefile bytes `base` nor `base` followed by
/// [`lakefile_lib`]`(name, C)` for a `name` `base` does not declare (`C` = `contract` when
/// given); `None` when they are.
pub fn lakefile_problem(
    base: &[u8],
    head: &[u8],
    name: &str,
    contract: Option<&str>,
) -> Option<String> {
    if head == base {
        return None;
    }
    if let Err(e) = check_name(name).and_then(|()| contract.map_or(Ok(()), check_contract)) {
        return Some(e);
    }
    let Ok(base_text) = std::str::from_utf8(base) else {
        return Some("the base's lakefile.lean is not UTF-8".into());
    };
    if lean_lib_declared(base_text, name) {
        return Some(format!("the base's lakefile already declares lean_lib {name}"));
    }
    let Some(added) = head.strip_prefix(base) else {
        return Some("it edits the base's lakefile.lean, not only appends to it".into());
    };
    let not_stanza = || Some(format!("what it appends is not the library stanza for {name}"));
    let (pre, post) = (stanza_head(name), stanza_tail(name));
    let (pre, post) = (pre.as_bytes(), post.as_bytes());
    if !(added.starts_with(pre) && added.ends_with(post) && added.len() > pre.len() + post.len()) {
        return not_stanza();
    }
    let Ok(c) = std::str::from_utf8(&added[pre.len()..added.len() - post.len()]) else {
        return not_stanza();
    };
    if !is_contract_name(c) {
        return not_stanza();
    }
    if let Some(contract) = contract
        && c != contract
    {
        return Some(format!(
            "the stanza names contract {}, not {}",
            py_repr(c),
            py_repr(contract)
        ));
    }
    match lakefile_lib(name, c) {
        Ok(stanza) if added == stanza.as_bytes() => None,
        _ => not_stanza(),
    }
}

/// The NAME of the inputs directory `Certified/NAME`, when it is a name the driver gives a run.
pub fn name_of(inputs_dir: &str) -> Option<&str> {
    inputs_dir.strip_prefix(INPUTS_PREFIX).filter(|n| is_run_name(n))
}

/// Why `head`'s `lakefile.lean` in the repository `repo` is not `base`'s or `base`'s plus the
/// stanza for the NAME of `inputs_dir`, or `None`.
pub fn lakefile_inputs_problem(
    repo: &Path,
    base: &str,
    head: &str,
    inputs_dir: &str,
    contract: Option<&str>,
) -> Result<Option<String>> {
    let Some(name) = name_of(inputs_dir) else {
        return Ok(Some(format!(
            "{} is not Certified/NAME for a name the driver gives a run",
            py_repr(inputs_dir)
        )));
    };
    let show = |rev: &str| -> Result<std::result::Result<Vec<u8>, String>> {
        let out = git(repo, ["show", &format!("{rev}:lakefile.lean")])?;
        Ok(if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(format!("cannot read {rev}:lakefile.lean"))
        })
    };
    let base_bytes = match show(base)? {
        Ok(b) => b,
        Err(e) => return Ok(Some(e)),
    };
    let head_bytes = match show(head)? {
        Ok(b) => b,
        Err(e) => return Ok(Some(e)),
    };
    Ok(lakefile_problem(&base_bytes, &head_bytes, name, contract))
}

// --- the checkout ---

fn is_inputs_dir(d: &str) -> bool {
    let b = d.as_bytes();
    let edge = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    b.len() >= 2
        && edge(b[0])
        && edge(b[b.len() - 1])
        && b[1..b.len() - 1].iter().all(|&c| edge(c) || matches!(c, b'.' | b'/' | b'-'))
        && !d.contains("..")
}

/// Refuses, naming the paths, an inputs commit `head` on `base` in the checkout `dir` that changes
/// a path outside `inputs_dir/` (other than `lakefile.lean` by exactly the driver's stanza), or
/// leaves under `inputs_dir/` a file git ignores.
pub fn check_inputs(dir: &Path, base: &str, head: &str, inputs_dir: &str) -> Result<()> {
    if !is_inputs_dir(inputs_dir) {
        return Err(die(format!(
            "CERTIFY_PIN_BASE needs the inputs directory, not '{inputs_dir}'"
        )));
    }
    let changed = git_line(
        dir,
        &["diff", "--no-renames", "--ignore-submodules=none", "--name-only", base, head],
        || format!("cannot diff {base}..{head}"),
    )?;
    let prefix = format!("{inputs_dir}/");
    let mut outside: Vec<&str> = changed.lines().filter(|l| !l.starts_with(&prefix)).collect();
    if outside == ["lakefile.lean"] {
        match lakefile_inputs_problem(dir, base, head, inputs_dir, None)? {
            None => outside.clear(),
            Some(why) => {
                return Err(die(format!(
                    "the inputs commit {head} touches paths outside {inputs_dir}/: lakefile.lean ({why})"
                )));
            }
        }
    }
    if !outside.is_empty() {
        return Err(die(format!(
            "the inputs commit {head} touches paths outside {inputs_dir}/: {}",
            head5(&outside.join("\n"), ' ')
        )));
    }
    let ignored = git_line(
        dir,
        &["ls-files", "--full-name", "--others", "--ignored", "--exclude-standard", "--", &prefix],
        || format!("cannot list the ignored files of {inputs_dir}/"),
    )?;
    if !ignored.is_empty() {
        return Err(die(format!(
            "the inputs commit {head} leaves out files git ignores under {inputs_dir}/: {}",
            head5(&ignored, ' ')
        )));
    }
    Ok(())
}

/// How the solidity-lean checkout relates to the pin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckoutKind {
    /// `SOLIDITY_LEAN_DIR` at the pin.
    Pinned,
    /// `SOLIDITY_LEAN_DIR` at one clean inputs commit on the pin (`CERTIFY_PIN_BASE`).
    Inputs {
        /// The inputs commit's tree.
        tree: String,
    },
    /// `SOLIDITY_LEAN_DIR` at another commit, accepted by `CERTIFY_ALLOW_UNPINNED=1`.
    Unpinned,
    /// The driver's own checkout of the pin in `target/certify/solidity-lean`.
    Owned,
}

/// The solidity-lean checkout a run uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    /// Its directory.
    pub dir: PathBuf,
    /// Its HEAD.
    pub head: String,
    /// The pin.
    pub pin: String,
    /// How HEAD relates to the pin.
    pub kind: CheckoutKind,
    /// The lines the driver prints on stderr about it.
    pub notes: Vec<String>,
}

impl Checkout {
    /// The run's caveat about the checkout: a HEAD that is neither the pin nor an inputs commit on
    /// it.
    pub fn caveat(&self) -> Option<String> {
        (self.kind == CheckoutKind::Unpinned)
            .then(|| format!("solidity-lean at {}, not the pinned {}", self.head, self.pin))
    }

    /// The provenance line of an inputs commit, as the driver prints it.
    pub fn provenance_line(&self, inputs_dir: &str) -> Option<String> {
        match &self.kind {
            CheckoutKind::Inputs { tree } => Some(format!(
                "provenance: solidity-lean {} + inputs {} (tree {tree}, {inputs_dir} only)",
                self.pin, self.head
            )),
            _ => None,
        }
    }
}

/// The solidity-lean checkout at the pin of the solar checkout `root`: see the module's
/// documentation. `inputs_dir` is the run's inputs directory (`Certified/NAME`), needed with
/// `CERTIFY_PIN_BASE`.
pub fn checkout(root: &Path, inputs_dir: Option<&str>, env: &Env) -> Result<Checkout> {
    if env.is_ci() && env.get("CERTIFY_ALLOW_UNPINNED").is_some() {
        return Err(Error::refused("certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI"));
    }
    let pin = parse_rev(&crate::util::read_to_string(&root.join(REV_PATH))?)?;
    let inputs_dir = inputs_dir.unwrap_or("");
    let pin_base = env.get("CERTIFY_PIN_BASE");
    if let Some(base) = pin_base {
        if base != pin {
            return Err(die(format!("CERTIFY_PIN_BASE {base} is not the pin {pin} of {REV_PATH}")));
        }
        if env.get("CERTIFY_ALLOW_UNPINNED").is_some() {
            return Err(die("CERTIFY_ALLOW_UNPINNED is refused with CERTIFY_PIN_BASE"));
        }
        if env.get("SOLIDITY_LEAN_DIR").is_none() {
            return Err(die("CERTIFY_PIN_BASE needs SOLIDITY_LEAN_DIR"));
        }
    }
    let Some(given) = env.get("SOLIDITY_LEAN_DIR") else {
        let dir = root.join(OWNED_CHECKOUT);
        owned_checkout(&dir, &pin, SOLIDITY_LEAN_URL)?;
        return Ok(Checkout {
            dir,
            head: pin.clone(),
            pin,
            kind: CheckoutKind::Owned,
            notes: Vec::new(),
        });
    };
    let dir = realpath(given).map_err(|_| die(format!("{given} is not a git checkout")))?;
    let shown = dir.display().to_string();
    let head = git_line(&dir, &["rev-parse", "HEAD"], || format!("{shown} is not a git checkout"))?;
    let mut notes = Vec::new();
    let kind = if head == pin {
        CheckoutKind::Pinned
    } else if pin_base.is_some() {
        let parents = git_line(&dir, &["rev-list", "--parents", "-n", "1", "HEAD"], || {
            format!("{shown} is not a git checkout")
        })?;
        let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
        if parents.len() != 1 {
            return Err(die(format!(
                "solidity-lean HEAD {head} has {} parents ({}): the inputs must be one commit on the pin {pin}",
                parents.len(),
                parents.join(" ")
            )));
        }
        if parents[0] != pin {
            return Err(die(format!(
                "solidity-lean HEAD {head} has parent {}, not the pin {pin}: the inputs must be one commit on the pin",
                parents[0]
            )));
        }
        let dirty = git_line(
            &dir,
            &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=all"],
            || format!("cannot read the status of {shown}"),
        )?;
        if !dirty.is_empty() {
            return Err(die(format!(
                "the solidity-lean checkout {shown} is not clean: {}",
                head5(&dirty, ';')
            )));
        }
        let subs = submodule_problems(&dir)?;
        if !subs.is_empty() {
            return Err(die(format!(
                "the solidity-lean checkout {shown} is not clean: {}",
                head5(&subs.join("\n"), ';')
            )));
        }
        check_inputs(&dir, &pin, &head, inputs_dir)?;
        let tree = git_line(&dir, &["rev-parse", &format!("{head}^{{tree}}")], || {
            format!("cannot read the tree of {head}")
        })?;
        notes.push(format!(
            "certify: solidity-lean {pin} + inputs {head} (tree {tree}, {inputs_dir} only)"
        ));
        CheckoutKind::Inputs { tree }
    } else {
        if !env.is_one("CERTIFY_ALLOW_UNPINNED") {
            return Err(die(format!(
                "{shown} is at {head}, not the pinned {pin} (CERTIFY_ALLOW_UNPINNED=1 accepts it)"
            )));
        }
        notes.push(format!("certify: warning: solidity-lean at {head}, not the pinned {pin}"));
        CheckoutKind::Unpinned
    };
    Ok(Checkout { dir, head, pin, kind, notes })
}

/// Brings the driver-owned checkout `dir` to `pin`, fetched from `url` when it lacks it,
/// resetting everything but `.lake`.
pub fn owned_checkout(dir: &Path, pin: &str, url: &str) -> Result<()> {
    let own = |dir: &Path| -> Result<bool> {
        let out = git(dir, ["rev-parse", "--show-toplevel"])?;
        if !out.status.success() {
            return Ok(false);
        }
        let top = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        Ok(match (realpath(top), realpath(dir)) {
            (Ok(top), Ok(real)) => top == real,
            _ => false,
        })
    };
    let run = |args: &[&str], what: String| -> Result<()> {
        if git(dir, args)?.status.success() { Ok(()) } else { Err(die(what)) }
    };
    // The one command that reaches the remote: [`git_command`] with [`FETCH_PROTOCOLS`] allowed
    // (`GIT_ALLOW_PROTOCOL` overrides the configuration) and [`FETCH_VARS`] kept.
    let fetch = |args: &[&str], what: String| -> Result<()> {
        if let Some(out) = check_local_only(dir)? {
            return Err(die(format!("{what}: {}", String::from_utf8_lossy(&out.stderr).trim())));
        }
        let mut cmd = git_command(dir)?;
        cmd.env("GIT_ALLOW_PROTOCOL", FETCH_PROTOCOLS);
        for k in FETCH_VARS {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        let out = cmd.args(args).stdin(Stdio::null()).output();
        let out = out.map_err(|e| Error::io("running git", e))?;
        if out.status.success() { Ok(()) } else { Err(die(what)) }
    };
    let shown = dir.display().to_string();
    if !dir.is_dir() || !own(dir)? {
        let dotgit = dir.join(".git");
        let removed = if dotgit.is_dir() {
            std::fs::remove_dir_all(&dotgit)
        } else if dotgit.exists() {
            std::fs::remove_file(&dotgit)
        } else {
            Ok(())
        };
        removed.map_err(|e| Error::io(format!("removing {}", dotgit.display()), e))?;
        std::fs::create_dir_all(dir).map_err(|e| Error::io(format!("creating {shown}"), e))?;
        run(&["init", "-q"], format!("cannot initialize {shown}"))?;
        run(&["remote", "add", "origin", url], format!("cannot add the remote of {shown}"))?;
    }
    if !own(dir)? {
        return Err(die(format!("{shown} is not a git checkout of its own")));
    }
    if !git(dir, ["cat-file", "-e", &format!("{pin}^{{commit}}")])?.status.success() {
        fetch(
            &["fetch", "-q", "--depth", "1", "origin", pin],
            format!("cannot fetch solidity-lean {pin}"),
        )?;
    }
    run(
        &["checkout", "-q", "--force", "--detach", pin],
        format!("cannot check out solidity-lean {pin}"),
    )?;
    run(&["clean", "-q", "-fdx", "-e", ".lake"], format!("cannot clean {shown}"))?;
    fetch(
        &["submodule", "update", "-q", "--init", "--recursive"],
        format!("cannot update the submodules of {shown}"),
    )?;
    Ok(())
}

/// The problems of the submodules of the checkout `dir`, found recursively: a gitlink staged
/// other than HEAD's, or a populated submodule that is not a checkout of its own, not at its
/// commit or not clean. Git reads each submodule through this module's `git`, so its own
/// configuration is checked first, and is told to ignore submodules, so no command enters one
/// unchecked; an unpopulated submodule (a missing or empty directory) passes.
pub fn submodule_problems(dir: &Path) -> Result<Vec<String>> {
    let mut bad = Vec::new();
    submodules_into(dir, "", 0, &mut bad)?;
    Ok(bad)
}

/// How deep [`submodule_problems`] follows submodules of submodules.
const SUBMODULE_DEPTH: usize = 8;

/// [`submodule_problems`] of the checkout `dir`, shown as `shown` (its path in the outermost
/// checkout), at nesting `depth`.
fn submodules_into(dir: &Path, shown: &str, depth: usize, bad: &mut Vec<String>) -> Result<()> {
    let named = |p: &str| if shown.is_empty() { p.to_string() } else { format!("{shown}/{p}") };
    // MODE TYPE OID\tPATH\0
    let out = git(dir, ["ls-tree", "-r", "-z", "--full-tree", "HEAD"])?;
    let tree = out.status.success().then(|| tree_entries(&out.stdout));
    let Some(Ok(tree)) = tree else {
        let why = tree.and_then(Result::err).map(|e| format!(": {e}")).unwrap_or_default();
        bad.push(format!("cannot read the tree of {}{why}", named(".")));
        return Ok(());
    };
    // MODE OID STAGE\tPATH\0, every stage of every path.
    let out = git(dir, ["ls-files", "--stage", "-z"])?;
    let index = out.status.success().then(|| index_entries(&out.stdout));
    let Some(Ok(index)) = index else {
        let why = index.and_then(Result::err).map(|e| format!(": {e}")).unwrap_or_default();
        bad.push(format!("cannot read the index of {}{why}", named(".")));
        return Ok(());
    };
    let unmerged: BTreeSet<&str> =
        index.iter().filter(|e| e.stage != 0).map(|e| e.path.as_str()).collect();
    for p in &unmerged {
        bad.push(format!("unmerged in the index: {}", named(p)));
    }
    let head = gitlinks(&tree);
    let index = gitlinks(&index);
    for p in head.keys().chain(index.keys()).collect::<BTreeSet<_>>() {
        if unmerged.contains(p.as_str()) {
            continue;
        }
        if head.get(p) != index.get(p) {
            bad.push(format!("submodule staged other than HEAD: {}", named(p)));
        }
    }
    for (p, oid) in &head {
        let full = dir.join(p);
        let name = named(p);
        let Ok(meta) = std::fs::symlink_metadata(&full) else { continue };
        if !meta.is_dir() {
            bad.push(format!("submodule is not a directory: {name}"));
            continue;
        }
        let empty = std::fs::read_dir(&full)
            .map_err(|e| Error::io(format!("reading {}", full.display()), e))?
            .next()
            .is_none();
        if empty {
            continue;
        }
        if depth >= SUBMODULE_DEPTH {
            bad.push(format!("submodule nested too deep: {name}"));
            continue;
        }
        let out = git(&full, ["rev-parse", "--show-toplevel"])?;
        let top = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let own = out.status.success()
            && matches!((realpath(&top), realpath(&full)), (Ok(a), Ok(b)) if a == b);
        if !own {
            bad.push(format!("submodule is not a checkout of its own: {name}"));
            continue;
        }
        let out = git(&full, ["rev-parse", "HEAD"])?;
        if !out.status.success() || String::from_utf8_lossy(&out.stdout).trim() != oid {
            bad.push(format!("submodule not at its commit: {name}"));
            continue;
        }
        let out = git(
            &full,
            ["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=all"],
        )?;
        if !out.status.success() || !out.stdout.is_empty() {
            bad.push(format!("submodule not clean: {name}"));
            continue;
        }
        submodules_into(&full, &name, depth + 1, bad)?;
    }
    Ok(())
}

/// The gitlinks (mode 160000) of index or tree entries, by path, with their object names.
fn gitlinks(entries: &[Entry]) -> BTreeMap<String, String> {
    entries.iter().filter(|e| e.mode == "160000").map(|e| (e.path.clone(), e.oid.clone())).collect()
}

/// One record of `git ls-files --stage -z` or `git ls-tree -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Six octal digits.
    pub mode: String,
    /// The object name, 40 or 64 lowercase hex digits.
    pub oid: String,
    /// The merge stage, 0 to 3 (0 for a tree record and for a merged index entry).
    pub stage: u8,
    /// The path, UTF-8.
    pub path: String,
}

/// The records of `git ls-files --stage -z` (`MODE OID STAGE\tPATH\0`), every one parsed, or the
/// first that is not exactly that shape: a record the parser cannot represent fails the read,
/// never drops out of it.
pub fn index_entries(stdout: &[u8]) -> std::result::Result<Vec<Entry>, String> {
    z_records(stdout, |meta| match meta[..] {
        [mode, oid, stage] => {
            let stage = match stage {
                "0" => 0,
                "1" => 1,
                "2" => 2,
                "3" => 3,
                _ => return None,
            };
            Some((mode, oid, stage))
        }
        _ => None,
    })
}

/// The records of `git ls-tree -z` (`MODE TYPE OID\tPATH\0`), as [`index_entries`] parses the
/// index's.
pub fn tree_entries(stdout: &[u8]) -> std::result::Result<Vec<Entry>, String> {
    z_records(stdout, |meta| match meta[..] {
        [mode, "blob" | "tree" | "commit", oid] => Some((mode, oid, 0)),
        _ => None,
    })
}

/// NUL-terminated `META\tPATH` records whose space-separated `META` fields `fields` reads as a
/// mode, an object name and a stage.
fn z_records(
    stdout: &[u8],
    fields: impl for<'a> Fn(&[&'a str]) -> Option<(&'a str, &'a str, u8)>,
) -> std::result::Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    let Some(body) = stdout.strip_suffix(b"\0").or(stdout.is_empty().then_some(stdout)) else {
        return Err(format!("a record has no end: {:?}", String::from_utf8_lossy(stdout)));
    };
    if body.is_empty() {
        return Ok(out);
    }
    for rec in body.split(|&b| b == 0) {
        let shown = || format!("{:?}", String::from_utf8_lossy(rec));
        let rec_str = std::str::from_utf8(rec).map_err(|_| format!("not UTF-8: {}", shown()))?;
        let parsed = rec_str.split_once('\t').and_then(|(meta, path)| {
            let meta: Vec<&str> = meta.split(' ').collect();
            let (mode, oid, stage) = fields(&meta)?;
            let mode_ok = mode.len() == 6 && mode.bytes().all(|b| (b'0'..=b'7').contains(&b));
            let oid_ok = matches!(oid.len(), 40 | 64)
                && oid.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            (mode_ok && oid_ok && !path.is_empty()).then(|| Entry {
                mode: mode.to_string(),
                oid: oid.to_string(),
                stage,
                path: path.to_string(),
            })
        });
        out.push(parsed.ok_or_else(|| format!("a record git printed: {}", shown()))?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const NAME: &str = "meter_ca0b7786";
    const PIN_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pins").join(name);
        crate::util::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn sources<'a>(
        rev: &'a str,
        gen_sh: &'a str,
        manifest: &'a str,
        verify: &'a str,
    ) -> PinSources<'a> {
        static DIGESTS: std::sync::LazyLock<BTreeMap<String, solar_certify_schema::Sha256>> =
            std::sync::LazyLock::new(|| {
                [("a", 0xaa), ("b", 0xbb)]
                    .map(|(n, b)| (n.to_string(), solar_certify_schema::Sha256([b; 32])))
                    .into()
            });
        PinSources {
            solidity_lean_rev: rev,
            solar_verify_pin: Some(verify),
            toolchain_sha256: "953aa1e72283c07686567bb71eeb3fca202baafe2958a7e57987d3b8c4434c25\n",
            gen_sh,
            lean_toolchain: "leanprover/lean4:v4.35.0\n",
            lake_manifest: manifest,
            package_digests: &DIGESTS,
        }
    }

    #[test]
    fn generates_pins_from_their_sources() {
        let (gen_sh, manifest, verify) =
            (fixture("gen-solc.txt"), fixture("lake-manifest.json"), fixture("solar-verify.pin"));
        let rev = "0123456789abcdef0123456789abcdef01234567\n";
        let pins = generate(&sources(rev, &gen_sh, &manifest, &verify)).unwrap();
        snapbox::assert_data_eq!(
            write_pins(&pins).unwrap(),
            snapbox::str![[r#"
{
  "schema": "solar-certify",
  "version": "2.6",
  "kind": "pins",
  "body": {
    "packages": [
      {
        "name": "a",
        "rev": "1111111111111111111111111111111111111111",
        "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
      },
      {
        "name": "b",
        "rev": "2222222222222222222222222222222222222222",
        "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      }
    ],
    "solar_verify": {
      "about": "A spec exporter.",
      "commit": "3333333333333333333333333333333333333333",
      "sha256": "4444444444444444444444444444444444444444444444444444444444444444"
    },
    "solc": {
      "sha256": "fa8ac9a32d301ad023a36ee5a29f8e291fe3200c60244e43c142539e82a617f4",
      "version": "0.8.35"
    },
    "solidity_lean": {
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "repository": "https://github.com/paradigmxyz/solidity-lean.git"
    },
    "toolchain": {
      "digest": "953aa1e72283c07686567bb71eeb3fca202baafe2958a7e57987d3b8c4434c25",
      "name": "leanprover/lean4:v4.35.0"
    }
  }
}

"#]]
        );
    }

    #[test]
    fn refuses_bad_sources() {
        let (gen_sh, manifest, verify) =
            (fixture("gen-solc.txt"), fixture("lake-manifest.json"), fixture("solar-verify.pin"));
        let rev = "0123456789abcdef0123456789abcdef01234567";
        let err = |s: PinSources<'_>| generate(&s).unwrap_err().to_string();
        snapbox::assert_data_eq!(
            [
                err(sources("0123", &gen_sh, &manifest, &verify)),
                err(sources(rev, "solc_version=0.8.35\n", &manifest, &verify)),
                err(sources(
                    rev,
                    &gen_sh,
                    "{\"packages\": [{\"name\": \"x\", \"type\": \"git\"}]}",
                    &verify
                )),
                err(sources(rev, &gen_sh, &manifest, "{}")),
            ]
            .join("\n"),
            snapbox::str![[r#"
certify: error: tools/certify/solidity-lean.rev does not hold a full commit sha
scripts/refinement/gen.sh names no solc_sha256
lake-manifest.json: package x has no full rev
tools/certify/solar-verify.pin: no string commit
"#]]
        );
    }

    #[test]
    fn committed_pins_agree_with_their_sources() {
        let root = Path::new(PIN_ROOT);
        let pins = read_pins(&root.join(PINS_PATH)).unwrap();
        check_agrees(&pins, root).unwrap();
        let text = crate::util::read_to_string(&root.join(PINS_PATH)).unwrap();
        assert_eq!(write_pins(&pins).unwrap(), text, "pins.json is not in canonical form");
    }

    #[test]
    fn disagreeing_pins_are_named() {
        let root = Path::new(PIN_ROOT);
        let mut pins = read_pins(&root.join(PINS_PATH)).unwrap();
        pins.solidity_lean.commit = "0".repeat(40);
        let e = check_agrees(&pins, root).unwrap_err().to_string();
        assert!(e.starts_with("tools/certify/pins.json pins solidity-lean 0000"), "{e}");
    }

    /// Writes `tools/certify/pins.json` from a solidity-lean clone named by
    /// `CERTIFY_REGENERATE_PINS`: `cargo nextest run -p solar-certify --run-ignored only
    /// regenerate`.
    #[test]
    #[ignore = "writes tools/certify/pins.json from a solidity-lean clone"]
    fn regenerate_pins_json() {
        let Some(dir) = std::env::var_os("CERTIFY_REGENERATE_PINS") else {
            panic!("CERTIFY_REGENERATE_PINS names no solidity-lean clone");
        };
        let root = Path::new(PIN_ROOT);
        let pins = generate_from_checkout(root, Path::new(&dir)).unwrap();
        crate::util::write(&root.join(PINS_PATH), write_pins(&pins).unwrap()).unwrap();
    }

    #[test]
    fn values_that_are_not_utf8_count_as_set() {
        use std::os::unix::ffi::OsStringExt;
        let os = |k: &str, v: &[u8]| (OsString::from(k), OsString::from_vec(v.to_vec()));
        let env =
            Env::from_vars_os([os("GITHUB_ACTIONS", b"\xff"), os("CERTIFY_ALLOW_UNPINNED", b"1")]);
        assert!(env.is_ci());
        assert_eq!(
            refuse_hatches_in_ci(&env).unwrap_err().to_string(),
            "certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI"
        );
        let env =
            Env::from_vars_os([os("CI", b"tr\x75\xff"), os("CERTIFY_ALLOW_UNPINNED", b"\xff")]);
        assert!(!env.is_ci());
        assert!(!env.is_one("CERTIFY_ALLOW_UNPINNED"));
        assert!(env.get("CERTIFY_ALLOW_UNPINNED").is_some());
    }

    #[test]
    fn hatches_are_refused_in_ci() {
        let ci = |k: &str, v: &str| Env::new([(k, v), ("CERTIFY_ALLOW_FOREIGN_SOLAR", "1")]);
        let msg = |e: &Env| refuse_hatches_in_ci(e).err().map(|e| e.to_string());
        assert_eq!(
            msg(&ci("CI", "true")).as_deref(),
            Some("certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI")
        );
        assert_eq!(
            msg(&ci("GITHUB_ACTIONS", "1")).as_deref(),
            Some("certify: error: CERTIFY_ALLOW_FOREIGN_SOLAR is refused in CI")
        );
        assert_eq!(msg(&ci("CI", "1")), None);
        assert_eq!(msg(&Env::new([("CI", "true"), ("CERTIFY_ALLOW_UNPINNED", "")])), None);
    }

    // --- the stanza, as test_lakefile_inputs.py checks it ---

    const BASE: &[u8] = b"-- lakefile\nlean_lib Base where\n";

    fn st(name: &str, contract: &str) -> Vec<u8> {
        lakefile_lib(name, contract).unwrap().into_bytes()
    }

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn stanza_bytes() {
        snapbox::assert_data_eq!(
            lakefile_lib(NAME, "Meter").unwrap(),
            snapbox::str![[r#"

-- meter_ca0b7786: the stages of Certified/meter_ca0b7786/meter_ca0b7786.sol's Meter and their kernel proofs, which
-- solar's scripts/certify writes.
lean_lib «meter_ca0b7786» where
  srcDir := "Certified"
  roots := #[`meter_ca0b7786.Proofs]
  globs := #[.submodules `meter_ca0b7786]

"#]]
        );
    }

    #[test]
    fn malicious_names_are_refused_before_rendering() {
        let mut refused = Vec::new();
        for n in [
            "a_0000abcd\nlean_lib x",
            "a\"_0000abcd",
            "a'_0000abcd",
            "a«_0000abcd",
            "a»_0000abcd",
            "a/b_0000abcd",
            "../a_0000abcd",
            "a.._0000abcd",
            "A_0000abcd",
            "a_0000abc",
            "a-b_0000abcd",
            "",
        ] {
            refused.push(lakefile_lib(n, "C").unwrap_err().to_string());
            assert!(lakefile_problem(BASE, &cat(&[BASE, b"x"]), n, None).is_some());
        }
        snapbox::assert_data_eq!(
            refused.join("\n"),
            snapbox::str![[r#"
'a_0000abcd/nlean_lib x' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a"_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
"a'_0000abcd" is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a«_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a»_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a/b_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'../a_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a.._0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'A_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a_0000abc' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'a-b_0000abcd' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
"#]]
        );
    }

    #[test]
    fn malicious_contracts_are_refused() {
        let refused: Vec<String> = ["C\nx", "C\"", "C«", "C/D", "C.D", "1C", ""]
            .iter()
            .map(|c| lakefile_lib(NAME, c).unwrap_err().to_string())
            .collect();
        snapbox::assert_data_eq!(
            refused.join("\n"),
            snapbox::str![[r#"
'C/nx' is not a Solidity contract name
'C"' is not a Solidity contract name
'C«' is not a Solidity contract name
'C/D' is not a Solidity contract name
'C.D' is not a Solidity contract name
'1C' is not a Solidity contract name
'' is not a Solidity contract name
"#]]
        );
    }

    #[test]
    fn inputs_dir_must_be_certified_name() {
        assert_eq!(name_of(&format!("Certified/{NAME}")), Some(NAME));
        for d in [
            format!("Certified/{NAME}/x"),
            "Certified/../x_0000abcd".into(),
            format!("Other/{NAME}"),
            "Certified/foo".into(),
        ] {
            assert_eq!(name_of(&d), None, "{d}");
        }
        for n in ["meter_ca0b7786", "flag_4ce5cf9a", "c_1_0000abcd", "c_ab12cd34"] {
            assert!(is_run_name(n), "{n}");
        }
    }

    #[test]
    fn the_lakefile_rule() {
        let s = st(NAME, "Meter");
        assert_eq!(lakefile_problem(BASE, &cat(&[BASE, &s]), NAME, None), None);
        assert_eq!(lakefile_problem(BASE, &cat(&[BASE, &s]), NAME, Some("Meter")), None);
        assert_eq!(lakefile_problem(BASE, BASE, NAME, None), None);
        let based = String::from_utf8_lossy(BASE).replace("Base", "Based").into_bytes();
        let srcdir = String::from_utf8_lossy(&s).replace("srcDir", "srcdir").into_bytes();
        let declared = cat(&[BASE, &s]);
        let cases: Vec<Option<String>> = vec![
            lakefile_problem(BASE, &cat(&[BASE, &srcdir]), NAME, None),
            lakefile_problem(BASE, &cat(&[&based, &s]), NAME, None),
            lakefile_problem(BASE, &cat(&[BASE, &st("zz_0000abcd", "Meter")]), NAME, None),
            lakefile_problem(&declared, &cat(&[&declared, &s]), NAME, None),
            lakefile_problem(BASE, &cat(&[BASE, &s, &s]), NAME, None),
            lakefile_problem(BASE, &cat(&[BASE, &s, b"\n"]), NAME, None),
            lakefile_problem(BASE, &cat(&[BASE, &st(NAME, "Other")]), NAME, Some("Meter")),
            lakefile_problem(BASE, &cat(&[BASE, &s]), "other_0000abcd", None),
            lakefile_problem(b"\xff", b"\xff\n", NAME, None),
        ];
        let lines: Vec<String> = cases.into_iter().map(|c| c.unwrap_or_default()).collect();
        snapbox::assert_data_eq!(
            lines.join("\n"),
            snapbox::str![[r#"
what it appends is not the library stanza for meter_ca0b7786
it edits the base's lakefile.lean, not only appends to it
what it appends is not the library stanza for meter_ca0b7786
the base's lakefile already declares lean_lib meter_ca0b7786
what it appends is not the library stanza for meter_ca0b7786
what it appends is not the library stanza for meter_ca0b7786
the stanza names contract 'Other', not 'Meter'
what it appends is not the library stanza for other_0000abcd
the base's lakefile.lean is not UTF-8
"#]]
        );
    }

    #[test]
    fn declared_libraries() {
        assert_eq!(py_repr("a\nb\\'"), r#""a\nb\\'""#);
        assert_eq!(py_repr("a'\""), r#"'a\'"'"#);
        assert!(lean_lib_declared("x\nlean_lib «a_0000abcd» where\n", "a_0000abcd"));
        assert!(lean_lib_declared("lean_lib a_0000abcd", "a_0000abcd"));
        assert!(!lean_lib_declared("lean_lib a_0000abcdx where", "a_0000abcd"));
        assert!(!lean_lib_declared(" lean_lib a_0000abcd", "a_0000abcd"));
    }

    // --- the checkout, as checkout_pin_test.sh checks it ---

    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        pin: String,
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

    fn commit(repo: &Path, msg: &str) -> String {
        g(repo, &["add", "-A"]);
        g(repo, &["commit", "-q", "--allow-empty", "-m", msg]);
        g(repo, &["rev-parse", "HEAD"])
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("root");
            let repo = tmp.path().join("sl");
            std::fs::create_dir_all(&repo).unwrap();
            g(&repo, &["init", "-q"]);
            put(&repo.join("lakefile.lean"), &cat(&[b"base\n", &st("dd_0000abcd", "C")]));
            put(&repo.join("Certified/bar/A.lean"), b"a\n");
            put(&repo.join(".gitignore"), b"*.olean\n");
            let pin = commit(&repo, "base");
            put(&root.join(REV_PATH), format!("{pin}\n").as_bytes());
            let repo = realpath(repo).unwrap();
            Self { _tmp: tmp, root, repo, pin }
        }

        fn env(&self) -> Env {
            Env::new([
                ("SOLIDITY_LEAN_DIR", self.repo.to_str().unwrap()),
                ("CERTIFY_PIN_BASE", self.pin.as_str()),
            ])
        }

        fn run(&self, env: &Env) -> std::result::Result<Checkout, String> {
            checkout(&self.root, Some("Certified/foo_0000abcd"), env).map_err(|e| e.to_string())
        }

        fn refused(&self, env: &Env) -> String {
            let e = self.run(env).unwrap_err();
            e.replace(&self.pin, "<pin>").replace(self.repo.to_str().unwrap(), "<repo>")
        }

        fn reset(&self) {
            g(&self.repo, &["reset", "-q", "--hard", &self.pin]);
            g(&self.repo, &["clean", "-q", "-fdx"]);
        }
    }

    #[test]
    fn the_pin_and_one_inputs_commit_are_accepted() {
        let f = Fixture::new();
        let c = f.run(&f.env()).unwrap();
        assert_eq!(
            (c.kind, c.head.as_str(), c.dir.as_path()),
            (CheckoutKind::Pinned, f.pin.as_str(), f.repo.as_path())
        );
        put(&f.repo.join("Certified/foo_0000abcd/foo_0000abcd.sol"), b"x\n");
        let inputs = commit(&f.repo, "inputs");
        let c = f.run(&f.env()).unwrap();
        let tree = g(&f.repo, &["rev-parse", "HEAD^{tree}"]);
        assert_eq!(c.kind, CheckoutKind::Inputs { tree: tree.clone() });
        assert_eq!(
            c.notes,
            [format!(
                "certify: solidity-lean {} + inputs {inputs} (tree {tree}, Certified/foo_0000abcd only)",
                f.pin
            )]
        );
        assert_eq!(
            c.provenance_line("Certified/foo_0000abcd").unwrap(),
            format!(
                "provenance: solidity-lean {} + inputs {inputs} (tree {tree}, Certified/foo_0000abcd only)",
                f.pin
            )
        );
        assert_eq!(c.caveat(), None);
        // The driver's stanza appended to the lakefile is the one change allowed outside.
        let mut lakefile = crate::util::read(&f.repo.join("lakefile.lean")).unwrap();
        lakefile.extend(st("foo_0000abcd", "Foo"));
        put(&f.repo.join("lakefile.lean"), &lakefile);
        g(&f.repo, &["commit", "-q", "--amend", "-a", "-m", "inputs"]);
        assert!(matches!(f.run(&f.env()).unwrap().kind, CheckoutKind::Inputs { .. }));
    }

    #[test]
    fn bad_inputs_commits_are_refused() {
        let f = Fixture::new();
        let mut out = Vec::new();
        let inputs = |f: &Fixture, files: &[(&str, &[u8])]| {
            f.reset();
            for (p, t) in files {
                put(&f.repo.join(p), t);
            }
            commit(&f.repo, "inputs")
        };
        let sol = "Certified/foo_0000abcd/foo_0000abcd.sol";
        inputs(&f, &[(sol, b"x\n")]);
        put(&f.repo.join(sol), b"dirty\n");
        out.push(f.refused(&f.env()));
        g(&f.repo, &["checkout", "-q", "--", sol]);
        put(&f.repo.join("Certified/foo_0000abcd/untracked.lean"), b"new\n");
        out.push(f.refused(&f.env()));
        for files in [
            &[(sol, b"x\n" as &[u8]), ("lakefile.lean", b"y\n")][..],
            &[(sol, b"x\n"), ("Certified/bar/A.lean", b"b\n")],
            &[(sol, b"x\n"), ("Certified/foo_0000abcdx.lean", b"x\n")],
            &[(sol, b"x\n"), ("Certified/foo_0000abcd/Foo.olean", b"o\n")],
        ] {
            let head = inputs(&f, files);
            out.push(f.refused(&f.env()).replace(&head, "<head>"));
        }
        let head = inputs(&f, &[(sol, b"x\n")]);
        put(&f.repo.join("Certified/foo_0000abcd/b"), b"2\n");
        let two = commit(&f.repo, "two");
        out.push(f.refused(&f.env()).replace(&head, "<head>").replace(&two, "<two>"));
        let mut env = f.env();
        env.set("CERTIFY_PIN_BASE", "0".repeat(40));
        out.push(f.refused(&env));
        let mut env = f.env();
        env.set("CERTIFY_ALLOW_UNPINNED", "1");
        out.push(f.refused(&env));
        env.set("CI", "true");
        out.push(f.refused(&env));
        out.push(f.refused(&Env::new([("CERTIFY_PIN_BASE", f.pin.as_str())])));
        let unpinned = Env::new([("SOLIDITY_LEAN_DIR", f.repo.to_str().unwrap())]);
        out.push(f.refused(&unpinned).replace(&two, "<two>"));
        snapbox::assert_data_eq!(
            out.join("\n"),
            snapbox::str![[r#"
certify: error: the solidity-lean checkout <repo> is not clean: M Certified/foo_0000abcd/foo_0000abcd.sol;
certify: error: the solidity-lean checkout <repo> is not clean: ?? Certified/foo_0000abcd/untracked.lean;
certify: error: the inputs commit <head> touches paths outside Certified/foo_0000abcd/: lakefile.lean (it edits the base's lakefile.lean, not only appends to it)
certify: error: the inputs commit <head> touches paths outside Certified/foo_0000abcd/: Certified/bar/A.lean 
certify: error: the inputs commit <head> touches paths outside Certified/foo_0000abcd/: Certified/foo_0000abcdx.lean 
certify: error: the inputs commit <head> leaves out files git ignores under Certified/foo_0000abcd/: Certified/foo_0000abcd/Foo.olean 
certify: error: solidity-lean HEAD <two> has parent <head>, not the pin <pin>: the inputs must be one commit on the pin
certify: error: CERTIFY_PIN_BASE 0000000000000000000000000000000000000000 is not the pin <pin> of tools/certify/solidity-lean.rev
certify: error: CERTIFY_ALLOW_UNPINNED is refused with CERTIFY_PIN_BASE
certify: error: CERTIFY_ALLOW_UNPINNED is refused in CI
certify: error: CERTIFY_PIN_BASE needs SOLIDITY_LEAN_DIR
certify: error: <repo> is at <two>, not the pinned <pin> (CERTIFY_ALLOW_UNPINNED=1 accepts it)
"#]]
        );
        let mut hatch = unpinned;
        hatch.set("CERTIFY_ALLOW_UNPINNED", "1");
        let c = f.run(&hatch).unwrap();
        assert_eq!(c.kind, CheckoutKind::Unpinned);
        assert_eq!(
            c.caveat().unwrap(),
            format!("solidity-lean at {two}, not the pinned {}", f.pin)
        );
    }

    #[test]
    fn the_owned_checkout_fetches_the_pin() {
        let f = Fixture::new();
        let dir = f.root.join(OWNED_CHECKOUT);
        owned_checkout(&dir, &f.pin, f.repo.to_str().unwrap()).unwrap();
        assert_eq!(g(&dir, &["rev-parse", "HEAD"]), f.pin);
        put(&dir.join("stray"), b"x");
        put(&dir.join(".lake/keep"), b"x");
        owned_checkout(&dir, &f.pin, f.repo.to_str().unwrap()).unwrap();
        assert!(!dir.join("stray").exists());
        assert!(dir.join(".lake/keep").exists());
    }

    // --- git ---

    /// The files under `dir`, recursively.
    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() { out.extend(files_under(&p)) } else { out.push(p) }
        }
        out.sort();
        out
    }

    #[test]
    fn fetches_no_missing_object() {
        let tmp = tempfile::tempdir().unwrap();
        let up = tmp.path().join("up");
        std::fs::create_dir_all(&up).unwrap();
        g(&up, &["init", "-q"]);
        g(&up, &["config", "uploadpack.allowFilter", "true"]);
        put(&up.join("a.txt"), b"only upstream has this blob\n");
        commit(&up, "base");
        let blob = g(&up, &["rev-parse", "HEAD:a.txt"]);
        let clone = tmp.path().join("clone");
        let url = format!("file://{}", up.display());
        g(tmp.path(), &["clone", "-q", "--no-checkout", "--filter=blob:none", &url, "clone"]);
        let objects = files_under(&clone.join(".git/objects"));

        // A partial clone is refused before git runs.
        let err = git(&clone, ["cat-file", "-p", &blob]).unwrap_err().to_string();
        assert!(err.contains("remote.origin.promisor"), "{err}");
        // Were it not, git still has no transport to fetch the blob with.
        let out = git_command(&clone).unwrap().args(["cat-file", "-p", &blob]).output().unwrap();
        assert!(!out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        assert_eq!(files_under(&clone.join(".git/objects")), objects);
    }

    #[test]
    fn runs_no_filter() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        g(&repo, &["init", "-q"]);
        let marker = tmp.path().join("ran");
        g(&repo, &["config", "filter.x.clean", &format!("touch {}; cat", marker.display())]);
        put(&repo.join(".gitattributes"), b"* filter=x\n");
        put(&repo.join("a.txt"), b"a\n");
        let err = git(&repo, ["hash-object", "a.txt"]).unwrap_err().to_string();
        assert!(err.contains("filter.x.clean"), "{err}");
        assert!(!marker.exists());
    }

    #[test]
    fn submodules_are_read_through_their_own_check() {
        let f = Fixture::new();
        let sub = f.repo.join("Certified/foo_0000abcd/sub");
        std::fs::create_dir_all(&sub).unwrap();
        g(&sub, &["init", "-q"]);
        put(&sub.join("a.txt"), b"a\n");
        let first = commit(&sub, "a");
        put(&f.repo.join("Certified/foo_0000abcd/foo_0000abcd.sol"), b"x\n");
        commit(&f.repo, "inputs");
        assert!(matches!(f.run(&f.env()).unwrap().kind, CheckoutKind::Inputs { .. }));
        let mut out = Vec::new();
        // A filter of the submodule's own: the outer status never enters it, and the check of
        // the submodule refuses it before git reads a file.
        let marker = f.repo.parent().unwrap().join("ran");
        g(&sub, &["config", "filter.x.clean", &format!("touch {}; cat", marker.display())]);
        put(&sub.join(".git/info/attributes"), b"* filter=x\n");
        put(&sub.join("a.txt"), b"b\n");
        out.push(f.refused(&f.env()));
        assert!(!marker.exists());
        g(&sub, &["config", "--unset", "filter.x.clean"]);
        out.push(f.refused(&f.env()));
        g(&sub, &["checkout", "-q", "--", "a.txt"]);
        put(&sub.join("b.txt"), b"b\n");
        commit(&sub, "b");
        out.push(f.refused(&f.env()));
        let second = g(&sub, &["rev-parse", "HEAD"]);
        g(&sub, &["reset", "-q", "--hard", &first]);
        let link = format!("160000,{second},Certified/foo_0000abcd/sub");
        g(&f.repo, &["update-index", "--cacheinfo", &link]);
        out.push(f.refused(&f.env()));
        g(&f.repo, &["reset", "-q"]);
        std::fs::rename(sub.join(".git"), f.repo.parent().unwrap().join("subgit")).unwrap();
        out.push(f.refused(&f.env()));
        std::fs::remove_dir_all(&sub).unwrap();
        std::fs::create_dir(&sub).unwrap();
        assert!(matches!(f.run(&f.env()).unwrap().kind, CheckoutKind::Inputs { .. }));
        let root = f.repo.parent().unwrap().to_str().unwrap().to_string();
        let out: Vec<String> = out.iter().map(|e| e.replace(&root, "<tmp>")).collect();
        let sub = "Certified/foo_0000abcd/sub";
        let unclean = "certify: error: the solidity-lean checkout <repo> is not clean";
        assert_eq!(
            out,
            [
                format!(
                    "certify: error: the git repository at <repo>/{sub} sets filter.x.clean: git would fetch or run a command reading it"
                ),
                format!("{unclean}: submodule not clean: {sub};"),
                format!("{unclean}: submodule not at its commit: {sub};"),
                format!("{unclean}: submodule staged other than HEAD: {sub};"),
                format!("{unclean}: submodule is not a checkout of its own: {sub};"),
            ]
        );
    }

    #[test]
    fn refuses_an_unmerged_submodule() {
        let f = Fixture::new();
        let sub = f.repo.join("Certified/foo_0000abcd/sub");
        std::fs::create_dir_all(&sub).unwrap();
        g(&sub, &["init", "-q"]);
        put(&sub.join("a.txt"), b"a\n");
        let first = commit(&sub, "a");
        put(&sub.join("b.txt"), b"b\n");
        let second = commit(&sub, "b");
        g(&sub, &["reset", "-q", "--hard", &first]);
        put(&f.repo.join("Certified/foo_0000abcd/foo_0000abcd.sol"), b"x\n");
        commit(&f.repo, "inputs");
        assert!(matches!(f.run(&f.env()).unwrap().kind, CheckoutKind::Inputs { .. }));
        // A conflicted gitlink whose last stage is HEAD's: stages 1 and 2 at another commit, 3 at
        // HEAD's, as a merge leaves it (`UU` in `git status`).
        let path = "Certified/foo_0000abcd/sub";
        let info = format!(
            "0 {zero}\t{path}\n160000 {second} 1\t{path}\n160000 {second} 2\t{path}\n160000 {first} 3\t{path}\n",
            zero = "0".repeat(40)
        );
        let mut child = Command::new("git")
            .arg("-C")
            .arg(&f.repo)
            .args(["update-index", "--index-info"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write as _;
        child.stdin.take().unwrap().write_all(info.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
        let staged = g(&f.repo, &["ls-files", "-s", "--", path]);
        assert_eq!(staged.lines().count(), 3, "{staged}");
        // The status the inputs check reads shows it; the receipt of a checkout's submodules
        // must too, whatever stage comes last.
        assert!(f.refused(&f.env()).contains(&format!("UU {path}")));
        assert_eq!(
            submodule_problems(&f.repo).unwrap(),
            [format!("unmerged in the index: {path}")]
        );
    }

    #[test]
    fn index_and_tree_records_fail_closed() {
        let oid = "a".repeat(40);
        let ok = format!("160000 {oid} 0\tsub\0100644 {oid} 0\tf\0");
        let entries = index_entries(ok.as_bytes()).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].mode.as_str(), entries[0].stage), ("160000", 0));
        for bad in [
            format!("160000 {oid}\tsub\0"),
            format!("160000 {oid} 4\tsub\0"),
            format!("16000 {oid} 0\tsub\0"),
            format!("160000 {} 0\tsub\0", "g".repeat(40)),
            format!("160000 {oid} 0 sub\0"),
            format!("160000 {oid} 0\t\0"),
            "160000 x".to_string(),
        ] {
            assert!(index_entries(bad.as_bytes()).is_err(), "{bad:?}");
        }
        let mut bytes = format!("160000 {oid} 0\t").into_bytes();
        bytes.extend_from_slice(b"\xff\0");
        assert!(index_entries(&bytes).is_err(), "a path that is not UTF-8");
        let tree = format!("160000 commit {oid}\tsub\0100644 blob {oid}\tf\0");
        assert_eq!(tree_entries(tree.as_bytes()).unwrap().len(), 2);
        assert!(tree_entries(format!("160000 commit {oid} 0\tsub\0").as_bytes()).is_err());
        assert!(tree_entries(format!("160000 {oid}\tsub\0").as_bytes()).is_err());
    }

    #[test]
    fn names_what_starts_something() {
        for key in [
            "extensions.partialClone",
            "remote.origin.promisor",
            "remote.a.b.partialclonefilter",
            "filter.lfs.process",
            "filter.X.Smudge",
            "diff.pdf.textconv",
            "diff.ext.command",
            "diff.external",
        ] {
            assert!(starts_something(key), "{key}");
        }
        for key in [
            "core.bare",
            "remote.origin.url",
            "filter.clean",
            "diff.renames",
            "extensions.objectformat",
        ] {
            assert!(!starts_something(key), "{key}");
        }
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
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

    /// A manifest blob replaced in the object store under its own ID, naming another revision of
    /// a package whose checkout is at that revision, is refused: the pin writer reads every
    /// source through verified objects.
    #[test]
    fn a_substituted_manifest_blob_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let top = realpath(tmp.path()).unwrap();
        let (root, lean, dep) = (top.join("solar"), top.join("lean"), top.join("dep"));
        for d in [&lean, &dep] {
            std::fs::create_dir_all(d).unwrap();
            sh(d, &["init", "-q"]);
        }
        crate::util::write(&dep.join("a"), "1\n").unwrap();
        sh(&dep, &["add", "-A"]);
        sh(&dep, &["commit", "-q", "-m", "1"]);
        let first = sh(&dep, &["rev-parse", "HEAD"]);
        crate::util::write(&dep.join("a"), "2\n").unwrap();
        sh(&dep, &["commit", "-q", "-am", "2"]);
        let second = sh(&dep, &["rev-parse", "HEAD"]);
        let manifest = |rev: &str| {
            format!(
                r#"{{"version": "1.1.0", "packagesDir": ".lake/packages", "packages": [{{"name": "dep", "type": "git", "url": "x", "rev": "{rev}"}}]}}"#
            )
        };
        crate::util::write(&lean.join("scripts/refinement/gen.sh"), fixture("gen-solc.txt"))
            .unwrap();
        crate::util::write(&lean.join("lean-toolchain"), "leanprover/lean4:v4.35.0\n").unwrap();
        crate::util::write(&lean.join("lake-manifest.json"), manifest(&first)).unwrap();
        crate::util::write(&lean.join(".gitignore"), ".lake/\n").unwrap();
        sh(&lean, &["add", "-A"]);
        sh(&lean, &["commit", "-q", "-m", "pin"]);
        let pin = sh(&lean, &["rev-parse", "HEAD"]);
        let packages = lean.join(".lake/packages");
        std::fs::create_dir_all(&packages).unwrap();
        sh(&packages, &["clone", "-q", dep.to_str().unwrap(), "dep"]);
        crate::util::write(&root.join(REV_PATH), format!("{pin}\n")).unwrap();
        crate::util::write(
            &root.join(TOOLCHAIN_SHA256_PATH),
            "953aa1e72283c07686567bb71eeb3fca202baafe2958a7e57987d3b8c4434c25\n",
        )
        .unwrap();
        // The honest manifest names the first revision, which the checkout is not at.
        assert!(generate_from_checkout(&root, &lean).is_err());
        // The second revision's manifest, stored as the first's blob.
        let honest = sh(&lean, &["rev-parse", &format!("{pin}:lake-manifest.json")]);
        crate::util::write(&lean.join("forged.json"), manifest(&second)).unwrap();
        let forged = sh(&lean, &["hash-object", "-w", "forged.json"]);
        let object = |id: &str| lean.join(".git/objects").join(&id[..2]).join(&id[2..]);
        std::fs::remove_file(object(&honest)).unwrap();
        std::fs::copy(object(&forged), object(&honest)).unwrap();
        std::fs::remove_file(lean.join("forged.json")).unwrap();
        let shown = sh(&lean, &["show", &format!("{pin}:lake-manifest.json")]);
        assert!(shown.contains(&second), "git show reads the substituted blob");
        let e = generate_from_checkout(&root, &lean).unwrap_err().to_string();
        assert!(e.contains(&format!("the object stored as {honest}")), "{e}");
    }
}
