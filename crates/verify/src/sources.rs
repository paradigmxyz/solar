//! Loading a file to verify together with the files it imports.
//!
//! The verifier resolves names globally, as if the files were flattened into one. [`Loader::load`]
//! parses a file and, recursively, every file it imports, resolving import paths with the
//! compiler's file resolver (remappings, base path and include paths, as `solar` and solc take
//! them), and returns the parsed files with every file after the files it imports. Two readings
//! cannot be flattened, so they are errors that stop the file from being verified: an import
//! that namespaces what it imports (`* as`, `import "a.sol" as A`), and a name that two files
//! define. Two exceptions: structs that contracts or interfaces declare, which `prog::build`
//! keys by their qualified names, and an interface that several files declare alike (see
//! [`same_interface`]), which the program reads as one. Like solc, an interface of one name
//! that two files declare is still an error where one file's scope sees both.

use solar_parse::{
    Parser,
    ast::{self, ImportItems, ItemKind, SourceUnit, visit::Visit},
    interface::{
        Session, SourceMap, Span,
        config::{CompileOpts, ImportRemapping},
        data_structures::{
            Never,
            map::{FxHashMap, FxHashSet},
        },
        source_map::{FileName, FileResolver, SourceFile, absolute_path},
    },
    unescape::{self, StrKind},
};
use std::{
    ops::ControlFlow,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// Where imports are looked up, as `solar` and solc take it on the command line.
#[derive(Clone, Debug, Default)]
pub(crate) struct ImportOpts {
    /// `prefix=path` and `context:prefix=path` remappings, as written.
    pub remappings: Vec<String>,
    pub base_path: Option<PathBuf>,
    pub include_paths: Vec<PathBuf>,
}

impl ImportOpts {
    /// Takes the option at `arg`, reading its value from `rest`; false when `arg` is not one.
    pub(crate) fn parse_arg(&mut self, arg: &str, rest: &mut impl Iterator<Item = String>) -> bool {
        match arg {
            "--base-path" => self.base_path = rest.next().map(PathBuf::from),
            "-I" | "--include-path" => self.include_paths.extend(rest.next().map(PathBuf::from)),
            _ if !arg.starts_with('-') && arg.contains('=') => self.remappings.push(arg.into()),
            _ => return false,
        }
        true
    }

    /// The options as arguments, for a child process.
    pub(crate) fn args(&self) -> Vec<String> {
        let mut args = self.remappings.clone();
        if let Some(base) = &self.base_path {
            args.extend(["--base-path".into(), base.display().to_string()]);
        }
        for path in &self.include_paths {
            args.extend(["--include-path".into(), path.display().to_string()]);
        }
        args
    }

    /// The remappings, or the first one that does not parse.
    pub(crate) fn parsed_remappings(&self) -> Result<Vec<ImportRemapping>, String> {
        self.remappings
            .iter()
            .map(|remapping| {
                remapping
                    .parse()
                    .map_err(|error| format!("invalid remapping `{remapping}`: {error}"))
            })
            .collect()
    }
}

/// A file to verify, parsed with the files it imports.
pub(crate) struct Loaded<'a> {
    /// The file to verify.
    pub file: Arc<SourceFile>,
    /// The source files of `units`, in their order.
    pub files: Vec<Arc<SourceFile>>,
    /// The parsed files, each after the files it imports, so the file to verify is last.
    pub units: Vec<&'a SourceUnit<'a>>,
    /// The import graph, one record per import directive: the index in `files` of the file
    /// it is in, its index among that file's items, and the index of the file it resolves to.
    /// Semantic analysis must bind every directive alike (see `hir::read`), and a `--jobs`
    /// worker must load the same graph (see `sources_digest`).
    pub imports: Vec<(usize, usize, usize)>,
    /// Every import path and `@custom:spec-import` path the files name, as written: the index in
    /// `files` of the file it is in, the path, and the index of the file it resolves to. A closure
    /// is replayed from its files only if each resolves alike (see `replay`).
    pub bindings: Vec<(usize, String, usize)>,
}

/// Why a file did not load. Its diagnostics are emitted either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadError {
    /// A file could not be read, resolved or parsed: the input is broken, which says nothing
    /// of whether it verifies.
    Input,
    /// The files read and parse, but verification refuses them as a whole: an import it cannot
    /// flatten, a name two files define, or a spec-only file that reaches code.
    Refused,
}

/// Parses files and the files they import.
pub(crate) struct Loader<'s, 'a> {
    sess: &'s Session,
    arena: &'a ast::Arena,
    resolver: FileResolver<'s>,
}

impl<'s, 'a> Loader<'s, 'a> {
    pub(crate) fn new(
        sess: &'s Session,
        arena: &'a ast::Arena,
        opts: &ImportOpts,
    ) -> Result<Self, String> {
        let mut resolver = FileResolver::new(sess.source_map());
        resolver.add_import_remappings(opts.parsed_remappings()?);
        if let Some(base) = &opts.base_path {
            resolver.set_base_path(&base_path(base)?);
        }
        resolver.add_include_paths(opts.include_paths.iter().cloned());
        Ok(Self { sess, arena, resolver })
    }

    /// `file` and everything it imports. With `mutant`, `file` holds what `mutant` holds instead
    /// of what is on disk, and imports resolve from where `file` is: this is how mutation testing
    /// verifies a mutant. Diagnostics are emitted; `Err` means they were.
    pub(crate) fn load(&self, file: &Path, mutant: Option<&Path>) -> Result<Loaded<'a>, ()> {
        self.load_or_why(file, mutant).map_err(drop)
    }

    /// As [`Loader::load`], saying why a file did not load.
    pub(crate) fn load_or_why(
        &self,
        file: &Path,
        mutant: Option<&Path>,
    ) -> Result<Loaded<'a>, LoadError> {
        // The parser may report an error and still return a tree it recovered: any error while
        // loading refuses the file, never only a failed parse.
        let errors = self.sess.dcx.err_count();
        let loaded = self.load_inner(file, mutant)?;
        if self.sess.dcx.err_count() > errors {
            self.sess
                .dcx
                .err(format!("`{}` has parse errors: nothing in it is verified", file.display()))
                .emit();
            return Err(LoadError::Input);
        }
        Ok(loaded)
    }

    fn load_inner(&self, file: &Path, mutant: Option<&Path>) -> Result<Loaded<'a>, LoadError> {
        let source_map = self.sess.source_map();
        let root = match mutant {
            // Named as the resolver names `file` read from disk: absolute and normalized, so
            // `./a.sol` and `a.sol` give the mutant one name, the original's, in every key.
            Some(mutant) => source_map
                .file_loader()
                .load_file(mutant)
                .and_then(|text| {
                    let name = absolute_path(None, &self.resolver.make_absolute(file));
                    source_map.new_source_file(FileName::Real(name), text)
                })
                .map_err(|error| error.to_string()),
            None => self.resolver.resolve_file(file, None).map_err(|error| error.to_string()),
        };
        let root = root.map_err(|error| {
            self.sess.dcx.err(format!("cannot read `{}`: {error}", file.display())).emit();
            LoadError::Input
        })?;
        let mut load = Load {
            loader: self,
            seen: FxHashSet::default(),
            units: vec![],
            imports: vec![],
            edges: vec![],
            bindings: vec![],
            broken: false,
            recovered: false,
            refused: 0,
        };
        let errors = self.sess.dcx.err_count();
        load.visit(root.clone());
        let Load { units, imports, edges, bindings, broken, recovered, refused, .. } = load;
        // Every error the traversal reports but a refused import is broken input, so a refusal
        // never hides one that no flag above names.
        let broken = broken || self.sess.dcx.err_count() - errors > refused;
        let index: FxHashMap<Arc<SourceFile>, usize> =
            units.iter().enumerate().map(|(i, (file, _))| (file.clone(), i)).collect();
        let imports: Vec<_> = imports
            .into_iter()
            .filter_map(|(from, import, to)| Some((*index.get(&from)?, import, *index.get(&to)?)))
            .collect();
        let (files, units): (Vec<_>, Vec<_>) = units.into_iter().unzip();
        // A root that did not parse loads no unit: nothing to check, and no root to name.
        if units.is_empty() {
            return Err(LoadError::Input);
        }
        let unique = self.check_unique_names(&files, &units, &imports);
        let root_at = units.len() - 1;
        let code = self.check_spec_only(&units, &imports, root_at);
        // A file that could not be read or parsed is broken input, whatever else is refused.
        if broken {
            if recovered {
                self.sess
                    .dcx
                    .err(format!(
                        "`{}` has parse errors: nothing in it is verified",
                        file.display()
                    ))
                    .emit();
            }
            return Err(LoadError::Input);
        }
        if refused > 0 || unique.is_err() || code.is_err() {
            return Err(LoadError::Refused);
        }
        let mut graph: Vec<(usize, usize, usize)> = edges
            .iter()
            .filter_map(|(from, item, to)| Some((*index.get(from)?, *item, *index.get(to)?)))
            .collect();
        // A test stands in for a binding that changed: the first two directives of a file
        // trade targets, which keeps every file and every pair of files the same.
        if std::env::var_os("SOLAR_VERIFY_GRAPH_SWAP").is_some()
            && let [a, b, ..] = &mut graph[..]
            && a.0 == b.0
        {
            std::mem::swap(&mut a.2, &mut b.2);
        }
        let bindings = bindings
            .into_iter()
            .filter_map(|(from, path, to)| Some((*index.get(&from)?, path, *index.get(&to)?)))
            .collect();
        Ok(Loaded { file: root, files, units, imports: graph, bindings })
    }

    /// Reports names that two files define: resolving names globally would pick one of them.
    /// `imports` holds each file's imports, with the files they import, by index in `units`.
    fn check_unique_names(
        &self,
        files: &[Arc<SourceFile>],
        units: &[&'a SourceUnit<'a>],
        imports: &[(usize, &'a ast::ImportDirective<'a>, usize)],
    ) -> Result<(), ()> {
        let mut defined: FxHashMap<String, (usize, Span, Option<String>, &'a ast::Item<'a>)> =
            FxHashMap::default();
        // Interfaces two files declare alike, with their later declarations.
        let mut shared: FxHashMap<String, Vec<Span>> = FxHashMap::default();
        let mut ok = true;
        for (index, unit) in units.iter().enumerate() {
            // File-level names, and the enums and user-defined value types contracts declare,
            // which are looked up by bare name too. A contract's structs are keyed by their
            // qualified names (`prog::build`).
            let nested = unit.items.iter().flat_map(|item| match &item.kind {
                ItemKind::Contract(contract) => &contract.body[..],
                _ => &[],
            });
            let types =
                nested.filter(|item| matches!(item.kind, ItemKind::Enum(_) | ItemKind::Udvt(_)));
            for item in unit.items.iter().chain(types) {
                let Some(name) = item.name() else { continue };
                let defines = matches!(
                    item.kind,
                    ItemKind::Contract(_)
                        | ItemKind::Function(_)
                        | ItemKind::Variable(_)
                        | ItemKind::Struct(_)
                        | ItemKind::Enum(_)
                        | ItemKind::Udvt(_)
                        | ItemKind::Error(_)
                        | ItemKind::Event(_)
                );
                if !defines {
                    continue;
                }
                let constant = self.constant_text(item);
                match defined.entry(name.as_str().to_string()) {
                    // The same constant, of the same type and value, in two files (Seaport's
                    // constant files repeat words like `OneWord = 0x20`): either one reads alike.
                    std::collections::hash_map::Entry::Occupied(first)
                        if constant.is_some() && first.get().2 == constant => {}
                    std::collections::hash_map::Entry::Occupied(first)
                        if first.get().0 != index
                            && same_interface(self.sess, first.get().3, item) =>
                    {
                        shared.entry(name.as_str().to_string()).or_default().push(name.span);
                    }
                    std::collections::hash_map::Entry::Occupied(first)
                        if first.get().0 != index =>
                    {
                        self.sess
                            .dcx
                            .err(format!("`{name}` is defined in more than one file"))
                            .span(name.span)
                            .span_note(first.get().1, "also defined here")
                            .note("solar-verify resolves names as if the files were flattened")
                            .emit();
                        ok = false;
                    }
                    std::collections::hash_map::Entry::Occupied(_) => {}
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert((index, name.span, constant, item));
                    }
                }
            }
        }
        // An interface declared in two files is one only where no file sees both: solc rejects
        // a scope that sees two declarations of a name (`Identifier already declared`).
        if !shared.is_empty() {
            let scopes = scopes(units, imports);
            for (name, later) in &shared {
                let mut decls = vec![defined[name].1];
                decls.extend(later.iter().copied());
                for (file, scope) in files.iter().zip(&scopes) {
                    let Some(seen) = scope.get(name) else { continue };
                    let both: Vec<Span> =
                        decls.iter().copied().filter(|sp| seen.contains(sp)).collect();
                    let [also, at, ..] = both[..] else { continue };
                    self.sess
                        .dcx
                        .err(format!(
                            "`{name}` is declared twice where `{}` sees it",
                            file.name.display()
                        ))
                        .span(at)
                        .span_note(also, "also declared here")
                        .note("solc rejects a file that imports two declarations of one name")
                        .emit();
                    ok = false;
                }
            }
        }
        if ok { Ok(()) } else { Err(()) }
    }

    /// Reports code that names a declaration only a `@custom:spec-import` brings in. A file
    /// that no import directive reaches from the file to verify is for specs only: solc would
    /// not compile code that names what it declares, so such code is an error, whatever else
    /// resolves the name. `root` is the index of the file to verify in `units`.
    fn check_spec_only(
        &self,
        units: &[&'a SourceUnit<'a>],
        imports: &[(usize, &'a ast::ImportDirective<'a>, usize)],
        root: usize,
    ) -> Result<(), ()> {
        let mut real = vec![false; units.len()];
        real[root] = true;
        let mut stack = vec![root];
        while let Some(at) = stack.pop() {
            for &(from, _, to) in imports {
                if from == at && !real[to] {
                    real[to] = true;
                    stack.push(to);
                }
            }
        }
        // A file-level `using` directive of a spec-only file would reach code too (a `global`
        // one binds functions to a type wherever it is used, and the verifier resolves member
        // calls through every file's directives), so it is refused rather than left to change
        // what code's calls run.
        let mut usings = vec![];
        for (unit, _) in units.iter().zip(&real).filter(|(_, real)| !**real) {
            for item in unit.items.iter() {
                if matches!(item.kind, ItemKind::Using(_)) {
                    usings.push(item.span);
                }
            }
        }
        for span in &usings {
            self.sess
                .dcx
                .err("a file `@custom:spec-import` loads, which is for specs, may not have a `using` directive: it would change what code's calls run")
                .span(*span)
                .emit();
        }
        if !usings.is_empty() {
            return Err(());
        }
        // The names the spec-only files declare: file-level ones, the names their imports bind
        // (an alias, such as `{L as abi}`, enters the program's names too), and the structs,
        // enums, user-defined value types, events and errors of their contracts, any of which the
        // verifier may look up by bare name.
        let mut names: FxHashSet<String> = FxHashSet::default();
        for (unit, _) in units.iter().zip(&real).filter(|(_, real)| !**real) {
            for item in unit.items.iter() {
                if let Some(n) = item.name() {
                    names.insert(n.as_str().to_string());
                }
                if let ItemKind::Import(import) = &item.kind {
                    match &import.items {
                        ast::ImportItems::Plain(alias) => {
                            names.extend(alias.iter().map(|a| a.as_str().to_string()))
                        }
                        ast::ImportItems::Glob(alias) => {
                            names.insert(alias.as_str().to_string());
                        }
                        ast::ImportItems::Aliases(paths) => {
                            for (_, alias) in paths.iter() {
                                if let Some(alias) = alias {
                                    names.insert(alias.as_str().to_string());
                                }
                            }
                        }
                    }
                }
                if let ItemKind::Contract(c) = &item.kind {
                    for sub in c.body.iter() {
                        if matches!(
                            sub.kind,
                            ItemKind::Struct(_)
                                | ItemKind::Enum(_)
                                | ItemKind::Udvt(_)
                                | ItemKind::Event(_)
                                | ItemKind::Error(_)
                        ) && let Some(n) = sub.name()
                        {
                            names.insert(n.as_str().to_string());
                        }
                    }
                }
            }
        }
        if names.is_empty() {
            return Ok(());
        }
        // Every expression and path of the other files: bodies, initializers, types,
        // inheritance, modifiers and using directives (specs are doc comments, not visited).
        struct Refs<'n> {
            names: &'n FxHashSet<String>,
            hits: Vec<(Span, String)>,
        }
        impl<'ast> Visit<'ast> for Refs<'_> {
            type BreakValue = Never;
            fn visit_expr(&mut self, e: &'ast ast::Expr<'ast>) -> ControlFlow<Never> {
                if let ast::ExprKind::Ident(i) = &e.kind
                    && self.names.contains(i.as_str())
                {
                    self.hits.push((i.span, i.as_str().to_string()));
                }
                self.walk_expr(e)
            }
            fn visit_path(&mut self, p: &'ast ast::PathSlice) -> ControlFlow<Never> {
                if let Some(first) = p.segments().first()
                    && self.names.contains(first.as_str())
                {
                    self.hits.push((first.span, first.as_str().to_string()));
                }
                self.walk_path(p)
            }
        }
        let mut refs = Refs { names: &names, hits: vec![] };
        for (unit, _) in units.iter().zip(&real).filter(|(_, real)| **real) {
            let _ = refs.visit_source_unit(unit);
        }
        if refs.hits.is_empty() {
            return Ok(());
        }
        for (span, name) in refs.hits {
            self.sess
                .dcx
                .err(format!(
                    "`{name}` is declared only in a file `@custom:spec-import` loads, which is for specs: code may not name it (import its file)"
                ))
                .span(span)
                .emit();
        }
        Err(())
    }

    /// A file-level constant's type and initializer, as written without whitespace: two
    /// constants with the same text, whose other names resolve uniquely, have the same value.
    fn constant_text(&self, item: &ast::Item<'_>) -> Option<String> {
        let ItemKind::Variable(v) = &item.kind else { return None };
        if v.mutability != Some(ast::VarMut::Constant) {
            return None;
        }
        let map = self.sess.source_map();
        let ty = map.span_to_snippet(v.ty.span).ok()?;
        let init = map.span_to_snippet(v.initializer.as_deref()?.span).ok()?;
        Some(format!("{ty}={init}").chars().filter(|c| !c.is_whitespace()).collect())
    }
}

/// One traversal of a file's imports.
struct Load<'l, 's, 'a> {
    loader: &'l Loader<'s, 'a>,
    seen: FxHashSet<Arc<SourceFile>>,
    /// The parsed files, each after the files it imports.
    units: Vec<(Arc<SourceFile>, &'a SourceUnit<'a>)>,
    /// Each import: the file it is in, the directive, and the file it imports.
    imports: Vec<(Arc<SourceFile>, &'a ast::ImportDirective<'a>, Arc<SourceFile>)>,
    /// Each import directive: the file it is in, its index among the file's items, and the file
    /// it resolves to.
    edges: Vec<(Arc<SourceFile>, usize, Arc<SourceFile>)>,
    /// Each import path and spec import resolved: the file it is in, the path as written, and the
    /// file it resolves to.
    bindings: Vec<(Arc<SourceFile>, String, Arc<SourceFile>)>,
    /// A file could not be read, resolved or parsed.
    broken: bool,
    /// A file the parser returned a tree for reported lexer or parser errors.
    recovered: bool,
    /// The imports verification cannot flatten, each reported once.
    refused: usize,
}

impl<'s, 'a> Load<'_, 's, 'a> {
    fn visit(&mut self, file: Arc<SourceFile>) {
        if !self.seen.insert(file.clone()) {
            return;
        }
        let sess = self.loader.sess;
        // An error the lexer or the parser recovered from breaks the file as one the parser gave
        // up on does. The parser lexes the whole file when it is made, so count from before.
        let errors = sess.dcx.err_count();
        let mut parser = Parser::from_source_file(sess, self.loader.arena, &file);
        let unit = match parser.parse_file() {
            Ok(unit) => &*self.loader.arena.alloc(unit),
            Err(error) => {
                error.emit();
                self.broken = true;
                return;
            }
        };
        if sess.dcx.err_count() > errors {
            self.broken = true;
            self.recovered = true;
        }
        let parent = match &file.name {
            FileName::Real(path) => path.as_path(),
            _ => Path::new(""),
        };
        for (item_index, item) in unit.items.iter().enumerate() {
            let ItemKind::Import(import) = &item.kind else { continue };
            // A refused import is still read: a file it names that is missing or broken makes
            // the input broken, which no refusal may hide.
            let flattenable = self.check_flattenable(import, item.span);
            let span = import.path.span;
            let (bytes, any_error) = unescape::parse_string_literal(
                import.path.value.as_str(),
                StrKind::Str,
                span,
                sess,
            );
            let path = (!any_error).then(|| std::str::from_utf8(&bytes).ok()).flatten();
            let Some(path) = path else {
                sess.dcx.err("import path is not a valid UTF-8 string").span(span).emit();
                self.broken = true;
                continue;
            };
            if let Some(imported) = self.resolve(path, span, parent) {
                self.bindings.push((file.clone(), path.to_string(), imported.clone()));
                if flattenable {
                    self.imports.push((file.clone(), import, imported.clone()));
                    self.edges.push((file.clone(), item_index, imported.clone()));
                }
                self.visit(imported);
            }
        }
        // `@custom:spec-import PATH` on a contract: the file, and what it imports, join the
        // program for specs only (the spec functions, lemmas and broadcast lemmas specs name), as
        // if imported. Its contracts are not verified here, as an imported file's are not.
        for item in unit.items.iter() {
            for (tag, content, span) in crate::prog::custom_tags(&item.docs) {
                if tag != "spec-import" {
                    continue;
                }
                let path = content.trim().trim_matches('"');
                if path.is_empty() {
                    sess.dcx.err("@custom:spec-import needs a path").span(span).emit();
                    self.broken = true;
                    continue;
                }
                if let Some(imported) = self.resolve(path, span, parent) {
                    self.bindings.push((file.clone(), path.to_string(), imported.clone()));
                    self.visit(imported);
                }
            }
        }
        self.units.push((file, unit));
    }

    /// Whether the import brings names in as they are, or renames single symbols (`{A as B}`,
    /// which `prog::build` resolves); namespaces are reported.
    fn check_flattenable(&mut self, import: &ast::ImportDirective<'_>, span: Span) -> bool {
        let namespaced = match &import.items {
            ImportItems::Plain(alias) => alias.is_some(),
            ImportItems::Aliases(_) => false,
            ImportItems::Glob(_) => true,
        };
        if namespaced {
            self.loader
                .sess
                .dcx
                .err("imports that namespace symbols are not supported")
                .span(span)
                .help("import the names: `import {A} from \"a.sol\";` or `import {A as B} from \"a.sol\";`")
                .emit();
            self.refused += 1;
        }
        !namespaced
    }

    fn resolve(&mut self, path: &str, span: Span, parent: &Path) -> Option<Arc<SourceFile>> {
        let sess = self.loader.sess;
        match self.loader.resolver.resolve_file(Path::new(path), Some(parent)) {
            Ok(file) => Some(file),
            Err(error) => {
                sess.dcx
                    .err(error.to_string())
                    .span(span)
                    .help("pass remappings as `prefix=path`, or `--base-path` and `--include-path`")
                    .emit();
                self.broken = true;
                None
            }
        }
    }
}

/// What a member of an interface (a function, event or error) declares to the code that uses
/// it: its kind, name, parameter and return types with their data locations, visibility and
/// state mutability, without parameter names or comments. None for any other member.
pub(crate) fn iface_member_shape(sess: &Session, item: &ast::Item<'_>) -> Option<String> {
    let map = sess.source_map();
    let var = |v: &ast::VariableDefinition<'_>| {
        let ty: String =
            map.span_to_snippet(v.ty.span).unwrap_or_default().split_whitespace().collect();
        format!("{ty} {:?} {}", v.data_location, v.indexed)
    };
    let list =
        |vs: &[ast::VariableDefinition<'_>]| vs.iter().map(var).collect::<Vec<_>>().join(",");
    match &item.kind {
        ItemKind::Function(f) => Some(format!(
            "{:?} {}({}) {:?} {:?} returns ({})",
            f.kind,
            f.header.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
            list(&f.header.parameters),
            f.header.visibility(),
            f.header.state_mutability(),
            list(f.header.returns()),
        )),
        ItemKind::Event(e) => {
            Some(format!("event {}({}) {}", e.name.as_str(), list(&e.parameters), e.anonymous))
        }
        ItemKind::Error(e) => Some(format!("error {}({})", e.name.as_str(), list(&e.parameters))),
        _ => None,
    }
}

/// Whether `a` and `b` are interfaces of one name that read alike to the code that uses either:
/// neither has specs (`@custom:` tags) or members other than functions, events and errors, they
/// have the same bases, and every member name both declare has the same declarations in each
/// (`iface_member_shape`). Code compiled against either reaches only members it declares, so
/// the program can stand for both with the members of both: a member only one declares is never
/// reached through the other.
pub(crate) fn same_interface(sess: &Session, a: &ast::Item<'_>, b: &ast::Item<'_>) -> bool {
    let (ItemKind::Contract(ca), ItemKind::Contract(cb)) = (&a.kind, &b.kind) else {
        return false;
    };
    if !ca.kind.is_interface() || !cb.kind.is_interface() || ca.name.name != cb.name.name {
        return false;
    }
    let specs =
        |docs: &ast::DocComments<'_>| docs.iter().any(|d| d.symbol.as_str().contains("@custom:"));
    let bases = |c: &ast::ItemContract<'_>| -> Vec<String> {
        c.bases
            .iter()
            .map(|b| b.name.segments().iter().map(|s| s.as_str()).collect::<Vec<_>>().join("."))
            .collect()
    };
    // Each member name with its declarations; None when a member cannot be shared.
    let members = |it: &ast::Item<'_>, c: &ast::ItemContract<'_>| {
        if specs(&it.docs) {
            return None;
        }
        let mut out: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for sub in c.body.iter() {
            let shape = iface_member_shape(sess, sub).filter(|_| !specs(&sub.docs))?;
            let name = sub.name().map(|n| n.as_str().to_string()).unwrap_or_default();
            out.entry(name).or_default().push(shape);
        }
        for shapes in out.values_mut() {
            shapes.sort();
        }
        Some(out)
    };
    let (Some(ma), Some(mb)) = (members(a, ca), members(b, cb)) else { return false };
    bases(ca) == bases(cb) && ma.iter().all(|(n, s)| mb.get(n).is_none_or(|t| s == t))
}

/// The names each file's scope sees, with the declarations (by name span) each stands for: its
/// own file-level declarations and what it imports, which for `import "a.sol"` is all that
/// `a.sol` sees.
fn scopes(
    units: &[&SourceUnit<'_>],
    imports: &[(usize, &ast::ImportDirective<'_>, usize)],
) -> Vec<FxHashMap<String, FxHashSet<Span>>> {
    let mut scopes: Vec<FxHashMap<String, FxHashSet<Span>>> = units
        .iter()
        .map(|u| {
            let mut own: FxHashMap<String, FxHashSet<Span>> = FxHashMap::default();
            for it in u.items.iter() {
                if let Some(n) = it.name() {
                    own.entry(n.as_str().to_string()).or_default().insert(n.span);
                }
            }
            own
        })
        .collect();
    // Imports may be circular: grow the scopes until none changes.
    loop {
        let mut grew = false;
        for &(from, import, to) in imports {
            let brought: Vec<(String, FxHashSet<Span>)> = match &import.items {
                ImportItems::Plain(None) => {
                    scopes[to].iter().map(|(n, s)| (n.clone(), s.clone())).collect()
                }
                ImportItems::Aliases(list) => list
                    .iter()
                    .filter_map(|(orig, alias)| {
                        let seen = scopes[to].get(orig.as_str())?;
                        Some((alias.unwrap_or(*orig).as_str().to_string(), seen.clone()))
                    })
                    .collect(),
                _ => vec![],
            };
            for (n, spans) in brought {
                let set = scopes[from].entry(n).or_default();
                let before = set.len();
                set.extend(spans);
                grew |= set.len() > before;
            }
        }
        if !grew {
            return scopes;
        }
    }
}

/// `--base-path` as the compiler takes it: a directory that exists, joined with the current
/// directory and normalized lexically, so that source unit names, and the remapping contexts that
/// name them, are the same as for the compiler.
fn base_path(base: &Path) -> Result<PathBuf, String> {
    let why = if !base.exists() {
        "does not exist"
    } else if !base.is_dir() {
        "is not a directory"
    } else {
        let current_dir = std::env::current_dir().ok();
        let abs = absolute_path(current_dir.as_deref(), base);
        if abs.is_absolute() {
            return Ok(abs);
        }
        "is relative and the current directory is unknown"
    };
    Err(format!("base path `{}` {why}", base.display()))
}

/// The remappings, as written, that map to an absolute path.
pub(crate) fn absolute_remappings(remappings: &[String]) -> Vec<&str> {
    remappings
        .iter()
        .filter(|r| r.split_once('=').is_some_and(|(_, to)| Path::new(to).is_absolute()))
        .map(String::as_str)
        .collect()
}

/// Why a closure run with the remappings `absolute` (`absolute_remappings`) names no file
/// they map to: the loader names a file a remapping maps to an absolute path by its path from the
/// base path, and the remapping still names the absolute path, which no file of the closure is
/// named.
pub(crate) fn absolute_remappings_why(absolute: &[&str]) -> String {
    format!(
        "the run names each file relative to the base path, and the remappings {} map to absolute \
         paths, which name no file it read (give each target relative to the base path)",
        absolute.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(", ")
    )
}

/// Whether a closure replays: whether its files, named `names` (`loaded`'s files, in their order),
/// and its remappings bind every import path and spec import of `loaded` as the run did, read as a
/// replay reads them. A replay places each file at its name under one directory, which is the base
/// path and the current directory, and gives the remappings and nothing else: no include paths, and
/// no file but the closure's. The base path reaches the closure through its names, which are from
/// the base path; the run's other resolver inputs are not recorded (the include paths, the current
/// directory, symbolic links on the way to a file, the file system's case folding), so a binding
/// one of them made differs here and is refused, naming the import and the input that made it.
pub(crate) fn replay(
    loaded: &Loaded<'_>,
    names: &[String],
    remappings: &[ImportRemapping],
    imports: &ImportOpts,
) -> Result<(), String> {
    // A root no import can name and no file system holds (a path with a NUL in it), so the replay
    // depends on no real location: the resolver may only bind the files placed under it.
    let root = Path::new(REPLAY_ROOT);
    let source_map = SourceMap::empty();
    let mut files = Vec::with_capacity(names.len());
    for (name, file) in names.iter().zip(&loaded.files) {
        if !Path::new(name).components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!(
                "the closure names {name}, which is not a path under the base path: a replay \
                 cannot place it"
            ));
        }
        let placed = source_map.new_source_file(root.join(name), file.src.as_str());
        files.push(placed.map_err(|e| format!("cannot place {name}: {e}"))?);
    }
    let mut resolver = FileResolver::new(&source_map);
    resolver.configure_from_opts(&CompileOpts { no_import_callback: true, ..Default::default() });
    resolver.set_current_dir(root);
    resolver.set_base_path(root);
    resolver.add_import_remappings(remappings.iter().cloned());
    for (from, path, to) in &loaded.bindings {
        let parent = files[*from].name.as_real().unwrap_or(root);
        let replayed = resolver.resolve_file(Path::new(path), Some(parent));
        let at = replayed.as_ref().ok().and_then(|f| files.iter().position(|g| Arc::ptr_eq(f, g)));
        if at == Some(*to) {
            continue;
        }
        let unit = resolver.import_unit_name(Path::new(path), parent);
        let got = match at {
            Some(at) => format!("binds {}", names[at]),
            None => format!("names {}, which is no file of the closure", unit.display()),
        };
        return Err(format!(
            "the closure does not replay: the import `{path}` in {} binds {} in this run, but from \
             the closure's files and remappings alone it {got}: {}",
            names[*from],
            names[*to],
            unrecorded(&loaded.files[*to], &unit, imports)
        ));
    }
    Ok(())
}

/// Which input the closure does not record bound an import, whose source unit name is `unit`, to
/// `file` in this run.
fn unrecorded(file: &SourceFile, unit: &Path, imports: &ImportOpts) -> String {
    // An absolute path or a `file:` URL names a file by where it is on this machine.
    if unit.has_root() || unit.to_string_lossy().starts_with("file:") {
        return "this run read it from an absolute path, which the closure does not record (import \
                it by a relative path, or through a remapping relative to the base path)"
            .to_string();
    }
    let current_dir = std::env::current_dir().ok();
    let under = |dir: &Path| {
        let dir = absolute_path(current_dir.as_deref(), dir);
        file.name.as_real().is_some_and(|path| path.starts_with(&dir))
    };
    if let Some(include) = imports.include_paths.iter().find(|dir| under(dir)) {
        return format!(
            "this run found it through `--include-path {}`, which the closure does not record \
             (give it as a remapping relative to the base path)",
            include.display()
        );
    }
    "this run bound it through an input the closure does not record (the current directory, a \
     symbolic link, or the file system's case folding)"
        .to_string()
}

/// The root a closure replays under (`replay`): absolute, with a NUL in it, which no file system
/// allows in a path, so an import that names it names no file the run could have read.
const REPLAY_ROOT: &str =
    if cfg!(windows) { "C:\\\0solar-verify-replay" } else { "/\0solar-verify-replay" };
