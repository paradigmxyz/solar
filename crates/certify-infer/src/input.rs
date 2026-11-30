//! Reading a contract's stage export (its manifest, its final EVM IR and its runtime bytecode) and
//! writing its `asm_cert` documents, one per checker.

use crate::{
    asm::{self, Head, InferError, Inferred},
    ctx::{CtxCert, CtxError, Skip, ctx_gas, infer_ctx},
    frames::infer_frames,
};
use alloy_primitives::aliases::U512;
use solar_certify_schema::{
    Body, Int, Sha256,
    cert::{AsmCert, AsmRoute, Cert, Ctx, Frames},
    manifest::{StageKind, StageManifest},
    stage::{Program, Stage, evm},
};
use std::{collections::BTreeMap, path::Path};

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

fn nat(v: i64) -> u32 {
    u32::try_from(v).expect("a height is a natural number")
}

fn int(v: U512) -> Int {
    v.to_string().parse().expect("a natural number")
}

fn idx(v: &[usize]) -> Vec<u32> {
    v.iter().map(|&b| b as u32).collect()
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

    fn doc(&self, route: AsmRoute, cert: Cert, maxs: Vec<u32>) -> AsmCert {
        AsmCert {
            stage: self.stage.clone(),
            stage_sha256: self.stage_sha256,
            bytecode_sha256: self.manifest.bytecode.sha256,
            route,
            cert,
            maxs,
            knowns: None,
            ctxs: None,
            frames: None,
            skipped: Vec::new(),
            gas_bound: None,
        }
    }

    fn inferred(&self, route: AsmRoute, i: Inferred) -> AsmCert {
        let mut doc = self.doc(route, i.cert, i.maxs.iter().map(|&m| nat(m)).collect());
        doc.knowns = i.knowns.map(|k| {
            k.into_iter().map(|ws| ws.into_iter().map(|w| w.map(Int::from)).collect()).collect()
        });
        doc
    }

    /// The assembly certificate of the loop checker that certifies the final EVM IR
    /// ([`asm::infer_route`]): route `loop` or `known`.
    pub fn asm_cert(&self) -> Result<AsmCert, InferError> {
        let (route, inferred) = asm::infer_route(&self.program, self.code())?;
        Ok(self.inferred(route, inferred))
    }

    /// The certificate of the checker of recursive code (`AssembleRec.checkF`) for the one
    /// recursive function entered at `entry` with cut points `heads`: route `recursive`, with
    /// its frames.
    pub fn asm_cert_recursive(
        &self,
        heads: &BTreeMap<usize, Head>,
        entry: usize,
    ) -> Result<AsmCert, InferError> {
        let (inferred, frames) = infer_frames(&self.program, self.code(), heads, entry)?;
        let mut doc = self.inferred(AsmRoute::Recursive, inferred);
        doc.frames = Some(Frames {
            blocks: idx(&frames.blocks),
            calls: frames
                .calls
                .into_iter()
                .map(|(t, keep, pos)| (t as u32, (keep, pos.map(|p| p as u32))))
                .collect(),
        });
        Ok(doc)
    }

    /// The certificate of the checker with contexts (`AssembleCtx`): route `contexts`, its base
    /// without needs or types and with memory unbounded (`2^140`), and each block's contexts.
    pub fn asm_cert_contexts(&self) -> Result<AsmCert, CtxError> {
        let c = infer_ctx(&self.program, self.code())?;
        let top = asm::dyn_top();
        let (env, reads, calls) = (c.env, c.reads, c.calls);
        Ok(self.contexts(c, top, env, reads, calls))
    }

    /// The certificate of the checker with contexts and gas (`AssembleCtxGas.checkXL`): route
    /// `contexts`, the blocks `skip` leaves unchecked, the checked blocks' memory bound and
    /// flags and, with `fuel` (the final EVM IR's block fuel), the gas bound.
    pub fn asm_cert_contexts_gas(
        &self,
        skip: &Skip,
        fuel: Option<U512>,
    ) -> Result<AsmCert, CtxError> {
        let g = ctx_gas(&self.program, self.code(), skip)?;
        let gas_bound = fuel.map(|f| int(g.gas_bound(f)));
        // NOTE: the gas checker's base leaves `calls` at its default (false), as the module the
        // Lean side reads always has.
        let mut doc = self.contexts(g.cert, g.top, g.env, g.reads, false);
        doc.skipped = idx(&g.skipped);
        doc.gas_bound = gas_bound;
        Ok(doc)
    }

    fn contexts(&self, c: CtxCert, top: U512, env: bool, reads: bool, calls: bool) -> AsmCert {
        let maxs =
            c.ctxs.iter().map(|row| row.iter().map(|x| nat(x.max)).max().unwrap_or(0)).collect();
        let ctxs = c
            .ctxs
            .iter()
            .map(|row| {
                row.iter()
                    .map(|x| Ctx {
                        need: nat(x.need),
                        max: nat(x.max),
                        types: x.types.clone(),
                        labs: x.labs.iter().map(|l| l.as_ref().map(|l| idx(l))).collect(),
                        succ: x.succ.iter().map(|&(t, j)| (t as u32, j as u32)).collect(),
                        rets: idx(&x.rets),
                    })
                    .collect()
            })
            .collect();
        let cert = Cert {
            offsets: c.offsets,
            needs: Vec::new(),
            top: int(top),
            turned: idx(&c.turned),
            costs: c.costs,
            types: Vec::new(),
            rets: idx(&c.rets),
            env,
            reads,
            calls,
            creates: false,
        };
        let mut doc = self.doc(AsmRoute::Contexts, cert, maxs);
        doc.ctxs = Some(ctxs);
        doc
    }
}
