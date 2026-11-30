//! The two compilers: the pinned solc (checked by SHA-256 before it runs) and solar.

use crate::obs::unhex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{path::Path, process::Command};

pub struct Solc {
    pub abi: Value,
    pub hashes: Value,
    pub bin: Vec<u8>,
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let bytes = std::fs::read(p).map_err(|e| format!("reading {}: {e}", p.display()))?;
    Ok(crate::obs::hex(&Sha256::digest(&bytes)))
}

/// Refuses unless `solc` is the binary the pin names.
pub fn check_pin(solc: &Path, sha256: &str) -> Result<(), String> {
    let got = sha256_file(solc)?;
    if got != sha256 {
        return Err(format!(
            "{} is not the pinned solc: sha256 {got}, pinned {sha256}",
            solc.display()
        ));
    }
    Ok(())
}

fn contract<'a>(json: &'a Value, file: &str, name: &str) -> Result<&'a Value, String> {
    let cs = json["contracts"].as_object().ok_or("no contracts in the compiler output")?;
    let key = format!("{file}:{name}");
    cs.get(&key).ok_or_else(|| format!("the compiler output has no {key}"))
}

fn rel(sol: &Path) -> (&Path, String) {
    let dir = sol.parent().unwrap_or(Path::new("."));
    (dir, sol.file_name().unwrap().to_string_lossy().into_owned())
}

/// solc at the Osaka rules: its default (legacy) pipeline, as the source-semantics corpus pins it,
/// or with `via_ir` its IR pipeline.
pub fn solc(solc: &Path, sol: &Path, name: &str, via_ir: bool) -> Result<Solc, String> {
    let (dir, file) = rel(sol);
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
    let json: Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("solc output: {e}"))?;
    let c = contract(&json, &file, name)?;
    let abi = match &c["abi"] {
        Value::String(s) => serde_json::from_str(s).map_err(|e| e.to_string())?,
        v => v.clone(),
    };
    let bin = c["bin"].as_str().ok_or("solc gives no bin")?;
    if bin.contains("__$") {
        return Err("solc's bytecode needs library linking (an external library call: outside the statement's one frame)".into());
    }
    Ok(Solc { abi, hashes: c["hashes"].clone(), bin: unhex(bin)? })
}

pub struct Solar {
    pub bin: Vec<u8>,
    pub runtime: Vec<u8>,
}

/// solar with the certify driver's options and `--emit=bin,bin-runtime`.
pub fn solar(solar: &Path, sol: &Path, name: &str, options: &[String]) -> Result<Solar, String> {
    let (dir, file) = rel(sol);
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
    let json: Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("solar output: {e}"))?;
    let c = contract(&json, &file, name)?;
    Ok(Solar {
        bin: unhex(c["bin"].as_str().ok_or("solar gives no bin")?)?,
        runtime: unhex(c["bin-runtime"].as_str().ok_or("solar gives no bin-runtime")?)?,
    })
}
