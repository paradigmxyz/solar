//! A run's inputs and outputs: the checks of its arguments and solar options, the compile and the
//! export, the checks that bind the exported documents to the source and the bytecode, the
//! [`CertifyRequest`] Lean reads, and the record, verdict and receipt manifest the run leaves.
//!
//! Ports `scripts/certify`'s step 3 and the end of a run, and `tools/certify/inputs.sh`'s checks,
//! with their messages. Every refusal is an [`Error::Refused`] whose message the binary prints
//! after `certify: error: `.

use crate::{
    Error, Result,
    closure::Closure,
    util::{self, HeldDir, HeldExe, sha256},
};
use solar_certify_schema::{
    Body, Hex, Int, Kind, Sha256,
    creation::{self, CreationCode},
    lean::{LeanReport, ReplayReceipt, TheoremStatus},
    manifest::{SourceFile, StageManifest},
    request::{CertifyRequest, DocumentRef, LeanOptions, Tier},
    run::{Admission, Code, Hashes, Record, RunManifest, Status, Verdict},
};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Path, PathBuf},
};

/// The solar options of a run that sets none.
pub const DEFAULT_OPTIONS: &[&str] = &["-Ogas", "--evm-version", "osaka"];

/// The `maxHeartbeats` of a run without a `heartbeats` file.
pub const DEFAULT_HEARTBEATS: u64 = 2_000_000;

/// The axioms a proof may use, sorted: solidity-lean's `allowedAxiomNames` (its
/// `Certify/Audit/Common.lean`). Fixed here, never read from an input: a replay must allow
/// exactly these, and every axiom a report or replay names must be one of them.
pub const ALLOWED_AXIOMS: [&str; 3] = ["Classical.choice", "Quot.sound", "propext"];

/// The options the driver sets itself, which a run may not, alone or as `FLAG=VALUE`.
const DRIVER_OPTIONS: &[&str] =
    &["--emit", "-Zemit-lean-stages", "-Zemit-certify-facts", "--out-dir"];

/// The words the driver sets itself, which a run may not, only alone.
const DRIVER_WORDS: &[&str] = &["-o", "-", "--stdin"];

/// Quotes a word as bash's `printf %q` does, for messages that name a malformed option.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in s.chars() {
            match c {
                '\t' => out.push_str("\\t"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\x1b' => out.push_str("\\E"),
                '\'' => out.push_str("\\'"),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => {
                    let _ = write!(out, "\\{:03o}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() && !(c.is_ascii_alphanumeric() || "_./:=@%+,-^".contains(c)) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `check_options WHAT OPTION...`: at least one option, each one word of visible characters, none
/// of those the driver sets itself, and no word that is neither a flag nor the value of the flag
/// before it (such as a second source file).
pub fn check_options(what: &str, options: &[String]) -> Result<()> {
    if options.is_empty() {
        return Err(Error::refused(format!(
            "{what}: no solar options (the defaults are -Ogas --evm-version osaka)"
        )));
    }
    let mut prev: Option<&str> = None;
    for o in options {
        if o.is_empty() || !o.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::refused(format!(
                "{what}: '{}' is not one word of visible characters",
                shell_quote(o)
            )));
        }
        let flag = o.split_once('=').map_or(o.as_str(), |(f, _)| f);
        if DRIVER_OPTIONS.contains(&flag) || DRIVER_WORDS.contains(&o.as_str()) {
            return Err(Error::refused(format!(
                "{what}: {o} is set by the driver, not an option of the run"
            )));
        }
        if o.starts_with('-') {
            prev = Some(o);
        } else {
            if prev.is_none_or(|p| p.contains('=')) {
                return Err(Error::refused(format!(
                    "{what}: {o} is neither a flag nor the value of one"
                )));
            }
            if [".sol", ".yul", ".json"].iter().any(|e| o.ends_with(e)) || o.contains('/') {
                return Err(Error::refused(format!(
                    "{what}: {o} names a file, not an option value"
                )));
            }
            prev = None;
        }
    }
    Ok(())
}

/// `check_number WHAT VALUE`: a decimal number.
pub fn check_number(what: &str, value: &str) -> Result<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::refused(format!("{what} is not a number: '{}'", shell_quote(value))));
    }
    value.parse().map_err(|_| Error::refused(format!("{what} is too large: {value}")))
}

/// `check_hex WHAT VALUE`: bytecode as solar prints it, a non-empty, even-length run of lowercase
/// hex digits.
pub fn check_hex(what: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(Error::refused(format!("{what} is empty")));
    }
    let hex = value.len().is_multiple_of(2)
        && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex {
        let head: String = value.chars().take(80).collect();
        return Err(Error::refused(format!("{what} is not hex bytes: '{head}'")));
    }
    Ok(())
}

/// A run's name: lowercase letters, digits and `_`, starting with a letter and ending with `_` and
/// 8 hex digits, the one rule the library stanza and the inputs commits read too
/// ([`crate::pins::check_name`]). The run's Lean library, modules and export namespace are named
/// after it, so the suffix keeps them apart from every other run's and committed export's.
pub fn check_name(name: &str) -> Result<()> {
    crate::pins::check_name(name).map_err(Error::refused)
}

/// A contract name: an identifier.
pub fn check_contract(contract: &str) -> Result<()> {
    let mut bytes = contract.bytes();
    let ok = bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(Error::refused(format!("the contract {contract} is not an identifier")))
    }
}

/// The default name of a run of `file` (`tools/certify/generic.py`'s `run_name`): its stem
/// lowered, every character but `a-z`, `0-9` and `_` as `_`, without leading or trailing `_`
/// (`c` when nothing is left, `c_` before one that does not start with a letter), then `_` and
/// the first 8 hex digits of the SHA-256 of its text with universal newlines.
pub fn default_name(file: &Path) -> Result<String> {
    let bytes = util::read(file)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::refused(format!("{} is not UTF-8 text", file.display())))?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let digest = sha256(text.as_bytes()).to_string();
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!("{}_{}", name_base(&stem), &digest[..8]))
}

/// The default name of a run of a frozen closure: its entry's stem as [`default_name`] reads it,
/// then `_` and the first 8 hex digits of the closure's digest.
pub fn default_closure_name(entry: &str, closure: &Sha256) -> String {
    let stem = Path::new(entry).file_stem().map(|s| s.to_string_lossy().into_owned());
    format!("{}_{}", name_base(&stem.unwrap_or_default()), &closure.to_string()[..8])
}

/// A file stem as a run's name starts: lowered, every character but `a-z`, `0-9` and `_` as `_`,
/// without leading or trailing `_` (`c` when nothing is left, `c_` before one that does not start
/// with a letter).
fn name_base(stem: &str) -> String {
    let base: String = stem
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' })
        .collect();
    let base = base.trim_matches('_');
    match base.chars().next() {
        None => "c".to_string(),
        Some(c) if !c.is_ascii_lowercase() => format!("c_{base}"),
        Some(_) => base.to_string(),
    }
}

/// The capitalized form of a name (`my_token` -> `MyToken`), as the run's Lean namespace uses it.
pub fn capitalize(name: &str) -> String {
    name.split('_')
        .map(|p| {
            let mut cs = p.chars();
            cs.next().map(|c| c.to_uppercase().chain(cs).collect::<String>()).unwrap_or_default()
        })
        .collect()
}

/// The contracts of solar's `--emit=bin-runtime` JSON that have runtime code, by name.
pub fn contracts_with_runtime(source: &str, json: &str) -> Result<Vec<String>> {
    let out: serde_json::Value = serde_json::from_str(json).map_err(|_| {
        Error::refused(format!("cannot read solar's output for {source} as its JSON"))
    })?;
    let Some(contracts) = out.get("contracts").and_then(|c| c.as_object()) else {
        return Ok(Vec::new());
    };
    Ok(contracts
        .iter()
        .filter(|(_, v)| {
            v.get("bin-runtime").and_then(|b| b.as_str()).is_some_and(|s| !s.is_empty())
        })
        .filter_map(|(k, _)| k.rsplit_once(':').map(|(_, c)| c.to_string()))
        .collect())
}

/// The contracts of solar's `--emit=bin-runtime` JSON declared in `source` that have runtime
/// code, by name: a closure's default contract is its entry's one, not one it imports.
pub fn contracts_with_runtime_in(source: &str, json: &str) -> Result<Vec<String>> {
    let out: serde_json::Value = serde_json::from_str(json).map_err(|_| {
        Error::refused(format!("cannot read solar's output for {source} as its JSON"))
    })?;
    let Some(contracts) = out.get("contracts").and_then(|c| c.as_object()) else {
        return Ok(Vec::new());
    };
    Ok(contracts
        .iter()
        .filter(|(_, v)| {
            v.get("bin-runtime").and_then(|b| b.as_str()).is_some_and(|s| !s.is_empty())
        })
        .filter_map(|(k, _)| {
            k.rsplit_once(':').filter(|(f, _)| *f == source).map(|(_, c)| c.to_string())
        })
        .collect())
}

/// The key (`SOURCE:CONTRACT`) of `contract` in solar's `--emit=bin-runtime` JSON for a closure
/// whose entry is `source`, which must declare it: the pinned checker certifies only a contract
/// the entry declares (`Joined.select` in solidity-lean's `Certify/Frontend/Closure.lean`), so a
/// contract only an imported file declares is refused before any request is staged. A name
/// several contracts of the closure share is refused, naming them: the facts exporter writes
/// documents for none of them, and a run names its contract's documents by name.
pub fn closure_key(source: &str, json: &str, contract: &str) -> Result<String> {
    let out: serde_json::Value = serde_json::from_str(json).map_err(|_| {
        Error::refused(format!("cannot read solar's output for {source} as its JSON"))
    })?;
    let keys: Vec<&String> = out
        .get("contracts")
        .and_then(|c| c.as_object())
        .into_iter()
        .flat_map(|c| c.keys())
        .filter(|k| k.rsplit_once(':').is_some_and(|(_, c)| c == contract))
        .collect();
    match keys.as_slice() {
        [] => Ok(format!("{source}:{contract}")),
        [key] => match key.rsplit_once(':') {
            Some((file, _)) if file == source => Ok(key.to_string()),
            declared => Err(Error::refused(format!(
                "--closure: {contract} is not a contract the entry {source} declares ({} declares it)",
                declared.map_or(key.as_str(), |(file, _)| file)
            ))),
        },
        several => {
            let files: Vec<&str> =
                several.iter().filter_map(|k| k.rsplit_once(':').map(|(f, _)| f)).collect();
            Err(Error::refused(format!(
                "no facts documents for {contract}: {} contracts of the closure are named {contract} ({}), and the exporter writes documents for none of them",
                several.len(),
                files.join(", ")
            )))
        }
    }
}

/// `bin_runtime WHAT`: the runtime bytecode of `key` (`SOURCE:CONTRACT`) in solar's JSON, failing
/// with WHAT when the output is not JSON, has no such contract or no `bin-runtime` string for it.
pub fn bin_runtime(what: &str, json: &str, key: &str) -> Result<String> {
    let out: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| Error::refused(format!("{what} is not JSON: {e}")))?;
    let contract = out
        .get("contracts")
        .and_then(|c| c.as_object())
        .and_then(|c| c.get(key))
        .ok_or_else(|| Error::refused(format!("{what} has no contract {key}")))?;
    match contract.get("bin-runtime") {
        None | Some(serde_json::Value::Null) => {
            Err(Error::refused(format!("{what} has no runtime bytecode (bin-runtime) for {key}")))
        }
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => {
            Err(Error::refused(format!("{what} has a bin-runtime for {key} that is not a string")))
        }
    }
}

/// Parse only static constructor words, without truncation, wrapping or padding.
pub(crate) fn constructor_words(text: &str) -> Result<Vec<Int>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let words = text
        .split(',')
        .map(str::parse)
        .collect::<std::result::Result<Vec<Int>, _>>()
        .map_err(Error::refused)?;
    creation::args_hex(&words).map_err(Error::refused)?;
    Ok(words)
}

/// The creation bytes of the exact runtime target, not a same-name imported contract.
fn init_code(output: &str, key: &str) -> Result<Hex> {
    let json = serde_json::from_str::<serde_json::Value>(output)
        .map_err(|e| Error::refused(format!("invalid creation output: {e}")))?;
    json.get("contracts")
        .and_then(|c| c.get(key))
        .and_then(|c| c.get("bin"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Error::refused(format!("no creation bytecode (bin) for {key}")))?
        .parse()
        .map_err(Error::refused)
}

fn creation_document(
    plain: &str,
    exported: &str,
    key: &str,
    contract: &str,
    words: &[Int],
) -> Result<CreationCode> {
    let code = init_code(plain, key)?;
    if code != init_code(exported, key)? {
        return Err(Error::refused("-Zemit-lean-stages changed the creation bytecode"));
    }
    CreationCode::new(contract, code, words).map_err(Error::refused)
}

/// Where a run's files live, relative to its directory (the run's `Certified/NAME`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The directory `-Zemit-lean-stages` writes to; the stage manifest is
    /// `<stages_dir>/<Contract>/stages.json`.
    pub stages_dir: String,
    /// The directory `-Zemit-certify-facts` writes to; its documents are
    /// `<facts_dir>/<Contract>/interface.json` and `.../source_facts.json`.
    pub facts_dir: String,
    /// The request.
    pub request: String,
    /// Where Lean writes its report.
    pub report: String,
    /// Where Lean writes the replay receipt.
    pub replay: String,
    /// The record.
    pub record: String,
    /// The verdict.
    pub verdict: String,
    /// The receipt manifest.
    pub manifest: String,
    /// The receipts' digests, one `<sha256>  <path>` line each.
    pub receipts: String,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            stages_dir: "gen".into(),
            facts_dir: "facts".into(),
            request: "certify_request.json".into(),
            report: "out/lean_report.json".into(),
            replay: "replay_receipt.json".into(),
            record: "record.json".into(),
            verdict: "verdict.json".into(),
            manifest: "MANIFEST.json".into(),
            receipts: "receipts.sha256".into(),
        }
    }
}

impl Layout {
    /// The stage manifest of `contract`, relative to the run's directory.
    pub fn stage_manifest(&self, contract: &str) -> String {
        format!("{}/{contract}/stages.json", self.stages_dir)
    }

    /// The interface document of `contract`.
    pub fn interface(&self, contract: &str) -> String {
        format!("{}/{contract}/interface.json", self.facts_dir)
    }

    /// The source facts of `contract`.
    pub fn source_facts(&self, contract: &str) -> String {
        format!("{}/{contract}/source_facts.json", self.facts_dir)
    }
}

/// A solar binary to compile with.
#[derive(Debug)]
pub struct Solar {
    /// The binary, held open: every compile runs the file opened.
    pub exe: HeldExe,
}

/// What one compile printed.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// Its exit status (-1 when a signal ended it).
    pub status: i32,
    /// Its standard output.
    pub stdout: String,
    /// Its standard error.
    pub stderr: String,
}

impl Solar {
    /// Runs `solar SOURCE OPTIONS --emit=bin-runtime EXTRA` in `dir`. solar's status is read on
    /// its own: output printed before a failure counts for nothing.
    pub fn compile(
        &self,
        dir: &Path,
        source: &str,
        options: &[String],
        extra: &[String],
    ) -> Result<Compiled> {
        let mut cmd = self.exe.command();
        cmd.current_dir(dir).arg(source).args(options).arg("--emit=bin-runtime").args(extra);
        let out = util::retry_busy(|| cmd.output())
            .map_err(|e| Error::io(format!("running {}", self.exe.path().display()), e))?;
        Ok(Compiled {
            status: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// What a run compiled and exported, checked.
#[derive(Clone, Debug)]
pub struct Export {
    /// The contract.
    pub contract: String,
    /// The runtime bytecode, as solar prints it.
    pub bytecode: String,
    /// The stage manifest.
    pub manifest: StageManifest,
    /// Its SHA-256.
    pub manifest_sha256: Sha256,
    /// Every exported file, relative to the run's directory, and its SHA-256.
    pub exports: BTreeMap<String, Sha256>,
    /// The documents the request names.
    pub documents: Vec<DocumentRef>,
    /// The source's bytes as read once and checked against the stage manifest: the bytes the run
    /// stages, never read again.
    pub source: Vec<u8>,
}

/// Where each run's private directory is made, relative to the driver's own checkout
/// ([crate::util::private_run_dir]): the source, the request, the documents it names and Lean's
/// reports, outside the solidity-lean checkout, whose caches a clean build removes.
pub const RUNS_DIR: &str = "target/certify/runs";

/// Step 3: in `root` (the solidity-lean checkout), compiles `source` (relative to `root`) with
/// `options`, picks the contract, exports its stages and facts into the run's private directory
/// `dir` under the namespace the `shape.json` of the run's inputs names ([`export_namespace`]),
/// refuses when the export flags change the bytecode or when it is not the pin
/// `run/bytecode.hex` (written when missing), and checks the stage manifest against the source
/// and the bytecode. The inputs are in the run's directory `run` (relative to `root`), held open
/// at `inputs`, through which they are read; `dir` is held open too. A frozen `closure` compiles
/// in the inputs' copy of it, `inputs/closure`, with its entry `source` and its remappings as
/// solar's only positional arguments, so solar resolves imports only inside it; its stage
/// manifest must name exactly the closure ([`check_stage_manifest`]). `stderr` gets solar's
/// diagnostics and the detail of a refusal.
#[allow(clippy::too_many_arguments)]
pub fn compile_and_export(
    solar: &Solar,
    root: &Path,
    run: &str,
    inputs: &Path,
    dir: &Path,
    source: &str,
    contract: Option<&str>,
    options: &[String],
    layout: &Layout,
    closure: Option<&Closure>,
    init_args: Option<&[Int]>,
    stderr: &mut dyn std::io::Write,
) -> Result<Export> {
    // A closure's remappings come first among solar's arguments, then the run's options.
    let closure_dir = inputs.join(crate::closure::CLOSURE_DIR);
    let cwd = match closure {
        Some(_) => closure_dir.as_path(),
        None => root,
    };
    let mut arguments = closure.map(Closure::remapping_args).unwrap_or_default();
    arguments.extend(options.iter().cloned());
    let options = arguments.as_slice();
    // Request both artifacts in each of the same two compiles. A separate third compile
    // would not establish which creation bytes accompanied the checked export.
    let mut extra = Vec::new();
    if init_args.is_some() {
        extra.push("--emit=bin".to_owned());
    }
    let plain = solar.compile(cwd, source, options, &extra)?;
    if plain.status != 0 {
        let _ = stderr.write_all(plain.stderr.as_bytes());
        return Err(Error::refused(format!(
            "solar does not compile {source} (exit {})",
            plain.status
        )));
    }
    let contract = match contract {
        Some(c) => c.to_string(),
        None => {
            let found = match closure {
                Some(_) => contracts_with_runtime_in(source, &plain.stdout)?,
                None => contracts_with_runtime(source, &plain.stdout)?,
            };
            match <[String; 1]>::try_from(found) {
                Ok([c]) => c,
                Err(_) => {
                    return Err(Error::refused(format!(
                        "{source} has no single contract with runtime code; name one with --contract"
                    )));
                }
            }
        }
    };
    let key = match closure {
        Some(_) => closure_key(source, &plain.stdout, &contract)?,
        None => format!("{source}:{contract}"),
    };
    let bytecode = bin_runtime("solar's output", &plain.stdout, &key).map_err(|e| {
        let _ = writeln!(stderr, "certify: error: {e}");
        Error::refused(format!("{source} has no contract {contract} with runtime bytecode (above)"))
    })?;
    check_hex(&format!("the runtime bytecode solar emits for {contract}"), &bytecode)?;
    // NOTE: the pin is compared before the export, so that a stale pin fails without exporting;
    // it is written only once the export left the bytecode as it is.
    let pinned = inputs.join("bytecode.hex").exists();
    if pinned {
        check_pin(inputs, run, &bytecode)?;
    }

    for d in [&layout.stages_dir, &layout.facts_dir] {
        let p = dir.join(d);
        if p.exists() {
            std::fs::remove_dir_all(&p)
                .map_err(|e| Error::io(format!("removing {}", p.display()), e))?;
        }
    }
    // NOTE: solar writes the stages and facts through the held directory's path, never through
    // the run's name, which the checkout may have moved or linked elsewhere since it was opened.
    let mut flags = vec![
        format!("-Zemit-lean-stages={}", dir.join(&layout.stages_dir).display()),
        format!("-Zemit-certify-facts={}", dir.join(&layout.facts_dir).display()),
    ];
    if let Some(prefix) = export_namespace(&inputs.join("shape.json"), run, &contract)? {
        flags.push(format!("-Zlean-stages-namespace={prefix}"));
    }
    flags.extend(extra);
    let exported = solar.compile(cwd, source, options, &flags)?;
    if exported.status != 0 {
        let errors: Vec<&str> =
            exported.stderr.lines().filter(|l| l.starts_with("error")).collect();
        if errors.is_empty() {
            let _ = stderr.write_all(exported.stderr.as_bytes());
        } else {
            for l in errors {
                let _ = writeln!(stderr, "{l}");
            }
        }
        return Err(Error::refused(format!(
            "the exporter rejects {contract} (exit {}, above): outside the fragment the stages have Lean semantics for",
            exported.status
        )));
    }
    let with_flags = bin_runtime("solar's output with -Zemit-lean-stages", &exported.stdout, &key)
        .map_err(|e| {
            let _ = writeln!(stderr, "certify: error: {e}");
            Error::refused(format!("the export of {contract} has no runtime bytecode (above)"))
        })?;
    check_hex(
        &format!("the runtime bytecode solar emits for {contract} with -Zemit-lean-stages"),
        &with_flags,
    )?;
    if with_flags != bytecode {
        return Err(Error::refused("-Zemit-lean-stages changed the bytecode"));
    }
    let creation = init_args
        .map(|words| creation_document(&plain.stdout, &exported.stdout, &key, &contract, words))
        .transpose()?;
    if !pinned {
        check_pin(inputs, run, &bytecode)?;
    }

    // The source the manifest must hash to is the run's own copy, read through the held directory:
    // a compile that read another file under the source's name does not match it.
    let source_bytes = match (closure, source.strip_prefix(run).and_then(|s| s.strip_prefix('/'))) {
        (Some(_), _) => util::read(&closure_dir.join(source))?,
        (None, Some(in_run)) => util::read(&inputs.join(in_run))?,
        (None, None) => util::read(&root.join(source))?,
    };
    let manifest_rel = layout.stage_manifest(&contract);
    let manifest_path = dir.join(&manifest_rel);
    if !manifest_path.is_file() {
        return Err(Error::refused(format!("the exporter wrote no {manifest_rel}")));
    }
    let manifest_bytes = util::read(&manifest_path)?;
    let manifest = check_stage_manifest(&manifest_path, source, &source_bytes, &bytecode, closure)?;
    let manifest_sha256 = sha256(&manifest_bytes);

    let mut exports = BTreeMap::new();
    exports.insert(manifest_rel.clone(), manifest_sha256);
    for stage in &manifest.stages {
        exports.insert(format!("{}/{contract}/{}", layout.stages_dir, stage.file), stage.sha256);
    }
    let mut documents = vec![DocumentRef {
        kind: Kind::StageManifest,
        path: manifest_rel,
        sha256: manifest_sha256,
    }];
    for (kind, rel) in [
        (Kind::Interface, layout.interface(&contract)),
        (Kind::SourceFacts, layout.source_facts(&contract)),
    ] {
        let path = dir.join(&rel);
        if !path.is_file() {
            return Err(Error::refused(format!("the exporter wrote no {rel}")));
        }
        let text = util::read_to_string(&path)?;
        let envelope = solar_certify_schema::Envelope::from_json(&text)
            .map_err(|e| Error::refused(format!("{rel}: {e}")))?;
        let found = envelope.document.kind();
        if found != kind {
            return Err(Error::refused(format!("{rel}: a {found} document, not {kind}")));
        }
        let digest = sha256(text.as_bytes());
        exports.insert(rel.clone(), digest);
        documents.push(DocumentRef { kind, path: rel, sha256: digest });
    }
    if let Some(doc) = creation {
        let path = "creation_code.json".to_string();
        let text = doc.try_write()?;
        let sha256 = sha256(text.as_bytes());
        util::write(&dir.join(&path), text)?;
        exports.insert(path.clone(), sha256);
        documents.push(DocumentRef { kind: Kind::CreationCode, path, sha256 });
    }
    Ok(Export {
        contract,
        bytecode,
        manifest,
        manifest_sha256,
        exports,
        documents,
        source: source_bytes,
    })
}

/// The prefix `-Zlean-stages-namespace` takes for a run whose `shape.json` (at `path`, named
/// `run/shape.json` in messages) names its export's namespace (`export_ns`, such as
/// `SolarTV.Export.NAME.C`): the namespace without its last segment, which must be `contract` or
/// `«contract»`. `None` without a `shape.json`, an `export_ns` or with an empty one. Ports
/// `scripts/certify`'s step 3: the run is exported under the namespace its statement names, so its
/// modules never meet another export of a contract with the same name in one Lean environment.
pub fn export_namespace(path: &Path, run: &str, contract: &str) -> Result<Option<String>> {
    if !path.is_file() {
        return Ok(None);
    }
    let unreadable = || Error::refused(format!("cannot read {run}/shape.json"));
    let shape: serde_json::Value =
        serde_json::from_slice(&util::read(path)?).map_err(|_| unreadable())?;
    let ns = match shape.as_object().ok_or_else(unreadable)?.get("export_ns") {
        None => return Ok(None),
        Some(serde_json::Value::String(s)) => s.trim_end_matches('\n').to_string(),
        Some(other) => other.to_string(),
    };
    if ns.is_empty() {
        return Ok(None);
    }
    // NOTE: as the shell's `${ns##*.}` and `${ns%.*}` read it: a namespace without a dot is its own
    // last segment and its own prefix.
    let (prefix, last) = ns.rsplit_once('.').unwrap_or((&ns, &ns));
    if last != contract && last != format!("«{contract}»") {
        return Err(Error::refused(format!(
            "shape.json: export_ns {ns} is not a namespace of {contract}"
        )));
    }
    Ok(Some(prefix.to_string()))
}

/// The bytecode pin `dir/bytecode.hex` (named `run/bytecode.hex` in messages): the bytecode must
/// be it; it is written when missing.
pub fn check_pin(dir: &Path, run: &str, bytecode: &str) -> Result<()> {
    let pin = dir.join("bytecode.hex");
    let rel = format!("{run}/bytecode.hex");
    if !pin.exists() {
        return util::write(&pin, format!("{bytecode}\n"));
    }
    if !pin.is_file() {
        return Err(Error::refused(format!("{rel} is not a file")));
    }
    let pinned: String =
        util::read_to_string(&pin)?.chars().filter(|c| !c.is_whitespace()).collect();
    check_hex(&format!("the pinned {rel}"), &pinned)?;
    if pinned != bytecode {
        return Err(Error::refused(format!("the bytecode is not the pinned {rel}: {bytecode}")));
    }
    Ok(())
}

/// Reads the stage manifest at `path` and checks it against the compiled artifacts: its sources
/// are exactly `source` with the digest of `source_bytes` (with a frozen `closure`, exactly the
/// closure's files, remappings and digest, [`crate::closure::check_manifest`], whose entry is
/// `source` with that digest), its bytecode is `bytecode` with that digest, and each stage file
/// next to it has its recorded digest.
pub fn check_stage_manifest(
    path: &Path,
    source: &str,
    source_bytes: &[u8],
    bytecode: &str,
    closure: Option<&Closure>,
) -> Result<StageManifest> {
    let mismatch = |what: String| {
        Error::refused(format!("the manifest does not match the compiled artifacts: {what}"))
    };
    let manifest =
        StageManifest::read(&util::read_to_string(path)?).map_err(|e| mismatch(e.to_string()))?;
    if let Some(closure) = closure {
        crate::closure::check_manifest(&manifest, closure)?;
        let entry = manifest.sources.iter().find(|s| s.path == source);
        if entry.is_none_or(|s| s.sha256 != sha256(source_bytes)) {
            return Err(mismatch("source hash".into()));
        }
    } else {
        let paths: Vec<&str> = manifest.sources.iter().map(|s| s.path.as_str()).collect();
        if paths != [source] {
            return Err(mismatch(format!("sources {paths:?}, not [{source:?}]")));
        }
        if manifest.sources[0].sha256 != sha256(source_bytes) {
            return Err(mismatch("source hash".into()));
        }
    }
    if manifest.bytecode.hex.to_string() != bytecode {
        return Err(mismatch("manifest bytecode".into()));
    }
    if manifest.bytecode.sha256 != sha256(&manifest.bytecode.hex.0) {
        return Err(mismatch("manifest bytecode sha256".into()));
    }
    let dir = path.parent().expect("a file has a parent");
    for stage in &manifest.stages {
        if stage.file.contains('/') || stage.file.starts_with('.') {
            return Err(mismatch(format!(
                "stage file {} is not in the manifest's directory",
                stage.file
            )));
        }
        if util::sha256_file(&dir.join(&stage.file))? != stage.sha256 {
            return Err(mismatch(stage.file.clone()));
        }
    }
    Ok(manifest)
}

/// The lines step 3 prints after the manifest checks.
pub fn export_summary(manifest: &StageManifest) -> String {
    let stages: Vec<String> =
        manifest.stages.iter().map(|s| format!("{} ({})", s.definition, s.pass)).collect();
    format!(
        "stages: {}\nbytecode: {} sha256 {}\n",
        stages.join(", "),
        manifest.bytecode.hex,
        manifest.bytecode.sha256
    )
}

/// What a request asks beyond the export.
#[derive(Clone, Debug)]
pub struct RequestInputs<'a> {
    /// The run's name.
    pub name: &'a str,
    /// The Lean module root (`Certified.NAME`).
    pub module: String,
    /// The tier asked for.
    pub tier: Tier,
    /// The source, relative to the run's directory.
    pub source: &'a str,
    /// The pins document, relative to the run's directory, and its digest.
    pub pins: Option<(&'a str, Sha256)>,
    /// `maxHeartbeats`.
    pub heartbeats: u64,
    /// `maxRecDepth`, when raised.
    pub max_rec_depth: Option<u64>,
    /// The digest of the frozen source closure the run compiled, if it compiled one.
    pub source_closure_sha256: Option<Sha256>,
}

/// The [`CertifyRequest`] of a run: every document the export wrote, each with its digest.
pub fn request(
    export: &Export,
    inputs: &RequestInputs<'_>,
    source_bytes: &[u8],
    layout: &Layout,
) -> CertifyRequest {
    let mut documents = export.documents.clone();
    if let Some((path, sha256)) = inputs.pins {
        documents.push(DocumentRef { kind: Kind::Pins, path: path.into(), sha256 });
    }
    CertifyRequest {
        name: inputs.name.into(),
        contract: export.contract.clone(),
        module: inputs.module.clone(),
        tier: inputs.tier,
        source: SourceFile { path: inputs.source.into(), sha256: sha256(source_bytes) },
        source_closure_sha256: inputs.source_closure_sha256,
        documents,
        constructor_args: Vec::new(),
        lean: LeanOptions::new(inputs.heartbeats, inputs.max_rec_depth),
        report: layout.report.clone(),
        succeeds_witness: None,
        routes: Vec::new(),
        any_caller: false,
        constructor_widths: Vec::new(),
        negative: None,
    }
}

/// Writes `request` into `dir` and returns its path and digest.
pub fn write_request(
    dir: &Path,
    layout: &Layout,
    request: &CertifyRequest,
) -> Result<(PathBuf, Sha256)> {
    let path = dir.join(&layout.request);
    let text = request.clone().try_write()?;
    util::write(&path, &text)?;
    Ok((path, sha256(text.as_bytes())))
}

/// Whether `axiom` is one of [`ALLOWED_AXIOMS`].
pub fn is_allowed_axiom(axiom: &str) -> bool {
    ALLOWED_AXIOMS.contains(&axiom)
}

/// The kinds of constant a replay's closure lists (solidity-lean's `Certify/Audit/Replay.lean`).
pub const CONSTANT_KINDS: [&str; 8] =
    ["axiom", "def", "theorem", "opaque", "quot", "inductive", "ctor", "rec"];

/// The theorem a run publishes and the statement it must have, as final.py writes them and
/// solidity-lean's check-final and replay name them. The driver names them, never an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    /// The theorem.
    pub theorem: String,
    /// Its statement.
    pub statement: String,
}

impl Published {
    /// The published theorem and statement of run `name` (the request's `name`):
    /// `Certified.NAME.Final.final` and `Certified.NAME.Final.Statement`.
    pub fn of_run(name: &str) -> Self {
        Self {
            theorem: format!("Certified.{name}.Final.final"),
            statement: format!("Certified.{name}.Final.Statement"),
        }
    }
}

/// Whether a kernel replay accounts for the whole closure of the run's `published` theorem with the
/// allowed axioms only; the reason when it does not. The allowed axioms are [`ALLOWED_AXIOMS`],
/// whatever the receipt allows. Every check the replay's accounting makes of what it writes
/// (solidity-lean's `Certify/Audit/Replay.lean`, as tools/certify/replay.py's `closure` made them)
/// is made again of the receipt: it is about the published theorem and its statement, lists a
/// non-empty closure of constants, sorted and each once, every one replayed and none trusted or
/// unaccounted for, with the published theorem among its theorems, its kinds, axioms and theorem
/// proofs counted from that list, and shards numbered 0 to N - 1 of N that all exit 0 and check
/// exactly the closure's theorem proofs.
pub fn check_replay(replay: &ReplayReceipt, published: &Published) -> Result<(), String> {
    if replay.theorem != published.theorem {
        return Err(format!(
            "the replay is of the closure of {}, not of the published {}",
            replay.theorem, published.theorem
        ));
    }
    if replay.statement != published.statement {
        return Err(format!(
            "the replay's statement is {}, not the published {}",
            replay.statement, published.statement
        ));
    }
    if replay.unit != "constants" {
        return Err(format!("the replay counts {:?}, not constants", replay.unit));
    }
    if replay.closure == 0 {
        return Err("the replay's closure is empty".into());
    }
    if replay.replayed_count != replay.closure {
        return Err(format!(
            "the replay checked {} of {} constants",
            replay.replayed_count, replay.closure
        ));
    }
    if replay.constants.len() as u64 != replay.closure {
        return Err(format!(
            "the replay lists {} constants of a closure of {}",
            replay.constants.len(),
            replay.closure
        ));
    }
    if replay.trusted_count != 0 || !replay.trusted.is_empty() {
        let names: Vec<&str> = replay.trusted.keys().map(String::as_str).collect();
        return Err(format!(
            "the replay trusted {} constants: [{}]",
            replay.trusted_count,
            names.join(", ")
        ));
    }
    if !replay.unaccounted.is_empty() {
        return Err(format!(
            "the replay left {} constants unaccounted for",
            replay.unaccounted.len()
        ));
    }
    if replay.sorry_present || replay.constants.iter().any(|(c, _)| c == "sorryAx") {
        return Err("the closure uses sorryAx".into());
    }
    if let Some(w) = replay.constants.windows(2).find(|w| w[0].0 >= w[1].0) {
        return Err(format!(
            "the replay's closure is not sorted or names a constant twice: {} before {}",
            w[0].0, w[1].0
        ));
    }
    if let Some((c, k)) =
        replay.constants.iter().find(|(_, k)| !CONSTANT_KINDS.contains(&k.as_str()))
    {
        return Err(format!("the replay's closure lists {c} as a {k}, not a kind of constant"));
    }
    let kind_of = |name: &str| replay.constants.iter().find(|(c, _)| c == name).map(|(_, k)| k);
    if kind_of(&published.theorem).map(String::as_str) != Some("theorem") {
        return Err(format!(
            "the replay's closure does not hold the theorem {}",
            published.theorem
        ));
    }
    let mut kinds = BTreeMap::<String, u64>::new();
    for (_, k) in &replay.constants {
        *kinds.entry(k.clone()).or_default() += 1;
    }
    if kinds != replay.kinds {
        return Err(format!(
            "the replay counts the kinds {:?}, not its closure's {kinds:?}",
            replay.kinds
        ));
    }
    let theorems = kinds.get("theorem").copied().unwrap_or(0);
    if replay.theorem_proofs != theorems {
        return Err(format!(
            "the replay counts {} theorem proofs, not its closure's {theorems}",
            replay.theorem_proofs
        ));
    }
    let mut allowed: Vec<&str> = replay.axioms_allowed.iter().map(String::as_str).collect();
    allowed.sort_unstable();
    if allowed != ALLOWED_AXIOMS {
        return Err(format!(
            "the replay allows the axioms [{}], not exactly {}",
            replay.axioms_allowed.join(", "),
            ALLOWED_AXIOMS.join(", ")
        ));
    }
    if let Some(a) = replay.axioms.iter().find(|a| !is_allowed_axiom(a)) {
        return Err(format!("the closure uses the axiom {a}, which is not allowed"));
    }
    let axioms: Vec<&String> =
        replay.constants.iter().filter(|(_, k)| k == "axiom").map(|(c, _)| c).collect();
    if replay.axioms.iter().collect::<Vec<_>>() != axioms {
        return Err(format!(
            "the replay names the axioms [{}], not its closure's [{}]",
            replay.axioms.join(", "),
            axioms.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if replay.shards.is_empty() {
        return Err("the replay ran no shard".into());
    }
    let n = replay.shards.len();
    for (k, s) in replay.shards.iter().enumerate() {
        if s.shard as usize != k || s.of as usize != n {
            return Err(format!(
                "replay shard {} of {} is listed as shard {k} of {n}",
                s.shard, s.of
            ));
        }
        if s.exit != 0 {
            return Err(format!("replay shard {} of {} exits {}", s.shard, s.of, s.exit));
        }
    }
    // NOTE: a plain sum would wrap in an optimized build, so shards whose counts overflow could add
    // up to the closure's theorem count; the sum is checked instead.
    let Some(proofs) =
        replay.shards.iter().try_fold(0u64, |sum, s| sum.checked_add(s.proofs_checked))
    else {
        return Err("the replay's shards checked more proofs than a count can hold".into());
    };
    if proofs != replay.theorem_proofs {
        return Err(format!(
            "the replay's shards checked {proofs} proofs, not the closure's {}",
            replay.theorem_proofs
        ));
    }
    if replay.checker.exit != 0 {
        return Err(format!("the replay checker exits {}", replay.checker.exit));
    }
    Ok(())
}

/// The status a run reaches from Lean's report and the replay: the requested tier only when every
/// theorem checked within [`ALLOWED_AXIOMS`] and the replay accounts for the closure of the run's
/// [`Published`] theorem; `REJECTED`
/// when a theorem failed or was refuted; `CHECKED` otherwise. A run with caveats never reaches
/// `CERTIFIED`.
pub fn decide(
    tier: Tier,
    report: &LeanReport,
    replay: Option<&ReplayReceipt>,
    published: &Published,
    caveats: &[String],
) -> Status {
    if report
        .theorems
        .iter()
        .any(|t| matches!(t.status, TheoremStatus::Failed | TheoremStatus::Refuted))
    {
        return Status::Rejected;
    }
    let all_checked = !report.theorems.is_empty()
        && report.theorems.iter().all(|t| {
            t.status == TheoremStatus::Checked && t.axioms.iter().all(|a| is_allowed_axiom(a))
        });
    let replayed = replay.is_some_and(|r| check_replay(r, published).is_ok());
    if !(all_checked && replayed) {
        return Status::Checked;
    }
    match tier {
        Tier::Certified if caveats.is_empty() => Status::Certified,
        Tier::Certified => Status::Checked,
        _ => Status::Tier,
    }
}

/// The record of a run from Lean's report and replay: the statuses are the report's `statuses`
/// probe as Lean wrote it, plus `strongest` (whether the run reached `CERTIFIED`); each theorem's
/// statement is in `end_to_end_statement` and its whole result under `theorems`.
pub fn record(
    request: &CertifyRequest,
    status: Status,
    report: &LeanReport,
    replay: Option<ReplayReceipt>,
    stage_manifest_sha256: Sha256,
    caveats: Vec<String>,
) -> Record {
    let mut statuses: BTreeMap<String, serde_json::Value> = report
        .probes
        .get("statuses")
        .and_then(|s| s.as_object())
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    statuses.insert("strongest".into(), serde_json::Value::Bool(status == Status::Certified));
    let end_to_end_statement =
        report.theorems.iter().map(|t| (t.name.clone(), t.statement.clone())).collect();
    let mut rest = BTreeMap::new();
    rest.insert("theorems".into(), serde_json::to_value(&report.theorems).expect("serializes"));
    rest.insert("module".into(), serde_json::Value::String(request.module.clone()));
    rest.insert("tier".into(), serde_json::to_value(request.tier).expect("serializes"));
    Record {
        name: request.name.clone(),
        contract: request.contract.clone(),
        status,
        statuses,
        end_to_end_statement,
        replay,
        stage_manifest_sha256: Some(stage_manifest_sha256),
        source_closure_sha256: request.source_closure_sha256,
        caveats,
        rest,
    }
}

/// `receipts.sha256`: one `<sha256>  <path>` line per receipt, sorted by path.
pub fn receipts_file(receipts: &BTreeMap<String, Sha256>) -> String {
    receipts.iter().map(|(p, d)| format!("{d}  {p}\n")).collect()
}

/// What the end of a run writes, besides the record and verdict it is given.
#[derive(Clone, Debug)]
pub struct Finish {
    /// The code the run certified with.
    pub code: Code,
    /// The command line.
    pub command: Vec<String>,
    /// The environment variables that change what the driver does, as set.
    pub env: BTreeMap<String, String>,
    /// The solar options.
    pub options: Vec<String>,
    /// The source, relative to the run's directory.
    pub source: String,
    /// The SHA-256 of the source the run compiled.
    pub source_sha256: Sha256,
    /// The compiler's version string.
    pub compiler: String,
    /// The solar binary's SHA-256.
    pub solar_sha256: Sha256,
    /// The negative controls' outcome lines.
    pub negatives: Vec<String>,
    /// The memory-capped units the run admitted.
    pub admission: Vec<Admission>,
    /// Further receipts the run left (the request, the replay's receipt...), relative to the run's
    /// directory, each with the SHA-256 the driver took when it wrote or read it.
    pub receipts: Vec<(String, Sha256)>,
}

/// Writes the record, `receipts.sha256`, the receipt manifest and, last, the verdict into `dir`,
/// and returns the manifest. The receipts are the digests the driver took, never taken again from
/// the files: before anything is written, the source, each export and each further receipt must
/// still be those bytes, read through `held`, the run's directory's handle, when there is one
/// ([HeldDir::check_digest]); a file changed since is refused. A verdict on disk thus means every
/// other file of the run was written.
pub fn finish(
    dir: &Path,
    held: Option<&HeldDir>,
    layout: &Layout,
    export: &Export,
    record: Record,
    verdict: Verdict,
    finish: Finish,
) -> Result<RunManifest> {
    let check = |rel: &str, digest: &Sha256| -> Result<()> {
        match held {
            Some(held) => held.check_digest(Path::new(rel), digest),
            None if util::sha256_file(&dir.join(rel))? == *digest => Ok(()),
            None => Err(Error::refused(format!(
                "{} is not the file the run wrote: its contents changed",
                dir.join(rel).display()
            ))),
        }
    };
    let mut receipts = export.exports.clone();
    receipts.insert(finish.source.clone(), finish.source_sha256);
    for (r, digest) in &finish.receipts {
        receipts.insert(r.clone(), *digest);
    }
    for (r, digest) in &receipts {
        check(r, digest)?;
    }
    let source_sha256 = finish.source_sha256;
    let record_text = record.clone().try_write()?;
    util::write(&dir.join(&layout.record), &record_text)?;
    let verdict_text = verdict.clone().try_write()?;
    receipts.insert(layout.record.clone(), sha256(record_text.as_bytes()));
    receipts.insert(layout.verdict.clone(), sha256(verdict_text.as_bytes()));
    util::write(&dir.join(&layout.receipts), receipts_file(&receipts))?;

    let manifest = RunManifest {
        code: finish.code,
        command: finish.command,
        env: finish.env,
        options: finish.options,
        source: finish.source,
        verdict,
        record_sha256: sha256(record_text.as_bytes()),
        hashes: Hashes {
            source_sha256,
            runtime_hex: export.manifest.bytecode.hex.clone(),
            runtime_sha256: export.manifest.bytecode.sha256,
            compiler: finish.compiler,
            solar_sha256: finish.solar_sha256,
            stage_manifest_sha256: export.manifest_sha256,
            exports: export.exports.clone(),
        },
        replay: record.replay,
        negatives: finish.negatives,
        admission: finish.admission,
        receipts,
    };
    util::write(&dir.join(&layout.manifest), manifest.clone().try_write()?)?;
    util::write(&dir.join(&layout.verdict), &verdict_text)?;
    Ok(manifest)
}

/// The receipts of a run's request for [Finish::receipts]: the request, at `request_rel` with the
/// digest the driver took when it wrote it, and every document it names (the exports, the pins,
/// solc's AST), each with the digest the request records, so that [finish] checks every input
/// Lean was given before it writes a verdict.
pub fn request_receipts(
    request_rel: &str,
    request_sha256: Sha256,
    request: &CertifyRequest,
) -> Vec<(String, Sha256)> {
    let mut receipts = vec![(request_rel.to_string(), request_sha256)];
    receipts.extend(request.documents.iter().map(|d| (d.path.clone(), d.sha256)));
    receipts
}

/// The inputs of the run's request at `request`, a path below the run's directory `held` whose
/// SHA-256 is `sha256`, as a step gets them ([crate::sandbox::Mount::Sealed]): the request, its
/// source, each document it names and each stage its stage manifest names, by their paths below
/// the run's directory, with the bytes read through the directory's handle without following a
/// link ([HeldDir::read]) and checked against the digest the request, or its stage manifest,
/// records, and checked as the sealed copy that mounts them is ([crate::sandbox::check_sealed]).
/// A missing file, a link, a file whose bytes changed or a set of files no sealed copy can hold
/// is refused. The step loader, the build's sandbox and `--prepare-only` before `PREPARED`
/// all check a request's inputs through this one function.
pub fn request_inputs(
    held: &HeldDir,
    request: &Path,
    sha256: &Sha256,
) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut inputs = BTreeMap::new();
    let mut take = |rel: PathBuf, digest: &Sha256| -> Result<String> {
        let bytes = held.read(&rel)?;
        let shown = held.shown().join(&rel);
        if util::sha256(&bytes) != *digest {
            return Err(Error::refused(format!(
                "{} is not the file the run wrote: its contents changed",
                shown.display()
            )));
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        inputs.insert(rel, bytes);
        Ok(text)
    };
    let read = |text: &str, rel: &Path| {
        CertifyRequest::read(text)
            .map_err(|e| Error::refused(format!("{}: {e}", held.shown().join(rel).display())))
    };
    let req = read(&take(request.to_path_buf(), sha256)?, request)?;
    let dir = request.parent().unwrap_or(Path::new(""));
    take(dir.join(&req.source.path), &req.source.sha256)?;
    let mut solc_ast = None;
    for doc in &req.documents {
        let rel = dir.join(&doc.path);
        let text = take(rel.clone(), &doc.sha256)?;
        if doc.kind == Kind::SolcAst {
            solc_ast = Some((rel.clone(), text.clone()));
        }
        if doc.kind == Kind::StageManifest {
            let manifest = StageManifest::read(&text).map_err(|e| {
                Error::refused(format!("{}: {e}", held.shown().join(&rel).display()))
            })?;
            let stages = rel.parent().unwrap_or(Path::new(""));
            for stage in &manifest.stages {
                take(stages.join(&stage.file), &stage.sha256)?;
            }
        }
    }
    // A closure run's frozen files, each by the digest its solc_ast's listing records, under the
    // listing's root: Lean's source front end reads them there (`Closure.load`).
    if req.source_closure_sha256.is_some() {
        let Some((rel, text)) = solc_ast else {
            return Err(Error::refused(format!(
                "{}: a closure run that names no solc_ast",
                held.shown().join(request).display()
            )));
        };
        let shown = held.shown().join(&rel);
        let doc = solar_certify_schema::source::SolcAst::read(&text)
            .map_err(|e| Error::refused(format!("{}: {e}", shown.display())))?;
        doc.validate()
            .map_err(|e| Error::refused(format!("{}: {}", shown.display(), e.join("; "))))?;
        doc.check_request(&req).map_err(|e| Error::refused(format!("{}: {e}", shown.display())))?;
        let closure = doc.closure.as_ref().expect("check_request: a closure run's solc_ast");
        let root = dir.join(&closure.root);
        for s in &closure.listing.sources {
            take(root.join(&s.path), &s.sha256)?;
        }
    }
    let inputs: Vec<(PathBuf, Vec<u8>)> = inputs.into_iter().collect();
    crate::sandbox::check_sealed(&inputs)?;
    Ok(inputs)
}

/// The machine-readable handoff to an independent checker. Use the digest the driver
/// checked through its handle, not a fresh hash of whatever occupies the path later.
/// A path that cannot be represented in JSON has no handoff, never a lossy one.
pub fn prepared_input(path: &Path, digest: Sha256) -> Option<String> {
    let file = path.to_str()?;
    Some(serde_json::json!({ "file": file, "sha256": digest.to_string() }).to_string())
}

#[cfg(test)]
/// The fixture request, written in `run` with every file it names, its source, its documents
/// and the stages of its stage manifest, each with the digest the request or the manifest
/// records; the request's text, which the caller writes.
pub(crate) fn whole_request(run: &Path) -> String {
    use solar_certify_schema::{Kind, manifest::StageManifest};
    let mut req = CertifyRequest::read(
        &util::read_to_string(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lake/request.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let put = |rel: &Path, text: &str| {
        util::write(&run.join(rel), text).unwrap();
        util::sha256(text.as_bytes())
    };
    req.source.sha256 = put(Path::new(&req.source.path), "contract C {}\n");
    for d in &mut req.documents {
        let text = if d.kind == Kind::StageManifest {
            let schema = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../certify-schema/tests/fixtures/stage_manifest.json");
            let mut m = StageManifest::read(&util::read_to_string(&schema).unwrap()).unwrap();
            let dir = Path::new(&d.path).parent().unwrap();
            for s in &mut m.stages {
                s.sha256 = put(&dir.join(&s.file), &format!("{}\n", s.file));
            }
            m.write()
        } else {
            format!("{}\n", d.path)
        };
        d.sha256 = put(Path::new(&d.path), &text);
    }
    req.write()
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{IntoData, assert_data_eq, str};

    /// A step's inputs are the request, its source, its documents and the stages of its stage
    /// manifest, each read through the run's handle and checked against the digest recorded for
    /// it: a changed request or document, a missing stage and a stage that is a link are refused.
    #[test]
    fn request_inputs_are_checked() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let held = util::private_run_dir(&root, Path::new("runs"), "r").unwrap();
        let text = whole_request(held.path());
        util::write(&held.path().join("request.json"), &text).unwrap();
        let sha = sha256(text.as_bytes());
        let inputs = request_inputs(&held, Path::new("request.json"), &sha).unwrap();
        let mut out: Vec<String> = inputs.iter().map(|(p, _)| p.display().to_string()).collect();
        let refused = || {
            refusal(request_inputs(&held, Path::new("request.json"), &sha))
                .replace(held.shown().to_str().unwrap(), "<run>")
        };
        let at = |rel: &str| held.path().join(rel);
        util::write(&at("request.json"), text.replace("Certified", "Other")).unwrap();
        out.push(refused());
        util::write(&at("request.json"), &text).unwrap();
        let kept = util::read(&at("interface.json")).unwrap();
        util::write(&at("interface.json"), "changed\n").unwrap();
        out.push(refused());
        util::write(&at("interface.json"), &kept).unwrap();
        let stage = inputs
            .iter()
            .map(|(p, _)| p.display().to_string())
            .find(|p| p.starts_with("gen/") && !p.ends_with("stages.json"))
            .unwrap();
        std::fs::rename(at(&stage), root.join("stage")).unwrap();
        out.push(refused());
        std::os::unix::fs::symlink(root.join("stage"), at(&stage)).unwrap();
        out.push(refused());
        std::fs::remove_file(at(&stage)).unwrap();
        std::fs::rename(root.join("stage"), at(&stage)).unwrap();
        assert_eq!(request_inputs(&held, Path::new("request.json"), &sha).unwrap(), inputs);
        assert_data_eq!(
            out.join("\n"),
            str![[r#"
asm_cert.json
entry_f4f02513.sol
gen/Entry/Mir1.json
gen/Entry/Sched.json
gen/Entry/Stage0.json
gen/Entry/stages.json
interface.json
pins.json
request.json
source_facts.json
spec.json
<run>/request.json is not the file the run wrote: its contents changed
<run>/interface.json is not the file the run wrote: its contents changed
<run>/gen/Entry/Mir1.json is not the file the run wrote: it is missing
<run>/gen/Entry/Mir1.json is not the file the run wrote: it is a symbolic link
"#]]
        );
    }

    fn opts(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    fn refusal<T: std::fmt::Debug>(r: Result<T>) -> String {
        r.expect_err("refused").to_string()
    }

    fn fixture<T: Body>(name: &str) -> T {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures")
            .join(name);
        T::read(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// The published theorem of the fixtures' run.
    fn published() -> Published {
        Published::of_run("entry_f4f02513")
    }

    /// The replay fixture, made a whole closure: its constants, kinds, axioms and proofs agree.
    fn receipt() -> ReplayReceipt {
        let mut r: ReplayReceipt = fixture("replay_receipt.json");
        r.constants = [
            ("Certified.entry_f4f02513.Final.final", "theorem"),
            ("Classical.choice", "axiom"),
            ("Nat", "inductive"),
            ("Nat.add", "def"),
            ("Quot.sound", "axiom"),
            ("propext", "axiom"),
        ]
        .map(|(c, k)| (c.to_string(), k.to_string()))
        .into();
        r.closure = 6;
        r.replayed_count = 6;
        r.kinds = [("axiom", 3), ("def", 1), ("inductive", 1), ("theorem", 1)]
            .map(|(k, n)| (k.to_string(), n))
            .into();
        r.theorem_proofs = 1;
        r.shards[0].proofs_checked = 1;
        r
    }

    /// Shard counts that overflow are refused whatever the build's overflow checks, never wrapped
    /// into the closure's theorem count.
    #[test]
    fn shard_counts_do_not_wrap() {
        let report: LeanReport = fixture("lean_report.json");
        let p = published();
        let mut r = receipt();
        let shard = r.shards[0].clone();
        r.shards = [u64::MAX, 2, 0, 0]
            .into_iter()
            .enumerate()
            .map(|(k, n)| {
                let mut s = shard.clone();
                s.shard = k as u32;
                s.of = 4;
                s.proofs_checked = n;
                s
            })
            .collect();
        // u64::MAX + 2 wraps to the closure's 1 theorem proof.
        assert_eq!(u64::MAX.wrapping_add(2), r.theorem_proofs);
        assert_eq!(
            check_replay(&r, &p).unwrap_err(),
            "the replay's shards checked more proofs than a count can hold"
        );
        assert_ne!(decide(Tier::Certified, &report, Some(&r), &p, &[]), Status::Certified);
    }

    #[test]
    fn creation_binds_origin_words_and_plain_output() {
        let output = r#"{"contracts":{"a.sol:C":{"bin":"6001"},"else.sol:C":{"bin":"6002"}}}"#;
        let words = constructor_words("0,42").unwrap();
        let check = |a, b| creation_document(a, b, "a.sol:C", "C", &words);
        let doc = check(output, output).unwrap();
        assert_eq!(doc.init_hex.0, [0x60, 1]);
        assert_eq!(doc.args_hex.0.len(), 64);
        assert_eq!(doc.args_hex.0[63], 42);
        assert!(doc.args_hex.0[..63].iter().all(|b| *b == 0));
        let changed = output.replace("6001", "6002");
        assert!(check(output, &changed).is_err());
        for invalid in [
            r#"{}"#,
            r#"{"contracts":{"a.sol:C":{"bin":null}}}"#,
            r#"{"contracts":{"a.sol:C":{"bin":""}}}"#,
            r#"{"contracts":{"a.sol:C":{"bin":"1"}}}"#,
        ] {
            assert!(check(invalid, invalid).is_err());
        }
        assert_eq!(constructor_words("").unwrap(), []);
        for bad in [
            "-1",
            "1,",
            "1,,3",
            "0x1",
            "1 2",
            "115792089237316195423570985008687907853269984665640564039457584007913129639936",
        ] {
            assert!(constructor_words(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn options() {
        check_options("o", &opts(DEFAULT_OPTIONS)).unwrap();
        check_options("o", &opts(&["-Ogas", "--evm-version=osaka", "-Zfoo"])).unwrap();
        let what = "the solar options";
        // NOTE: snapbox normalizes backslashes to slashes, so the quoted forms are compared as
        // they are.
        assert_eq!(
            refusal(check_options(what, &opts(&["-O gas"]))),
            r"the solar options: '-O\ gas' is not one word of visible characters"
        );
        assert_eq!(
            refusal(check_options(what, &opts(&["-Ogas\t"]))),
            r"the solar options: '$'-Ogas\t'' is not one word of visible characters"
        );
        let lines = [
            refusal(check_options(what, &[])),
            refusal(check_options(what, &opts(&["-Ogas", ""]))),
            refusal(check_options(what, &opts(&["--emit=abi"]))),
            refusal(check_options(what, &opts(&["-Zemit-lean-stages=x"]))),
            refusal(check_options(what, &opts(&["-Zemit-certify-facts"]))),
            refusal(check_options(what, &opts(&["--stdin"]))),
            refusal(check_options(what, &opts(&["osaka"]))),
            refusal(check_options(what, &opts(&["--evm-version=osaka", "x"]))),
            refusal(check_options(what, &opts(&["--import-path", "lib/x"]))),
            refusal(check_options(what, &opts(&["-O", "Other.sol"]))),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the solar options: no solar options (the defaults are -Ogas --evm-version osaka)
the solar options: '''' is not one word of visible characters
the solar options: --emit=abi is set by the driver, not an option of the run
the solar options: -Zemit-lean-stages=x is set by the driver, not an option of the run
the solar options: -Zemit-certify-facts is set by the driver, not an option of the run
the solar options: --stdin is set by the driver, not an option of the run
the solar options: osaka is neither a flag nor the value of one
the solar options: x is neither a flag nor the value of one
the solar options: lib/x names a file, not an option value
the solar options: Other.sol names a file, not an option value
"#]]
        );
    }

    #[test]
    fn names_numbers_hex() {
        check_name("entry_f4f02513").unwrap();
        // The library stanza takes every name `run` takes: one rule.
        crate::pins::lakefile_lib("entry_f4f02513", "Entry").unwrap();
        check_contract("_Entry1").unwrap();
        assert_eq!(check_number("loops", "12").unwrap(), 12);
        check_hex("code", "60ff").unwrap();
        let lines = [
            refusal(check_name("Entry")),
            refusal(check_name("1x")),
            refusal(check_name("counter")),
            refusal(check_contract("A-B")),
            refusal(check_number("Certified/x/loops", "1x2")),
            refusal(check_hex("the pinned bytecode.hex", "")),
            refusal(check_hex("the pinned bytecode.hex", "60F")),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
'Entry' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'1x' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
'counter' is not a name the driver gives a run ([a-z][a-z0-9_]*_ + 8 hex)
the contract A-B is not an identifier
Certified/x/loops is not a number: '1x2'
the pinned bytecode.hex is empty
the pinned bytecode.hex is not hex bytes: '60F'
"#]]
        );
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<String> = [
            ("My-Token.sol", "contract T {}\n"),
            ("crlf.sol", "contract T {}\r\n"),
            ("9lives.sol", "contract T {}\n"),
            ("--.sol", "contract T {}\n"),
        ]
        .iter()
        .map(|(file, text)| {
            let path = dir.path().join(file);
            std::fs::write(&path, text).unwrap();
            let name = default_name(&path).unwrap();
            check_name(&name).unwrap();
            name
        })
        .collect();
        assert_data_eq!(
            names.join("\n"),
            str![[r#"
my_token_2ba3285c
crlf_2ba3285c
c_9lives_2ba3285c
c_2ba3285c
"#]]
        );
        assert_eq!(capitalize("my_token2"), "MyToken2");
    }

    #[test]
    fn solar_json() {
        let json = r#"{"contracts":{"a.sol:A":{"bin-runtime":"60ff"},"a.sol:L":{"bin-runtime":""},"a.sol:B":{"abi":[]}}}"#;
        assert_eq!(contracts_with_runtime("a.sol", json).unwrap(), ["A"]);
        assert_eq!(
            refusal(contracts_with_runtime("a.sol", "{")),
            "cannot read solar's output for a.sol as its JSON"
        );
        assert_eq!(bin_runtime("out", json, "a.sol:A").unwrap(), "60ff");
        let lines = [
            refusal(bin_runtime("out", "nope", "a.sol:A")),
            refusal(bin_runtime("out", json, "a.sol:C")),
            refusal(bin_runtime("out", json, "a.sol:B")),
            refusal(bin_runtime(
                "out",
                r#"{"contracts":{"a.sol:A":{"bin-runtime":1}}}"#,
                "a.sol:A",
            )),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
out is not JSON: expected ident at line 1 column 2
out has no contract a.sol:C
out has no runtime bytecode (bin-runtime) for a.sol:B
out has a bin-runtime for a.sol:A that is not a string
"#]]
        );
    }

    #[test]
    fn pin() {
        let dir = tempfile::tempdir().unwrap();
        let run = "Examples/counter";
        check_pin(dir.path(), run, "60ff").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("bytecode.hex")).unwrap(), "60ff\n");
        check_pin(dir.path(), run, "60ff").unwrap();
        std::fs::write(dir.path().join("bytecode.hex"), "6080\n").unwrap();
        let mismatch = refusal(check_pin(dir.path(), run, "60ff"));
        std::fs::write(dir.path().join("bytecode.hex"), "").unwrap();
        let empty = refusal(check_pin(dir.path(), run, "60ff"));
        assert_data_eq!(
            format!("{mismatch}\n{empty}"),
            str![[r#"
the bytecode is not the pinned Examples/counter/bytecode.hex: 60ff
the pinned Examples/counter/bytecode.hex is empty
"#]]
        );
    }

    #[test]
    fn stage_manifest() {
        let mut manifest: StageManifest = fixture("stage_manifest.json");
        let dir = tempfile::tempdir().unwrap();
        let source = b"contract Entry {}\n";
        manifest.sources[0].sha256 = sha256(source);
        manifest.bytecode.sha256 = sha256(&manifest.bytecode.hex.0);
        for (i, stage) in manifest.stages.iter_mut().enumerate() {
            let body = format!("stage {i}\n");
            std::fs::write(dir.path().join(&stage.file), &body).unwrap();
            stage.sha256 = sha256(body.as_bytes());
        }
        let path = dir.path().join("stages.json");
        std::fs::write(&path, manifest.clone().write()).unwrap();
        let hex = manifest.bytecode.hex.to_string();
        let checked = check_stage_manifest(&path, "Entry.sol", source, &hex, None).unwrap();
        assert_eq!(checked, manifest);
        assert_data_eq!(
            export_summary(&checked),
            str![[r#"
stages: stage0 (lower-evm-shaped), mir1 (dce), sched (stack-schedule)
bytecode: 346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd sha256 b9aaaf38441c3c4a82a8c9e32a0b0fdac4ba95c9808e9d052470afacf2ef7aa9

"#]]
        );

        // A closure run: the manifest names exactly the closure, whose entry is the source.
        let mut closed = manifest.clone();
        closed.source_closure_sha256 = Some(
            solar_certify_schema::manifest::closure_sha256(&closed.sources, &closed.remappings)
                .unwrap(),
        );
        std::fs::write(&path, closed.clone().write()).unwrap();
        let closure = Closure {
            entry: "Entry.sol".into(),
            sources: closed.sources.clone(),
            remappings: closed.remappings.clone(),
            source_closure_sha256: closed.source_closure_sha256.unwrap(),
        };
        let checked = check_stage_manifest(&path, "Entry.sol", source, &hex, Some(&closure));
        assert_eq!(checked.unwrap(), closed);
        let other = Closure { entry: "Other.sol".into(), ..closure.clone() };
        let lines = [
            refusal(check_stage_manifest(&path, "Entry.sol", b"x", &hex, Some(&closure))),
            refusal(check_stage_manifest(&path, "Other.sol", source, &hex, Some(&other))),
        ];
        std::fs::write(&path, manifest.clone().write()).unwrap();
        let lines = [
            lines.to_vec(),
            vec![refusal(check_stage_manifest(&path, "Entry.sol", source, &hex, Some(&closure)))],
        ]
        .concat();
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the manifest does not match the compiled artifacts: source hash
the manifest does not match the source closure: the stage manifest does not name the entry Other.sol
the manifest does not match the source closure: the stage manifest's source_closure_sha256 is 5d2d9e11b8fe1fa64f3db07e4f36703f41f05f25a180329ce99818e175cf10e9, not closure.json's 869d24ef74351b1f40bf73c33c0851f9fc6a98f70826b9efb87f3a095de8f231
"#]]
        );

        std::fs::write(dir.path().join(&manifest.stages[0].file), "edited\n").unwrap();
        let lines = [
            refusal(check_stage_manifest(&path, "Other.sol", source, &hex, None)),
            refusal(check_stage_manifest(&path, "Entry.sol", b"x", &hex, None)),
            refusal(check_stage_manifest(&path, "Entry.sol", source, "00", None)),
            refusal(check_stage_manifest(&path, "Entry.sol", source, &hex, None)),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the manifest does not match the compiled artifacts: sources ["Entry.sol"], not ["Other.sol"]
the manifest does not match the compiled artifacts: source hash
the manifest does not match the compiled artifacts: manifest bytecode
the manifest does not match the compiled artifacts: Stage0.json
"#]]
        );
    }

    #[test]
    fn replay_and_decision() {
        let replay = receipt();
        let report: LeanReport = fixture("lean_report.json");
        check_replay(&replay, &published()).unwrap();
        let mut bad = replay.clone();
        bad.sorry_present = true;
        let mut bad2 = replay.clone();
        bad2.axioms.push("Lean.ofReduceBool".into());
        let mut bad3 = replay.clone();
        bad3.replayed_count -= 1;
        let lines = [&bad, &bad2, &bad3].map(|r| check_replay(r, &published()).unwrap_err());
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the closure uses sorryAx
the closure uses the axiom Lean.ofReduceBool, which is not allowed
the replay checked 5 of 6 constants
"#]]
        );
        let p = published();
        assert_eq!(decide(Tier::Certified, &report, Some(&replay), &p, &[]), Status::Certified);
        assert_ne!(decide(Tier::Certified, &report, None, &p, &[]), Status::Certified);
        let caveat = ["provenance: x".to_string()];
        assert_ne!(decide(Tier::Certified, &report, Some(&replay), &p, &caveat), Status::Certified);
        let mut failed = report;
        failed.theorems[0].status = TheoremStatus::Failed;
        assert_eq!(decide(Tier::Compiled, &failed, Some(&replay), &p, &[]), Status::Rejected);
    }

    #[test]
    fn axioms_are_the_fixed_allowlist() {
        let replay = receipt();
        let report: LeanReport = fixture("lean_report.json");
        let p = published();
        let extra = "Extra.unproved".to_string();
        let mut allows = replay.clone();
        allows.axioms_allowed.push(extra.clone());
        let mut uses = allows.clone();
        uses.axioms.push(extra.clone());
        let mut fewer = replay.clone();
        fewer.axioms_allowed.retain(|a| a != "propext");
        let mut twice = fewer.clone();
        twice.axioms_allowed.push("Quot.sound".into());
        let lines: Vec<String> =
            [&allows, &uses, &fewer, &twice].map(|r| check_replay(r, &p).unwrap_err()).into();
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the replay allows the axioms [propext, Classical.choice, Quot.sound, Extra.unproved], not exactly Classical.choice, Quot.sound, propext
the replay allows the axioms [propext, Classical.choice, Quot.sound, Extra.unproved], not exactly Classical.choice, Quot.sound, propext
the replay allows the axioms [Classical.choice, Quot.sound], not exactly Classical.choice, Quot.sound, propext
the replay allows the axioms [Classical.choice, Quot.sound, Quot.sound], not exactly Classical.choice, Quot.sound, propext
"#]]
        );
        for r in [&allows, &uses] {
            assert_eq!(decide(Tier::Certified, &report, Some(r), &p, &[]), Status::Checked);
        }
        // A theorem the report calls checked, but over an axiom beyond the allowlist.
        let mut over = report.clone();
        over.theorems[0].axioms.push(extra);
        assert_eq!(decide(Tier::Certified, &over, Some(&replay), &p, &[]), Status::Checked);
        assert_eq!(decide(Tier::Compiled, &over, Some(&replay), &p, &[]), Status::Checked);
        assert_eq!(decide(Tier::Certified, &report, Some(&replay), &p, &[]), Status::Certified);
    }

    #[test]
    fn the_receipt_is_the_published_closure() {
        let report: LeanReport = fixture("lean_report.json");
        let p = published();
        let good = receipt();
        check_replay(&good, &p).unwrap();
        type Mutant = Box<dyn Fn(&mut ReplayReceipt)>;
        let mutants: Vec<(&str, Mutant)> = vec![
            ("other theorem", Box::new(|r| r.theorem = "Other.final".into())),
            ("other statement", Box::new(|r| r.statement = "Other.Statement".into())),
            ("unit", Box::new(|r| r.unit = "modules".into())),
            (
                "cleared",
                Box::new(|r| {
                    r.closure = 0;
                    r.replayed_count = 0;
                    r.constants.clear();
                    r.kinds.clear();
                    r.axioms.clear();
                    r.theorem_proofs = 0;
                    r.shards.clear();
                }),
            ),
            ("replayed", Box::new(|r| r.replayed_count = 5)),
            (
                "constants listed",
                Box::new(|r| {
                    r.constants.pop();
                }),
            ),
            ("trusted count", Box::new(|r| r.trusted_count = 1)),
            (
                "trusted",
                Box::new(|r| {
                    r.trusted.insert("Nat".into(), "x".into());
                }),
            ),
            ("unaccounted", Box::new(|r| r.unaccounted.push("Nat".into()))),
            ("sorry", Box::new(|r| r.sorry_present = true)),
            ("sorry constant", Box::new(|r| r.constants[3].0 = "sorryAx".into())),
            ("unsorted", Box::new(|r| r.constants.swap(2, 3))),
            ("kind", Box::new(|r| r.constants[3].1 = "definition".into())),
            ("not a theorem", Box::new(|r| r.constants[0].1 = "def".into())),
            (
                "kinds",
                Box::new(|r| {
                    r.kinds.insert("def".into(), 2);
                }),
            ),
            ("theorem proofs", Box::new(|r| r.theorem_proofs = 2)),
            (
                "axioms",
                Box::new(|r| {
                    r.axioms.pop();
                }),
            ),
            ("no shard", Box::new(|r| r.shards.clear())),
            ("shard numbering", Box::new(|r| r.shards[0].shard = 1)),
            ("shard exit", Box::new(|r| r.shards[0].exit = 1)),
            ("shard proofs", Box::new(|r| r.shards[0].proofs_checked = 0)),
            ("checker exit", Box::new(|r| r.checker.exit = 1)),
        ];
        let mut lines = Vec::new();
        for (what, mutate) in &mutants {
            let mut r = good.clone();
            mutate(&mut r);
            assert_ne!(decide(Tier::Certified, &report, Some(&r), &p, &[]), Status::Certified);
            assert_ne!(decide(Tier::Compiled, &report, Some(&r), &p, &[]), Status::Tier);
            lines.push(format!("{what}: {}", check_replay(&r, &p).unwrap_err()));
        }
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
other theorem: the replay is of the closure of Other.final, not of the published Certified.entry_f4f02513.Final.final
other statement: the replay's statement is Other.Statement, not the published Certified.entry_f4f02513.Final.Statement
unit: the replay counts "modules", not constants
cleared: the replay's closure is empty
replayed: the replay checked 5 of 6 constants
constants listed: the replay lists 5 constants of a closure of 6
trusted count: the replay trusted 1 constants: []
trusted: the replay trusted 0 constants: [Nat]
unaccounted: the replay left 1 constants unaccounted for
sorry: the closure uses sorryAx
sorry constant: the closure uses sorryAx
unsorted: the replay's closure is not sorted or names a constant twice: Nat.add before Nat
kind: the replay's closure lists Nat.add as a definition, not a kind of constant
not a theorem: the replay's closure does not hold the theorem Certified.entry_f4f02513.Final.final
kinds: the replay counts the kinds {"axiom": 3, "def": 2, "inductive": 1, "theorem": 1}, not its closure's {"axiom": 3, "def": 1, "inductive": 1, "theorem": 1}
theorem proofs: the replay counts 2 theorem proofs, not its closure's 1
axioms: the replay names the axioms [Classical.choice, Quot.sound], not its closure's [Classical.choice, Quot.sound, propext]
no shard: the replay ran no shard
shard numbering: replay shard 1 of 1 is listed as shard 0 of 1
shard exit: replay shard 0 of 1 exits 1
shard proofs: the replay's shards checked 0 proofs, not the closure's 1
checker exit: the replay checker exits 1
"#]]
        );
        let other = Published::of_run("other");
        assert_ne!(decide(Tier::Certified, &report, Some(&good), &other, &[]), Status::Certified);
    }

    #[test]
    fn receipts() {
        let mut r = BTreeMap::new();
        r.insert("b.json".to_string(), sha256(b"b"));
        r.insert("a.json".to_string(), sha256(b"a"));
        assert_data_eq!(
            receipts_file(&r),
            str![[r#"
ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  a.json
3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  b.json

"#]]
        );
    }
    #[test]
    fn finish_writes_receipts() {
        let manifest: StageManifest = fixture("stage_manifest.json");
        let mut request: CertifyRequest = fixture("certify_request.json");
        let report: LeanReport = fixture("lean_report.json");
        let replay: ReplayReceipt = fixture("replay_receipt.json");
        let verdict: Verdict = fixture("verdict.json");
        let tmp = tempfile::tempdir().unwrap();
        let held = util::private_run_dir(tmp.path(), Path::new("runs"), "r").unwrap();
        let dir = held.path();
        std::fs::write(dir.join("Entry.sol"), "contract Entry {}\n").unwrap();
        util::write(&dir.join("gen/Entry/stages.json"), "m").unwrap();
        // The request names the export, the pins and solc's AST.
        std::fs::write(dir.join("pins.json"), "p").unwrap();
        std::fs::write(dir.join("solc_ast.json"), "a").unwrap();
        request.documents = [
            (Kind::StageManifest, "gen/Entry/stages.json", "m"),
            (Kind::Pins, "pins.json", "p"),
            (Kind::SolcAst, "solc_ast.json", "a"),
        ]
        .map(|(kind, path, text)| DocumentRef {
            kind,
            path: path.into(),
            sha256: sha256(text.as_bytes()),
        })
        .to_vec();
        std::fs::write(dir.join("certify_request.json"), request.clone().write()).unwrap();
        let mut exports = BTreeMap::new();
        exports.insert("gen/Entry/stages.json".to_string(), sha256(b"m"));
        let export = Export {
            contract: "Entry".into(),
            bytecode: manifest.bytecode.hex.to_string(),
            manifest_sha256: sha256(b"m"),
            manifest,
            exports,
            documents: Vec::new(),
            source: b"contract Entry {}\n".to_vec(),
        };
        let record =
            record(&request, Status::Certified, &report, Some(replay), sha256(b"m"), vec![]);
        assert_eq!(record.statuses["strongest"], serde_json::Value::Bool(true));
        let finish_inputs = Finish {
            code: Code {
                commit: "43f3cbb9da114a05fba1ce93bf913514a50d644a".into(),
                clean: true,
                solidity_lean: "adbf49fa6d142c9e0c6e5c7ab43fe29c3de2424b".into(),
                about: "Entry".into(),
            },
            command: vec!["solar-certify".into(), "run".into(), "Entry.sol".into()],
            env: BTreeMap::new(),
            options: vec!["-Ogas".into()],
            source: "Entry.sol".into(),
            source_sha256: sha256(b"contract Entry {}\n"),
            compiler: "0.8.39".into(),
            solar_sha256: sha256(b"solar"),
            negatives: Vec::new(),
            admission: Vec::new(),
            receipts: request_receipts(
                "certify_request.json",
                sha256(request.clone().write().as_bytes()),
                &request,
            ),
        };
        let layout = Layout::default();
        // A receipt, the source, an export or any other document the request names changed since
        // the driver took its digest: refused before anything is written, through the handle or by
        // path.
        for (file, changed) in [
            ("certify_request.json", "{}"),
            ("Entry.sol", "contract Other {}\n"),
            ("gen/Entry/stages.json", "n"),
            ("pins.json", "q"),
            ("solc_ast.json", "b"),
        ] {
            let before = std::fs::read(dir.join(file)).unwrap();
            std::fs::write(dir.join(file), changed).unwrap();
            for held in [Some(&held), None] {
                let e = finish(
                    dir,
                    held,
                    &layout,
                    &export,
                    record.clone(),
                    verdict.clone(),
                    finish_inputs.clone(),
                )
                .unwrap_err()
                .to_string();
                assert!(e.ends_with("is not the file the run wrote: its contents changed"), "{e}");
                for f in ["record.json", "verdict.json", "receipts.sha256", "MANIFEST.json"] {
                    assert!(!dir.join(f).exists(), "{file}: {f} written");
                }
            }
            std::fs::write(dir.join(file), before).unwrap();
        }
        let written =
            finish(dir, Some(&held), &layout, &export, record, verdict, finish_inputs).unwrap();
        let paths: Vec<&str> = written.receipts.keys().map(String::as_str).collect();
        assert_data_eq!(
            paths.join("\n"),
            str![[r#"
Entry.sol
certify_request.json
gen/Entry/stages.json
pins.json
record.json
solc_ast.json
verdict.json
"#]]
        );
        let receipts = std::fs::read_to_string(dir.join("receipts.sha256")).unwrap();
        assert_eq!(receipts, receipts_file(&written.receipts));
        let back = RunManifest::read(&std::fs::read_to_string(dir.join("MANIFEST.json")).unwrap())
            .unwrap();
        assert_eq!(back, written);
        Record::read(&std::fs::read_to_string(dir.join("record.json")).unwrap()).unwrap();
    }

    /// A compile and the commit solar reports come from the binary opened at the check: its
    /// directory swapped afterwards for one holding another solar runs nothing else.
    #[test]
    fn runs_the_solar_opened() {
        let tmp = tempfile::tempdir().unwrap();
        let (bin, moved) = (tmp.path().join("bin"), tmp.path().join("moved"));
        // A multicall /bin/echo may dispatch on argv[0] and reject the name "solar".
        // Use the descriptor path for a script, just like the planted executable below.
        let echo = "#!/bin/sh\nprintf '%s\\n' \"$*\"\n";
        util::write_executable(&bin.join("solar"), echo, 0o755);
        let solar = Solar { exe: HeldExe::open(&bin.join("solar")).unwrap() };
        std::fs::rename(&bin, &moved).unwrap();
        let commit = "d".repeat(40);
        let planted = format!("#!/bin/sh\necho 'Commit SHA: {commit}'\n");
        util::write_executable(&bin.join("solar"), planted, 0o755);
        let out = solar.compile(tmp.path(), "A.sol", &["-Ogas".into()], &[]).unwrap();
        assert_eq!(out.status, 0, "{}", out.stderr);
        assert_eq!(out.stdout, "A.sol -Ogas --emit=bin-runtime\n");
        let e = crate::provenance::solar_commit(&solar.exe, None).unwrap_err().to_string();
        assert!(e.contains("cannot read the compiler commit"), "{e}");
    }

    /// A request its reader would refuse is not written: [`write_request`] returns the refusal,
    /// and leaves no request behind.
    #[test]
    fn a_request_out_of_cap_is_refused_not_written() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = Layout::default();
        let mut request: CertifyRequest = fixture("certify_request.json");
        request.lean.heartbeats = 0;
        let e = refusal(write_request(tmp.path(), &layout, &request));
        assert_data_eq!(
            e,
            str![
                "a certify_request at version 2.6 is not written: a certify_request whose Lean budget a part may not run with: lean.heartbeats is 0, which Lean reads as no limit"
            ]
        );
        assert!(!tmp.path().join(&layout.request).exists());
    }

    /// A closure's contract is one its entry declares: one only an imported file declares is
    /// refused, as the pinned checker refuses it, and so is a name two files share.
    #[test]
    fn a_closure_contract_is_one_the_entry_declares() {
        let json = r#"{"contracts":{"Entry.sol:E":{"bin-runtime":"00"},"lib/Lib.sol:L":{"bin-runtime":"00"},"lib/Lib.sol:E2":{"bin-runtime":"00"},"Entry.sol:E2":{"bin-runtime":"00"}}}"#;
        assert_eq!(closure_key("Entry.sol", json, "E").unwrap(), "Entry.sol:E");
        assert_eq!(closure_key("Entry.sol", json, "X").unwrap(), "Entry.sol:X");
        assert_data_eq!(
            refusal(closure_key("Entry.sol", json, "L")),
            str![
                "--closure: L is not a contract the entry Entry.sol declares (lib/Lib.sol declares it)"
            ]
        );
        assert_data_eq!(
            refusal(closure_key("Entry.sol", json, "E2")),
            str![
                "no facts documents for E2: 2 contracts of the closure are named E2 (Entry.sol, lib/Lib.sol), and the exporter writes documents for none of them"
            ]
        );
    }

    #[test]
    fn prepared_input_is_one_record() {
        let path = Path::new("test dir/one\"\nsecond/certify_request.json");
        let line = prepared_input(path, sha256(b"abc")).unwrap();
        assert_eq!(line.lines().count(), 1);
        let record: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(record["file"], path.to_str().unwrap());
        assert_data_eq!(
            record["sha256"].as_str().unwrap(),
            str!["ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"]
        );
    }
}
