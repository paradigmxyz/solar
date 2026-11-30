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
    manifest::{SourceFile, StageManifest},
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

/// A run's name: lowercase letters, digits and `_`, starting with a letter.
pub fn check_name(name: &str) -> Result<()> {
    let mut bytes = name.bytes();
    let ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(Error::refused(format!("the name {name} is not lowercase letters, digits and _")))
    }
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

/// The default name of a run of `file`: its base name without `.sol`, upper case letters lowered
/// and `-` as `_` (`tr 'A-Z-' 'a-z_'`).
pub fn default_name(file: &Path) -> String {
    let base = file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = base.strip_suffix(".sol").unwrap_or(&base);
    base.chars()
        .map(|c| match c {
            'A'..='Z' => c.to_ascii_lowercase(),
            '-' => '_',
            c => c,
        })
        .collect()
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
}

/// Step 3: in `root` (the solidity-lean checkout), compiles `source` (relative to `root`) with
/// `options`, picks the contract, exports its stages and facts into the run's directory `run`
/// (relative to `root`), refuses when the export flags change the bytecode or when it is not the
/// pin `run/bytecode.hex` (written when missing), and checks the stage manifest against the source
/// and the bytecode. `stderr` gets solar's diagnostics and the detail of a refusal.
#[allow(clippy::too_many_arguments)]
pub fn compile_and_export(
    solar: &Solar,
    root: &Path,
    run: &str,
    source: &str,
    contract: Option<&str>,
    options: &[String],
    layout: &Layout,
    stderr: &mut dyn std::io::Write,
) -> Result<Export> {
    let dir = root.join(run);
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
    let pinned = dir.join("bytecode.hex").exists();
    if pinned {
        check_pin(&dir, run, &bytecode)?;
    }

    for d in [&layout.stages_dir, &layout.facts_dir] {
        let p = dir.join(d);
        if p.exists() {
            std::fs::remove_dir_all(&p)
                .map_err(|e| Error::io(format!("removing {}", p.display()), e))?;
        }
    }
    let flags = [
        format!("-Zemit-lean-stages={run}/{}", layout.stages_dir),
        format!("-Zemit-certify-facts={run}/{}", layout.facts_dir),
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
        check_pin(&dir, run, &bytecode)?;
    }

    let source_bytes = util::read(&root.join(source))?;
    let manifest_rel = layout.stage_manifest(&contract);
    let manifest_path = dir.join(&manifest_rel);
    if !manifest_path.is_file() {
        return Err(Error::refused(format!("the exporter wrote no {run}/{manifest_rel}")));
    }
    let manifest_bytes = util::read(&manifest_path)?;
    let manifest = check_stage_manifest(&manifest_path, source, &source_bytes, &bytecode)?;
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
    Ok(Export { contract, bytecode, manifest, manifest_sha256, exports, documents })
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

/// Whether a kernel replay accounts for its whole closure with the allowed axioms only; the
/// reason when it does not. The allowed axioms are [`ALLOWED_AXIOMS`], whatever the receipt allows.
pub fn check_replay(replay: &ReplayReceipt) -> Result<(), String> {
    if replay.replayed_count != replay.closure {
        return Err(format!(
            "the replay checked {} of {} constants",
            replay.replayed_count, replay.closure
        ));
    }
    if replay.trusted_count != 0 || !replay.trusted.is_empty() {
        return Err(format!("the replay trusted {} constants", replay.trusted_count));
    }
    if !replay.unaccounted.is_empty() {
        return Err(format!(
            "the replay left {} constants unaccounted for",
            replay.unaccounted.len()
        ));
    }
    if replay.sorry_present {
        return Err("the closure uses sorryAx".into());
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
    if let Some(s) = replay.shards.iter().find(|s| s.exit != 0) {
        return Err(format!("replay shard {} of {} exits {}", s.shard, s.of, s.exit));
    }
    if replay.checker.exit != 0 {
        return Err(format!("the replay checker exits {}", replay.checker.exit));
    }
    Ok(())
}

/// The status a run reaches from Lean's report and the replay: the requested tier only when every
/// theorem checked within [`ALLOWED_AXIOMS`] and the replay accounts for the closure; `REJECTED`
/// when a theorem failed or was refuted; `CHECKED` otherwise. A run with caveats never reaches
/// `CERTIFIED`.
pub fn decide(
    tier: Tier,
    report: &LeanReport,
    replay: Option<&ReplayReceipt>,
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
    let replayed = replay.is_some_and(|r| check_replay(r).is_ok());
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
        check_contract("_Entry1").unwrap();
        assert_eq!(check_number("loops", "12").unwrap(), 12);
        check_hex("code", "60ff").unwrap();
        let lines = [
            refusal(check_name("Entry")),
            refusal(check_name("1x")),
            refusal(check_contract("A-B")),
            refusal(check_number("Certified/x/loops", "1x2")),
            refusal(check_hex("the pinned bytecode.hex", "")),
            refusal(check_hex("the pinned bytecode.hex", "60F")),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the name Entry is not lowercase letters, digits and _
the name 1x is not lowercase letters, digits and _
the contract A-B is not an identifier
Certified/x/loops is not a number: '1x2'
the pinned bytecode.hex is empty
the pinned bytecode.hex is not hex bytes: '60F'
"#]]
        );
        assert_eq!(default_name(Path::new("dir/My-Token.sol")), "my_token");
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

    #[test]
    fn replay_and_decision() {
        let replay: ReplayReceipt = fixture("replay_receipt.json");
        let report: LeanReport = fixture("lean_report.json");
        check_replay(&replay).unwrap();
        let mut bad = replay.clone();
        bad.sorry_present = true;
        let mut bad2 = replay.clone();
        bad2.axioms.push("Lean.ofReduceBool".into());
        let mut bad3 = replay.clone();
        bad3.replayed_count -= 1;
        let lines = [
            check_replay(&bad).unwrap_err(),
            check_replay(&bad2).unwrap_err(),
            check_replay(&bad3).unwrap_err(),
        ];
        assert_data_eq!(
            lines.join("\n").raw(),
            str![[r#"
the closure uses sorryAx
the closure uses the axiom Lean.ofReduceBool, which is not allowed
the replay checked 36503 of 36504 constants
"#]]
        );
        assert_eq!(decide(Tier::Certified, &report, Some(&replay), &[]), Status::Certified);
        assert_ne!(decide(Tier::Certified, &report, None, &[]), Status::Certified);
        let caveat = ["provenance: x".to_string()];
        assert_ne!(decide(Tier::Certified, &report, Some(&replay), &caveat), Status::Certified);
        let mut failed = report;
        failed.theorems[0].status = TheoremStatus::Failed;
        assert_eq!(decide(Tier::Compiled, &failed, Some(&replay), &[]), Status::Rejected);
    }

    #[test]
    fn axioms_are_the_fixed_allowlist() {
        let replay: ReplayReceipt = fixture("replay_receipt.json");
        let report: LeanReport = fixture("lean_report.json");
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
            [&allows, &uses, &fewer, &twice].map(|r| check_replay(r).unwrap_err()).into();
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
            assert_eq!(decide(Tier::Certified, &report, Some(r), &[]), Status::Checked);
        }
        // A theorem the report calls checked, but over an axiom beyond the allowlist.
        let mut over = report.clone();
        over.theorems[0].axioms.push(extra);
        assert_eq!(decide(Tier::Certified, &over, Some(&replay), &[]), Status::Checked);
        assert_eq!(decide(Tier::Compiled, &over, Some(&replay), &[]), Status::Checked);
        assert_eq!(decide(Tier::Certified, &report, Some(&replay), &[]), Status::Certified);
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
}
