use crate::{
    bytecode::MaybeHexBytecode,
    ethdebug::{
        EthdebugOutput, EthdebugProgram, EthdebugResources, make_ethdebug_compilation,
        make_ethdebug_program,
    },
    source_map::SourceMapEncoder,
};
use alloy_json_abi::AbiItem;
use anstyle::{AnsiColor, Color, Style};
use solar_codegen::{
    ContractArtifact, ContractSelection, RuntimeDataFn,
    backend::evm::{self, ir},
    generate_contract_bytecodes, generate_mir_input_bytecode,
    mir::{Module, pass, validate},
};
use solar_config::{CompilerOutput, Dump, DumpKind};
use solar_data_structures::map::FxHashMap;
use solar_interface::Result;
use solar_sema::{CompilerRef, Gcx, hir::ContractId, output::SourceAstJson};
use std::{
    collections::BTreeMap,
    fmt,
    io::{self, Write},
    path::Path,
    sync::Arc,
};

type Hashes = BTreeMap<String, String>;

#[derive(Default, serde::Serialize)]
struct CombinedJson<'a, 'gcx> {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    contracts: BTreeMap<String, CombinedJsonContract<'a>>,
    #[serde(rename = "sourceList", skip_serializing_if = "Option::is_none")]
    source_list: Option<Vec<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    sources: BTreeMap<String, CombinedJsonSource<'a, 'gcx>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ethdebug: Option<EthdebugOutput>,
    version: &'static str,
}

#[derive(serde::Serialize)]
struct CombinedJsonSource<'a, 'gcx> {
    #[serde(rename = "AST")]
    ast: SourceAstJson<'a, 'gcx>,
    id: u32,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
struct CombinedJsonContract<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    abi: Option<&'a [AbiItem<'a>]>,
    /// Hex bytecode; unresolved library addresses print as solc's `__$<hash>$__` placeholders.
    #[serde(skip_serializing_if = "Option::is_none")]
    bin: Option<MaybeHexBytecode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bin_runtime: Option<MaybeHexBytecode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hashes: Option<Hashes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ethdebug: Option<EthdebugProgram>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ethdebug_runtime: Option<EthdebugProgram>,
    #[serde(skip_serializing_if = "Option::is_none")]
    srcmap: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    srcmap_runtime: Option<String>,
}

pub(crate) fn emit_requested(
    compiler: &mut CompilerRef<'_>,
    bytecode_contracts: ContractSelection,
    runtime_data: Option<&RuntimeDataFn<'_>>,
    capture_debug_info: ContractSelection,
) -> Result<Option<FxHashMap<ContractId, ContractArtifact>>> {
    let emitted =
        emit_requested_staged(compiler, bytecode_contracts, runtime_data, capture_debug_info);
    let gcx = compiler.gcx();
    // Lean stages are published only when everything succeeded; a failed compilation leaves none.
    // Standard JSON publishes them once its output is written (`commands::compile`).
    if !gcx.sess.opts.standard_json {
        let succeeded = emitted.is_ok() && gcx.dcx().has_errors().is_ok();
        solar_codegen::lean_stages::finish(gcx, succeeded)?;
    }
    emitted
}

fn emit_requested_staged(
    compiler: &mut CompilerRef<'_>,
    bytecode_contracts: ContractSelection,
    runtime_data: Option<&RuntimeDataFn<'_>>,
    capture_debug_info: ContractSelection,
) -> Result<Option<FxHashMap<ContractId, ContractArtifact>>> {
    let gcx = compiler.gcx();
    if !gcx.sess.opts.language.is_source() {
        emit_ir_input(gcx)?;
        return Ok(None);
    }

    crate::certify_facts::emit(gcx)?;
    let dump_contracts = codegen_dump_contracts(gcx)?;
    let pipeline_mir_output = mir_pipeline_output_requested(gcx);
    let mut capture_mir = ContractSelection::empty(gcx);
    if let Some(contracts) = dump_contracts.as_ref().filter(|_| has_mir_dump(gcx)) {
        capture_mir.union_with(contracts);
    }
    if pipeline_mir_output {
        capture_mir.union_with(&ContractSelection::All);
    }
    let mut capture_evm_ir = ContractSelection::empty(gcx);
    if let Some(contracts) = dump_contracts.as_ref().filter(|_| has_evm_ir_dump(gcx)) {
        capture_evm_ir.union_with(contracts);
    }
    let mut generated_bytecode_contracts = bytecode_contracts;
    if gcx.sess.opts.unstable.emit_lean_stages.is_some() {
        generated_bytecode_contracts.union_with(&ContractSelection::All);
    }
    if has_disasm_dump(gcx)
        && let Some(contracts) = &dump_contracts
    {
        generated_bytecode_contracts.union_with(contracts);
    }
    let generate_artifacts = !generated_bytecode_contracts.is_empty()
        || !capture_mir.is_empty()
        || !capture_evm_ir.is_empty()
        || !capture_debug_info.is_empty();
    let artifacts = if generate_artifacts {
        Some(generate_contract_bytecodes(
            gcx,
            &generated_bytecode_contracts,
            &capture_mir,
            &capture_evm_ir,
            runtime_data,
            &capture_debug_info,
        )?)
    } else {
        None
    };

    if let Some(contracts) = &dump_contracts
        && has_mir_dump(gcx)
    {
        dump_mir(gcx, contracts, artifacts.as_ref().expect("artifacts should be generated"))?;
    }
    if pipeline_mir_output {
        emit_mir_pipeline_output(gcx, artifacts.as_ref().expect("artifacts should be generated"))?;
    }
    emit_combined_json(gcx, artifacts.as_ref())?;
    if let Some(artifacts) = &artifacts {
        emit_lean_manifests(gcx, artifacts)?;
    }
    if let Some(contracts) = &dump_contracts
        && has_evm_ir_dump(gcx)
    {
        dump_evm_ir(gcx, contracts, artifacts.as_ref().expect("artifacts should be generated"))?;
    }
    if let Some(contracts) = &dump_contracts
        && has_disasm_dump(gcx)
    {
        dump_disassembly(
            gcx,
            contracts,
            artifacts.as_ref().expect("artifacts should be generated"),
        )?;
    }
    Ok(artifacts)
}

/// Writes the manifest of every contract whose stages `-Zemit-lean-stages` wrote.
fn emit_lean_manifests(
    gcx: Gcx<'_>,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    if gcx.sess.opts.unstable.emit_lean_stages.is_none() {
        return Ok(());
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let sources = gcx
        .hir
        .source_ids()
        .map(|id| {
            let file = &gcx.hir.source(id).file;
            (file.name.display().to_string(), file.src.as_bytes())
        })
        .collect();
    let binary = running_executable(gcx)?;
    let info = lean_manifest_info(gcx, &arguments, sources, &binary);
    let mut written = BTreeMap::new();
    for (&id, artifact) in artifacts {
        let name = gcx.hir.contract(id).name.as_str();
        if let Some(other) = written.insert(name, id)
            && other != id
        {
            return Err(gcx
                .dcx()
                .err(format!("-Zemit-lean-stages: two contracts are named `{name}`"))
                .emit());
        }
        let immutables = artifact
            .immutable_references
            .iter()
            .map(|reference| {
                (reference.id, reference.start, usize::from(reference.type_size.bytes()))
            })
            .collect::<Vec<_>>();
        solar_codegen::lean_stages::write_manifest(
            gcx,
            name,
            &artifact.runtime,
            !artifact.runtime_link_references.is_empty(),
            &immutables,
            &artifact.runtime_data,
            &info,
        )?;
    }
    Ok(())
}

/// The bytes of the running executable, whose digest the stage manifest records.
fn running_executable(gcx: Gcx<'_>) -> Result<Vec<u8>> {
    // The executable is this compiler's own output, not a source the source map loads.
    #[allow(clippy::disallowed_methods)]
    std::env::current_exe().and_then(std::fs::read).map_err(|e| {
        gcx.dcx().err(format!("-Zemit-lean-stages: cannot read the running executable: {e}")).emit()
    })
}

/// What a stage manifest binds besides a contract's own outputs.
fn lean_manifest_info<'a>(
    gcx: Gcx<'_>,
    arguments: &'a [String],
    sources: Vec<(String, &'a [u8])>,
    binary: &[u8],
) -> solar_codegen::lean_stages::ManifestInfo<'a> {
    let remappings = gcx
        .sess
        .opts
        .import_remappings
        .iter()
        .map(|r| (r.context.clone(), r.prefix.clone(), r.path.clone()))
        .collect();
    solar_codegen::lean_stages::ManifestInfo {
        compiler: solar_config::version::solc_compat_version(),
        arguments,
        sources,
        remappings,
        build: solar_codegen::lean_stages::BuildInfo {
            commit: solar_config::version::commit_sha(),
            tree_clean: solar_config::version::tree_clean(),
            profile: solar_config::version::BUILD_PROFILE,
            binary_sha256: <sha2::Sha256 as sha2::Digest>::digest(binary).into(),
        },
    }
}

/// Writes the stage manifest of a MIR input, when `-Zemit-lean-stages` exported its stages.
/// Only an input without program data or immutables can have one: assembly records where it
/// places either for a contract, not for a MIR input, so the stages of any other input cannot be
/// completed, which fails the compilation.
fn emit_mir_input_manifest(
    gcx: Gcx<'_>,
    file: &solar_interface::source_map::SourceFile,
    module: &Module,
    runtime: &[u8],
    libraries: bool,
) -> Result {
    if gcx.sess.opts.unstable.emit_lean_stages.is_none() {
        return Ok(());
    }
    let unplaced = if !module.data.is_empty() {
        Some("program data")
    } else if module.iter_immutables().next().is_some() {
        Some("immutables")
    } else {
        None
    };
    if let Some(unplaced) = unplaced {
        return Err(gcx
            .dcx()
            .err(format!(
                "-Zemit-lean-stages: the stages of MIR input `{}` cannot be completed: \
                 assembly does not place the {unplaced} of a MIR input",
                module.name
            ))
            .emit());
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let sources = vec![(file.name.display().to_string(), file.src.as_bytes())];
    let binary = running_executable(gcx)?;
    let info = lean_manifest_info(gcx, &arguments, sources, &binary);
    let name = module.name.as_str();
    solar_codegen::lean_stages::write_manifest(gcx, name, runtime, libraries, &[], &[], &info)
}

fn emit_ir_input(gcx: Gcx<'_>) -> Result {
    let source = &gcx.sources.first().expect("IR source should be loaded").file;
    if gcx.sess.opts.language.is_mir() {
        let mut module = Module::parse(gcx.sess, source)?;
        validate(gcx.dcx(), &module);
        if gcx.dcx().has_errors().is_ok() {
            let name = source.name.display().to_string();
            let _changed = pass::run_pipeline(gcx, &mut module, Some(&name));
            gcx.dcx().has_errors()?;
            validate(gcx.dcx(), &module);
            gcx.dcx().has_errors()?;

            let value = gcx
                .sess
                .opts
                .unstable
                .mir_pipeline
                .as_deref()
                .expect("MIR pipeline should be configured");
            if should_print_pipeline_output(gcx, value) {
                write_pipeline_output(
                    gcx,
                    source.name.display(),
                    pass::pipeline_label(value),
                    module.to_text(),
                )?;
            }
            emit_mir_input_artifacts(gcx, source, &name, module)?;
        }
    } else {
        debug_assert!(gcx.sess.opts.language.is_evm_ir());
        let mut module = ir::Module::parse(gcx.sess, source)?;
        ir::validate(gcx, &module);
        if gcx.dcx().has_errors().is_ok() {
            let name = source.name.display().to_string();
            let _changed = ir::run_pipeline(gcx, &mut module, Some(&name));
            ir::validate(gcx, &module);
            gcx.dcx().has_errors()?;

            // The disassembly shows the program's own bytecode, which `--emit=bin-runtime` outputs
            // too.
            if has_disasm_dump(gcx) {
                dump_evm_ir_input_disassembly(gcx, module.clone())?;
            }
            let value = gcx
                .sess
                .opts
                .unstable
                .evm_ir_pipeline
                .as_deref()
                .expect("EVM IR pipeline should be configured");
            if should_print_pipeline_output(gcx, value) {
                write_pipeline_output(
                    gcx,
                    source.name.display(),
                    pass::pipeline_label(value),
                    module.to_text(),
                )?;
            }
            emit_evm_ir_input_artifacts(gcx, &name, module)?;
        }
    }
    Ok(())
}

/// Compiles a MIR input module when `--emit` asks for contract outputs or `-Zdump` for code
/// generation dumps, and emits them as for a contract named after the file and the module. MIR
/// declares no parameter types, so the module's ABI is empty.
fn emit_mir_input_artifacts(
    gcx: Gcx<'_>,
    source: &solar_interface::source_map::SourceFile,
    file: &str,
    mut module: Module,
) -> Result {
    let sess = gcx.sess;
    let [mut emit_abi, mut emit_hashes, mut emit_bin, mut emit_bin_runtime] = [false; 4];
    for &output in &sess.opts.emit {
        match output {
            CompilerOutput::Abi => emit_abi = true,
            CompilerOutput::Hashes => emit_hashes = true,
            CompilerOutput::Bin => emit_bin = true,
            CompilerOutput::BinRuntime => emit_bin_runtime = true,
            output if output.is_codegen() => {
                let message = format!("`--emit={output}` is not supported for MIR input");
                return Err(sess.dcx.err(message).emit());
            }
            _ => {}
        }
    }
    let dump = sess.opts.unstable.dump.as_ref().filter(|dump| {
        dump.kinds.iter().any(|kind| {
            matches!(
                kind,
                DumpKind::MirFinal
                    | DumpKind::EvmIr
                    | DumpKind::EvmIrRuntime
                    | DumpKind::EvmIrRuntimeScheduled
                    | DumpKind::DisasmDeploy
                    | DumpKind::DisasmRuntime
            )
        })
    });
    let emit_contract = emit_abi || emit_hashes || emit_bin || emit_bin_runtime;
    if !emit_contract && dump.is_none() {
        return Ok(());
    }
    let name = format!("{}:{}", file.replace('\\', "/"), module.name);
    let artifact = if emit_bin || emit_bin_runtime || dump.is_some() {
        let artifact = generate_mir_input_bytecode(gcx, &mut module)?;
        if !artifact.deployment_library_relocations.is_empty()
            || !artifact.runtime_library_relocations.is_empty()
        {
            let message = "MIR input that links libraries has no bytecode to emit";
            return Err(sess.dcx.err(message).emit());
        }
        emit_mir_input_manifest(gcx, source, &module, &artifact.runtime, false)?;
        Some(artifact)
    } else {
        None
    };
    if let Some(dump) = dump
        && let Some(artifact) = &artifact
    {
        let mut writer = console_writer(sess.opts.color);
        if dump.kinds.contains(&DumpKind::MirFinal) {
            writeln!(writer, "; === {name} ===")
                .and_then(|()| write_highlighted(&mut writer, module.to_string(), Syntax::Ir))
                .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
        }
        let evm_ir = [
            artifact.deployment_evm_ir.as_ref(),
            artifact.runtime_evm_ir.as_ref(),
            artifact.runtime_scheduled_evm_ir.as_ref(),
        ];
        write_evm_ir(&mut writer, gcx, dump, &name, evm_ir)?;
        write_disassembly(&mut writer, gcx, dump, &name, &artifact.deployment, &artifact.runtime)?;
        writer
            .flush()
            .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    }
    if !emit_contract {
        return Ok(());
    }
    let mut output =
        CombinedJson { version: solar_config::version::SEMVER_VERSION, ..Default::default() };
    let contract = output.contracts.entry(name).or_default();
    if emit_abi {
        contract.abi = Some(&[]);
    }
    if emit_hashes {
        contract.hashes = Some(Hashes::new());
    }
    if let Some(artifact) = &artifact {
        if emit_bin {
            contract.bin = Some(MaybeHexBytecode::new(artifact.deployment.clone().into(), &[]));
        }
        if emit_bin_runtime {
            contract.bin_runtime =
                Some(MaybeHexBytecode::new(artifact.runtime.clone().into(), &[]));
        }
    }
    write_output_json(gcx, &output, emit_bin || emit_bin_runtime)
}

/// Assembles an EVM IR input program when `--emit` asks for contract outputs, and emits them as
/// for a contract named after the file and the module. The program is runtime code: its creation
/// code only deploys it, and it declares no ABI.
fn emit_evm_ir_input_artifacts(gcx: Gcx<'_>, file: &str, module: ir::Module) -> Result {
    let sess = gcx.sess;
    let [mut emit_abi, mut emit_hashes, mut emit_bin, mut emit_bin_runtime] = [false; 4];
    for &output in &sess.opts.emit {
        match output {
            CompilerOutput::Abi => emit_abi = true,
            CompilerOutput::Hashes => emit_hashes = true,
            CompilerOutput::Bin => emit_bin = true,
            CompilerOutput::BinRuntime => emit_bin_runtime = true,
            output if output.is_codegen() || output == CompilerOutput::EthdebugResources => {
                let message = format!("`--emit={output}` is not supported for EVM IR input");
                return Err(sess.dcx.err(message).emit());
            }
            _ => {}
        }
    }
    if !(emit_abi || emit_hashes || emit_bin || emit_bin_runtime) {
        return Ok(());
    }
    let name = format!("{}:{}", file.replace('\\', "/"), module.name);
    let bytecode = if emit_bin || emit_bin_runtime {
        Some(ir::into_deployable_bytecode(gcx, module)?)
    } else {
        None
    };
    let mut output = CombinedJson {
        version: solar_config::version::solc_compat_version(),
        ..Default::default()
    };
    let contract = output.contracts.entry(name).or_default();
    if emit_abi {
        contract.abi = Some(&[]);
    }
    if emit_hashes {
        contract.hashes = Some(Hashes::new());
    }
    if let Some(bytecode) = bytecode {
        if emit_bin {
            contract.bin = Some(MaybeHexBytecode::new(bytecode.deployment.into(), &[]));
        }
        if emit_bin_runtime {
            contract.bin_runtime = Some(MaybeHexBytecode::new(bytecode.runtime.into(), &[]));
        }
    }
    write_output_json(gcx, &output, emit_bin || emit_bin_runtime)
}

fn dump_evm_ir_input_disassembly(gcx: Gcx<'_>, module: ir::Module) -> Result {
    let dump = gcx.sess.opts.unstable.dump.as_ref().expect("dump options should be present");
    let name = module.name;
    let bytecode = ir::into_bytecode(gcx, module)?;
    let mut writer = console_writer(gcx.sess.opts.color);
    if dump.kinds.contains(&DumpKind::DisasmDeploy) {
        writeln!(writer, "; === {name} (deployment) ===")
            .and_then(|()| {
                write_highlighted(
                    &mut writer,
                    evm::disassemble(
                        &bytecode.bytes,
                        gcx.sess.opts.evm_version,
                        gcx.sess.opts.unstable.instrument_coverage,
                    ),
                    Syntax::Disasm,
                )
            })
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    if dump.kinds.contains(&DumpKind::DisasmRuntime) {
        writeln!(writer, "; === {name} (runtime) ===")
            .and_then(|()| {
                write_highlighted(
                    &mut writer,
                    evm::disassemble(
                        &bytecode.bytes,
                        gcx.sess.opts.evm_version,
                        gcx.sess.opts.unstable.instrument_coverage,
                    ),
                    Syntax::Disasm,
                )
            })
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    writer.flush().map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())
}

fn mir_pipeline_output_requested(gcx: Gcx<'_>) -> bool {
    !gcx.sess.opts.standard_json
        && gcx.sess.opts.unstable.mir_pipeline.is_some()
        && !gcx.sess.opts.emit.iter().any(|output| output.is_codegen())
        && !gcx.sess.opts.unstable.dump.as_ref().is_some_and(|dump| dump.needs_codegen())
}

fn emit_mir_pipeline_output(
    gcx: Gcx<'_>,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let value =
        gcx.sess.opts.unstable.mir_pipeline.as_deref().expect("MIR pipeline should be configured");
    if !should_print_pipeline_output(gcx, value) {
        return Ok(());
    }

    let mut writer = console_writer(gcx.sess.opts.color);
    for id in ContractSelection::All.into_iter(gcx) {
        let module = artifacts
            .get(&id)
            .and_then(|artifact| artifact.mir.as_ref())
            .expect("requested MIR should be captured");
        writeln!(
            writer,
            "; === {} (after {}) ===",
            gcx.contract_fully_qualified_name(id),
            pass::pipeline_label(value)
        )
        .and_then(|()| write_highlighted(&mut writer, module.to_text().to_string(), Syntax::Ir))
        .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    writer.flush().map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    Ok(())
}

fn should_print_pipeline_output(gcx: Gcx<'_>, value: &str) -> bool {
    // An EVM IR program's pipeline output would precede the JSON of `--emit` on stdout.
    (!gcx.sess.opts.language.is_evm_ir()
        || !(has_disasm_dump(gcx) || !gcx.sess.opts.emit.is_empty()))
        && !gcx.sess.opts.unstable.print_after_each
        && (!gcx.sess.opts.unstable.pass_diff || value == "default")
}

fn write_pipeline_output(
    gcx: Gcx<'_>,
    name: impl std::fmt::Display,
    label: impl std::fmt::Display,
    text: impl std::fmt::Display,
) -> Result {
    let mut writer = console_writer(gcx.sess.opts.color);
    writeln!(writer, "; === {name} (after {label}) ===")
        .and_then(|()| write_highlighted(&mut writer, text.to_string(), Syntax::Ir))
        .and_then(|()| writer.flush())
        .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())
}

#[tracing::instrument(name = "combined_json", level = "debug", skip_all)]
fn emit_combined_json(
    gcx: Gcx<'_>,
    artifacts: Option<&FxHashMap<ContractId, ContractArtifact>>,
) -> Result {
    let sess = gcx.sess;
    if sess.opts.standard_json || sess.opts.emit.is_empty() {
        return Ok(());
    }

    let [
        mut emit_abi,
        mut emit_ast,
        mut emit_hashes,
        mut emit_bin,
        mut emit_bin_runtime,
        mut emit_ethdebug,
        mut emit_ethdebug_runtime,
        mut emit_ethdebug_resources,
        mut emit_srcmap,
        mut emit_srcmap_runtime,
        mut codegen_requested,
    ] = [false; _];
    for output in &sess.opts.emit {
        codegen_requested |= output.is_codegen();
        match output {
            CompilerOutput::Abi => emit_abi = true,
            CompilerOutput::Ast => emit_ast = true,
            CompilerOutput::Hashes => emit_hashes = true,
            CompilerOutput::Bin => emit_bin = true,
            CompilerOutput::BinRuntime => emit_bin_runtime = true,
            CompilerOutput::Ethdebug => emit_ethdebug = true,
            CompilerOutput::EthdebugRuntime => emit_ethdebug_runtime = true,
            CompilerOutput::EthdebugResources => emit_ethdebug_resources = true,
            CompilerOutput::Srcmap => emit_srcmap = true,
            CompilerOutput::SrcmapRuntime => emit_srcmap_runtime = true,
            _ => {}
        }
    }
    let compilation = (emit_ethdebug || emit_ethdebug_runtime || emit_ethdebug_resources)
        .then(|| make_ethdebug_compilation(gcx, None));
    let source_map_encoder =
        (emit_srcmap || emit_srcmap_runtime).then(|| SourceMapEncoder::new(gcx));
    if emit_ast {
        gcx.dcx().has_errors()?;
    }
    let ast_json = emit_ast.then(|| gcx.ast_json(sess.opts.pretty_json));
    let mut output = CombinedJson {
        source_list: (emit_ast || source_map_encoder.is_some()).then(|| {
            gcx.hir
                .source_ids()
                .map(|id| gcx.hir.source(id).file.name.display().to_string())
                .collect()
        }),
        version: solar_config::version::solc_compat_version(),
        ..Default::default()
    };
    if let Some(ast_json) = &ast_json {
        for id in gcx.hir.source_ids() {
            if let Some(ast) = ast_json.source(id) {
                let name = gcx.hir.source(id).file.name.display().to_string();
                output.sources.insert(name, CombinedJsonSource { ast, id: id.index() as u32 });
            }
        }
    }

    let emit_contracts = emit_abi || emit_hashes || codegen_requested;
    for id in gcx.hir.contract_ids().filter(|_| emit_contracts) {
        let name = gcx.contract_fully_qualified_name(id).to_string();
        let contract_output = output.contracts.entry(name).or_default();

        if emit_abi {
            contract_output.abi = Some(gcx.contract_abi(id));
        }
        if emit_hashes {
            contract_output.hashes = Some(contract_hashes(gcx, id));
        }

        if let Some(artifact) = artifacts.and_then(|artifacts| artifacts.get(&id)) {
            if emit_bin {
                contract_output.bin = Some(MaybeHexBytecode::new(
                    artifact.deployment.clone(),
                    &artifact.deployment_link_references,
                ));
            }
            if emit_bin_runtime {
                contract_output.bin_runtime = Some(MaybeHexBytecode::new(
                    artifact.runtime.clone(),
                    &artifact.runtime_link_references,
                ));
            }
            if let Some(compilation) = &compilation {
                if emit_ethdebug {
                    contract_output.ethdebug =
                        make_ethdebug_program(gcx, id, artifact, compilation.id(), false);
                }
                if emit_ethdebug_runtime {
                    contract_output.ethdebug_runtime =
                        make_ethdebug_program(gcx, id, artifact, compilation.id(), true);
                }
            }
            if let Some(encoder) = &source_map_encoder {
                if emit_srcmap && let Some(instructions) = &artifact.deployment_debug_info {
                    contract_output.srcmap =
                        Some(encoder.encode(gcx, &artifact.deployment, instructions));
                }
                if emit_srcmap_runtime && let Some(instructions) = &artifact.runtime_debug_info {
                    contract_output.srcmap_runtime =
                        Some(encoder.encode(gcx, &artifact.runtime, instructions));
                }
            }
        }
    }

    // Every emitted program references the compilation, including its source contents.
    output.ethdebug = compilation.map(|compilation| EthdebugOutput {
        resources: emit_ethdebug_resources.then(EthdebugResources::new),
        compilation: Some(compilation),
    });
    let write = || {
        write_output_json(gcx, &output, codegen_requested || emit_ast || output.ethdebug.is_some())
    };
    match &ast_json {
        // The output writes the sources sorted by name.
        Some(ast_json) => ast_json
            .render(&output.sources.values().map(|source| source.ast).collect::<Vec<_>>(), write),
        None => write(),
    }
}

#[tracing::instrument(name = "write_output", level = "debug", skip_all)]
fn write_output_json<T: serde::Serialize>(
    gcx: Gcx<'_>,
    output: &T,
    trailing_newline: bool,
) -> Result {
    let sess = gcx.sess;
    let out_path = sess.opts.out_dir.as_deref().map(|dir| dir.join("combined.json"));
    let mut writer = out_writer(out_path.as_deref())
        .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    to_json(&mut writer, &output, sess.opts.pretty_json)
        .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    if trailing_newline {
        writer
            .write_all(b"\n")
            .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    }
    writer.flush().map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;

    Ok(())
}

fn has_mir_dump(gcx: Gcx<'_>) -> bool {
    gcx.sess.opts.unstable.dump.as_ref().is_some_and(|dump| {
        dump.kinds
            .iter()
            .any(|kind| matches!(kind, DumpKind::Mir | DumpKind::MirCfg | DumpKind::MirFinal))
    })
}

fn has_evm_ir_dump(gcx: Gcx<'_>) -> bool {
    gcx.sess.opts.unstable.dump.as_ref().is_some_and(|dump| {
        dump.kinds.iter().any(|kind| {
            matches!(
                kind,
                DumpKind::EvmIr | DumpKind::EvmIrRuntime | DumpKind::EvmIrRuntimeScheduled
            )
        })
    })
}

fn has_disasm_dump(gcx: Gcx<'_>) -> bool {
    gcx.sess.opts.unstable.dump.as_ref().is_some_and(|dump| {
        dump.kinds
            .iter()
            .any(|kind| matches!(kind, DumpKind::DisasmDeploy | DumpKind::DisasmRuntime))
    })
}

fn codegen_dump_contracts(gcx: Gcx<'_>) -> Result<Option<ContractSelection>> {
    let Some(dump) = &gcx.sess.opts.unstable.dump else { return Ok(None) };
    if !dump.needs_codegen() {
        return Ok(None);
    }
    matching_dump_contracts(gcx, dump).map(Some)
}

fn dump_mir(
    gcx: Gcx<'_>,
    contracts: &ContractSelection,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let sess = gcx.sess;
    let dump = sess.opts.unstable.dump.as_ref().expect("dump options should be present");
    let mut writer = console_writer(sess.opts.color);
    let mut first = true;
    for id in contracts.into_iter(gcx) {
        dump_mir_contract(&mut writer, gcx, dump, id, artifacts, &mut first)?;
    }
    writer.flush().map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;

    Ok(())
}

fn dump_mir_contract(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    dump: &Dump,
    id: ContractId,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
    first: &mut bool,
) -> Result {
    let Some(module) = artifacts.get(&id).and_then(|artifact| artifact.mir.as_ref()) else {
        return Ok(());
    };
    if dump.kinds.contains(&DumpKind::Mir) {
        write_mir_dump_contract(writer, gcx, id, module, DumpKind::Mir, first)?;
    }
    if dump.kinds.contains(&DumpKind::MirCfg) {
        write_mir_dump_contract(writer, gcx, id, module, DumpKind::MirCfg, first)?;
    }
    if dump.kinds.contains(&DumpKind::MirFinal) {
        let module = artifacts[&id].final_mir.as_ref().unwrap_or(module);
        write_mir_dump_contract(writer, gcx, id, module, DumpKind::MirFinal, first)?;
    }
    Ok(())
}

fn is_dumpable_contract(gcx: Gcx<'_>, id: ContractId) -> bool {
    let contract = gcx.hir.contract(id);
    contract.can_be_deployed()
}

fn contract_dump_path_matches(gcx: Gcx<'_>, id: ContractId, path: &str) -> bool {
    let contract = gcx.hir.contract(id);
    let source = gcx.hir.source(contract.source);
    if gcx.get_file(path.to_owned()).is_some_and(|file| Arc::ptr_eq(&file, &source.file)) {
        return true;
    }

    path == gcx.contract_fully_qualified_name(id).to_string()
}

fn matching_dump_contracts(gcx: Gcx<'_>, dump: &Dump) -> Result<ContractSelection> {
    let Some(paths) = dump.paths.as_deref() else {
        return Ok(ContractSelection::All);
    };

    let mut contracts = ContractSelection::empty(gcx);
    for path in paths {
        let mut matched = false;
        for id in gcx.hir.contract_ids() {
            if !is_dumpable_contract(gcx, id) || !contract_dump_path_matches(gcx, id, path) {
                continue;
            }
            matched = true;
            contracts.insert(id);
        }
        if !matched {
            let kinds = dump.kinds.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
            let msg = format!("`-Zdump={kinds}={path}` did not match any contract");
            let note = format!("available contracts: {}", available_dump_contracts(gcx));
            return Err(gcx.dcx().err(msg).note(note).emit());
        }
    }
    Ok(contracts)
}

fn write_mir_dump_contract(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    id: ContractId,
    module: &Module,
    kind: DumpKind,
    first: &mut bool,
) -> Result {
    if !std::mem::replace(first, false) {
        writeln!(writer)
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    let name = gcx.contract_fully_qualified_name(id);
    // NOTE: Graphviz has no `;` comments, so the DOT output keeps a `//` header.
    let comment = if kind == DumpKind::MirCfg { "//" } else { ";" };
    writeln!(writer, "{comment} === {name} ===")
        .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    match kind {
        DumpKind::Mir | DumpKind::MirFinal => {
            write_highlighted(writer, module.to_string(), Syntax::Ir)
        }
        DumpKind::MirCfg => writeln!(writer, "{}", module.to_dot()),
        _ => unreachable!("checked by caller"),
    }
    .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    Ok(())
}

fn available_dump_contracts(gcx: Gcx<'_>) -> String {
    gcx.hir
        .contract_ids()
        .filter(|&id| is_dumpable_contract(gcx, id))
        .map(|id| gcx.contract_fully_qualified_name(id).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn dump_evm_ir(
    gcx: Gcx<'_>,
    contracts: &ContractSelection,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let sess = gcx.sess;
    let dump = sess.opts.unstable.dump.as_ref().expect("dump options should be present");
    let mut writer = console_writer(sess.opts.color);
    if sess.opts.out_dir.is_none()
        && sess
            .opts
            .emit
            .iter()
            .any(|output| matches!(output, CompilerOutput::Abi | CompilerOutput::Hashes))
    {
        writeln!(writer)
            .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    }
    for id in contracts.into_iter(gcx) {
        write_evm_ir_dump_contract(&mut writer, gcx, dump, id, artifacts)?;
    }
    writer.flush().map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    Ok(())
}

fn write_evm_ir_dump_contract(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    dump: &Dump,
    id: ContractId,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let Some(artifact) = artifacts.get(&id) else { return Ok(()) };
    let name = gcx.contract_fully_qualified_name(id);
    let evm_ir = [
        artifact.deployment_evm_ir.as_ref(),
        artifact.runtime_evm_ir.as_ref(),
        artifact.runtime_scheduled_evm_ir.as_ref(),
    ];
    write_evm_ir(writer, gcx, dump, name, evm_ir)
}

/// Writes the EVM IR of contract `name` that `dump` asks for: the creation code, the runtime code,
/// and the runtime code as stack scheduling emitted it.
fn write_evm_ir(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    dump: &Dump,
    name: impl fmt::Display,
    [deployment, runtime, scheduled]: [Option<&ir::Module>; 3],
) -> Result {
    if dump.kinds.contains(&DumpKind::EvmIr) {
        writeln!(writer, "; === {name} (creation) ===")
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        if let Some(deployment) = deployment {
            write_highlighted(writer, deployment.to_text().to_string(), Syntax::Ir)
                .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        }
    }
    if dump.kinds.contains(&DumpKind::EvmIrRuntime) {
        writeln!(writer, "; === {name} (runtime) ===")
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        if let Some(runtime) = runtime {
            write_highlighted(writer, runtime.to_text().to_string(), Syntax::Ir)
                .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        }
    }
    if dump.kinds.contains(&DumpKind::EvmIrRuntimeScheduled) {
        writeln!(writer, "; === {name} (scheduled runtime) ===")
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        if let Some(scheduled) = scheduled {
            write_highlighted(writer, scheduled.to_text().to_string(), Syntax::Ir)
                .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        }
    }
    Ok(())
}

fn dump_disassembly(
    gcx: Gcx<'_>,
    contracts: &ContractSelection,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let sess = gcx.sess;
    let dump = sess.opts.unstable.dump.as_ref().expect("dump options should be present");
    let mut writer = console_writer(sess.opts.color);
    if sess.opts.out_dir.is_none()
        && sess
            .opts
            .emit
            .iter()
            .any(|output| matches!(output, CompilerOutput::Abi | CompilerOutput::Hashes))
    {
        writeln!(writer)
            .map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    }
    for id in contracts.into_iter(gcx) {
        write_disassembly_dump_contract(&mut writer, gcx, dump, id, artifacts)?;
    }
    writer.flush().map_err(|e| sess.dcx.err(format!("failed to write to output: {e}")).emit())?;
    Ok(())
}

fn write_disassembly_dump_contract(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    dump: &Dump,
    id: ContractId,
    artifacts: &FxHashMap<ContractId, ContractArtifact>,
) -> Result {
    let Some(artifact) = artifacts.get(&id) else { return Ok(()) };
    let name = gcx.contract_fully_qualified_name(id);
    write_disassembly(writer, gcx, dump, name, &artifact.deployment, &artifact.runtime)
}

/// Writes the disassembly of contract `name` that `dump` asks for. The deployment bytecode ends
/// with the runtime bytecode, which only the runtime disassembly shows.
fn write_disassembly(
    writer: &mut ConsoleWriter,
    gcx: Gcx<'_>,
    dump: &Dump,
    name: impl fmt::Display,
    deployment: &[u8],
    runtime: &[u8],
) -> Result {
    if dump.kinds.contains(&DumpKind::DisasmDeploy) {
        writeln!(writer, "; === {name} (deployment) ===")
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        let deployment_prefix = deployment
            .strip_suffix(runtime)
            .expect("deployment bytecode should end with runtime bytecode");
        write_highlighted(
            writer,
            evm::disassemble(
                deployment_prefix,
                gcx.sess.opts.evm_version,
                gcx.sess.opts.unstable.instrument_coverage,
            ),
            Syntax::Disasm,
        )
        .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    if dump.kinds.contains(&DumpKind::DisasmRuntime) {
        writeln!(writer, "; === {name} (runtime) ===")
            .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
        write_highlighted(
            writer,
            evm::disassemble(
                runtime,
                gcx.sess.opts.evm_version,
                gcx.sess.opts.unstable.instrument_coverage,
            ),
            Syntax::Disasm,
        )
        .map_err(|e| gcx.dcx().err(format!("failed to write to output: {e}")).emit())?;
    }
    Ok(())
}

fn contract_hashes(gcx: Gcx<'_>, id: ContractId) -> Hashes {
    let mut hashes = Hashes::default();
    for function in gcx.interface_functions(id) {
        hashes.insert(
            gcx.item_signature(function.id.into()).to_string(),
            alloy_primitives::hex::encode(function.selector),
        );
    }
    hashes
}

#[derive(Clone, Copy)]
enum Syntax {
    Ir,
    Disasm,
}

fn write_highlighted(writer: &mut ConsoleWriter, text: String, syntax: Syntax) -> io::Result<()> {
    if matches!(
        writer.get_ref().current_choice(),
        anstream::ColorChoice::Always | anstream::ColorChoice::AlwaysAnsi
    ) {
        for line in text.split_inclusive('\n') {
            let comment_start = line.find(';');
            let (code, comment) = comment_start.map_or((line, ""), |i| line.split_at(i));
            let (code, metadata) = code.find(" !").map_or((code, ""), |i| code.split_at(i + 1));
            let start = code.len() - code.trim_start().len();
            let trimmed = &code[start..];
            let token_start = if trimmed.starts_with('@')
                || trimmed.starts_with("fn ")
                || matches!(syntax, Syntax::Disasm)
                || trimmed.split_whitespace().next().is_some_and(|token| token.ends_with(':'))
            {
                start
            } else {
                code.find(" = ").map_or(start, |i| i + 3)
            };
            let token_end = code[token_start..]
                .find(char::is_whitespace)
                .map_or(code.len(), |i| token_start + i);
            let token = &code[token_start..token_end];
            let style = if token.ends_with(':') { LABEL_STYLE } else { OPCODE_STYLE };
            write_operands(writer, &code[..token_start])?;
            if token.starts_with(is_operand_char) {
                write!(writer, "{style}{token}{style:#}")?;
            } else {
                writer.write_all(token.as_bytes())?;
            }
            write_operands(writer, &code[token_end..])?;
            if !metadata.is_empty() {
                write!(writer, "{MUTED_STYLE}{metadata}{MUTED_STYLE:#}")?;
            }
            if !comment.is_empty() {
                write!(writer, "{MUTED_STYLE}{comment}{MUTED_STYLE:#}")?;
            }
        }
        Ok(())
    } else {
        writer.write_all(text.as_bytes())
    }
}

fn write_operands(writer: &mut ConsoleWriter, text: &str) -> io::Result<()> {
    for chunk in text.split_inclusive(|c| !is_operand_char(c)) {
        let token_end = chunk.find(|c| !is_operand_char(c)).unwrap_or(chunk.len());
        let (token, punctuation) = chunk.split_at(token_end);
        if !token.is_empty() {
            write_operand(writer, token)?;
        }
        writer.write_all(punctuation.as_bytes())?;
    }
    Ok(())
}

fn is_operand_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '@' | '_')
}

fn write_operand(writer: &mut ConsoleWriter, token: &str) -> io::Result<()> {
    let style = if is_indexed(token, "bb") {
        Some(LABEL_STYLE)
    } else if token.starts_with('@')
        || ["v", "arg", "fn"].into_iter().any(|prefix| is_indexed(token, prefix))
    {
        Some(VALUE_STYLE)
    } else if token == "true"
        || token == "false"
        || token == "undef"
        || token.chars().all(|c| c.is_ascii_digit())
        || token
            .strip_prefix("0x")
            .is_some_and(|value| value.chars().all(|c| c.is_ascii_hexdigit()))
    {
        Some(LITERAL_STYLE)
    } else {
        None
    };
    if let Some(style) = style {
        write!(writer, "{style}{token}{style:#}")
    } else {
        writer.write_all(token.as_bytes())
    }
}

fn is_indexed(token: &str, prefix: &str) -> bool {
    token
        .strip_prefix(prefix)
        .is_some_and(|index| !index.is_empty() && index.chars().all(|c| c.is_ascii_digit()))
}

type ConsoleWriter = io::BufWriter<anstream::AutoStream<io::Stdout>>;

const BLUE: Color =
    Color::Ansi(if cfg!(windows) { AnsiColor::BrightCyan } else { AnsiColor::BrightBlue });
const OPCODE_STYLE: Style = Style::new().fg_color(Some(BLUE)).bold();
const LABEL_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::BrightCyan))).bold();
const MUTED_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::BrightBlack)));
const VALUE_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Magenta))).bold();
const LITERAL_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::BrightGreen)));

fn console_writer(color: solar_config::ColorChoice) -> ConsoleWriter {
    io::BufWriter::new(anstream::AutoStream::new(io::stdout(), color))
}

fn out_writer(path: Option<&Path>) -> io::Result<impl io::Write> {
    let out: Box<dyn io::Write> = if let Some(path) = path {
        Box::new(std::fs::File::create(path)?)
    } else {
        Box::new(std::io::stdout())
    };
    Ok(io::BufWriter::new(out))
}

pub(crate) fn to_json<W: io::Write, T: serde::Serialize>(
    writer: W,
    value: &T,
    pretty: bool,
) -> serde_json::Result<()> {
    // serde_json makes many tiny writes. A concrete buffer lets them inline, which a `dyn Write`
    // behind the caller's buffer does not.
    let mut writer = io::BufWriter::with_capacity(1 << 16, writer);
    if pretty {
        serde_json::to_writer_pretty(&mut writer, value)?;
    } else {
        serde_json::to_writer(&mut writer, value)?;
    }
    writer.flush().map_err(serde_json::Error::io)
}
