use crate::{Gcx, hir::SourceId, ty::GcxMut};
use rayon::prelude::*;
use solar_ast::{self as ast, Span};
use solar_data_structures::{
    bit_set::DenseBitSet,
    index::{Idx, IndexVec, index_vec},
    map::{FxHashMap, FxHashSet},
    sync::Mutex,
};
use solar_interface::{
    Result, Session,
    config::CompilerStage,
    diagnostics::{DeferredDiagnostics, DiagCtxt, ErrorGuaranteed},
    source_map::{FileName, FileResolver, ResolveError, SourceFile},
};
use solar_parse::{Lexer, Parser, unescape};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};
use thread_local::ThreadLocal;

/// Builder for parsing sources into a [`Compiler`](crate::Compiler).
///
/// Created from [`CompilerRef::parse`](crate::CompilerRef::parse).
///
/// # Examples
///
/// ```
/// # let mut compiler = solar_sema::Compiler::new(solar_interface::Session::builder().with_stderr_emitter().build());
/// compiler.enter_mut(|compiler| {
///     let mut pcx = compiler.parse();
///     pcx.set_resolve_imports(false);
///     pcx.load_stdin();
///     pcx.parse();
/// });
/// ```
#[must_use = "`ParsingContext::parse` must be called to parse the sources"]
pub struct ParsingContext<'gcx> {
    /// The compiler session.
    pub sess: &'gcx Session,
    /// The file resolver.
    pub file_resolver: FileResolver<'gcx>,
    /// The loaded sources. Consumed once `parse` is called.
    pub(crate) sources: &'gcx mut Sources<'gcx>,
    /// The AST arenas.
    pub(crate) arenas: &'gcx ThreadLocal<ast::Arena>,
    /// Whether to recursively resolve and parse imports.
    resolve_imports: bool,
    /// Whether `parse` has been called.
    parsed: bool,
    gcx: Gcx<'gcx>,
}

impl<'gcx> ParsingContext<'gcx> {
    /// Creates a new parser context.
    pub(crate) fn new(mut gcx_: GcxMut<'gcx>) -> Self {
        let gcx = gcx_.get_mut();
        let sess = gcx.sess;
        let mut file_resolver = FileResolver::new(sess.source_map());
        file_resolver.configure_from_sess(sess);
        Self {
            sess,
            file_resolver,
            sources: &mut gcx.sources,
            arenas: &gcx.ast_arenas,
            resolve_imports: !sess.opts.unstable.no_resolve_imports,
            parsed: false,
            gcx: gcx_.get(),
        }
    }

    /// Returns the diagnostics context.
    #[inline]
    pub fn dcx(&self) -> &'gcx DiagCtxt {
        &self.sess.dcx
    }

    /// Sets whether to recursively resolve and parse imports.
    ///
    /// Default: `!sess.opts.unstable.no_resolve_imports`, `true`.
    pub fn set_resolve_imports(&mut self, resolve_imports: bool) {
        self.resolve_imports = resolve_imports;
    }

    /// Resolves a file.
    pub fn resolve_file(&self, path: impl AsRef<Path>) -> Result<Arc<SourceFile>> {
        self.file_resolver.resolve_file(path.as_ref(), None).map_err(self.map_resolve_error())
    }

    /// Resolves a list of files.
    pub fn resolve_files(
        &self,
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
    ) -> impl Iterator<Item = Result<Arc<SourceFile>>> {
        paths.into_iter().map(|path| self.resolve_file(path))
    }

    /// Resolves a list of files in parallel.
    pub fn par_resolve_files(
        &self,
        paths: impl IntoParallelIterator<Item = impl AsRef<Path>>,
    ) -> impl ParallelIterator<Item = Result<Arc<SourceFile>>> {
        paths.into_par_iter().map(|path| self.resolve_file(path))
    }

    /// Loads `stdin` into the context.
    #[instrument(level = "debug", skip_all)]
    pub fn load_stdin(&mut self) -> Result<()> {
        let file = self.file_resolver.load_stdin().map_err(self.map_resolve_error())?;
        self.add_file(file);
        Ok(())
    }

    /// Loads files into the context.
    #[instrument(level = "debug", skip_all)]
    pub fn load_files(&mut self, paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<()> {
        for path in paths {
            self.load_file(path.as_ref())?;
        }
        Ok(())
    }

    /// Loads files into the context in parallel.
    pub fn par_load_files(
        &mut self,
        paths: impl IntoParallelIterator<Item = impl AsRef<Path>>,
    ) -> Result<()> {
        let dcx = self.dcx();
        let results = paths
            .into_par_iter()
            .map(|path| dcx.defer(|| self.resolve_file(path)))
            .collect::<Vec<_>>();
        // Like a sequential load, stop at the first file that fails.
        let mut resolved = Vec::with_capacity(results.len());
        for (result, diagnostics) in results {
            dcx.emit_deferred(diagnostics);
            resolved.push(result?);
        }
        self.add_files(resolved);
        Ok(())
    }

    /// Loads files with already available contents into the context in parallel.
    pub fn par_load_files_with_contents<I, N, S>(&mut self, files: I) -> Result<()>
    where
        I: IntoParallelIterator<Item = (N, S)>,
        N: Into<FileName> + Send,
        S: Into<String> + Send,
    {
        let source_map = self.sess.source_map();
        let dcx = self.dcx();
        let results = files
            .into_par_iter()
            .map(|(name, src)| {
                dcx.defer(|| {
                    source_map
                        .new_source_file(name, src)
                        .map_err(|e| dcx.err(format!("failed to load source: {e}")).emit())
                })
            })
            .collect::<Vec<_>>();
        // Like a sequential load, stop at the first file that fails.
        let mut files = Vec::with_capacity(results.len());
        for (result, diagnostics) in results {
            dcx.emit_deferred(diagnostics);
            files.push(result?);
        }
        self.add_files(files);
        Ok(())
    }

    /// Loads a file into the context.
    #[instrument(level = "debug", skip_all)]
    pub fn load_file(&mut self, path: &Path) -> Result<()> {
        let file = self.resolve_file(path)?;
        self.add_file(file);
        Ok(())
    }

    /// Adds a preloaded file to the resolver.
    pub fn add_files(&mut self, files: impl IntoIterator<Item = Arc<SourceFile>>) {
        for file in files {
            self.add_file(file);
        }
    }

    /// Adds a preloaded file to the resolver.
    pub fn add_file(&mut self, file: Arc<SourceFile>) {
        self.sources.get_or_insert_file(file);
    }

    /// Resolves all the imports of all the loaded sources.
    pub fn force_resolve_all_imports(mut self) {
        let mut sources = std::mem::take(self.sources);
        let mut any_new = false;
        for id in sources.indices() {
            let source = &mut sources[id];
            let ast = source.ast.take();
            for (import_item_id, import_file) in
                self.resolve_imports(&source.file.clone(), ast.as_ref())
            {
                let (_import_id, is_new) =
                    sources.add_import(id, import_item_id, import_file, true);
                if is_new {
                    any_new = true;
                }
            }
            sources[id].ast = ast;
        }
        *self.sources = sources;

        self.parsed = true;
        if any_new {
            self.parse_inner();
        }
    }

    /// Parses all the loaded sources, recursing into imports if specified.
    ///
    /// Sources are not guaranteed to be in any particular order, as they may be parsed in parallel.
    pub fn parse(mut self) {
        self.parse_inner();
    }

    #[instrument(name = "parse", level = "debug", skip_all)]
    fn parse_inner(&mut self) {
        self.parsed = true;
        let _ = self.gcx.advance_stage(CompilerStage::Parsing);
        if self.gcx.plugins().is_err() {
            return;
        }

        let mut sources = std::mem::take(self.sources);
        if self.sess.opts.language.is_source() && !sources.is_empty() {
            let dbg = enabled!(tracing::Level::DEBUG);
            let len_before = sources.len();
            let sources_parsed_before = if dbg { sources.count_parsed() } else { 0 };

            if self.sess.is_sequential() || (sources.len() == 1 && !self.resolve_imports) {
                self.parse_sequential(&mut sources, self.arenas.get_or_default());
            } else {
                self.parse_parallel(&mut sources, self.arenas);
            }

            if dbg {
                let len_after = sources.len();
                let sources_added =
                    len_after.checked_sub(len_before).expect("parsing removed sources?");

                let sources_parsed_after = sources.count_parsed();
                let solidity_sources_parsed = sources_parsed_after
                    .checked_sub(sources_parsed_before)
                    .expect("parsing removed parsed sources?");

                if sources_added > 0 || solidity_sources_parsed > 0 {
                    debug!(
                        sources_added,
                        solidity_sources_parsed,
                        num_sources = len_after,
                        num_contracts = sources.iter().map(|s| s.count_contracts()).sum::<usize>(),
                        total_bytes = %crate::fmt_bytes(sources.iter().map(|s| s.file.src.len()).sum::<usize>()),
                        total_lines = sources.iter().map(|s| s.file.count_lines()).sum::<usize>(),
                        "parsed",
                    );
                }
            }
        }

        sources.assert_unique();
        *self.sources = sources;
    }

    fn parse_sequential<'ast>(&self, sources: &mut Sources<'ast>, arena: &'ast ast::Arena) {
        for i in 0.. {
            let id = SourceId::from_usize(i);
            let Some(source) = sources.get(id) else { break };
            if source.ast.is_some() {
                continue;
            }

            let file = source.file.clone();
            let parent = parent_path(&file);
            let imports_len = sources[id].imports.len();
            let ast = self.parse_one(&file, arena, |item_id, _, import| {
                let _guard = trace_span!("resolve_import").entered();
                match self.resolve_import_directive(import, parent) {
                    Ok(import_file) => {
                        sources.add_import(id, item_id, import_file, false);
                    }
                    Err(name) => {
                        sources[id].unresolved_imports.extend(name.map(|name| (item_id, name)))
                    }
                }
            });
            if ast.is_none() {
                sources[id].imports.truncate(imports_len);
                sources[id].unresolved_imports.clear();
            }
            sources[id].ast = ast;
        }
    }

    fn parse_parallel<'ast>(
        &self,
        sources: &mut Sources<'ast>,
        arenas: &'ast ThreadLocal<ast::Arena>,
    ) {
        let roots = sources
            .iter_enumerated()
            .filter(|(_, source)| source.ast.is_none())
            .map(|(id, source)| (id, source.file.clone()))
            .collect::<Vec<_>>();
        let order = roots.iter().map(|&(id, _)| id).collect();
        let lock = Mutex::new(std::mem::take(sources));
        let jobs = ParseJobs { sources: &lock, parsed: Mutex::default() };
        rayon::scope(|scope| {
            for (id, file) in roots {
                self.spawn_parse_job(&jobs, id, file, arenas, scope);
            }
        });
        let parsed = jobs.parsed.into_inner();
        *sources = lock.into_inner();
        self.emit_parse_diagnostics(order, parsed);
    }

    /// Emits the diagnostics of the parse jobs in the order of a sequential parse: roots in order,
    /// then each file's imports in order of discovery.
    fn emit_parse_diagnostics(
        &self,
        mut order: Vec<SourceId>,
        mut parsed: FxHashMap<SourceId, ParsedFile>,
    ) {
        let mut i = 0;
        while let Some(&id) = order.get(i) {
            i += 1;
            // A file that is queued twice, or that an earlier parse already handled, has nothing
            // left to emit.
            let Some(file) = parsed.remove(&id) else { continue };
            order.extend(file.discovered);
            self.dcx().emit_deferred(file.diagnostics);
        }
    }

    fn spawn_parse_job<'ast, 'scope>(
        &'scope self,
        jobs: &'scope ParseJobs<'scope, 'ast>,
        id: SourceId,
        file: Arc<SourceFile>,
        arenas: &'ast ThreadLocal<ast::Arena>,
        scope: &rayon::Scope<'scope>,
    ) {
        scope.spawn(move |scope| self.parse_job(jobs, id, file, arenas, scope));
    }

    #[instrument(level = "debug", skip_all)]
    fn parse_job<'ast, 'scope>(
        &'scope self,
        jobs: &'scope ParseJobs<'scope, 'ast>,
        id: SourceId,
        file: Arc<SourceFile>,
        arenas: &'ast ThreadLocal<ast::Arena>,
        scope: &rayon::Scope<'scope>,
    ) {
        let mut imports = Vec::new();
        let mut unresolved = Vec::new();
        let mut discovered = Vec::new();
        let parent = parent_path(&file);
        let (ast, diagnostics) = self.dcx().defer(|| {
            self.parse_one(&file, arenas.get_or_default(), |item_id, _, import| {
                let _guard = trace_span!("resolve_import").entered();
                let import_file = match self.resolve_import_directive(import, parent) {
                    Ok(import_file) => import_file,
                    Err(name) => {
                        unresolved.extend(name.map(|name| (item_id, name)));
                        return;
                    }
                };
                imports.push((item_id, import_file.clone()));

                let (import_id, is_new) = {
                    let sources = &mut *jobs.sources.lock();
                    sources.get_or_insert_imported_file(import_file.clone())
                };
                discovered.push(import_id);
                if is_new {
                    self.spawn_parse_job(jobs, import_id, import_file, arenas, scope);
                }
            })
        });
        jobs.parsed.lock().insert(id, ParsedFile { discovered, diagnostics });

        // Set AST and add imports.
        let _guard = debug_span!("add_imports").entered();
        let sources = &mut *jobs.sources.lock();
        assert!(sources[id].ast.is_none());
        sources[id].ast = ast;
        if sources[id].ast.is_some() {
            for (import_item_id, import_file) in imports {
                sources.add_import(id, import_item_id, import_file, false);
            }
            sources[id].unresolved_imports = unresolved;
        }
    }

    /// Parses a single file.
    #[instrument(level = "debug", skip_all, fields(file = %file.name.display()))]
    fn parse_one<'ast>(
        &self,
        file: &SourceFile,
        arena: &'ast ast::Arena,
        import_callback: impl FnMut(ast::ItemId, Span, &ast::ImportDirective<'ast>),
    ) -> Option<ast::SourceUnit<'ast>> {
        let lexer = Lexer::from_source_file(self.sess, file);
        let mut parser = Parser::from_lexer(arena, lexer);
        if !self.sess.opts.unstable.load_pass_plugin.is_empty() {
            let plugins = self.gcx.plugins().ok()?;
            parser.set_plugin_expansion(move |namespace, request| {
                for plugin in plugins {
                    if plugin.manifest()?.name == namespace {
                        let manifest = plugin.frontend_manifest()?;
                        if request.kind == solar_pass_plugin::ExtensionKind::Expression
                            && let Some(builtin) = manifest
                                .builtins
                                .iter()
                                .find(|builtin| builtin.name == request.name)
                        {
                            return Ok(solar_pass_plugin::Expansion::Builtin(
                                builtin.signature.clone(),
                            ));
                        }
                        if manifest.extensions.iter().any(|extension| {
                            extension.name == request.name && extension.kind == request.kind
                        }) {
                            return plugin.expand(request);
                        }
                    }
                }
                Err(format!("unknown frontend extension `@{namespace}.{}`", request.name))
            });
        }

        if self.resolve_imports {
            parser.set_import_callback(import_callback);
        }
        if self.sess.opts.language.is_yul() {
            let _file = parser.parse_yul_file_object().map_err(|e| e.emit());
            None
        } else {
            parser.parse_file().map_err(|e| e.emit()).ok()
        }
    }

    /// Resolves the imports of the given file, returning an iterator over all the imported files
    /// that were successfully resolved.
    fn resolve_imports(
        &self,
        file: &SourceFile,
        ast: Option<&ast::SourceUnit<'_>>,
    ) -> impl Iterator<Item = (ast::ItemId, Arc<SourceFile>)> {
        let parent = parent_path(file);
        let items =
            ast.filter(|_| self.resolve_imports).map(|ast| &ast.items[..]).unwrap_or_default();
        items.iter_enumerated().filter_map(move |(id, item)| {
            self.resolve_import(item, parent).ok().map(|file| (id, file))
        })
    }

    fn resolve_import(
        &self,
        item: &ast::Item<'_>,
        parent: &Path,
    ) -> Result<Arc<SourceFile>, Option<PathBuf>> {
        let ast::ItemKind::Import(import) = &item.kind else { return Err(None) };
        self.resolve_import_directive(import, parent)
    }

    fn resolve_import_directive(
        &self,
        import: &ast::ImportDirective<'_>,
        parent: &Path,
    ) -> Result<Arc<SourceFile>, Option<PathBuf>> {
        self.resolve_import_path(&import.path, parent)
    }

    /// Resolves an import path. A failure has the name of the source that the path refers to, if
    /// the compilation stops after parsing: then it only warns, and the AST has the import.
    fn resolve_import_path(
        &self,
        import_path: &ast::StrLit,
        parent: &Path,
    ) -> Result<Arc<SourceFile>, Option<PathBuf>> {
        let span = import_path.span;
        let path_str = import_path.value.as_str();
        let (path_bytes, any_error) =
            unescape::parse_string_literal(path_str, unescape::StrKind::Str, span, self.sess);
        if any_error {
            return Err(None);
        }
        let Some(path) = path_from_bytes(&path_bytes[..]) else {
            self.dcx().emit_err(span, "import path is not a valid UTF-8 string");
            return Err(None);
        };
        self.file_resolver.resolve_file(path, Some(parent)).map_err(|e| {
            if self.sess.stop_after(CompilerStage::Parsing) {
                self.dcx().warn(e.to_string()).span(span).emit();
                Some(self.file_resolver.import_unit_name(path, parent))
            } else {
                self.map_resolve_error_with(Some(span))(e);
                None
            }
        })
    }

    fn map_resolve_error(&self) -> impl FnOnce(ResolveError) -> ErrorGuaranteed {
        self.map_resolve_error_with(None)
    }

    fn map_resolve_error_with(
        &self,
        span: Option<Span>,
    ) -> impl FnOnce(ResolveError) -> ErrorGuaranteed {
        move |e| {
            let mut err = self.dcx().err(e.to_string());
            if let Some(span) = span {
                err = err.span(span);
            }
            err.emit()
        }
    }
}

impl Drop for ParsingContext<'_> {
    fn drop(&mut self) {
        if self.parsed || self.dcx().err_count() > 0 {
            return;
        }
        // This used to be a call to `bug` but it can be hit legitimately for example when there is
        // an error returned with `?` in between calls to `parse`.
        warn!("`ParsingContext::parse` not called");
    }
}

/// Shared state of the parallel parse jobs.
struct ParseJobs<'a, 'ast> {
    sources: &'a Mutex<Sources<'ast>>,
    parsed: Mutex<FxHashMap<SourceId, ParsedFile>>,
}

/// The outcome of a parse job that does not depend on the order of the jobs.
struct ParsedFile {
    /// The files that the file imports, in order of appearance, including when its parse failed.
    discovered: Vec<SourceId>,
    diagnostics: DeferredDiagnostics,
}

/// Returns the path that imports in `file` are relative to.
fn parent_path(file: &SourceFile) -> &Path {
    match &file.name {
        FileName::Real(path) => path,
        FileName::Stdin | FileName::Custom(_) => Path::new(""),
    }
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Option<&Path> {
    use std::os::unix::ffi::OsStrExt;
    Some(Path::new(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Option<&Path> {
    std::str::from_utf8(bytes).ok().map(Path::new)
}

/// Sources.
#[derive(Default)]
pub struct Sources<'ast> {
    sources: IndexVec<SourceId, Source<'ast>>,
    file_to_id: FxHashMap<Arc<SourceFile>, SourceId>,
}

impl fmt::Debug for Sources<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ParsedSources")?;
        self.sources.fmt(f)
    }
}

impl<'ast> Sources<'ast> {
    /// Creates a new empty list of parsed sources.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a reference to the source, if it exists.
    #[inline]
    pub fn get(&self, id: SourceId) -> Option<&Source<'ast>> {
        self.sources.get(id)
    }

    /// Returns a mutable reference to the source, if it exists.
    #[inline]
    pub fn get_mut(&mut self, id: SourceId) -> Option<&mut Source<'ast>> {
        self.sources.get_mut(id)
    }

    /// Returns the ID of the source file, if it exists.
    pub fn get_file(&self, file: &Arc<SourceFile>) -> Option<(SourceId, &Source<'ast>)> {
        self.file_to_id.get(file).map(|&id| {
            debug_assert_eq!(self.sources[id].file, *file, "file_to_id is inconsistent");
            (id, &self.sources[id])
        })
    }

    /// Returns the ID of the source file, if it exists.
    pub fn get_file_mut(
        &mut self,
        file: &Arc<SourceFile>,
    ) -> Option<(SourceId, &mut Source<'ast>)> {
        self.file_to_id.get(file).map(|&id| {
            debug_assert_eq!(self.sources[id].file, *file, "file_to_id is inconsistent");
            (id, &mut self.sources[id])
        })
    }

    /// Returns the ID of the given file, or inserts it if it doesn't exist.
    ///
    /// Returns `true` if the file was newly inserted.
    #[instrument(level = "trace", skip_all)]
    pub fn get_or_insert_file(&mut self, file: Arc<SourceFile>) -> (SourceId, bool) {
        let mut new = false;
        let id = *self.file_to_id.entry(file).or_insert_with_key(|file| {
            new = true;
            self.sources.push(Source::new(file.clone()))
        });
        (id, new)
    }

    /// Like [`Self::get_or_insert_file`], for a file that an import names.
    fn get_or_insert_imported_file(&mut self, file: Arc<SourceFile>) -> (SourceId, bool) {
        let (id, new) = self.get_or_insert_file(file);
        if new {
            self.sources[id].imported = true;
        }
        (id, new)
    }

    /// Removes the given file from the sources.
    pub fn remove_file(&mut self, file: &Arc<SourceFile>) -> Option<Source<'ast>> {
        self.file_to_id.remove(file).map(|id| self.sources.remove(id))
    }

    /// Returns an iterator over all the ASTs.
    pub fn asts(&self) -> impl DoubleEndedIterator<Item = &ast::SourceUnit<'ast>> {
        self.sources.iter().filter_map(|source| source.ast.as_ref())
    }

    /// Returns a parallel iterator over all the ASTs.
    pub fn par_asts(&self) -> impl ParallelIterator<Item = &ast::SourceUnit<'ast>> {
        self.sources.as_raw_slice().par_iter().filter_map(|source| source.ast.as_ref())
    }

    fn count_parsed(&self) -> usize {
        self.sources.iter().filter(|s| s.ast.is_some()).count()
    }

    /// Returns the ID of the imported file, and whether it was newly added.
    fn add_import(
        &mut self,
        current: SourceId,
        import_item_id: ast::ItemId,
        import: Arc<SourceFile>,
        check_dup: bool,
    ) -> (SourceId, bool) {
        let ret = self.get_or_insert_imported_file(import);
        let (import_id, new) = ret;

        let current = &mut self.sources[current].imports;
        let value = (import_item_id, import_id);
        if check_dup && current.contains(&value) {
            assert!(!new, "duplicate import but source is new?");
            return ret;
        }
        current.push(value);

        ret
    }

    /// Asserts that all sources are unique.
    fn assert_unique(&self) {
        if self.sources.len() <= 1 {
            return;
        }

        debug_assert_eq!(
            self.sources.iter().map(|s| &*s.file).collect::<FxHashSet<_>>().len(),
            self.sources.len(),
            "parsing produced duplicate source files"
        );
    }

    /// Sorts the sources topologically in-place. Invalidates all source IDs.
    ///
    /// Reference: <https://github.com/argotorg/solidity/blob/965166317bbc2b02067eb87f222a2dce9d24e289/libsolidity/interface/CompilerStack.cpp#L1350>
    #[instrument(level = "debug", skip_all)]
    pub fn topo_sort(&mut self) {
        let len = self.len();
        if len <= 1 {
            return;
        }

        let mut order = IndexVec::with_capacity(len);
        let mut map = index_vec![SourceId::MAX; len];
        let mut seen = DenseBitSet::new_empty(len);
        debug_span!("topo_order").in_scope(|| {
            // Roots in source-name order: for acyclic imports any root order
            // yields a valid topological order, but cyclic imports are cut at
            // the first back edge from the root, so the root order decides
            // whether a base contract's source still precedes its derived
            // contract's. solc roots its DFS in name order (`m_sources` is an
            // ordered map by raw name bytes); match it so cycles are cut identically.
            let mut roots = self.sources.indices().collect::<Vec<_>>();
            roots.sort_by_cached_key(|&id| self.sources[id].file.name.source_unit_name_key());
            for id in roots {
                self.topo_order(id, &mut order, &mut map, &mut seen);
            }
        });
        debug_assert!(
            order.len() == len && !map.contains(&SourceId::MAX) && seen.count() == len,
            "topo_order did not visit all sources"
        );

        debug_span!("remap_state").in_scope(|| {
            for source in &mut self.sources {
                for (_, import) in &mut source.imports {
                    *import = map[*import];
                }
            }

            for id in self.file_to_id.values_mut() {
                *id = map[*id];
            }
        });

        debug_span!("sort_by_indices").in_scope(|| {
            sort_by_indices(&mut self.sources, order);
        });
    }

    fn topo_order(
        &self,
        id: SourceId,
        order: &mut IndexVec<SourceId, SourceId>,
        map: &mut IndexVec<SourceId, SourceId>,
        seen: &mut DenseBitSet<SourceId>,
    ) {
        if !seen.insert(id) {
            return;
        }
        for &(_, import_id) in &self.sources[id].imports {
            self.topo_order(import_id, order, map, seen);
        }
        map[id] = order.push(id);
    }
}

impl<'ast> std::ops::Deref for Sources<'ast> {
    type Target = IndexVec<SourceId, Source<'ast>>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.sources
    }
}

impl std::ops::DerefMut for Sources<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.sources
    }
}

/// A single source.
pub struct Source<'ast> {
    /// The source file.
    pub file: Arc<SourceFile>,
    /// Whether an import loaded the source, as solc's import callback does, rather than the
    /// caller giving it.
    pub imported: bool,
    /// The individual imports with their resolved source IDs.
    ///
    /// Note that the source IDs may not be unique, as multiple imports may resolve to the same
    /// source.
    pub imports: Vec<(ast::ItemId, SourceId)>,
    /// The imports that could not be resolved, with the names of the sources they refer to.
    ///
    /// Only for a compilation that stops after parsing, which warns about them.
    pub unresolved_imports: Vec<(ast::ItemId, PathBuf)>,
    /// The AST.
    ///
    /// `None` if:
    /// - not yet parsed
    /// - an error occurred during parsing
    /// - the source is a Yul file
    /// - manually dropped to free memory
    pub ast: Option<ast::SourceUnit<'ast>>,
}

impl fmt::Debug for Source<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("file", &self.file.name)
            .field("imports", &self.imports)
            .field("ast", &self.ast)
            .finish()
    }
}

impl Source<'_> {
    /// Creates a new empty source.
    pub fn new(file: Arc<SourceFile>) -> Self {
        Self {
            file,
            imported: false,
            ast: None,
            imports: Vec::new(),
            unresolved_imports: Vec::new(),
        }
    }

    fn count_contracts(&self) -> usize {
        self.ast.as_ref().map(|ast| ast.count_contracts()).unwrap_or(0)
    }
}

/// Sorts `data` according to `indices`.
///
/// Adapted from: <https://stackoverflow.com/a/69774341>
fn sort_by_indices<I: Idx, T>(data: &mut IndexVec<I, T>, mut indices: IndexVec<I, I>) {
    assert_eq!(data.len(), indices.len());
    for idx in data.indices() {
        if indices[idx] != idx {
            let mut current_idx = idx;
            loop {
                let target_idx = indices[current_idx];
                indices[current_idx] = current_idx;
                if indices[target_idx] == target_idx {
                    break;
                }
                data.swap(current_idx, target_idx);
                current_idx = target_idx;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use solar_ast::ItemId;

    use super::*;

    #[test]
    fn sources_consistency() {
        let sess = Session::builder().with_test_emitter().build();
        sess.enter_sequential(|| {
            let mut sources = Sources::new();

            let (aid, new) = sources.get_or_insert_file(
                sess.source_map().new_source_file(PathBuf::from("a.sol"), "abcd").unwrap(),
            );
            assert!(new);

            let (bid, new) = sources.get_or_insert_file(
                sess.source_map().new_source_file(PathBuf::from("b.sol"), "aaaaa").unwrap(),
            );
            assert!(new);

            let (cid, new) = sources.get_or_insert_file(
                sess.source_map().new_source_file(PathBuf::from("c.sol"), "cccccc").unwrap(),
            );
            assert!(new);

            let files = vec![
                (aid, PathBuf::from("a.sol")),
                (bid, PathBuf::from("b.sol")),
                (cid, PathBuf::from("c.sol")),
            ];

            sources[aid].imports.push((ItemId::new(0), cid));

            for (id, path) in &files {
                assert_eq!(sources[*id].file.name, FileName::Real(path.clone()));
            }

            let assert_maps = |sources: &mut Sources<'_>| {
                for (_, path) in &files {
                    let file = sess.source_map().get_file(path).unwrap();
                    let id = sources.get_file(&file).unwrap().0;
                    assert_eq!(sources[id].file, file);
                }
            };

            assert_maps(&mut sources);
            sources.topo_sort();
            assert_maps(&mut sources);
        });
    }
}
