//! Reading a contract's stage export: its manifest, its final EVM IR and its runtime bytecode.

use crate::asm::{self, InferError};
use solar_certify_schema::{
    Body, Int, Sha256,
    cert::AsmCert,
    manifest::{StageKind, StageManifest},
    stage::{Program, Stage, evm},
};
use std::path::Path;

/// One contract's export, as the inference needs it.
#[derive(Clone, Debug)]
pub struct Contract {
    /// The stage manifest.
    pub manifest: StageManifest,
    /// The final EVM IR stage document's file name.
    pub stage: String,
    /// Its SHA-256.
    pub stage_sha256: Sha256,
    /// The final EVM IR program.
    pub program: evm::Program,
}

fn sha256(bytes: &[u8]) -> Sha256 {
    use sha2::Digest;
    Sha256(sha2::Sha256::digest(bytes).into())
}

impl Contract {
    /// Reads the export in `dir` (`stages.json` and the last EVM IR stage it lists).
    // NOTE: the export is the driver's input files, not compiler sources, so it is read directly.
    #[allow(clippy::disallowed_methods)]
    pub fn read(dir: &Path) -> Result<Self, String> {
        let read = |name: &str| {
            std::fs::read(dir.join(name)).map_err(|e| format!("{}: {e}", dir.join(name).display()))
        };
        let text = |b: Vec<u8>| String::from_utf8(b).map_err(|e| e.to_string());
        let manifest = StageManifest::read(&text(read("stages.json")?)?)
            .map_err(|e| format!("stages.json: {e}"))?;
        let last = manifest
            .stages
            .iter()
            .filter(|s| s.kind == StageKind::Evm)
            .max_by_key(|s| s.index)
            .ok_or("the stage export has no EVM IR stage")?;
        let bytes = read(&last.file)?;
        let stage_sha256 = sha256(&bytes);
        let doc = Stage::read(&text(bytes)?).map_err(|e| format!("{}: {e}", last.file))?;
        let Program::Evm(program) = doc.program else {
            return Err(format!("{} is not an EVM IR stage", last.file));
        };
        Ok(Self { stage: last.file.clone(), stage_sha256, program, manifest })
    }

    /// The runtime bytecode.
    pub fn code(&self) -> &[u8] {
        &self.manifest.bytecode.hex.0
    }

    /// The assembly certificate of the loop checker that certifies the final EVM IR
    /// ([`asm::infer_route`]).
    pub fn asm_cert(&self) -> Result<AsmCert, InferError> {
        let (route, inferred) = asm::infer_route(&self.program, self.code())?;
        Ok(AsmCert {
            stage: self.stage.clone(),
            stage_sha256: self.stage_sha256,
            bytecode_sha256: self.manifest.bytecode.sha256,
            route,
            cert: inferred.cert,
            maxs: inferred
                .maxs
                .iter()
                .map(|&m| u32::try_from(m).expect("a height is natural"))
                .collect(),
            knowns: inferred.knowns.map(|k| {
                k.into_iter()
                    .map(|ws| ws.into_iter().map(|w| w.map(Int::from)).collect())
                    .collect()
            }),
            ctxs: None,
            frames: None,
            skipped: Vec::new(),
            gas_bound: None,
        })
    }
}
