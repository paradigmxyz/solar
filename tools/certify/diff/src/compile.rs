//! The two compilers: the pinned solc (checked by SHA-256 before it runs) and solar.

use crate::{abi::AbiItem, obs::unhex};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, process::Command};

/// solc's `--combined-json abi,bin,hashes` output.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolcOutput {
    contracts: BTreeMap<String, SolcContract>,
    #[allow(dead_code)]
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolcContract {
    abi: Vec<AbiItem>,
    bin: String,
    hashes: BTreeMap<String, String>,
}

/// solar's `--emit=bin,bin-runtime` output.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolarOutput {
    contracts: BTreeMap<String, SolarContract>,
    #[allow(dead_code)]
    version: String,
}

/// A contract solar does not deploy (an interface, an abstract contract) has no bytecode.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolarContract {
    bin: Option<String>,
    #[serde(rename = "bin-runtime")]
    bin_runtime: Option<String>,
}

pub struct Solc {
    pub abi: Vec<AbiItem>,
    /// Method identifiers by signature.
    pub hashes: BTreeMap<String, String>,
    pub bin: Vec<u8>,
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let bytes = std::fs::read(p).map_err(|e| format!("reading {}: {e}", p.display()))?;
    Ok(crate::obs::hex(&Sha256::digest(&bytes)))
}

/// Refuses unless `solc` is the binary the pin names. `solc` must be an absolute path (as the
/// option parser resolves it): the file hashed here is then the file every later use runs.
pub fn check_pin(solc: &Path, sha256: &str) -> Result<(), String> {
    if !solc.is_absolute() {
        return Err(format!(
            "{} is not an absolute path to solc: it could hash one file and run another",
            solc.display()
        ));
    }
    let got = sha256_file(solc)?;
    if got != sha256 {
        return Err(format!(
            "{} is not the pinned solc: sha256 {got}, pinned {sha256}",
            solc.display()
        ));
    }
    Ok(())
}

fn contract<T>(mut contracts: BTreeMap<String, T>, file: &str, name: &str) -> Result<T, String> {
    let key = format!("{file}:{name}");
    contracts.remove(&key).ok_or_else(|| format!("the compiler output has no {key}"))
}

fn rel<'a>(sol: &'a Path, root: Option<&'a Path>) -> Result<(&'a Path, String), String> {
    let dir = root.unwrap_or_else(|| sol.parent().unwrap_or(Path::new(".")));
    let file = sol
        .strip_prefix(dir)
        .map_err(|_| format!("{} is outside {}", sol.display(), dir.display()))?;
    Ok((dir, file.to_string_lossy().into_owned()))
}

/// solc at the Osaka rules: its default (legacy) pipeline, as the source-semantics corpus pins it,
/// or with `via_ir` its IR pipeline.
pub fn solc(
    solc: &Path,
    sol: &Path,
    name: &str,
    via_ir: bool,
    root: Option<&Path>,
) -> Result<Solc, String> {
    let (dir, file) = rel(sol, root)?;
    let mut cmd = Command::new(solc);
    if via_ir {
        cmd.arg("--via-ir");
    }
    let out = cmd
        .args(["--combined-json", "abi,bin,hashes", "--evm-version", "osaka", &file])
        .current_dir(dir)
        .output()
        .map_err(|e| format!("running solc: {e}"))?;
    if !out.status.success() {
        return Err(format!("solc refuses: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let parsed: SolcOutput =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("solc output: {e}"))?;
    let c = contract(parsed.contracts, &file, name)?;
    if c.bin.contains("__$") {
        return Err("solc's bytecode needs library linking (an external library call: outside the statement's one frame)".into());
    }
    Ok(Solc { abi: c.abi, hashes: c.hashes, bin: unhex(&c.bin)? })
}

pub struct Solar {
    pub bin: Vec<u8>,
    pub runtime: Vec<u8>,
}

/// solar with the certify driver's options and `--emit=bin,bin-runtime`.
pub fn solar(
    solar: &Path,
    sol: &Path,
    name: &str,
    options: &[String],
    root: Option<&Path>,
) -> Result<Solar, String> {
    let (dir, file) = rel(sol, root)?;
    let out = Command::new(solar)
        .arg(&file)
        .args(options)
        .arg("--emit=bin,bin-runtime")
        .current_dir(dir)
        .output()
        .map_err(|e| format!("running solar: {e}"))?;
    if !out.status.success() {
        return Err(format!("solar refuses: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let parsed: SolarOutput =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("solar output: {e}"))?;
    let c = contract(parsed.contracts, &file, name)?;
    let bin = c.bin.ok_or_else(|| format!("solar gives no bin for {name}"))?;
    let runtime = c.bin_runtime.ok_or_else(|| format!("solar gives no bin-runtime for {name}"))?;
    Ok(Solar { bin: unhex(&bin)?, runtime: unhex(&runtime)? })
}
