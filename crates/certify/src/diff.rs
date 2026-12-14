//! Optional source-model cross-check, bound to the bytes in the proof request.

use crate::{Error, Result, run::Export, util};
use serde::Deserialize;
use solar_certify_schema::Sha256;
use std::{
    path::Path,
    process::{Command, Stdio},
};

pub(crate) const RECEIPT: &str = "diff.json";

pub(crate) struct Check<'a> {
    pub tool: &'a Path,
    pub source: &'a Path,
    pub source_sha256: Sha256,
    pub lean_dir: &'a Path,
    pub lake: &'a Path,
    pub lean_memory_mb: Option<u64>,
    pub solar: &'a Path,
    pub solc: &'a Path,
    pub solc_sha256: Sha256,
    pub options: &'a [String],
    pub export: &'a Export,
}

#[derive(Deserialize)]
struct Report {
    engine: String,
    contract: String,
    source_sha256: Sha256,
    solidcore_source: std::path::PathBuf,
    solc_sha256: Sha256,
    solar_runtime_sha256: Sha256,
    solar_runtime_overridden: bool,
    solar_deployed_runtime_matches: bool,
    compared: usize,
    functions: Vec<Function>,
    incomplete_functions: Vec<String>,
    deployment: Deployment,
    divergences: Vec<serde_json::Value>,
    verdict: String,
}

#[derive(Deserialize)]
struct Function {
    compared: usize,
}

#[derive(Deserialize)]
struct Deployment {
    divergences: Vec<serde_json::Value>,
}

impl Report {
    fn agrees_with(&self, check: &Check<'_>, source: &Path) -> bool {
        self.engine == "evm2"
            && self.contract == check.export.contract
            && self.source_sha256 == check.source_sha256
            && self.solidcore_source == source
            && self.solc_sha256 == check.solc_sha256
            && self.solar_runtime_sha256 == check.export.manifest.bytecode.sha256
            && self.solar_runtime_overridden
            && self.solar_deployed_runtime_matches
            && self.compared > 0
            && !self.functions.is_empty()
            && self.functions.iter().all(|function| function.compared > 0)
            && self.incomplete_functions.is_empty()
            && self.deployment.divergences.is_empty()
            && self.divergences.is_empty()
            && self.verdict == "agree"
    }
}

fn source_identity(path: &Path) -> Result<(u64, Option<std::time::SystemTime>, Option<u64>)> {
    let metadata =
        std::fs::metadata(path).map_err(|e| Error::io("reading the differential source", e))?;
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        Some(metadata.ino())
    };
    #[cfg(not(unix))]
    let inode = None;
    Ok((metadata.len(), metadata.modified().ok(), inode))
}

/// Run the operator's cross-check binary and write its evidence only after checking its bindings.
pub(crate) fn run(dir: &Path, check: &Check<'_>) -> Result<usize> {
    // A rerun that refuses must not leave the previous run's agreement receipt behind.
    let receipt_path = dir.join(RECEIPT);
    match std::fs::remove_file(&receipt_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::io("clearing the differential receipt", error)),
    }
    if check.export.manifest.evm_version != "osaka" {
        return Err(Error::refused("the differential runner requires Osaka bytecode"));
    }
    let source =
        check.source.canonicalize().map_err(|e| Error::io("locating differential source", e))?;
    // Bind the bytes the request names, and notice a source swapped while the tool runs:
    // the legs reopen the path, so a hash taken only after they finish proves too little.
    let source_bytes = util::read(&source)?;
    if util::sha256(&source_bytes) != check.source_sha256 {
        return Err(Error::refused("the differential source differs from its request digest"));
    }
    let before = source_identity(&source)?;
    let tool_sha256 = util::sha256_file(check.tool)?;
    let scratch = tempfile::Builder::new()
        .prefix("solar-certify-diff-")
        .tempdir()
        .map_err(|e| Error::io("creating differential work directory", e))?;
    let report_path = scratch.path().join("report.json");

    let tool =
        check.tool.canonicalize().map_err(|e| Error::io("locating differential runner", e))?;
    #[cfg(target_os = "macos")]
    let mut command = macos_command(&tool, scratch.path())?;
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new(tool);
    command
        .current_dir(scratch.path())
        .env("HOME", scratch.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("check")
        .arg("--source")
        .arg(&source)
        .arg("--contract")
        .arg(&check.export.contract)
        .arg("--lean-dir")
        .arg(check.lean_dir)
        .arg("--lake")
        .arg(check.lake)
        .arg("--solar")
        .arg(check.solar)
        .arg("--solc")
        .arg(check.solc)
        .arg("--solc-sha256")
        .arg(check.solc_sha256.to_string())
        .arg("--solar-runtime")
        .arg(&check.export.bytecode)
        .arg("--work")
        .arg(scratch.path().join("work"))
        .arg("--out")
        .arg(&report_path);
    if let Some(memory) = check.lean_memory_mb {
        command.arg("--lean-mem-mb").arg(memory.to_string());
    }
    for option in check.options {
        command.arg("--solar-option").arg(option);
    }
    // The tool elaborates Lean derived from the source. Give it a read-only home and a
    // throwaway writable scratch, so the check cannot write outside the run's work tree.
    #[cfg(not(target_os = "macos"))]
    let child = crate::sandbox::spawn(
        &mut command,
        &crate::sandbox::SandboxConfig::home_from_env(scratch.path())?,
    )?;
    #[cfg(target_os = "macos")]
    let child = command.spawn().map_err(|e| Error::io("starting the differential sandbox", e))?;
    let output =
        child.wait_with_output().map_err(|e| Error::io("running the differential check", e))?;
    if util::read(&source)? != source_bytes || source_identity(&source)? != before {
        let work = scratch.keep();
        return Err(Error::refused(format!(
            "the differential source changed while the check ran, see {}",
            work.display(),
        )));
    }
    if !output.status.success() {
        let work = scratch.keep();
        return Err(Error::refused(format!(
            "differential check failed ({}), see {}\n{}{}",
            output.status,
            work.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        )));
    }
    let document = util::read(&report_path)?;
    let report: Report = serde_json::from_slice(&document)
        .map_err(|e| Error::refused(format!("invalid differential report: {e}")))?;
    if util::sha256_file(check.tool)? != tool_sha256 || !report.agrees_with(check, &source) {
        let work = scratch.keep();
        return Err(Error::refused(format!(
            "differential report does not attest agreement for the request's inputs, see {}",
            work.display(),
        )));
    }
    let report_json: serde_json::Value = serde_json::from_slice(&document)
        .map_err(|e| Error::refused(format!("invalid differential report: {e}")))?;
    let receipt = serde_json::json!({ "tool_sha256": tool_sha256, "report": report_json });
    let receipt = serde_json::to_string_pretty(&receipt)
        .map_err(|e| Error::refused(format!("encoding differential receipt: {e}")))?;
    util::write(&receipt_path, format!("{receipt}\n"))?;
    Ok(report.compared)
}

#[cfg(target_os = "macos")]
fn macos_command(tool: &Path, scratch: &Path) -> Result<Command> {
    let scratch =
        scratch.canonicalize().map_err(|e| Error::io("locating differential work directory", e))?;
    let mut parameter = std::ffi::OsString::from("CERTIFY_SCRATCH=");
    parameter.push(&scratch);
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command
        .arg("-D")
        .arg(parameter)
        .args([
            "-p",
            r#"(version 1) (allow default) (deny network*) (deny file-write*)
               (allow file-write* (subpath (param "CERTIFY_SCRATCH")))"#,
        ])
        .arg(tool)
        .env("TMPDIR", scratch);
    // The runner uses a scratch HOME, so preserve the location of Elan's installed toolchains.
    if std::env::var_os("ELAN_HOME").is_none()
        && let Some(home) = std::env::var_os("HOME")
    {
        command.env("ELAN_HOME", Path::new(&home).join(".elan"));
    }
    Ok(command)
}
