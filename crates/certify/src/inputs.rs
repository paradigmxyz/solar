//! What a run's request carries beyond the export, computed as the Python driver did: the loop
//! checker's `asm_cert` with its gas bound (`solar_certify_infer`, at the statement's fuel).

use crate::{
    Error, Result,
    util::{self, sha256},
    verdict::{Reason, group},
};
use solar_certify_infer::{Contract, InferError};
use solar_certify_schema::{
    Body, Kind, Sha256, Word,
    closure::Closure,
    manifest::Schedule,
    request::DocumentRef,
    run::Blocked,
    spec::SpecExport,
    stage::{
        evm::{Instr, MemoryOp, Op},
        machine::{Effect, ImmutableRead},
    },
};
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
    asm_cert_with(dir, stages, Proposal::Ordinary)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proposal {
    Ordinary,
    Runtime,
    Creation,
}

/// A word placeholder occupies one PUSH in the template. Propose heights and offsets
/// only: the export stays unmodified, and Lean rechecks the linked program against the
/// deployed bytes, including any proposed known stack values. No narrow reads or casts.
fn template_pushes(instrs: &mut [Instr]) {
    for i in instrs {
        if let Instr::Effect {
            effect: Effect::Immutable { bytes: 32, read: ImmutableRead::Word, .. },
            arity: 0,
        } = i
        {
            *i = Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: Word::default() } } };
        }
    }
}

/// The translation path has its own verified layout adapter. Never use its proposal
/// for a proof route that expects unconditional fallthrough.
pub(crate) fn asm_cert_with(dir: &Path, stages: &Path, proposal: Proposal) -> Result<Asm> {
    let inferred = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<Asm> {
        let mut c = Contract::read(stages).map_err(Error::refused)?;
        if proposal == Proposal::Creation && !c.manifest.immutables.is_empty() {
            for block in &mut c.program.blocks {
                template_pushes(&mut block.instrs);
            }
        }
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
        let certificate = if proposal == Proposal::Ordinary {
            c.asm_cert_at(fuel)
        } else {
            c.translation_cert(fuel)
        };
        let doc = match certificate {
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

/// Bind the typed block/stack map the exporter wrote, not the legacy text map.
/// The checker uses it only to propose a relation at each cyclic cut point.
pub(crate) fn schedule(
    staging: &util::HeldDir,
    layout: &crate::run::Layout,
    contract: &str,
) -> Result<DocumentRef> {
    let path = format!("{}/{contract}/stage_schedule.json", layout.stages_dir);
    let bytes = staging.read(Path::new(&path))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| Error::refused(format!("{path}: {e}")))?;
    let map = Schedule::read(text).map_err(|e| Error::refused(format!("{path}: {e}")))?;
    if map.contract != contract {
        return Err(Error::refused(format!("{path}: wrong contract {}", map.contract)));
    }
    Ok(DocumentRef { kind: Kind::Schedule, path, sha256: sha256(&bytes) })
}

/// Carry the exact user policy as data. Do not regenerate or normalize it. The checker
/// reconstructs the proposition from the same bytes and proves it, not an exporter's verdict.
pub(crate) fn policy(
    staging: &util::HeldDir,
    bytes: &[u8],
    contract: &str,
    source: Sha256,
    closure: Option<&Closure>,
    runtime: Sha256,
) -> Result<DocumentRef> {
    let text = std::str::from_utf8(bytes).map_err(|e| Error::refused(format!("policy: {e}")))?;
    let doc = SpecExport::read(text).map_err(|e| Error::refused(format!("policy: {e}")))?;
    // The validated digest covers the sources and ordered remappings, not the entry.
    // Two entry files can have identical bytes and resolve their imports differently.
    if doc.manifest.source_sha256 != source {
        return Err(Error::refused("policy: expected the selected source"));
    }
    match (&doc.closure, closure) {
        (None, None) => {}
        (Some(got), Some(want))
            if got.source_closure_sha256 == want.source_closure_sha256
                && doc.manifest.source == want.entry
                && got.sources.iter().any(|s| s.path == want.entry && s.sha256 == source) => {}
        _ => return Err(Error::refused("policy: import closure or entry mismatch")),
    }
    let pin = &doc.manifest.bytecode_sha256;
    if !pin.is_empty() && *pin != runtime.to_string() {
        return Err(Error::refused("policy: runtime mismatch"));
    }
    if !doc.trusted.is_empty() {
        return Err(Error::refused("policy: trusted assumptions are not supported"));
    }
    let mut entries = doc.contracts.iter().filter(|c| c.name == contract);
    let Some(c) = entries.next() else {
        return Err(Error::refused("policy: missing selected contract"));
    };
    if entries.next().is_some() || c.bundle.spec.name != contract || c.bundle.spec.specs.is_empty()
    {
        return Err(Error::refused(
            "policy: expected one nonempty bundle for the selected contract",
        ));
    }
    let path = "spec_export.json";
    let digest = sha256(bytes);
    util::write(&staging.path().join(path), bytes)?;
    staging.check_digest(Path::new(path), &digest)?;
    Ok(DocumentRef { kind: Kind::SpecExport, path: path.into(), sha256: digest })
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::{assert_data_eq, str};
    use solar_certify_schema::{
        cert::AsmCert,
        manifest::{SourceFile, closure_sha256},
        spec::{Bundle, ContractExport, ContractSpec, FnSpec, SpecClosure, SpecManifest},
    };

    #[test]
    fn template_proposes_only_word_pushes() {
        let read = |bytes, read, arity| Instr::Effect {
            effect: Effect::Immutable { id: 7, bytes, read },
            arity,
        };
        let orig = [
            read(32, ImmutableRead::Word, 0),
            read(20, ImmutableRead::Word, 0),
            read(32, ImmutableRead::ShiftLeft { bits: Word::from_u64(8) }, 0),
            read(32, ImmutableRead::Word, 1),
        ];
        let mut view = orig.clone();
        template_pushes(&mut view);
        assert_eq!(
            view[0],
            Instr::Op { op: MemoryOp::Stack { op: Op::Push { value: Word::default() } } }
        );
        assert_eq!(view[1..], orig[1..]);
    }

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

    #[test]
    fn schedule_pins_only_the_selected_contract() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = util::private_run_dir(tmp.path(), Path::new("runs"), "export").unwrap();
        let layout = crate::run::Layout::default();
        let file = staging.shown().join("gen/C/stage_schedule.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut map = Schedule { contract: "C".into(), functions: vec![] };
        let text = map.clone().write();
        util::write(&file, &text).unwrap();
        let doc = schedule(&staging, &layout, "C").unwrap();
        assert_eq!(doc.kind, Kind::Schedule);
        assert_eq!(doc.path, "gen/C/stage_schedule.json");
        assert_eq!(doc.sha256, sha256(text.as_bytes()));

        map.contract = "Other".into();
        util::write(&file, map.write()).unwrap();
        assert!(staging.check_digest(Path::new(&doc.path), &doc.sha256).is_err());
        assert_data_eq!(
            schedule(&staging, &layout, "C").unwrap_err().to_string(),
            str!["gen/C/stage_schedule.json: wrong contract Other"]
        );
    }

    fn example_policy(source: Sha256, runtime: Sha256) -> SpecExport {
        // This input is not provable. Staging it only pins the choice.
        let f = FnSpec {
            name: "C.f".into(),
            selector: 7,
            params: vec![],
            rets: vec![],
            payable: false,
            requires: vec![],
            ensures: vec![],
            succeeds_if: vec![],
            ghost_sets: vec![],
        };
        let spec = ContractSpec {
            name: "C".into(),
            fns: vec![],
            invariants: vec![],
            ghosts: vec![],
            specs: vec![f],
            ctor: None,
        };
        let c = ContractExport {
            name: "C".into(),
            bundle: Bundle { spec, fuel: 0 },
            facts: vec![],
            ctor_refused: None,
            ghost_refused: vec![],
            ghost_sets: vec![],
            ctor_ghost_sets: vec![],
            ctor_ghost_sets_declared: false,
            ctor_export: None,
        };
        SpecExport {
            manifest: SpecManifest {
                source: "C.sol".into(),
                source_sha256: source,
                compiler: String::new(),
                options: vec![],
                bytecode_sha256: runtime.to_string(),
            },
            contracts: vec![c],
            trusted: vec![],
            closure: None,
        }
    }

    #[test]
    fn bind_policy_without_rewriting_it() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = util::private_run_dir(tmp.path(), Path::new("runs"), "policy").unwrap();
        let source = sha256(b"source");
        let runtime = sha256(b"runtime");
        let mut doc = example_policy(source, runtime);
        let text = format!("  {}\n", doc.clone().write());
        let save = |data: &str, name: &str, src, code| {
            policy(&staging, data.as_bytes(), name, src, None, code)
        };
        let reject = |data: &str, name: &str, src, code| {
            save(data, name, src, code).unwrap_err().to_string()
        };
        assert_data_eq!(
            reject(&text, "C", runtime, runtime),
            str!["policy: expected the selected source"]
        );
        assert_data_eq!(reject(&text, "C", source, source), str!["policy: runtime mismatch"]);
        assert_data_eq!(
            reject(&text, "Other", source, runtime),
            str!["policy: missing selected contract"]
        );
        doc.contracts.push(doc.contracts[0].clone());
        assert_data_eq!(
            reject(&doc.clone().write(), "C", source, runtime),
            str!["policy: expected one nonempty bundle for the selected contract"]
        );
        doc.trusted.push("assume".into());
        assert_data_eq!(
            reject(&doc.write(), "C", source, runtime),
            str!["policy: trusted assumptions are not supported"]
        );
        assert!(!staging.has_file("spec_export.json"));
        let pinned = save(&text, "C", source, runtime).unwrap();
        assert_eq!(pinned.kind, Kind::SpecExport);
        assert_eq!(pinned.sha256, sha256(text.as_bytes()));
        assert_eq!(staging.read(Path::new(&pinned.path)).unwrap(), text.as_bytes());
    }

    #[test]
    fn bind_policy_to_imports_and_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = util::private_run_dir(tmp.path(), Path::new("runs"), "imports").unwrap();
        let source = sha256(b"source");
        let runtime = sha256(b"runtime");
        let sources = vec![
            SourceFile { path: "C.sol".into(), sha256: source },
            SourceFile { path: "Other.sol".into(), sha256: source },
            SourceFile { path: "Base.sol".into(), sha256: sha256(b"base") },
        ];
        let digest = closure_sha256(&sources, &[]).unwrap();
        let want = Closure {
            entry: "C.sol".into(),
            sources: sources.clone(),
            remappings: vec![],
            source_closure_sha256: digest,
        };
        let mut doc = example_policy(source, runtime);
        let save = |d: &SpecExport, c| {
            policy(&staging, d.clone().write().as_bytes(), "C", source, c, runtime)
        };
        assert!(save(&doc, Some(&want)).is_err());
        doc.closure =
            Some(SpecClosure { sources, remappings: vec![], source_closure_sha256: digest });
        assert!(save(&doc, None).is_err());
        let mut switched = doc.clone();
        switched.manifest.source = "Other.sol".into();
        assert_data_eq!(
            save(&switched, Some(&want)).unwrap_err().to_string(),
            str!["policy: import closure or entry mismatch"]
        );
        let mut changed = doc.clone();
        let c = changed.closure.as_mut().unwrap();
        c.sources[2].sha256 = sha256(b"changed");
        c.source_closure_sha256 = closure_sha256(&c.sources, &[]).unwrap();
        assert!(save(&changed, Some(&want)).is_err());
        assert!(!staging.has_file("spec_export.json"));
        let pinned = save(&doc, Some(&want)).unwrap();
        assert_eq!(staging.read(Path::new(&pinned.path)).unwrap(), doc.write().as_bytes());
    }
}
