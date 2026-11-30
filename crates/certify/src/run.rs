//! A run's inputs and outputs: the checks of its arguments and solar options, the compile and the
//! export, the checks that bind the exported documents to the source and the bytecode, the
//! [`CertifyRequest`] Lean reads, and the record, verdict and receipt manifest the run leaves.
//!
//! Ports `scripts/certify`'s step 3 and the end of a run, and `tools/certify/inputs.sh`'s checks,
//! with their messages. Every refusal is an [`Error::Refused`] whose message the binary prints
//! after `certify: error: `.

use crate::{
    Error, Result,
    util::{self, sha256},
};
use solar_certify_schema::{
    Body, Kind, Sha256,
    lean::{LeanReport, ReplayReceipt, TheoremStatus},
    manifest::{SourceFile, StageManifest, closure_sha256},
    request::{CertifyRequest, DocumentRef, LeanOptions, Tier},
    run::{Admission, Code, Hashes, Record, RunManifest, Status, Verdict},
};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    process::Command,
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
const DRIVER_OPTIONS: &[&str] = &[
    "--emit",
    "-Zemit-lean-stages",
    "-Zemit-certify-facts",
    "-Zlean-stages-namespace",
    "--out-dir",
];

/// Where the driver keeps each run's directory, relative to the solidity-lean checkout: outside
/// its source tree, so that the exporter's files never meet the modules Lean writes for the run
/// (`Certified/NAME/...`) or a committed export.
pub const RUNS_DIR: &str = ".lake/certify-runs";

/// The directory of run `name`, relative to the solidity-lean checkout: the export, the request
/// and every document it names, Lean's reports, the record and the verdict.
pub fn run_dir(name: &str) -> String {
    format!("{RUNS_DIR}/{name}")
}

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
    let base: String = stem
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' })
        .collect();
    let base = base.trim_matches('_');
    let base = match base.chars().next() {
        None => "c".to_string(),
        Some(c) if !c.is_ascii_lowercase() => format!("c_{base}"),
        Some(_) => base.to_string(),
    };
    Ok(format!("{base}_{}", &digest[..8]))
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

/// Where a run's files live, relative to its directory ([`run_dir`]).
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
            report: "lean_report.json".into(),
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
#[derive(Clone, Debug)]
pub struct Solar {
    /// The binary.
    pub path: PathBuf,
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
        let out = Command::new(&self.path)
            .current_dir(dir)
            .arg(source)
            .args(options)
            .arg("--emit=bin-runtime")
            .args(extra)
            .output()
            .map_err(|e| Error::io(format!("running {}", self.path.display()), e))?;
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
    /// What [`check_provenance`] checked the stage manifest against: only it makes one, so every
    /// [`Export`], and every record [`finish`] writes from one, passed it.
    pub provenance: Provenance,
}

/// Step 3: in `root` (the solidity-lean checkout), compiles `source` (relative to `root`) with
/// `options`, picks the contract, exports its stages and facts into the run's directory `run`
/// (relative to `root`) under the run's own namespace (`SolarTV.Export.NAME`), or the one the
/// run's `inputs/shape.json` names ([`export_namespace`]), refuses when the export flags change the
/// bytecode or when it is not the pin `inputs/bytecode.hex` (written when missing), and checks the
/// stage manifest against the source, the bytecode, the namespace and the run's provenance
/// ([`check_provenance`]: `compiler`, the solar that ran, and the arguments it ran with). Every
/// route of a run, the loop routes included, starts from this export. `stderr` gets solar's
/// diagnostics and the detail of a refusal.
#[allow(clippy::too_many_arguments)]
pub fn compile_and_export(
    solar: &Solar,
    root: &Path,
    inputs: &str,
    run: &str,
    name: &str,
    source: &str,
    contract: Option<&str>,
    options: &[String],
    layout: &Layout,
    compiler: &RunCompiler,
    stderr: &mut dyn std::io::Write,
) -> Result<Export> {
    let dir = root.join(run);
    let inputs_dir = root.join(inputs);
    let namespace = crate::scan::run_prefix(name)?;
    let plain = solar.compile(root, source, options, &[])?;
    if plain.status != 0 {
        let _ = stderr.write_all(plain.stderr.as_bytes());
        return Err(Error::refused(format!(
            "solar does not compile {source} (exit {})",
            plain.status
        )));
    }
    let contract = match contract {
        Some(c) => c.to_string(),
        None => match <[String; 1]>::try_from(contracts_with_runtime(source, &plain.stdout)?) {
            Ok([c]) => c,
            Err(_) => {
                return Err(Error::refused(format!(
                    "{source} has no single contract with runtime code; name one with --contract"
                )));
            }
        },
    };
    let key = format!("{source}:{contract}");
    let bytecode = bin_runtime("solar's output", &plain.stdout, &key).map_err(|e| {
        let _ = writeln!(stderr, "certify: error: {e}");
        Error::refused(format!("{source} has no contract {contract} with runtime bytecode (above)"))
    })?;
    check_hex(&format!("the runtime bytecode solar emits for {contract}"), &bytecode)?;
    // NOTE: the pin is compared before the export, so that a stale pin fails without exporting;
    // it is written only once the export left the bytecode as it is.
    let pinned = inputs_dir.join("bytecode.hex").exists();
    if pinned {
        check_pin(&inputs_dir, inputs, &bytecode)?;
    }

    for d in [&layout.stages_dir, &layout.facts_dir] {
        let p = dir.join(d);
        if p.exists() {
            std::fs::remove_dir_all(&p)
                .map_err(|e| Error::io(format!("removing {}", p.display()), e))?;
        }
    }
    // A run whose statement names its export's namespace is exported under that one.
    let namespace =
        export_namespace(&inputs_dir.join("shape.json"), inputs, &contract)?.unwrap_or(namespace);
    let flags = [
        format!("-Zemit-lean-stages={run}/{}", layout.stages_dir),
        format!("-Zemit-certify-facts={run}/{}", layout.facts_dir),
        format!("-Zlean-stages-namespace={namespace}"),
    ];
    let exported = solar.compile(root, source, options, &flags)?;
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
    if !pinned {
        check_pin(&inputs_dir, inputs, &bytecode)?;
    }

    let source_bytes = util::read(&root.join(source))?;
    let manifest_rel = layout.stage_manifest(&contract);
    let manifest_path = dir.join(&manifest_rel);
    if !manifest_path.is_file() {
        return Err(Error::refused(format!("the exporter wrote no {run}/{manifest_rel}")));
    }
    let manifest_bytes = util::read(&manifest_path)?;
    let mut arguments = vec![source.to_string()];
    arguments.extend(options.iter().cloned());
    arguments.push("--emit=bin-runtime".into());
    arguments.extend(flags.iter().cloned());
    let expected = Expected {
        source,
        source_bytes: &source_bytes,
        bytecode: &bytecode,
        compiler,
        arguments,
        options,
    };
    let (manifest, provenance) = check_provenance(&manifest_path, &expected)?;
    let want = crate::scan::of_contract(&contract, &namespace);
    if manifest.namespace != want {
        return Err(Error::refused(format!(
            "the export's namespace is {}, not the run's {want}",
            manifest.namespace
        )));
    }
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
            return Err(Error::refused(format!("the exporter wrote no {run}/{rel}")));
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
    Ok(Export { contract, bytecode, manifest, manifest_sha256, exports, documents, provenance })
}

/// The prefix `-Zlean-stages-namespace` takes for a run whose `shape.json` (at `path`, named
/// `dir/shape.json` in messages) names its export's namespace (`export_ns`, such as
/// `SolarTV.Export.NAME.C`): the namespace without its last segment, which must be `contract` or
/// `«contract»`. `None` without a `shape.json`, an `export_ns` or with an empty one. Ports
/// `scripts/certify`'s step 3: the run is exported under the namespace its statement names, so its
/// modules never meet another export of a contract with the same name in one Lean environment.
pub fn export_namespace(path: &Path, dir: &str, contract: &str) -> Result<Option<String>> {
    if !path.is_file() {
        return Ok(None);
    }
    let unreadable = || Error::refused(format!("cannot read {dir}/shape.json"));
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
/// are exactly `source` with the digest of `source_bytes`, its bytecode is `bytecode` with that
/// digest, and each stage file next to it has its recorded digest.
pub fn check_stage_manifest(
    path: &Path,
    source: &str,
    source_bytes: &[u8],
    bytecode: &str,
) -> Result<StageManifest> {
    let mismatch = |what: String| {
        Error::refused(format!("the manifest does not match the compiled artifacts: {what}"))
    };
    let manifest =
        StageManifest::read(&util::read_to_string(path)?).map_err(|e| mismatch(e.to_string()))?;
    let paths: Vec<&str> = manifest.sources.iter().map(|s| s.path.as_str()).collect();
    if paths != [source] {
        return Err(mismatch(format!("sources {paths:?}, not [{source:?}]")));
    }
    if manifest.sources[0].sha256 != sha256(source_bytes) {
        return Err(mismatch("source hash".into()));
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

/// The solar a run compiled with, as the driver found it before the compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunCompiler {
    /// The commit its `--version` reports.
    pub commit: String,
    /// Its SHA-256, hashed before the compile.
    pub binary_sha256: Sha256,
    /// Whether a build of an unclean tree (`compiler.tree_clean` false) is accepted: only a
    /// scratch run, `--prepare-only` with `CERTIFY_ALLOW_FOREIGN_SOLAR=1`, which writes no record.
    pub allow_unclean: bool,
}

/// What [`check_provenance`] compares a stage manifest with.
#[derive(Clone, Debug)]
pub struct Expected<'a> {
    /// The source, as the compile named it.
    pub source: &'a str,
    /// Its bytes.
    pub source_bytes: &'a [u8],
    /// The runtime bytecode the compile printed.
    pub bytecode: &'a str,
    /// The solar that ran.
    pub compiler: &'a RunCompiler,
    /// Every argument the driver ran solar with, after the program: the source, the options,
    /// `--emit=bin-runtime` and the export flags.
    pub arguments: Vec<String>,
    /// The run's solar options.
    pub options: &'a [String],
}

/// A stage manifest's provenance, checked by [`check_provenance`]: the solar that ran and the
/// options it ran with. Only [`check_provenance`] makes one.
// NOTE: a private field rather than `#[non_exhaustive]`, so that no other module of this crate
// makes one either.
#[allow(clippy::manual_non_exhaustive)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    /// The compiler commit.
    pub commit: String,
    /// The solar binary's SHA-256.
    pub binary_sha256: Sha256,
    /// The run's solar options.
    pub options: Vec<String>,
    checked: (),
}

/// The value the options give `long` (`--flag VALUE`, `--flag=VALUE`) or `short` (`-FVALUE`,
/// `-F=VALUE`, `-F VALUE`), the last one when given twice; `None` when they give none.
pub fn option_value(options: &[String], long: &str, short: Option<&str>) -> Option<String> {
    let mut found = None;
    let mut words = options.iter();
    while let Some(o) = words.next() {
        if o == long || short.is_some_and(|s| o == s) {
            found = words.next().cloned();
        } else if let Some(v) = o.strip_prefix(long).and_then(|r| r.strip_prefix('=')) {
            found = Some(v.to_string());
        } else if let Some(s) = short
            && let Some(v) = o.strip_prefix(s)
            && !v.is_empty()
        {
            found = Some(v.strip_prefix('=').unwrap_or(v).to_string());
        }
    }
    found
}

/// The provenance check every route of a run passes before anything reads its export. The
/// stage manifest at `path` is checked against the compiled artifacts ([`check_stage_manifest`]:
/// its sources, its bytecode and each stage document's digest) and against the run: its compiler
/// is the solar that ran (the commit, the binary's SHA-256 and a clean tree, unless
/// [`RunCompiler::allow_unclean`]), its `arguments` are exactly the ones the driver ran solar
/// with, its `evm_version` and `optimization` are the ones the options state (`--evm-version`,
/// `-O` or `--optimize`; an option the run leaves out leaves solar's default), it names no
/// remapping, and its `source_closure_sha256` is the closure of its sources.
pub fn check_provenance(path: &Path, expect: &Expected<'_>) -> Result<(StageManifest, Provenance)> {
    let manifest = check_stage_manifest(path, expect.source, expect.source_bytes, expect.bytecode)?;
    let refuse =
        |what: String| Error::refused(format!("the stage manifest does not match the run: {what}"));
    let compiler = &manifest.compiler;
    let ran = expect.compiler;
    match compiler.commit.as_deref() {
        None => return Err(refuse("it names no compiler commit".into())),
        Some(c) if c != ran.commit => {
            return Err(refuse(format!(
                "compiler commit {c}, not {}, the commit of the solar that ran",
                ran.commit
            )));
        }
        Some(_) => {}
    }
    if compiler.binary_sha256 != ran.binary_sha256 {
        return Err(refuse(format!(
            "compiler binary {}, not {}, the SHA-256 of the solar that ran",
            compiler.binary_sha256, ran.binary_sha256
        )));
    }
    if !compiler.tree_clean && !ran.allow_unclean {
        return Err(refuse(
            "the compiler was built from an unclean tree (tree_clean false), which only a scratch run (--prepare-only with CERTIFY_ALLOW_FOREIGN_SOLAR=1) accepts".into(),
        ));
    }
    if manifest.arguments != expect.arguments {
        let (got, want) = (&manifest.arguments, &expect.arguments);
        let at = got.iter().zip(want).position(|(g, w)| g != w);
        return Err(refuse(match at.filter(|_| got.len() == want.len()) {
            Some(i) => format!(
                "argument {i} is {:?}, not {:?}, the one the driver ran solar with",
                got[i], want[i]
            ),
            None => format!("arguments {got:?}, not {want:?}, the ones the driver ran solar with"),
        }));
    }
    let stated = [
        ("evm_version", &manifest.evm_version, option_value(expect.options, "--evm-version", None)),
        (
            "optimization",
            &manifest.optimization,
            option_value(expect.options, "--optimize", Some("-O")),
        ),
    ];
    for (field, got, want) in stated {
        if let Some(want) = want
            && !got.eq_ignore_ascii_case(&want)
        {
            return Err(refuse(format!("{field} {got}, not {want}, the one the options state")));
        }
    }
    if !manifest.remappings.is_empty() {
        return Err(refuse("it names remappings, and the run passes none".into()));
    }
    let closure = closure_sha256(&manifest.sources, &manifest.remappings).map_err(refuse)?;
    match manifest.source_closure_sha256 {
        None => return Err(refuse("it names no source_closure_sha256".into())),
        Some(d) if d != closure => {
            return Err(refuse(format!(
                "source_closure_sha256 {d}, not {closure}, the closure of its sources"
            )));
        }
        Some(_) => {}
    }
    let provenance = Provenance {
        commit: ran.commit.clone(),
        binary_sha256: ran.binary_sha256,
        options: expect.options.to_vec(),
        checked: (),
    };
    Ok((manifest, provenance))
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
        documents,
        constructor_args: Vec::new(),
        lean: LeanOptions { heartbeats: inputs.heartbeats, max_rec_depth: inputs.max_rec_depth },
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
    let text = request.clone().write();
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
    /// The compiler's version string.
    pub compiler: String,
    /// The solar binary's SHA-256.
    pub solar_sha256: Sha256,
    /// The negative controls' outcome lines.
    pub negatives: Vec<String>,
    /// The memory-capped units the run admitted.
    pub admission: Vec<Admission>,
    /// Further receipts the run left (the request, Lean's report...), relative to the run's
    /// directory; each must exist.
    pub receipts: Vec<String>,
}

/// Writes the record, the verdict, `receipts.sha256` and the receipt manifest into `dir`, and
/// returns the manifest.
pub fn finish(
    dir: &Path,
    layout: &Layout,
    export: &Export,
    record: Record,
    verdict: Verdict,
    finish: Finish,
) -> Result<RunManifest> {
    // NOTE: the record states the solar and the options the export's provenance check passed,
    // never others.
    let checked = &export.provenance;
    if finish.code.commit != checked.commit
        || finish.solar_sha256 != checked.binary_sha256
        || finish.options != checked.options
    {
        return Err(Error::refused(
            "the record's compiler or options are not the ones the export's provenance check passed",
        ));
    }
    let record_text = record.clone().write();
    util::write(&dir.join(&layout.record), &record_text)?;
    let verdict_text = verdict.clone().write();
    util::write(&dir.join(&layout.verdict), &verdict_text)?;
    let source_sha256 = util::sha256_file(&dir.join(&finish.source))?;

    let mut receipts = export.exports.clone();
    receipts.insert(layout.record.clone(), sha256(record_text.as_bytes()));
    receipts.insert(layout.verdict.clone(), sha256(verdict_text.as_bytes()));
    receipts.insert(finish.source.clone(), source_sha256);
    for r in &finish.receipts {
        receipts.insert(r.clone(), util::sha256_file(&dir.join(r))?);
    }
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
    util::write(&dir.join(&layout.manifest), manifest.clone().write())?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{IntoData, assert_data_eq, str};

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
        let checked = check_stage_manifest(&path, "Entry.sol", source, &hex).unwrap();
        assert_eq!(checked, manifest);
        assert_data_eq!(
            export_summary(&checked),
            str![[r#"
stages: stage0 (lower-evm-shaped), mir1 (dce), sched (stack-schedule)
bytecode: 346031575f3560e01c80638f51edf8036031576044361060016004351117603157600435156031576024355f5260205ff35b5f5ffd sha256 b9aaaf38441c3c4a82a8c9e32a0b0fdac4ba95c9808e9d052470afacf2ef7aa9

"#]]
        );

        std::fs::write(dir.path().join(&manifest.stages[0].file), "edited\n").unwrap();
        let lines = [
            refusal(check_stage_manifest(&path, "Other.sol", source, &hex)),
            refusal(check_stage_manifest(&path, "Entry.sol", b"x", &hex)),
            refusal(check_stage_manifest(&path, "Entry.sol", source, "00")),
            refusal(check_stage_manifest(&path, "Entry.sol", source, &hex)),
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

    /// Every field the provenance check compares, edited one at a time, is refused; the manifest
    /// as solar wrote it passes.
    #[test]
    fn provenance() {
        let mut manifest: StageManifest = fixture("stage_manifest.json");
        let dir = tempfile::tempdir().unwrap();
        let source = b"contract Entry {}\n";
        manifest.sources[0].sha256 = sha256(source);
        manifest.source_closure_sha256 =
            Some(closure_sha256(&manifest.sources, &manifest.remappings).unwrap());
        for (i, stage) in manifest.stages.iter_mut().enumerate() {
            let body = format!("stage {i}\n");
            std::fs::write(dir.path().join(&stage.file), &body).unwrap();
            stage.sha256 = sha256(body.as_bytes());
        }
        let path = dir.path().join("stages.json");
        let hex = manifest.bytecode.hex.to_string();
        let ran = RunCompiler {
            commit: manifest.compiler.commit.clone().unwrap(),
            binary_sha256: manifest.compiler.binary_sha256,
            allow_unclean: false,
        };
        let options = opts(&["-Ogas", "--evm-version", "osaka"]);
        let check = |m: &StageManifest, ran: &RunCompiler, options: &[String]| {
            std::fs::write(&path, m.clone().write()).unwrap();
            let mut arguments = vec!["Entry.sol".to_string()];
            arguments.extend(options.iter().cloned());
            arguments.push("--emit=bin-runtime".into());
            let expect = Expected {
                source: "Entry.sol",
                source_bytes: source,
                bytecode: &hex,
                compiler: ran,
                arguments,
                options,
            };
            check_provenance(&path, &expect).map(|(_, p)| p)
        };
        let passed = check(&manifest, &ran, &options).unwrap();
        assert_eq!(
            (passed.commit.as_str(), passed.options.as_slice()),
            ("43f3cbb9da114a05fba1ce93bf913514a50d644a", options.as_slice())
        );

        let edit = |f: &dyn Fn(&mut StageManifest)| {
            let mut m = manifest.clone();
            f(&mut m);
            refusal(check(&m, &ran, &options))
        };
        let mut lines = vec![
            edit(&|m| m.compiler.commit = None),
            edit(&|m| m.compiler.commit = Some("0".repeat(40))),
            edit(&|m| m.compiler.binary_sha256 = sha256(b"another solar")),
            edit(&|m| m.compiler.tree_clean = false),
            edit(&|m| m.arguments[1] = "-Osize".into()),
            edit(&|m| m.evm_version = "prague".into()),
            edit(&|m| m.optimization = "size".into()),
            edit(&|m| {
                m.remappings.push(solar_certify_schema::manifest::Remapping {
                    context: String::new(),
                    prefix: "a/".into(),
                    path: "b/".into(),
                })
            }),
            edit(&|m| m.source_closure_sha256 = None),
            edit(&|m| m.source_closure_sha256 = Some(sha256(b"another closure"))),
            edit(&|m| m.stages[0].sha256 = sha256(b"another stage")),
        ];
        // The options state what the manifest must say; the manifest's own arguments agree.
        let mut size = manifest.clone();
        size.arguments[1] = "-Osize".into();
        lines.push(refusal(check(&size, &ran, &opts(&["-Osize", "--evm-version", "osaka"]))));
        size.optimization = "size".into();
        check(&size, &ran, &opts(&["-Osize", "--evm-version", "osaka"])).unwrap();
        // An unclean tree passes only a scratch run.
        let mut unclean = manifest.clone();
        unclean.compiler.tree_clean = false;
        check(&unclean, &RunCompiler { allow_unclean: true, ..ran.clone() }, &options).unwrap();
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the stage manifest does not match the run: it names no compiler commit
the stage manifest does not match the run: compiler commit 0000000000000000000000000000000000000000, not 43f3cbb9da114a05fba1ce93bf913514a50d644a, the commit of the solar that ran
the stage manifest does not match the run: compiler binary bf072d26f08b4c4d380dd4a35f167c43aac56b2f17d7780d7c1c7f4a3d7119eb, not c33437e1024cdd6a86d281104d42bc60657afd911f89be7ecbdc63fabb8f401e, the SHA-256 of the solar that ran
the stage manifest does not match the run: the compiler was built from an unclean tree (tree_clean false), which only a scratch run (--prepare-only with CERTIFY_ALLOW_FOREIGN_SOLAR=1) accepts
the stage manifest does not match the run: argument 1 is "-Osize", not "-Ogas", the one the driver ran solar with
the stage manifest does not match the run: evm_version prague, not osaka, the one the options state
the stage manifest does not match the run: optimization size, not gas, the one the options state
the stage manifest does not match the run: it names remappings, and the run passes none
the stage manifest does not match the run: it names no source_closure_sha256
the stage manifest does not match the run: source_closure_sha256 df450694ee90cd850a514933f65db774c6044a223910c59bdfa4ab8f93e21fff, not 869d24ef74351b1f40bf73c33c0851f9fc6a98f70826b9efb87f3a095de8f231, the closure of its sources
the manifest does not match the compiled artifacts: Stage0.json
the stage manifest does not match the run: optimization gas, not size, the one the options state
"#]]
        );
    }

    #[test]
    fn option_values() {
        let o = |xs: &[&str]| {
            (
                option_value(&opts(xs), "--evm-version", None),
                option_value(&opts(xs), "--optimize", Some("-O")),
            )
        };
        assert_eq!(
            o(&["-Ogas", "--evm-version", "osaka"]),
            (Some("osaka".into()), Some("gas".into()))
        );
        assert_eq!(
            o(&["-O", "size", "--evm-version=prague"]),
            (Some("prague".into()), Some("size".into()))
        );
        assert_eq!(o(&["--optimize=none", "--optimize-runs", "200"]), (None, Some("none".into())));
        assert_eq!(o(&["-O=gas", "-Osize"]), (None, Some("size".into())));
        assert_eq!(o(&["--via-ir"]), (None, None));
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
        let request: CertifyRequest = fixture("certify_request.json");
        let report: LeanReport = fixture("lean_report.json");
        let replay: ReplayReceipt = fixture("replay_receipt.json");
        let verdict: Verdict = fixture("verdict.json");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Entry.sol"), "contract Entry {}\n").unwrap();
        std::fs::write(dir.path().join("certify_request.json"), request.clone().write()).unwrap();
        let mut exports = BTreeMap::new();
        exports.insert("gen/Entry/stages.json".to_string(), sha256(b"m"));
        let export = Export {
            contract: "Entry".into(),
            bytecode: manifest.bytecode.hex.to_string(),
            manifest_sha256: sha256(b"m"),
            manifest,
            exports,
            documents: Vec::new(),
            provenance: Provenance {
                commit: "43f3cbb9da114a05fba1ce93bf913514a50d644a".into(),
                binary_sha256: sha256(b"solar"),
                options: vec!["-Ogas".into()],
                checked: (),
            },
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
            compiler: "0.8.39".into(),
            solar_sha256: sha256(b"solar"),
            negatives: Vec::new(),
            admission: Vec::new(),
            receipts: vec!["certify_request.json".into()],
        };
        let layout = Layout::default();
        // A record of other options or another solar than the provenance check passed is refused.
        for edit in [
            &(|f: &mut Finish| f.options = vec!["-Osize".into()]) as &dyn Fn(&mut Finish),
            &|f| f.solar_sha256 = sha256(b"another solar"),
            &|f| f.code.commit = "0".repeat(40),
        ] {
            let mut other = finish_inputs.clone();
            edit(&mut other);
            let why = finish(dir.path(), &layout, &export, record.clone(), verdict.clone(), other);
            assert_eq!(
                refusal(why),
                "the record's compiler or options are not the ones the export's provenance check passed"
            );
            assert!(!dir.path().join("record.json").exists());
        }
        let written = finish(dir.path(), &layout, &export, record, verdict, finish_inputs).unwrap();
        let paths: Vec<&str> = written.receipts.keys().map(String::as_str).collect();
        assert_data_eq!(
            paths.join("\n"),
            str![[r#"
Entry.sol
certify_request.json
gen/Entry/stages.json
record.json
verdict.json
"#]]
        );
        let receipts = std::fs::read_to_string(dir.path().join("receipts.sha256")).unwrap();
        assert_eq!(receipts, receipts_file(&written.receipts));
        let back =
            RunManifest::read(&std::fs::read_to_string(dir.path().join("MANIFEST.json")).unwrap())
                .unwrap();
        assert_eq!(back, written);
        Record::read(&std::fs::read_to_string(dir.path().join("record.json")).unwrap()).unwrap();
    }
}
