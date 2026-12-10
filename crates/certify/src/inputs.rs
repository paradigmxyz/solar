//! What a run's request carries beyond the export, computed as the Python driver did: the loop
//! checker's `asm_cert` with its gas bound (`solar_certify_infer`, at the statement's fuel).

use crate::{
    Error, Result,
    util::{self, sha256},
    verdict::{Reason, group},
};
use solar_certify_infer::{Contract, InferError};
use solar_certify_schema::{Body, Kind, request::DocumentRef, run::Blocked};
use std::{panic::AssertUnwindSafe, path::Path};

/// Where the run's `asm_cert` goes, relative to the run's directory.
pub const ASM_CERT: &str = "asm_cert.json";

/// The loop checker's certificate of a run, or what blocks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asm {
    /// The `asm_cert` document, written, and why it has no gas bound when it has none.
    Cert(DocumentRef, Option<String>),
    /// The final EVM IR is outside the checker's fragment, or its stack has no bound the checker
    /// accepts (`generic.loop_checker_gas`) or no entry heights it can state (a negative one):
    /// the run ends `BLOCKED`.
    Blocked(Vec<Blocked>),
}

/// The `asm_cert` of the export in `stages` (one contract's `stages.json` directory), relative to
/// the run's directory `dir`: the route `infer_route` picks (`checkL`, else `checkK`) and the gas
/// bound `gasBoundL` at the block fuel `certify.py` fixed (the first lowered MIR's loop
/// iterations), written to [`ASM_CERT`]. The inference is untrusted; Lean checks the certificate
/// and that the final EVM IR ends within the fuel.
pub fn asm_cert(dir: &Path, stages: &Path) -> Result<Asm> {
    let inferred = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<Asm> {
        let c = Contract::read(stages).map_err(Error::refused)?;
        if let Some((block, instr)) = solar_certify_infer::outside(&c.program, false) {
            return Ok(Asm::Blocked(group(&[Reason::new(
                "assembly fragment",
                "",
                format!(
                    "the final EVM IR is outside the loop checker's fragment: block {block}: {instr}"
                ),
            )])));
        }
        let first = c.first_mir(stages).map_err(Error::refused)?;
        let (fuel, why) = match c.statement_fuel(&first) {
            Ok(f) => (Some(f), None),
            Err(e) => (None, Some(format!("no fixed fuel for the final EVM IR: {e}"))),
        };
        let doc = match c.asm_cert_at(fuel) {
            Ok(doc) => doc,
            Err(InferError::Unbounded(s) | InferError::Underflow(s)) => {
                return Ok(Asm::Blocked(group(&[Reason::new("stack bound", "", s)])));
            }
            Err(e) => return Err(Error::refused(format!("asm_cert: {e}"))),
        };
        let text = doc.write();
        util::write(&dir.join(ASM_CERT), &text)?;
        let doc = DocumentRef {
            kind: Kind::AsmCert,
            path: ASM_CERT.into(),
            sha256: sha256(text.as_bytes()),
        };
        Ok(Asm::Cert(doc, why))
    }));
    inferred.unwrap_or_else(|_| {
        Err(Error::refused(
            "the assembly inference failed on the final EVM IR (it panicked, above)",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::cert::AsmCert;

    fn infer_case(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../certify-infer/tests").join(name)
    }

    /// The bound the Python driver's statement states: for `encode_library_push`, whose copy loop
    /// runs twice, `checkK` at the cut-point route's fixed fuel of 12 blocks, 6099621 gas (not the
    /// loop-free 2033221).
    #[test]
    fn asm_cert_takes_the_python_drivers_bound() {
        let dir = tempfile::tempdir().unwrap();
        let stages = infer_case("statement_fuel/verify_encode_library_push_EncodeLibraryPush");
        let Asm::Cert(doc, why) = asm_cert(dir.path(), &stages).unwrap() else { panic!("blocked") };
        let text = std::fs::read_to_string(dir.path().join(ASM_CERT)).unwrap();
        assert_eq!(doc.sha256, sha256(text.as_bytes()));
        let cert = AsmCert::read(&text).unwrap();
        assert_data_eq!(
            format!(
                "{} {} {why:?} {:?} {}",
                doc.kind,
                doc.path,
                cert.route,
                cert.gas_bound.unwrap()
            ),
            str!["asm_cert asm_cert.json None Known 6099621"]
        );
    }

    #[test]
    fn negative_heights_block_the_run() {
        // The ERC20-like export whose heights fall below zero (certify-infer's underflow test).
        let dir = tempfile::tempdir().unwrap();
        let Asm::Blocked(blocked) =
            asm_cert(dir.path(), &infer_case("underflow/erc20_like_Token")).unwrap()
        else {
            panic!("not blocked")
        };
        assert_data_eq!(
            crate::verdict::blocked_text(&blocked),
            str![
                "stack bound (1x, first the stack heights of the final EVM IR have no entry height the assembly checker accepts: bb2 is entered with -1 words from bb7, whose run from its lowest entry height, 2 words (from bb9), takes more words than that; bb7 returns by a dynamic jump, which the checker sends to every return label (bb2, bb9), so a return from one call site reaches the others, whose frames hold more words)"
            ]
        );
        assert!(!dir.path().join(ASM_CERT).exists());
    }
}
