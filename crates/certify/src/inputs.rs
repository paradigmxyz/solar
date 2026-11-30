//! What a run's request carries beyond the export, each computed as the Python driver did: the
//! loop checker's `asm_cert` with its gas bound (`solar_certify_infer`, at the statement's fuel),
//! the `asm_cert` of the checker with contexts and gas for the statement about every caller,
//! solar-verify's `spec_export` for a tier with a specification, the succeeds witness that needs
//! no probe, and the checks that the `source_facts` document carries what the statement reads.

use crate::{
    Error, Result, solc,
    util::{self, sha256},
    verdict::{Reason, group},
};
use solar_certify_infer::{Contract, ctx::Skip};
use solar_certify_schema::{
    Body, Kind, Sha256,
    interface::{Interface, Mutability},
    request::DocumentRef,
    run::Blocked,
    source::SourceFacts,
};
use std::{panic::AssertUnwindSafe, path::Path, process::Command};

/// Where the run's `asm_cert` goes, relative to the run's directory.
pub const ASM_CERT: &str = "asm_cert.json";

/// Where the run's `asm_cert` of the checker with contexts and gas goes, relative to the run's
/// directory.
pub const ASM_CERT_CONTEXTS: &str = "asm_cert_contexts.json";

/// Where the run's `spec_export` goes, relative to the run's directory.
pub const SPEC_EXPORT: &str = "spec_export.json";

/// Where the run records the solar-verify that wrote its `spec_export`, relative to the run's
/// directory; a receipt of the run's manifest.
pub const SPEC_EXPORTER: &str = "spec_exporter.json";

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
        let fuel = c.first_mir(stages).map_err(Error::refused)?;
        let (fuel, why) = match c.statement_fuel(&fuel) {
            Ok(f) => (Some(f), None),
            Err(e) => (None, Some(format!("no fixed fuel for the final EVM IR: {e}"))),
        };
        let doc = match c.asm_cert_at(fuel) {
            Ok(doc) => doc,
            Err(
                solar_certify_infer::InferError::Unbounded(s)
                | solar_certify_infer::InferError::Underflow(s),
            ) => {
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

/// The certificate of the checker with contexts and gas of a run, or why it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contexts {
    /// The `asm_cert` document of route `contexts`, written.
    Cert(DocumentRef),
    /// Why the checker with contexts does not certify the whole final EVM IR at the statement's
    /// fuel: the run sends no such document, and Lean refuses the statement about every caller.
    Refused(String),
}

/// The `asm_cert` of the checker with contexts and gas (`AssembleCtxGas.checkXL`) of the export
/// in `stages`, relative to the run's directory `dir`, as generic.py's `ctx_route` infers it: no
/// block skipped, and the gas bound at the statement's fuel, the same as [`asm_cert`]'s; written
/// to [`ASM_CERT_CONTEXTS`]. Refused, as `ctx_route` refuses the route for every caller, when
/// the inference stops, a checked block reads the environment, a block is left unchecked or the
/// final EVM IR has no fixed fuel. Untrusted: Lean checks the certificate.
pub fn asm_cert_contexts(dir: &Path, stages: &Path) -> Result<Contexts> {
    let inferred = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<Contexts> {
        let c = Contract::read(stages).map_err(Error::refused)?;
        let fuel = c
            .first_mir(stages)
            .and_then(|first| c.statement_fuel(&first).map_err(|e| e.to_string()));
        let refused = |why: String| Ok(Contexts::Refused(why));
        let doc = match c.asm_cert_contexts_gas(&Skip::Blocks(Vec::new()), fuel.clone().ok()) {
            Ok(doc) => doc,
            Err(e) => return refused(format!("the checker with contexts and gas: {}", e.0)),
        };
        if doc.cert.reads {
            return refused(
                "the final EVM IR reads environment words the checker with contexts does not bind to the caller"
                    .into(),
            );
        }
        if !doc.skipped.is_empty() {
            let skipped: Vec<_> = doc.skipped.iter().map(ToString::to_string).collect();
            return refused(format!(
                "the checker with contexts leaves blocks [{}] unchecked",
                skipped.join(", ")
            ));
        }
        if let Err(e) = fuel {
            return refused(format!("no fixed fuel for the final EVM IR: {e}"));
        }
        let text = doc.write();
        util::write(&dir.join(ASM_CERT_CONTEXTS), &text)?;
        Ok(Contexts::Cert(DocumentRef {
            kind: Kind::AsmCert,
            path: ASM_CERT_CONTEXTS.into(),
            sha256: sha256(text.as_bytes()),
        }))
    }));
    inferred.unwrap_or_else(|_| {
        Ok(Contexts::Refused(
            "the inference of the checker with contexts failed on the final EVM IR (it panicked, above)"
                .into(),
        ))
    })
}

/// The functions the succeeds witness is chosen from, from the interface's NatSpec as
/// `generic.py` reads the ABI's (`mutates`, `specified`, `succeeds`; lines 1305-1312).
pub fn candidates(iface: &Interface) -> Vec<solc::Candidate> {
    iface
        .functions
        .iter()
        .map(|f| {
            let has = |tags: &[&str]| f.natspec.iter().any(|t| tags.contains(&t.tag.as_str()));
            solc::Candidate {
                name: f.name.clone(),
                sig: f.signature.clone(),
                selector: f.selector,
                arity: f.inputs.len() as u32,
                mutates: !matches!(f.mutability, Mutability::View | Mutability::Pure),
                specified: has(&["custom:ensures", "custom:requires"]),
                succeeds: has(&["custom:succeeds-if", "custom:succeeds_if"]),
            }
        })
        .collect()
}

/// The record of the spec exporter `verify`, this checkout's solar-verify at `commit`
/// (`provenance::check_spec_exporter` checked it): its path, commit and SHA-256, written to
/// [`SPEC_EXPORTER`] in the run's directory `dir` and returned for the run's record.
pub fn spec_exporter(dir: &Path, verify: &Path, commit: &str) -> Result<serde_json::Value> {
    let v = serde_json::json!({
        "binary": verify.display().to_string(),
        "commit": commit,
        "sha256": util::sha256_file(verify)?.to_string(),
        "tree_clean": true,
    });
    let text = serde_json::to_string_pretty(&v).expect("JSON") + "\n";
    util::write(&dir.join(SPEC_EXPORTER), text)?;
    Ok(v)
}

/// solar-verify's `spec_export` of the run's source: `verify` (this checkout's) runs in the
/// run's directory `dir` on `source` (the copy there, relative to it), bound to the compiler and
/// the runtime bytecode's digest, and writes [`SPEC_EXPORT`]. Refused when it fails or writes
/// anything but a `spec_export` document; `stderr` gets its diagnostics then.
pub fn spec_export(
    verify: &Path,
    dir: &Path,
    source: &str,
    compiler: &str,
    bytecode_sha256: &Sha256,
    stderr: &mut dyn std::io::Write,
) -> Result<DocumentRef> {
    let out = dir.join(SPEC_EXPORT);
    let _ = std::fs::remove_file(&out);
    let ran = Command::new(verify)
        .current_dir(dir)
        .args(["--emit-spec-json", SPEC_EXPORT, "--lean-spec-compiler", compiler])
        .args(["--lean-spec-bytecode-sha256", &bytecode_sha256.to_string(), source])
        .output()
        .map_err(|e| Error::io(format!("running {}", verify.display()), e))?;
    if !ran.status.success() || !out.is_file() {
        let _ = stderr.write_all(&ran.stderr);
        let why = String::from_utf8_lossy(&ran.stderr);
        let first = why.lines().find(|l| !l.trim().is_empty()).unwrap_or("no output");
        return Err(Error::refused(format!(
            "solar-verify does not export the specs of {source}: {}",
            crate::verdict::clip(first, 200)
        )));
    }
    let text = util::read_to_string(&out)?;
    solar_certify_schema::spec::SpecExport::read(&text)
        .map_err(|e| Error::refused(format!("{SPEC_EXPORT}: {e}")))?;
    Ok(DocumentRef {
        kind: Kind::SpecExport,
        path: SPEC_EXPORT.into(),
        sha256: sha256(text.as_bytes()),
    })
}

/// Checks that the `source_facts` document `rel` is about `contract` and carries what the
/// statement reads of each feature (its name, line and detail; whether only creation reaches it)
/// and each loop (its function, line, trip count when literal, and whether only creation runs
/// it): a feature or loop without a name, function or line is refused.
pub fn check_facts(facts: &SourceFacts, contract: &str, rel: &str) -> Result<()> {
    let refuse =
        |what: String| Err(Error::refused(format!("{rel}: {what}, which the statement reads")));
    if facts.contract != contract {
        return refuse(format!("the facts of {}, not of {contract}", facts.contract));
    }
    for (i, f) in facts.features.iter().enumerate() {
        if f.feature.is_empty() || f.detail.is_empty() {
            return refuse(format!("feature {i} has no name or detail"));
        }
        if f.span.line == 0 {
            return refuse(format!("feature {i} ({}) has no line", f.feature));
        }
    }
    for (i, l) in facts.loops.iter().enumerate() {
        if l.function.is_empty() {
            return refuse(format!("loop {i} has no function"));
        }
        if l.span.line == 0 {
            return refuse(format!("loop {i} (in {}) has no line", l.function));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use std::os::unix::fs::PermissionsExt as _;

    fn fixture<T: Body>(name: &str) -> T {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures")
            .join(name);
        T::read(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn facts_carry_what_the_statement_reads() {
        let facts: SourceFacts = fixture("source_facts.json");
        check_facts(&facts, &facts.contract, "facts/C/source_facts.json").unwrap();
        let mut no_line = facts.clone();
        if let Some(l) = no_line.loops.first_mut() {
            l.span.line = 0;
        }
        let mut no_detail = facts.clone();
        if let Some(f) = no_detail.features.first_mut() {
            f.detail.clear();
        }
        assert!(!facts.loops.is_empty() && !facts.features.is_empty());
        let lines = [
            check_facts(&facts, "Other", "f.json").unwrap_err().to_string(),
            check_facts(&no_line, &facts.contract, "f.json").unwrap_err().to_string(),
            check_facts(&no_detail, &facts.contract, "f.json").unwrap_err().to_string(),
        ];
        assert_data_eq!(
            lines.join("\n"),
            str![[r#"
f.json: the facts of Bump, not of Other, which the statement reads
f.json: loop 0 (in Bump.bump) has no line, which the statement reads
f.json: feature 0 has no name or detail, which the statement reads
"#]]
        );
    }

    #[test]
    fn candidates_read_the_natspec() {
        let iface: Interface = fixture("interface.json");
        let lines: Vec<String> = candidates(&iface)
            .iter()
            .map(|c| {
                format!(
                    "{} mutates={} specified={} succeeds={}",
                    c.sig, c.mutates, c.specified, c.succeeds
                )
            })
            .collect();
        assert_data_eq!(
            lines.join("\n"),
            str!["echo(bool,uint256) mutates=false specified=true succeeds=false"]
        );
    }

    #[test]
    fn negative_heights_block_the_run() {
        // The ERC20-like export whose heights fall below zero (certify-infer's underflow test).
        let stages = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-infer/tests/underflow/erc20_like_Token");
        let dir = tempfile::tempdir().unwrap();
        let Asm::Blocked(blocked) = asm_cert(dir.path(), &stages).unwrap() else {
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

    #[test]
    fn contexts_refusal_writes_no_document() {
        // A program whose block 1 jumps to itself in another context (certify-infer's fixture).
        let stages = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-infer/tests/fixtures/rec_cuts_RecSum");
        let dir = tempfile::tempdir().unwrap();
        let Contexts::Refused(why) = asm_cert_contexts(dir.path(), &stages).unwrap() else {
            panic!("not refused")
        };
        assert_data_eq!(
            why,
            str!["the checker with contexts and gas: block 1 jumps to itself in another context"]
        );
        assert!(!dir.path().join(ASM_CERT_CONTEXTS).exists());
    }

    #[test]
    fn spec_export_runs_the_pinned_binary() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../certify-schema/tests/fixtures/spec_export.json");
        let verify = dir.path().join("solar-verify");
        // A stand-in that records its arguments and writes the schema's example export.
        std::fs::write(
            &verify,
            format!(
                "#!/bin/sh\necho \"$@\" > args\n[ \"$1\" = --emit-spec-json ] || exit 2\ncp '{}' \"$2\"\n",
                fixture.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&verify, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sha = sha256(b"code");
        let doc =
            spec_export(&verify, dir.path(), "x_00000000.sol", "0.8.39", &sha, &mut Vec::new())
                .unwrap();
        assert_eq!(doc.sha256, util::sha256_file(&fixture).unwrap());
        // The exporter that ran is recorded beside the export.
        let recorded =
            spec_exporter(dir.path(), &verify, "47fd25590236c2bdfa9e9d91029f2d8f6c20c775").unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(SPEC_EXPORTER)).unwrap())
                .unwrap();
        assert_eq!(written, recorded);
        assert_eq!(recorded["sha256"], util::sha256_file(&verify).unwrap().to_string());
        assert_eq!(recorded["binary"], verify.display().to_string());
        assert_data_eq!(
            format!(
                "{} {}\n{}",
                doc.kind,
                doc.path,
                std::fs::read_to_string(dir.path().join("args")).unwrap()
            ),
            str![[r#"
spec_export spec_export.json
--emit-spec-json spec_export.json --lean-spec-compiler 0.8.39 --lean-spec-bytecode-sha256 5694d08a2e53ffcae0c3103e5ad6f6076abd960eb1f8a56577040bc1028f702b x_00000000.sol

"#]]
        );
        std::fs::write(
            &verify,
            "#!/bin/sh\necho 'error: cannot export to Lean: a loop' >&2\nexit 1\n",
        )
        .unwrap();
        let mut stderr = Vec::new();
        let refused =
            spec_export(&verify, dir.path(), "x_00000000.sol", "0.8.39", &sha, &mut stderr)
                .unwrap_err();
        assert_data_eq!(
            refused.to_string(),
            str![
                "solar-verify does not export the specs of x_00000000.sol: error: cannot export to Lean: a loop"
            ]
        );
    }
}
