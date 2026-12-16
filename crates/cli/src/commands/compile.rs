use solar_codegen::ContractSelection;
use solar_config::{CompileOpts, CompilerOutput};
use solar_interface::{
    Result, Session, data_structures::map::FxHashMap, diagnostics::DiagCtxt, error_code,
    source_map::SourceFile,
};
use solar_sema::{CompilerRef, ParsingContext};
use std::{ops::ControlFlow, path::Path, process::ExitCode, sync::Arc};

pub(super) fn run(opts: CompileOpts) -> ExitCode {
    match run_compiler_args(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

pub fn run_compiler_args(mut opts: CompileOpts) -> Result {
    opts.unstable.keep_asts |= opts.emit.contains(&CompilerOutput::Ast);
    // NOTE: the certification facts are read from the AST JSON, which needs the ASTs.
    opts.unstable.keep_asts |= opts.unstable.emit_certify_facts.is_some();
    // The certification facts are written to a temporary sibling of their directory, reserved
    // before reading any source, and published only when the whole compilation succeeded, as the
    // stages are; a failed compilation leaves none.
    let Some(root) = opts.unstable.emit_certify_facts.clone() else {
        return run_compiler_args_reserved(opts, None);
    };
    let staging = solar_codegen::lean_stages::reserve(&root).map_err(|message| {
        DiagCtxt::new_early().err(format!("-Zemit-certify-facts: {message}")).emit()
    })?;
    // The requested directory stays the option the compilation records; only the facts' writer
    // reads the temporary one.
    opts.unstable.certify_facts_staging = Some(staging.clone());
    let result = run_compiler_args_reserved(opts, Some((&root, &staging)));
    // Published or not, the temporary directory never outlives the compilation.
    solar_codegen::lean_stages::discard(&staging);
    result
}

/// The facts' directory and the temporary directory they are written to, when they are requested.
type Facts<'a> = Option<(&'a Path, &'a Path)>;

fn run_compiler_args_reserved(mut opts: CompileOpts, facts: Facts<'_>) -> Result {
    // Refuse a directory the stages cannot be published to before reading any source.
    if let Some(dir) = &opts.unstable.emit_lean_stages
        && opts.unstable.lean_stages_staging.is_none()
    {
        let staging = solar_codegen::lean_stages::reserve(dir).map_err(|message| {
            DiagCtxt::new_early().err(format!("-Zemit-lean-stages: {message}")).emit()
        })?;
        opts.unstable.lean_stages_staging = Some(staging.clone());
        let result = run_compiler_args_staged(opts, facts);
        // Published or not, the temporary directory never outlives the compilation.
        solar_codegen::lean_stages::discard(&staging);
        return result;
    }
    run_compiler_args_staged(opts, facts)
}

fn run_compiler_args_staged(opts: CompileOpts, facts: Facts<'_>) -> Result {
    if opts.standard_json {
        let unstable = &opts.unstable;
        let stages = unstable.emit_lean_stages.clone().zip(unstable.lean_stages_staging.clone());
        let reported_error = crate::standard_json::run(opts).map_err(|e| {
            DiagCtxt::new_early().err(format!("failed to write standard JSON output: {e}")).emit()
        })?;
        // Standard JSON reports a failed compilation in its output, so the stages are published
        // only here, once the whole output is written and reports no error.
        if let Some((root, staging)) = stages
            && !reported_error
        {
            solar_codegen::lean_stages::publish(&root, &staging).map_err(|message| {
                DiagCtxt::new_early().err(format!("-Zemit-lean-stages: {message}")).emit()
            })?;
        }
        if let Some((root, staging)) = facts
            && !reported_error
        {
            publish_facts(root, staging)?;
        }
        return Ok(());
    }

    let result = run_compiler_with(opts, run_default);
    if let Some((root, staging)) = facts
        && result.is_ok()
    {
        publish_facts(root, staging)?;
    }
    result
}

fn publish_facts(root: &Path, staging: &Path) -> Result {
    crate::certify_facts::publish(root, staging).map_err(|message| {
        DiagCtxt::new_early().err(format!("-Zemit-certify-facts: {message}")).emit()
    })
}

fn run_default(compiler: &mut CompilerRef<'_>) -> Result {
    let control_flow = run_pipeline(
        compiler,
        |pcx| {
            // Partition arguments into three categories:
            // - `stdin`: `-`, occurrences after the first are ignored
            // - remappings: `[context:]prefix=path`, already parsed as part of `CompileOpts`
            // - paths: everything else
            let mut seen_stdin = false;
            let mut paths = Vec::new();
            for arg in pcx.sess.opts.input.clone() {
                if arg == "-" {
                    if !seen_stdin {
                        pcx.load_stdin()?;
                    }
                    seen_stdin = true;
                    continue;
                }

                if arg.contains('=') {
                    continue;
                }

                paths.push(arg);
            }

            pcx.par_load_files(paths)
        },
        |_| {},
    )?;
    if control_flow.is_break() {
        return Ok(());
    }

    let bytecode_contracts =
        if compiler.gcx().sess.opts.emit.iter().any(|output| output.is_codegen()) {
            ContractSelection::All
        } else {
            ContractSelection::empty(compiler.gcx())
        };
    let capture_debug_info =
        if compiler.gcx().sess.opts.emit.iter().any(|output| output.needs_debug_info()) {
            ContractSelection::All
        } else {
            ContractSelection::empty(compiler.gcx())
        };
    crate::emit::emit_requested(compiler, bytecode_contracts, None, capture_debug_info)?;
    Ok(())
}

pub(crate) fn run_pipeline(
    compiler: &mut CompilerRef<'_>,
    load_sources: impl FnOnce(&mut ParsingContext<'_>) -> Result,
    after_parsing: impl FnOnce(&CompilerRef<'_>),
) -> Result<ControlFlow<()>> {
    let sess = compiler.gcx().sess;
    if sess.opts.language.is_yul() && !sess.opts.unstable.parse_yul {
        return Err(sess.dcx.err("Yul is not supported yet").emit());
    }

    let mut pcx = compiler.parse();
    load_sources(&mut pcx)?;
    pcx.parse();

    if compiler.gcx().sources.is_empty() {
        let msg = "no files found";
        let note = "if you wish to use the standard input, please specify `-` explicitly";
        return Err(sess.dcx.err(msg).note(note).emit());
    }
    // Standard JSON keys are unique names.
    if !sess.opts.standard_json {
        check_source_unit_names(sess, compiler.gcx().sources.iter().map(|source| &source.file))?;
    }

    compiler.sources_mut().topo_sort();
    after_parsing(compiler);

    let ControlFlow::Continue(()) = compiler.lower_asts()? else {
        return Ok(ControlFlow::Break(()));
    };
    if !sess.opts.unstable.keep_asts {
        compiler.drop_asts();
    }
    let ControlFlow::Continue(()) = compiler.analysis()? else {
        return Ok(ControlFlow::Break(()));
    };

    let needs_codegen = sess.opts.emit.iter().any(|e| e.is_codegen())
        || sess.opts.unstable.dump.as_ref().is_some_and(|dump| dump.needs_codegen());
    warn_experimental_codegen(sess, needs_codegen);

    Ok(ControlFlow::Continue(()))
}

pub(crate) fn warn_experimental_codegen(sess: &Session, needs_codegen: bool) {
    if needs_codegen {
        sess.dcx.warn("code generation is experimental").code(error_code!(2264)).emit();
    }
}

pub(crate) fn run_compiler_with(
    opts: CompileOpts,
    f: impl FnOnce(&mut CompilerRef<'_>) -> Result + Send,
) -> Result {
    run_compiler_session_with(Session::new(opts), f, true)
}

pub(crate) fn run_compiler_session_with(
    sess: Session,
    f: impl FnOnce(&mut CompilerRef<'_>) -> Result + Send,
    finish: bool,
) -> Result {
    sess.validate()?;
    let mut compiler = solar_sema::Compiler::new(sess);
    let result = compiler.enter_mut(|compiler| {
        let result = f(compiler);
        if !finish {
            return result;
        }
        finish_session(compiler.gcx().sess, result)
    });
    if compiler.sess().opts.unstable.forget_gcx {
        std::mem::forget(compiler);
    }
    result
}

fn finish_session(sess: &Session, result: Result) -> Result {
    let diagnostics = sess.dcx.print_error_count();
    result?;
    diagnostics
}

/// Rejects different files with the same source unit name, which solc reports for input files.
fn check_source_unit_names<'a>(
    sess: &Session,
    files: impl IntoIterator<Item = &'a Arc<SourceFile>>,
) -> Result {
    // Sort for a deterministic order, since parsing adds sources in parallel.
    let mut files = files.into_iter().collect::<Vec<_>>();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    let mut names = FxHashMap::default();
    let mut result = Ok(());
    for file in files {
        let name = file.name.display().to_string();
        if let Some(other) = names.insert(name.clone(), file)
            && !Arc::ptr_eq(other, file)
        {
            let note =
                format!("`{}` and `{}`", real_path(other).display(), real_path(file).display());
            let msg = format!("source unit name `{name}` matches multiple files");
            result = Err(sess.dcx.err(msg).note(note).emit());
        }
    }
    result
}

fn real_path(file: &SourceFile) -> &Path {
    file.name.as_real().unwrap_or(Path::new(""))
}
