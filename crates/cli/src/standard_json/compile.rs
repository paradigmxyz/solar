//! Standard JSON compiler orchestration and output generation.

use super::{
    data::{
        BytecodeOutput, CborAuxdata, CompilerInput, CompilerOutput, ContractOutput,
        CoverageRecordOutput, DebugInfoComponent, DebugSettings, DecisionCoverageOutput, EvmOutput,
        MetadataHash, MetadataSettings, OffsetLength, OutputSelection, OutputSelectionFlags,
        ReadCallbackResult, Settings, SourceCoverageOutput, SourceOutput, StandardJsonReadCallback,
        optimizer_settings, print_standard_json_stats, strip_json_comments,
    },
    metadata::{Metadata, source_name},
};
use crate::{
    bytecode::MaybeHexBytecode,
    ethdebug::{
        EthdebugCompilation, EthdebugOutput, EthdebugResources, make_ethdebug_compilation,
        make_ethdebug_program,
    },
};
use clap::{CommandFactory, FromArgMatches, parser::ValueSource};
use rayon::prelude::*;
use serde_json::json;
use solar_codegen::{
    ContractArtifact, ContractSelection, ImmutableReference, RuntimeDataFn,
    coverage::{CoverageMap, DecisionId, RecordOwner},
};
use solar_config::{
    CompileOpts, CompilerStage, EvmVersion, ImportRemapping, Language, LibraryAddress,
    OptimizationMode, RevertStrings, UnstableOpts,
};
use solar_data_structures::map::{FxHashMap, FxHashSet, FxIndexMap};
use solar_interface::{
    SourceMap,
    diagnostics::{DiagCtxt, InMemoryEmitter, JsonEmitter, SolcDiagnostic},
    source_map::{FileLoader, RealFileLoader},
};
use solar_sema::{
    Gcx,
    hir::ContractId,
    output::{AstJson, SourceAstJson},
};
use std::{
    borrow::Cow,
    cell::OnceCell,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

/// Compiles Standard JSON input and returns Standard JSON output.
pub fn compile_standard_json(
    input: &str,
    opts: CompileOpts,
    read_callback: Option<Arc<dyn StandardJsonReadCallback>>,
    out: &mut (dyn Write + Send),
) -> io::Result<()> {
    let read_callback = read_callback.filter(|_| !opts.no_import_callback);
    compile_standard_json_with(input, opts, StandardJsonFileLoader { read_callback }, out)
}

fn compile_standard_json_with(
    input: &str,
    mut opts: CompileOpts,
    file_loader: impl FileLoader,
    out: &mut (dyn Write + Send),
) -> io::Result<()> {
    // Library callers bypass CLI argument conflicts. Only outputSelection may
    // select Standard JSON artifacts; never leak a second CLI-shaped document.
    opts.standard_json = true;
    opts.emit.clear();
    let source_map = Arc::new(SourceMap::empty());
    source_map.set_file_loader(file_loader);
    let (emitter, diagnostics) = InMemoryEmitter::new();
    let dcx = DiagCtxt::new(Box::new(emitter))
        .with_flags(|flags| flags.update_from_opts(&opts))
        .with_allowed_diagnostic_codes(opts.allow.iter().cloned());

    let input = if opts.unstable.ui_testing {
        Cow::Owned(strip_json_comments(input))
    } else {
        Cow::Borrowed(input)
    };
    let parsed = tracing::debug_span!("parse_input")
        .in_scope(|| serde_json::from_str::<CompilerInput<'_>>(&input));
    match parsed {
        Ok(compiler_input) => {
            if opts.unstable.standard_json_stats {
                print_standard_json_stats(&input, &compiler_input);
            }
            return compile(
                compiler_input,
                &mut opts,
                Arc::clone(&source_map),
                dcx,
                &diagnostics,
                out,
            );
        }
        Err(e) => {
            dcx.err(format!("JSON parse error: {e}")).emit();
        }
    }

    write_empty_standard_json_output(Arc::clone(&source_map), &opts, &diagnostics, out)
}

pub(crate) fn run(opts: CompileOpts) -> io::Result<()> {
    let mut stdout = io::BufWriter::new(io::stdout());
    let mut input = String::new();
    let result = tracing::debug_span!("read_input").in_scope(|| match opts.input.as_slice() {
        [] => io::stdin().read_to_string(&mut input),
        [arg] if arg == "-" => io::stdin().read_to_string(&mut input),
        [path] => File::open(path).and_then(|mut file| file.read_to_string(&mut input)),
        _ => unreachable!("standard JSON input count is validated during argument parsing"),
    });
    match result {
        Ok(_) if opts.no_import_callback => compile_standard_json(&input, opts, None, &mut stdout)?,
        Ok(_) => {
            let reader = FileReader::new(&opts);
            compile_standard_json_with(&input, opts, reader, &mut stdout)?
        }
        Err(e) => standard_json_error_output(
            format!("failed to read standard JSON input: {e}"),
            &mut stdout,
        )?,
    }
    stdout.write_all(b"\n")?;
    stdout.flush()
}

fn standard_json_error_output(message: String, out: &mut dyn Write) -> io::Result<()> {
    let output = json!({
        "errors": [{
            "severity": "error",
            "type": "IOError",
            "message": message,
        }],
    });
    serde_json::to_writer(out, &output).map_err(io::Error::other)
}

fn write_empty_standard_json_output(
    source_map: Arc<SourceMap>,
    opts: &CompileOpts,
    diagnostics: &solar_data_structures::sync::RwLock<Vec<solar_interface::diagnostics::Diag>>,
    out: &mut (dyn Write + Send),
) -> io::Result<()> {
    let output: CompilerOutput<'_> = CompilerOutput::default();
    let diagnostics = diagnostics.read();
    finish_standard_json_output(output, source_map, opts, &diagnostics, None, out)
}

#[tracing::instrument(name = "write_output", level = "debug", skip_all)]
fn finish_standard_json_output<'a, 'gcx>(
    mut output: CompilerOutput<'a, ContractOutput<'a>, SourceOutput<'_, 'gcx>>,
    source_map: Arc<SourceMap>,
    opts: &CompileOpts,
    diagnostics: &'a [solar_interface::diagnostics::Diag],
    ast_json: Option<&AstJson<'gcx>>,
    out: &mut (dyn Write + Send),
) -> io::Result<()> {
    let mut emitter = JsonEmitter::new(Box::new(io::sink()), source_map, opts.color)
        .ui_testing(opts.unstable.ui_testing)
        .human_kind(opts.error_format_human)
        .terminal_width(opts.diagnostic_width);
    output.errors =
        diagnostics.iter().map(|diagnostic| emitter.solc_diagnostic(diagnostic)).collect();

    if output.errors.iter().any(SolcDiagnostic::is_error) {
        output.contracts.clear();
    }

    // Raw contracts would not be indented, and with nothing to parallelize, buffering every
    // serialized contract only raises peak memory.
    // The contracts are serialized before the sources are written ahead, which would occupy
    // the threads that serialize them.
    if opts.pretty_json || output.contracts.is_empty() || rayon::current_num_threads() == 1 {
        let attached = attached_asts(&output);
        render_asts(ast_json, &attached, || crate::emit::to_json(out, &output, opts.pretty_json))
    } else {
        let output = output.serialize_contracts()?;
        let attached = attached_asts(&output);
        render_asts(ast_json, &attached, || crate::emit::to_json(out, &output, false))
    }
    .map_err(Into::into)
}

/// Returns the ASTs of the sources of the output, in the order of the output.
fn attached_asts<'a, 'gcx, C>(
    output: &CompilerOutput<'_, C, SourceOutput<'a, 'gcx>>,
) -> Vec<SourceAstJson<'a, 'gcx>> {
    output.sources.iter().flatten().filter_map(|(_, source)| source.ast).collect()
}

/// Calls `write` while the ASTs, which it writes in this order, are written ahead.
fn render_asts<'gcx, R: Send>(
    ast_json: Option<&AstJson<'gcx>>,
    attached: &[SourceAstJson<'_, 'gcx>],
    write: impl FnOnce() -> R + Send,
) -> R {
    match ast_json {
        Some(ast_json) => ast_json.render(attached, write),
        None => write(),
    }
}

/// Applies `settings.debug`, enforcing solc's selection rules.
///
/// `debugInfo` components only affect Yul IR output, which we do not emit, so only the rules
/// that solc rejects inputs for are checked: `snippet` requires `location`, and `ethdebug`
/// requires `ast-id`.
fn apply_debug_settings(dcx: &DiagCtxt, opts: &mut CompileOpts, debug: &DebugSettings) {
    match debug.revert_strings {
        Some(RevertStrings::VerboseDebug) => {
            dcx.err(
                "only `default`, `strip` and `debug` are implemented for `settings.debug.revertStrings` for now",
            )
            .emit();
        }
        Some(revert_strings) => opts.revert_strings = revert_strings,
        None => {}
    }
    if debug.debug_info.is_none() {
        return;
    }
    if debug.selects_debug_info(DebugInfoComponent::Snippet)
        && !debug.selects_debug_info(DebugInfoComponent::Location)
    {
        dcx.err("to use `snippet` with `settings.debug.debugInfo` you must also select `location`")
            .emit();
    }
    if debug.selects_debug_info(DebugInfoComponent::Ethdebug)
        && !debug.selects_debug_info(DebugInfoComponent::AstId)
    {
        dcx.err("to use `ethdebug` with `settings.debug.debugInfo` you must also select `ast-id`")
            .emit();
    }
}

/// Applies `settings.solar.flags`. Only `--optimize` and `--optimize-runs` are accepted: they
/// change output and have no native setting except `settings.optimizer`, which conflicts with
/// them. Other flags have a native setting or do not change output.
fn apply_stable_flags(
    dcx: &DiagCtxt,
    opts: &mut CompileOpts,
    flags: &[String],
    has_optimizer: bool,
) {
    if flags.is_empty() {
        return;
    }
    if flags.iter().any(String::is_empty) {
        dcx.err("invalid `settings.solar.flags`: empty flag").emit();
        return;
    }
    let mut command = CompileOpts::command().disable_help_flag(true).disable_version_flag(true);
    let args = std::iter::once(String::new()).chain(flags.iter().map(|f| format!("--{f}")));
    let parsed = command.try_get_matches_from_mut(args).and_then(|matches| {
        CompileOpts::from_arg_matches(&matches).map(|parsed| (matches, parsed))
    });
    let (matches, parsed) = match parsed {
        Ok(parsed) => parsed,
        Err(e) => {
            dcx.err(format!("invalid `settings.solar.flags`: {}", first_line(&e))).emit();
            return;
        }
    };
    let is_set = |id| matches.value_source(id) == Some(ValueSource::CommandLine);
    for arg in command.get_arguments() {
        let id = arg.get_id().as_str();
        let optimizer_flag = matches!(id, "optimization" | "optimizer_runs");
        if !is_set(id) || (optimizer_flag && !has_optimizer) {
            continue;
        }
        let problem = match id {
            "optimization" | "optimizer_runs" => "conflicts with `settings.optimizer`",
            "evm_version" => "is not accepted, use `settings.evmVersion`",
            "stop_after" => "is not accepted, use `settings.stopAfter`",
            "revert_strings" => "is not accepted, use `settings.debug.revertStrings`",
            "libraries" => "is not accepted, use `settings.libraries`",
            "language" => "is not accepted, use `language`",
            "emit" => "is not accepted, use `settings.outputSelection`",
            _ => "is not accepted, only `--optimize` and `--optimize-runs` are",
        };
        let long = arg.get_long().unwrap_or(id);
        dcx.err(format!("invalid `settings.solar.flags`: `--{long}` {problem}")).emit();
    }
    if is_set("optimization") {
        opts.optimization = parsed.optimization;
    }
    if is_set("optimizer_runs") {
        opts.optimizer_runs = parsed.optimizer_runs;
    }
}

/// Returns the first line of a clap error, without its `error:` prefix.
fn first_line(e: &clap::Error) -> String {
    let message = e.to_string();
    message.lines().next().unwrap_or_default().trim_start_matches("error:").trim().to_string()
}

fn compile(
    input: CompilerInput<'_>,
    opts: &mut CompileOpts,
    source_map: Arc<SourceMap>,
    dcx: DiagCtxt,
    diagnostics: &solar_data_structures::sync::RwLock<Vec<solar_interface::diagnostics::Diag>>,
    out: &mut (dyn Write + Send),
) -> io::Result<()> {
    let CompilerInput { language, sources, settings } = input;
    // Destructure `Settings` so every recognized field is handled explicitly;
    // fields we don't act on yet are bound with a leading underscore and a note.
    // Adding a field to `Settings` then forces a decision here instead of it
    // being silently ignored.
    let Settings {
        remappings,
        output_selection,
        stop_after,
        evm_version,
        optimizer,
        metadata,
        libraries,
        debug,
        solar,
    } = &settings;

    if !metadata.append_cbor
        && metadata.bytecode_hash.is_explicit
        && metadata.bytecode_hash.value != MetadataHash::None
    {
        dcx.err("when `settings.metadata.appendCBOR` is false, `bytecodeHash` must be `none`")
            .emit();
        return write_empty_standard_json_output(source_map, opts, diagnostics, out);
    }

    let mut parsed_remappings = Vec::with_capacity(remappings.len());
    for remapping in remappings {
        match remapping.parse::<ImportRemapping>() {
            Ok(remapping) => parsed_remappings.push(remapping),
            Err(e) => {
                dcx.err(format!("invalid remapping `{remapping}`: {e}")).emit();
            }
        }
    }
    if dcx.has_errors().is_err() {
        return write_empty_standard_json_output(source_map, opts, diagnostics, out);
    }

    opts.import_remappings = parsed_remappings;
    // Like solc, Standard JSON takes the settings that change its output only from its input, so
    // that the input and the compiler version determine the output: the command line's
    // `--evm-version`, `--stop-after`, `--revert-strings` and `-Z` flags that change output do not
    // apply, and `settings.solar.flags` and `settings.solar.unstable` replace the latter.
    opts.evm_version = EvmVersion::default();
    opts.stop_after = None;
    opts.revert_strings = RevertStrings::Default;
    let (optimizer_enabled, optimizer_runs) = optimizer_settings(optimizer.as_ref());
    // Treat lower run counts as size optimization.
    opts.optimization = if optimizer_enabled {
        if optimizer_runs >= 200 { OptimizationMode::Gas } else { OptimizationMode::Size }
    } else {
        OptimizationMode::None
    };
    opts.optimizer_runs = optimizer_enabled.then_some(optimizer_runs);
    apply_stable_flags(&dcx, opts, &solar.flags, optimizer.is_some());
    match UnstableOpts::try_parse_flags(&solar.unstable) {
        Ok(unstable) => opts.unstable.set_output_options(unstable),
        Err(e) => {
            dcx.err(format!("invalid `settings.solar.unstable`: {}", first_line(&e))).emit();
        }
    }
    if let Some(version) = evm_version.as_deref() {
        match EvmVersion::from_str(version) {
            Ok(version) => opts.evm_version = version,
            Err(_) => {
                dcx.err(format!("invalid EVM version `{version}`")).emit();
            }
        }
    }
    opts.language = match language.as_ref() {
        "Solidity" | "solidity" => Language::Solidity,
        "Yul" | "yul" => Language::Yul,
        language => {
            dcx.err(format!("unsupported language `{language}`")).emit();
            return write_empty_standard_json_output(source_map, opts, diagnostics, out);
        }
    };
    if let Some(stage) = stop_after.as_deref() {
        match CompilerStage::from_str(stage) {
            Ok(stage) => opts.stop_after = Some(stage),
            Err(_) => {
                dcx.err(format!("invalid compiler stage `{stage}`")).emit();
            }
        }
    }
    if let Some(debug) = debug {
        apply_debug_settings(&dcx, opts, debug);
    }
    if dcx.has_errors().is_err() {
        return write_empty_standard_json_output(source_map, opts, diagnostics, out);
    }

    opts.libraries = Vec::with_capacity(libraries.len());
    for (source, libraries) in &libraries.0 {
        opts.libraries.extend(libraries.iter().map(|(name, &address)| LibraryAddress {
            source: Some(source.to_string()),
            name: name.to_string(),
            address,
        }));
    }
    opts.input = sources.keys().map(ToString::to_string).collect();
    opts.unstable.keep_asts = output_selection.requests_ast();

    let sess = solar_interface::Session::builder()
        .source_map(Arc::clone(&source_map))
        .dcx(dcx)
        .opts(opts.clone())
        .build();

    let mut output_result = None;
    let _ = crate::commands::compile::run_compiler_session_with(
        sess,
        |compiler| {
            // The AST JSON must outlive the output that borrows it.
            let ast_json = OnceCell::new();
            let mut output = CompilerOutput::default();
            let result = (|| {
                let mut parsed_sources = FxIndexMap::default();
                let control_flow = crate::commands::compile::run_pipeline(
                    compiler,
                    |pcx| {
                        let mut files = Vec::<(PathBuf, String)>::with_capacity(sources.len());
                        for (name, source) in sources {
                            let Some(content) = source.content else {
                                let message = if source.urls.is_empty() {
                                    format!("source `{name}` is missing `content`")
                                } else {
                                    format!("source URLs are not supported for `{name}`")
                                };
                                return Err(pcx.dcx().err(message).emit());
                            };
                            files.push((PathBuf::from(name.as_ref()), content.into()));
                        }
                        output.sources = (!files.is_empty()).then(FxIndexMap::default);
                        pcx.par_load_files_with_contents(files)
                    },
                    |compiler| parsed_sources = source_outputs_from_compiler(compiler),
                )?;
                compiler.gcx().dcx().has_errors()?;
                output.sources = Some(parsed_sources);
                if output_selection.requests_ast() {
                    let gcx = compiler.gcx();
                    let ast_json = ast_json.get_or_init(|| gcx.ast_json(opts.pretty_json));
                    let sources = output.sources.iter_mut().flatten();
                    for ((name, source), id) in sources.zip(gcx.sources.indices()) {
                        if output_selection.ast(name) {
                            source.ast = ast_json.source(id);
                        }
                    }
                }
                if control_flow.is_break() {
                    return Ok(());
                }

                let gcx = compiler.gcx();
                let bytecode_contracts = requested_bytecode_contracts(gcx, output_selection);
                let debug_info_contracts = requested_debug_info_contracts(gcx, output_selection);
                let needs_metadata = output_selection.requests_metadata()
                    || metadata.append_cbor && !bytecode_contracts.is_empty();
                let contract_metadata = needs_metadata.then(|| Metadata::new(gcx, &settings));

                let source_map_outputs = OutputSelectionFlags::BYTECODE_SOURCE_MAP
                    | OutputSelectionFlags::DEPLOYED_BYTECODE_SOURCE_MAP;
                let source_map_encoder =
                    contract_output_requested(gcx, output_selection, source_map_outputs)
                        .then(|| crate::source_map::SourceMapEncoder::new(gcx));
                crate::commands::compile::warn_experimental_codegen(
                    gcx.sess,
                    !bytecode_contracts.is_empty(),
                );
                let runtime_data = contract_metadata
                    .as_ref()
                    .map(|metadata| |contract_id| metadata.runtime_data(contract_id));
                let runtime_data = runtime_data.as_ref().map(|data| data as &RuntimeDataFn<'_>);
                let emit = |bytecode_contracts| {
                    crate::emit::emit_requested(
                        compiler,
                        bytecode_contracts,
                        runtime_data,
                        debug_info_contracts,
                    )
                };
                let parallel = gcx.sess.is_parallel();
                let precompute_metadata =
                    contract_metadata.as_ref().filter(|_| parallel).and_then(|contract_metadata| {
                        let contracts = requested_metadata_contracts(
                            gcx,
                            output_selection,
                            &bytecode_contracts,
                            *metadata,
                        )?;
                        Some((contract_metadata, contracts))
                    });
                let precompute_asts = ast_json
                    .get()
                    .filter(|_| parallel)
                    .map(|ast_json| (ast_json, attached_asts(&output)));
                let bytecodes = if precompute_metadata.is_some() || precompute_asts.is_some() {
                    // Metadata and ASTs do not depend on bytecode, so write them while codegen
                    // leaves workers idle.
                    gcx.sess
                        .join(
                            || emit(bytecode_contracts),
                            || {
                                if let Some((contract_metadata, contracts)) = &precompute_metadata {
                                    contract_metadata.precompute(contracts);
                                }
                                if let Some((ast_json, sources)) = &precompute_asts {
                                    ast_json.write_large(sources);
                                }
                            },
                        )
                        .0
                } else {
                    emit(bytecode_contracts)
                }?;

                gcx.dcx().has_errors()?;

                if let Some(coverage) = solar_codegen::coverage::coverage_map(gcx)
                    && let Some(sources) = &mut output.sources
                {
                    let mut names = FxHashSet::default();
                    for id in gcx.hir.source_ids() {
                        if let Some(source) = sources.get_mut(&source_name(gcx, id)) {
                            source.coverage =
                                Some(source_coverage_output(gcx, coverage, id, &mut names));
                        }
                    }
                }

                let global_ethdebug = output_selection.global();
                let ethdebug_outputs = OutputSelectionFlags::BYTECODE_ETHDEBUG
                    | OutputSelectionFlags::DEPLOYED_BYTECODE_ETHDEBUG;
                let compilation_requested = !global_ethdebug.is_empty()
                    || contract_output_requested(gcx, output_selection, ethdebug_outputs);
                let compilation = compilation_requested.then(|| {
                    // Metadata settings and `settings.solar` affect the CBOR trailer
                    // independently of the code-generation options stored in the session.
                    let mut identity = format!("{metadata:?}{:?}", solar.unstable);
                    if !solar.flags.is_empty() {
                        identity += &format!("{:?}", solar.flags);
                    }
                    let metadata_identity = alloy_primitives::keccak256(identity);
                    make_ethdebug_compilation(gcx, Some(metadata_identity))
                });
                let compilation_id = compilation.as_ref().map(EthdebugCompilation::id);

                let contract_outputs = tracing::debug_span!("contract_outputs").in_scope(|| {
                    gcx.hir
                        .par_contracts_enumerated()
                        .filter_map(|(contract_id, contract)| {
                            let source_name = source_name(gcx, contract.source);
                            let contract_name = contract.name.as_str();
                            let contract_selection =
                                output_selection.contract(&source_name, contract_name);
                            let contract_output = make_contract_output(
                                gcx,
                                contract_id,
                                contract_selection,
                                bytecodes.as_ref(),
                                contract_metadata.as_ref(),
                                compilation_id,
                                source_map_encoder.as_ref(),
                            );
                            (!contract_output.is_empty()).then_some((
                                source_name,
                                contract_name,
                                contract_output,
                            ))
                        })
                        .collect::<Vec<_>>()
                });
                for (source_name, contract_name, contract_output) in contract_outputs {
                    output
                        .contracts
                        .entry(source_name)
                        .or_default()
                        .insert(contract_name.to_string(), contract_output);
                }

                if let Some(compilation) = compilation {
                    let mut ethdebug = EthdebugOutput::default();
                    if global_ethdebug.contains(OutputSelectionFlags::ETHDEBUG_RESOURCES) {
                        ethdebug.resources = Some(EthdebugResources::new());
                    }
                    // A program always references its compilation resource. Emit it
                    // even when the caller selected only a per-contract program.
                    if compilation_requested {
                        ethdebug.compilation = Some(compilation);
                    }
                    if ethdebug.resources.is_some() || ethdebug.compilation.is_some() {
                        output.ethdebug = Some(ethdebug);
                    }
                }

                Ok(())
            })();

            let diagnostics = diagnostics.read();
            output_result = Some(finish_standard_json_output(
                output,
                Arc::clone(&source_map),
                opts,
                &diagnostics,
                ast_json.get(),
                &mut *out,
            ));
            result
        },
        false,
    );

    output_result
        .unwrap_or_else(|| write_empty_standard_json_output(source_map, opts, diagnostics, out))
}

struct StandardJsonFileLoader {
    read_callback: Option<Arc<dyn StandardJsonReadCallback>>,
}

impl FileLoader for StandardJsonFileLoader {
    fn canonicalize_path(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(strip_current_dir(path))
    }

    fn load_stdin(&self) -> io::Result<String> {
        self.read_source(Path::new("stdin"))
    }

    fn load_file(&self, path: &Path) -> io::Result<String> {
        self.read_source(path)
    }

    fn load_binary_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        Err(disallowed_io(path))
    }
}

impl StandardJsonFileLoader {
    fn read_source(&self, path: &Path) -> io::Result<String> {
        let Some(read_callback) = &self.read_callback else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "File import callback not supported",
            ));
        };
        match read_callback.read("source", &path.to_string_lossy()) {
            ReadCallbackResult::Success(contents) => Ok(contents),
            ReadCallbackResult::Error(error) => Err(io::Error::other(error)),
            ReadCallbackResult::Unsupported => {
                Err(io::Error::new(io::ErrorKind::Unsupported, unsupported_callback_kind("source")))
            }
        }
    }
}

/// Reads imports from disk for the command line, like solc's file reader: only regular files in
/// `--allow-paths`, the base path (or the current directory) and the include paths.
///
/// The file resolver joins each source unit name with the base path and include paths and
/// reports ambiguous imports, so this only checks and reads the given path. It refuses a file
/// that exists with [`io::ErrorKind::PermissionDenied`], which still makes an import ambiguous.
// Reference: <https://github.com/argotorg/solidity/blob/v0.8.37/libsolidity/interface/FileReader.cpp>
struct FileReader {
    /// Canonical allowed directories.
    allowed: Vec<PathBuf>,
}

impl FileReader {
    fn new(opts: &CompileOpts) -> Self {
        let base_path = opts.base_path.as_deref().filter(|p| !p.as_os_str().is_empty());
        let base_path = base_path.unwrap_or(Path::new("."));
        let allowed = opts
            .allow_paths
            .iter()
            .chain(&opts.include_paths)
            .map(PathBuf::as_path)
            .chain([base_path])
            .filter_map(|dir| RealFileLoader.canonicalize_path(dir).ok())
            .collect();
        Self { allowed }
    }
}

impl FileLoader for FileReader {
    fn canonicalize_path(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(strip_current_dir(path))
    }

    fn load_stdin(&self) -> io::Result<String> {
        Err(disallowed_io(Path::new("stdin")))
    }

    fn load_file(&self, path: &Path) -> io::Result<String> {
        // The resolver keeps the prefix in the name without a base path or include paths.
        let path = path.to_str().and_then(|s| s.strip_prefix("file://")).map_or(path, Path::new);
        let Ok(path) = RealFileLoader.canonicalize_path(path) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "File not found."));
        };
        let refuse = |msg: &str| Err(io::Error::new(io::ErrorKind::PermissionDenied, msg));
        if !self.allowed.iter().any(|dir| path.starts_with(dir)) {
            return refuse("File outside of allowed directories.");
        }
        if !path.is_file() {
            return refuse("Not a valid file.");
        }
        // The file exists, so a failed read still makes an import ambiguous.
        RealFileLoader.load_file(&path).or_else(|e| refuse(&e.to_string()))
    }

    fn load_binary_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        Err(disallowed_io(path))
    }
}

/// Makes a path inside the current directory relative to it.
fn strip_current_dir(path: &Path) -> PathBuf {
    if path.is_absolute()
        && let Ok(cwd) = std::env::current_dir()
        && let Ok(path) = path.strip_prefix(cwd)
    {
        path.to_path_buf()
    } else {
        path.to_path_buf()
    }
}

/// Returns the diagnostic message for an unsupported Standard JSON callback kind.
pub(crate) fn unsupported_callback_kind(kind: &str) -> String {
    format!("Callback kind `{kind}` is not supported")
}

fn disallowed_io(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("standard JSON mode cannot read `{}` from the filesystem", path.display()),
    )
}

#[tracing::instrument(name = "source_outputs", level = "debug", skip_all)]
fn source_outputs_from_compiler<'a, 'gcx>(
    compiler: &solar_sema::CompilerRef<'_>,
) -> FxIndexMap<String, SourceOutput<'a, 'gcx>> {
    let gcx = compiler.gcx();
    gcx.sources
        .iter_enumerated()
        .map(|(id, source)| {
            (
                source.file.name.display().to_string(),
                SourceOutput { id: id.index() as u32, ast: None, coverage: None },
            )
        })
        .collect()
}

/// Returns the coverage map of the source `id`.
fn source_coverage_output(
    gcx: Gcx<'_>,
    coverage: &CoverageMap,
    id: solar_sema::hir::SourceId,
    names: &mut FxHashSet<String>,
) -> SourceCoverageOutput {
    let functions = coverage
        .source(id)
        .records
        .iter()
        .map(|record| {
            let mut name = record_name(gcx, coverage, id, record.owner);
            if !names.insert(name.clone()) {
                // Yul functions of different blocks, or overloads that differ in types the name
                // does not spell out, can share a name. The offset in the file keeps it stable
                // when other sources change.
                let file_start = gcx.hir.source(id).file.start_pos.0;
                let start =
                    record.regions.first().map_or(0, |region| region.span.lo().0 - file_start);
                name = format!("{name}@{start}");
                names.insert(name.clone());
            }
            let encoded = record.encode(gcx);
            CoverageRecordOutput {
                name,
                hash: format!("{:#018x}", encoded.hash),
                counters: record.counters,
                files: record.files.iter().map(|file| file.index() as u32).collect(),
                expressions: encoded.expressions,
                regions: encoded.regions,
                decisions: record
                    .decisions
                    .iter()
                    .map(|decision| DecisionCoverageOutput {
                        id: match decision.id {
                            DecisionId::Probe(id) => Some(id),
                            DecisionId::Expansions(_) => None,
                        },
                        expansions: match &decision.id {
                            DecisionId::Probe(_) => None,
                            DecisionId::Expansions(ids) => Some(ids.clone()),
                        },
                        conditions: decision.conditions,
                        vectors: decision.vectors.clone(),
                    })
                    .collect(),
            }
        })
        .collect();
    SourceCoverageOutput { version: 2, functions }
}

/// Returns the PGO name of a record: the source path, the contract, and the function with its
/// parameter types.
fn record_name(
    gcx: Gcx<'_>,
    coverage: &CoverageMap,
    source: solar_sema::hir::SourceId,
    owner: RecordOwner,
) -> String {
    let path = source_name(gcx, source);
    match owner {
        // A Yul function is named after the function that holds it, so that it never takes the
        // name of a Solidity function.
        RecordOwner::Function(id) if let Some(parent) = coverage.yul_parent(id) => format!(
            "{}::{}",
            record_name(gcx, coverage, source, RecordOwner::Function(parent)),
            gcx.hir.function(id).name_or_kind()
        ),
        RecordOwner::Init(contract) => {
            format!("{path}:{}.<init>", gcx.hir.contract(contract).name)
        }
        RecordOwner::Constants(_) => format!("{path}:<init>"),
        RecordOwner::Function(id) => {
            let function = gcx.hir.function(id);
            // The library form names structs, enums, and contracts, so it handles recursive
            // structs and tells apart most internal overloads that share an ABI signature.
            let signature = gcx.mk_abi_signature(
                function.name_or_kind().as_str(),
                gcx.item_parameter_types(id).iter().copied(),
                true,
            );
            match function.contract {
                Some(contract) => format!("{path}:{}.{signature}", gcx.hir.contract(contract).name),
                None => format!("{path}:{signature}"),
            }
        }
    }
}

fn make_contract_output<'gcx>(
    gcx: Gcx<'gcx>,
    contract_id: ContractId,
    output_selection: OutputSelectionFlags,
    bytecodes: Option<&FxHashMap<ContractId, ContractArtifact>>,
    metadata: Option<&Metadata<'_, '_, 'gcx>>,
    compilation_id: Option<&str>,
    source_map_encoder: Option<&crate::source_map::SourceMapEncoder>,
) -> ContractOutput<'gcx> {
    let mut output = ContractOutput::default();

    if output_selection.contains(OutputSelectionFlags::ABI) {
        output.abi = Some(gcx.contract_abi(contract_id));
    }
    if output_selection.contains(OutputSelectionFlags::METADATA) {
        output.metadata = Some(
            metadata
                .expect("metadata cache must exist when metadata is requested")
                .json(contract_id)
                .to_string(),
        );
    }
    if output_selection.contains(OutputSelectionFlags::USERDOC) {
        output.userdoc = Some(gcx.user_documentation(contract_id));
    }
    if output_selection.contains(OutputSelectionFlags::DEVDOC) {
        output.devdoc = Some(gcx.dev_documentation(contract_id));
    }
    if output_selection.contains(OutputSelectionFlags::STORAGE_LAYOUT) {
        output.storage_layout = Some(gcx.storage_layout(contract_id));
    }
    if output_selection.contains(OutputSelectionFlags::TRANSIENT_STORAGE_LAYOUT) {
        output.transient_storage_layout = Some(gcx.transient_storage_layout(contract_id));
    }

    let mut evm = EvmOutput::default();
    if output_selection.contains(OutputSelectionFlags::METHOD_IDENTIFIERS) {
        let method_identifiers = evm.method_identifiers.insert(FxIndexMap::default());
        for function in gcx.interface_functions(contract_id) {
            method_identifiers.insert(
                gcx.item_signature(function.id.into()).to_string(),
                alloy_primitives::hex::encode(function.selector),
            );
        }
    }
    let artifact = bytecodes.and_then(|bytecodes| bytecodes.get(&contract_id));
    let bytecode_outputs = OutputSelectionFlags::BYTECODE_OBJECT
        | OutputSelectionFlags::BYTECODE_OPCODES
        | OutputSelectionFlags::BYTECODE_SOURCE_MAP
        | OutputSelectionFlags::BYTECODE_LINK_REFERENCES
        | OutputSelectionFlags::BYTECODE_ETHDEBUG
        | OutputSelectionFlags::BYTECODE_CBOR_AUXDATA
        | OutputSelectionFlags::BYTECODE_COVERAGE_ALIASES;
    if output_selection.intersects(bytecode_outputs) {
        evm.bytecode = Some(make_bytecode_output(
            gcx,
            contract_id,
            artifact,
            output_selection,
            compilation_id,
            source_map_encoder,
            false,
        ));
    }
    let deployed_bytecode_outputs = OutputSelectionFlags::DEPLOYED_BYTECODE_OBJECT
        | OutputSelectionFlags::DEPLOYED_BYTECODE_OPCODES
        | OutputSelectionFlags::DEPLOYED_BYTECODE_SOURCE_MAP
        | OutputSelectionFlags::DEPLOYED_BYTECODE_LINK_REFERENCES
        | OutputSelectionFlags::DEPLOYED_BYTECODE_IMMUTABLE_REFERENCES
        | OutputSelectionFlags::DEPLOYED_BYTECODE_ETHDEBUG
        | OutputSelectionFlags::DEPLOYED_BYTECODE_CBOR_AUXDATA
        | OutputSelectionFlags::DEPLOYED_BYTECODE_COVERAGE_ALIASES;
    if output_selection.intersects(deployed_bytecode_outputs) {
        evm.deployed_bytecode = Some(make_bytecode_output(
            gcx,
            contract_id,
            artifact,
            output_selection,
            compilation_id,
            source_map_encoder,
            true,
        ));
    }
    if !evm.is_empty() {
        output.evm = Some(evm);
    }

    output
}

fn make_bytecode_output(
    gcx: Gcx<'_>,
    contract_id: ContractId,
    artifact: Option<&ContractArtifact>,
    output_selection: OutputSelectionFlags,
    compilation_id: Option<&str>,
    source_map_encoder: Option<&crate::source_map::SourceMapEncoder>,
    deployed: bool,
) -> BytecodeOutput {
    let object_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_OBJECT
    } else {
        OutputSelectionFlags::BYTECODE_OBJECT
    };
    let opcodes_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_OPCODES
    } else {
        OutputSelectionFlags::BYTECODE_OPCODES
    };
    let link_references_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_LINK_REFERENCES
    } else {
        OutputSelectionFlags::BYTECODE_LINK_REFERENCES
    };
    let source_map_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_SOURCE_MAP
    } else {
        OutputSelectionFlags::BYTECODE_SOURCE_MAP
    };
    let coverage_aliases_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_COVERAGE_ALIASES
    } else {
        OutputSelectionFlags::BYTECODE_COVERAGE_ALIASES
    };
    let ethdebug_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_ETHDEBUG
    } else {
        OutputSelectionFlags::BYTECODE_ETHDEBUG
    };
    let cbor_auxdata_flag = if deployed {
        OutputSelectionFlags::DEPLOYED_BYTECODE_CBOR_AUXDATA
    } else {
        OutputSelectionFlags::BYTECODE_CBOR_AUXDATA
    };
    let bytecode =
        artifact.map(|artifact| if deployed { &artifact.runtime } else { &artifact.deployment });

    let mut output = BytecodeOutput::default();
    if output_selection.contains(object_flag) {
        let references = artifact.map_or(&[][..], |artifact| {
            if deployed {
                &artifact.runtime_link_references
            } else {
                &artifact.deployment_link_references
            }
        });
        output.object =
            Some(MaybeHexBytecode::new(bytecode.cloned().unwrap_or_default(), references));
    }
    if output_selection.contains(opcodes_flag) {
        output.opcodes = Some(solar_codegen::backend::evm::disassemble_standard_json(
            bytecode.map_or(&[], |bytecode| bytecode.as_ref()),
            gcx.sess.opts.evm_version,
            gcx.sess.opts.unstable.instrument_coverage,
        ));
    }
    if output_selection.contains(source_map_flag) {
        let debug_info = artifact.and_then(|artifact| {
            if deployed {
                artifact.runtime_debug_info.as_ref()
            } else {
                artifact.deployment_debug_info.as_ref()
            }
        });
        output.source_map = Some(match (source_map_encoder, debug_info) {
            (Some(encoder), Some(info)) => {
                encoder.encode(gcx, bytecode.map_or(&[], |bytecode| bytecode.as_ref()), info)
            }
            _ => String::new(),
        });
    }
    if output_selection.contains(cbor_auxdata_flag) {
        // Codegen records where it places each trailer, `INVALID` followed by the CBOR auxdata, and
        // which contract it belongs to, so code or data that only looks like a trailer is never
        // reported.
        let trailers = artifact.map_or(&[][..], |artifact| {
            if deployed { &artifact.runtime_trailers } else { &artifact.deployment_trailers }
        });
        let mut by_contract = FxIndexMap::<String, Vec<CborAuxdata>>::default();
        for trailer in trailers {
            let offset = trailer.range.start + 1;
            let value = &bytecode.expect("trailers imply bytecode")[offset..trailer.range.end];
            let value = alloy_primitives::hex::encode_prefixed(value);
            for contract in &trailer.contracts {
                by_contract
                    .entry(contract.as_str().to_string())
                    .or_default()
                    .push(CborAuxdata { offset, value: value.clone() });
            }
        }
        output.cbor_auxdata = Some(by_contract);
    }
    if gcx.sess.opts.unstable.instrument_coverage
        && output_selection.contains(coverage_aliases_flag)
    {
        output.coverage_aliases = Some(artifact.map_or_else(Vec::new, |artifact| {
            if deployed {
                artifact.runtime_coverage_aliases.clone()
            } else {
                artifact.deployment_coverage_aliases.clone()
            }
        }));
    }
    if output_selection.contains(link_references_flag) {
        let references = artifact.into_iter().flat_map(|artifact| {
            if deployed {
                artifact.runtime_link_references.iter()
            } else {
                artifact.deployment_link_references.iter()
            }
        });
        let mut by_source = FxIndexMap::<String, FxIndexMap<String, Vec<OffsetLength>>>::default();
        for reference in references {
            let (source, name) = reference.library.split();
            by_source
                .entry(source.to_string())
                .or_default()
                .entry(name.to_string())
                .or_default()
                .push(OffsetLength { start: reference.start, length: 20 });
        }
        output.link_references = Some(by_source);
    }
    if output_selection.contains(ethdebug_flag)
        && let (Some(artifact), Some(compilation_id)) = (artifact, compilation_id)
    {
        output.ethdebug =
            make_ethdebug_program(gcx, contract_id, artifact, compilation_id, deployed);
    }
    if deployed
        && output_selection.contains(OutputSelectionFlags::DEPLOYED_BYTECODE_IMMUTABLE_REFERENCES)
    {
        // Source immutables are keyed by AST ID; a library's own deployment address has
        // none and uses the name solc's IR pipeline gives it.
        let mut references = artifact
            .into_iter()
            .flat_map(|artifact| artifact.immutable_references.iter())
            .map(|reference| {
                let ast_id = reference.variable_id.map(|id| gcx.hir.global_item_id(id) as u64);
                (ast_id, reference)
            })
            .collect::<Vec<_>>();
        references.sort_unstable_by_key(|(ast_id, reference)| (*ast_id, reference.start));

        let mut by_key = FxIndexMap::<String, Vec<OffsetLength>>::default();
        for (ast_id, reference) in references {
            let key = ast_id.map_or_else(
                || ImmutableReference::LIBRARY_DEPLOY_ADDRESS.to_owned(),
                |ast_id| ast_id.to_string(),
            );
            by_key.entry(key).or_default().push(OffsetLength {
                start: reference.start,
                length: usize::from(reference.type_size.bytes()),
            });
        }
        output.immutable_references = Some(by_key);
    }
    output
}

fn requested_bytecode_contracts(
    gcx: Gcx<'_>,
    output_selection: &OutputSelection<'_>,
) -> ContractSelection {
    let bytecode_outputs = OutputSelectionFlags::BYTECODE
        | OutputSelectionFlags::DEPLOYED_BYTECODE
        | OutputSelectionFlags::BYTECODE_ETHDEBUG
        | OutputSelectionFlags::DEPLOYED_BYTECODE_ETHDEBUG;
    if output_selection.all().intersects(bytecode_outputs) {
        return ContractSelection::All;
    }

    let mut contracts = ContractSelection::empty(gcx);
    for (contract_id, contract) in gcx.hir.contracts_enumerated() {
        if !contract.can_be_deployed() {
            continue;
        }

        let source_name = source_name(gcx, contract.source);
        let contract_name = contract.name.as_str();
        if output_selection.contract(&source_name, contract_name).intersects(bytecode_outputs) {
            contracts.insert(contract_id);
        }
    }
    contracts
}

/// Returns the contracts whose metadata is requested directly or hashed into their bytecode,
/// or `None` if no contracts need metadata.
fn requested_metadata_contracts(
    gcx: Gcx<'_>,
    output_selection: &OutputSelection<'_>,
    bytecode_contracts: &ContractSelection,
    metadata: MetadataSettings,
) -> Option<Vec<ContractId>> {
    let requests_metadata = output_selection.requests_metadata();
    let hashes_metadata = metadata.append_cbor
        && metadata.bytecode_hash.value != MetadataHash::None
        && !bytecode_contracts.is_empty();
    if !requests_metadata && !hashes_metadata {
        return None;
    }
    let mut contracts = ContractSelection::empty(gcx);
    if hashes_metadata {
        contracts.union_with(bytecode_contracts);
    }
    if requests_metadata {
        for (contract_id, contract) in gcx.hir.contracts_enumerated() {
            let source_name = source_name(gcx, contract.source);
            if output_selection
                .contract(&source_name, contract.name.as_str())
                .contains(OutputSelectionFlags::METADATA)
            {
                contracts.insert(contract_id);
            }
        }
    }
    let contracts = contracts.into_iter(gcx).collect::<Vec<_>>();
    (!contracts.is_empty()).then_some(contracts)
}

fn requested_debug_info_contracts(
    gcx: Gcx<'_>,
    output_selection: &OutputSelection<'_>,
) -> ContractSelection {
    let debug_outputs = OutputSelectionFlags::BYTECODE_ETHDEBUG
        | OutputSelectionFlags::DEPLOYED_BYTECODE_ETHDEBUG
        | OutputSelectionFlags::BYTECODE_SOURCE_MAP
        | OutputSelectionFlags::DEPLOYED_BYTECODE_SOURCE_MAP;
    if output_selection.all().intersects(debug_outputs) {
        return ContractSelection::All;
    }

    let mut contracts = ContractSelection::empty(gcx);
    for (contract_id, contract) in gcx.hir.contracts_enumerated() {
        if !contract.can_be_deployed() {
            continue;
        }

        let source_name = source_name(gcx, contract.source);
        if output_selection.contract(&source_name, contract.name.as_str()).intersects(debug_outputs)
        {
            contracts.insert(contract_id);
        }
    }
    contracts
}

fn contract_output_requested(
    gcx: Gcx<'_>,
    output_selection: &OutputSelection<'_>,
    outputs: OutputSelectionFlags,
) -> bool {
    output_selection.all().intersects(outputs)
        || gcx.hir.contracts().any(|contract| {
            let source_name = source_name(gcx, contract.source);
            output_selection.contract(&source_name, contract.name.as_str()).intersects(outputs)
        })
}
