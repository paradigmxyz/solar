//! Name resolution from the compiler's HIR.
//!
//! The verifier executes the AST, but which declaration a name stands for is the compiler's
//! answer, not the verifier's: [`read`] runs Solar's semantic analysis (name resolution, type
//! checking, linearization) over the source map the verifier parsed into, so HIR spans and AST
//! spans are the same positions, and keeps what the verifier asks of it as plain data:
//!
//! - for every identifier of the program's code (Solidity and inline assembly) that names a
//!   variable, the declaration it names ([`Names::decl_of`]);
//! - for every named variable, whether it is a local or state ([`Var`]);
//! - for every call whose callee the type checker resolved to a function, that function (the
//!   overload it selects, or the base function `B.f` names), by the callee's span, and every
//!   function's parameter types;
//! - which locals a specification sees where it is written ([`Names::spec_decl`]).
//!
//! A spec is parsed from its NatSpec text as a file of its own, so no HIR exists for it: its
//! names resolve here in the scope of what it annotates. A function's specs see its parameters
//! and returns; a statement's specs see the locals in scope before that statement, and a `for`
//! loop's also its init declaration; a block-end assert sees the block's locals. Quantifier
//! binders and the spec language's own names are the evaluator's (they are no declarations), and
//! any other name is state or a constant, which stays keyed by its name, unless several state
//! variables of the running contract share it (a base's private variable and a derived
//! contract's): then each is keyed by its declaration, and a spec's name means the one
//! [`Names::in_scope`] gives where the spec is written (see `prog::Contract::shared`).
//!
//! The VC generator keys a local by [`Names::key`]: its name and where it is declared. Two
//! locals of one name (a callee's and its caller's, an inner scope's and an outer one's) are two
//! keys, so a storage pointer of one never answers for the other.
//!
//! When the compiler reports an error for the program there is no HIR to read: [`read`]
//! returns `None`, and every name is keyed by itself.

use crate::prog::Program;
use solar_parse::interface::{
    Session, Span,
    data_structures::map::{FxHashMap, FxHashSet},
    source_map::SourceFile,
};
use solar_sema::hir::{self, Visit};
use std::{ops::ControlFlow, path::PathBuf, sync::Arc};

/// A named variable, as the compiler declares it.
#[derive(Clone, Debug)]
pub(crate) struct Var {
    /// A state or file-level variable, keyed by its name (by its declaration where several
    /// state variables of a contract share the name, see `prog::Contract::shared`).
    pub global: bool,
}

/// Where a spec is written, which gives its scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Site {
    /// A spec of the function or modifier whose item has this span.
    Func(Span),
    /// A spec of the statement with this span.
    Stmt(Span),
    /// An assert or assume at the end of the block with this span.
    BlockEnd(Span),
}

/// What kind of declaration a type name stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeItem {
    Struct,
    Enum,
    Udvt,
    Contract,
}

/// The declaration a type name of code (a type, or a struct constructor's callee) names.
#[derive(Clone, Debug)]
pub(crate) struct TypeRef {
    pub kind: TypeItem,
    pub name: String,
    /// The contract that declares it, or None at file level.
    pub container: Option<String>,
}

/// A call's callee as the type checker resolved it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Callee {
    /// The span of the function's item.
    pub item: Span,
    /// A member call the compiler attached to its receiver through `using for`: the receiver
    /// is the function's first argument.
    pub attached: bool,
}

/// What kind of user-defined type a declaration is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeKind {
    Struct,
    Enum,
    Udvt,
    Contract,
}

/// A user-defined type's declaration, as the compiler has it.
#[derive(Clone, Debug)]
pub(crate) struct TypeDecl {
    pub kind: TypeKind,
    pub name: String,
    /// The name of the contract that declares it, if any.
    pub container: Option<String>,
}

/// What a name means in a declaration scope (a contract's, its bases' visible declarations
/// included, or a source file's), as the compiler resolves an unqualified name there: what a spec
/// written in that scope reads, when no local of its site has the name (see [`Names::in_scope`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Meaning {
    /// A state or file-level variable or constant: its name's span.
    Var(Span),
    /// Functions (an overload set): their items' spans.
    Fns(Vec<Span>),
    /// A struct, enum, user-defined value type or contract: its name's span.
    Type(Span),
    /// A builtin, such as `msg`, `block` or `this`, by its name.
    Builtin(String),
    /// No declaration of that name is visible there.
    Nothing,
    /// Anything else: an event, an error, a modifier, an import namespace, or several kinds.
    Other,
}

/// The locals (name, name span) each site sees, outermost first.
type Found = FxHashMap<Site, Vec<(String, Span)>>;

/// See the module docs.
#[derive(Default, Debug)]
pub(crate) struct Names {
    /// Identifier span -> the span of the name of the variable it names.
    uses: FxHashMap<Span, Span>,
    /// Name span of every named variable -> the variable.
    vars: FxHashMap<Span, Var>,
    /// Callee span -> the function it resolves to.
    callees: FxHashMap<Span, Callee>,
    /// Item span of every function -> its parameter types, as the type checker prints them.
    sigs: FxHashMap<Span, String>,
    /// Item span of every function -> its parameter names in declaration order.
    params: FxHashMap<Span, Vec<Option<String>>>,
    /// Span of every modifier invocation -> the parameter names of the modifier declaration the
    /// source name resolves to, before virtual dispatch.
    modifier_params: FxHashMap<Span, Vec<Option<String>>>,
    /// Span of every modifier invocation -> the item span of the modifier declaration the
    /// compiler resolves it to, before virtual dispatch.
    modifier_decls: FxHashMap<Span, Span>,
    /// The locals each site sees.
    scopes: Found,
    /// Span of a type name of code (a type, or an expression naming a type) -> its declaration.
    types: FxHashMap<Span, TypeRef>,
    /// Every spec expression's span and site, ordered by position.
    specs: Vec<(Span, Site)>,
    /// Name span of every contract -> the names of its linearized bases, the contract itself
    /// first (C3, as the compiler computes it). Absent where the linearization failed.
    lins: FxHashMap<Span, Vec<String>>,
    /// Span of every type name and type expression of code that names a user-defined type
    /// (struct, enum, user-defined value type or contract) -> the span of its declaration's
    /// name.
    type_refs: FxHashMap<Span, Span>,
    /// Name span of every user-defined type's declaration -> the declaration.
    type_decls: FxHashMap<Span, TypeDecl>,
    /// Every source file's extent.
    sources: Vec<Span>,
    /// (scope, name) -> what the name means there, for every identifier-like word of the scope's
    /// source file: the scope is a contract (its name's span) or the file (its extent).
    scope_names: FxHashMap<(Span, String), Meaning>,
    /// Item span of every function -> its name and number of parameters.
    fn_items: FxHashMap<Span, (String, usize)>,
    /// Key user-defined types by name, not by declaration (see `Names::types_by_name`).
    types_by_name: bool,
    /// Item span of every function with a body -> the body's span.
    bodies: FxHashMap<Span, Span>,
    /// Name span of every interface -> its ERC-165 interface id, as the compiler computes it.
    iids: FxHashMap<Span, u32>,
}

impl Names {
    /// The name span of the variable that the identifier of code at `use_span` names.
    pub(crate) fn decl_of(&self, use_span: Span) -> Option<Span> {
        self.uses.get(&use_span).copied()
    }

    /// The variable declared with its name at `decl`.
    pub(crate) fn var(&self, decl: Span) -> Option<&Var> {
        self.vars.get(&decl)
    }

    /// The function the callee at `span` resolves to.
    pub(crate) fn callee(&self, span: Span) -> Option<Callee> {
        self.callees.get(&span).copied()
    }

    /// The parameter names of the function declaration `item`, in declaration order.
    pub(crate) fn function_params(&self, item: Span) -> Option<&[Option<String>]> {
        self.params.get(&item).map(Vec::as_slice)
    }

    /// The parameter names of the modifier declaration a call at `span` names, in declaration
    /// order (before virtual dispatch).
    pub(crate) fn modifier_params(&self, span: Span) -> Option<&[Option<String>]> {
        self.modifier_params.get(&span).map(Vec::as_slice)
    }

    /// The item span of the modifier declaration a modifier invocation at `span` names, before
    /// virtual dispatch. None for a base constructor invocation.
    pub(crate) fn modifier_decl(&self, span: Span) -> Option<Span> {
        self.modifier_decls.get(&span).copied()
    }

    /// The parameter names of the function declaration a call callee at `span` names.
    pub(crate) fn callee_params(&self, span: Span) -> Option<&[Option<String>]> {
        self.function_params(self.callee(span)?.item)
    }

    /// The linearization of the contract whose name is declared at `name`, most derived
    /// first, as the compiler computes it.
    pub(crate) fn lin(&self, name: Span) -> Option<&[String]> {
        self.lins.get(&name).map(Vec::as_slice)
    }

    /// The declaration (its name's span) of the user-defined type the type name or type
    /// expression at `span` names.
    pub(crate) fn type_ref(&self, span: Span) -> Option<Span> {
        self.type_refs.get(&span).copied()
    }

    /// The user-defined type declared with its name at `decl`.
    pub(crate) fn type_decl(&self, decl: Span) -> Option<&TypeDecl> {
        self.type_decls.get(&decl)
    }

    /// Every user-defined type's declaration, by its name's span.
    pub(crate) fn type_decls(&self) -> impl Iterator<Item = (Span, &TypeDecl)> {
        self.type_decls.iter().map(|(s, d)| (*s, d))
    }

    /// Every type name and type expression of code that names a user-defined type, with the
    /// span of its declaration's name (see `type_ref`).
    pub(crate) fn type_refs(&self) -> impl Iterator<Item = (Span, Span)> + '_ {
        self.type_refs.iter().map(|(r, d)| (*r, *d))
    }

    /// These names, with user-defined types keyed by their names rather than by declaration
    /// (see `crate::tykeys`), as the Lean export, which names types by their names, needs.
    pub(crate) fn types_by_name(mut self) -> Self {
        self.types_by_name = true;
        self
    }

    /// Whether user-defined types are to be keyed by their names (see `types_by_name`).
    pub(crate) fn keys_types_by_name(&self) -> bool {
        self.types_by_name
    }

    /// The parameter types of the function whose item has span `item`.
    pub(crate) fn sig(&self, item: Span) -> Option<&str> {
        self.sigs.get(&item).map(String::as_str)
    }

    /// The declaration the type name of code at `span` (a type, or an expression such as a
    /// struct constructor's callee) names.
    pub(crate) fn type_at(&self, span: Span) -> Option<&TypeRef> {
        self.types.get(&span)
    }

    /// The site of the spec whose expression holds `span`.
    pub(crate) fn site_of(&self, span: Span) -> Option<Site> {
        let i = self.specs.partition_point(|(s, _)| s.lo() <= span.lo());
        let (s, site) = *self.specs.get(i.checked_sub(1)?)?;
        (span.hi() <= s.hi()).then_some(site)
    }

    /// The declaration a name written in a spec stands for at `span`: the innermost local or
    /// parameter of that name in scope where the spec is written. None for a name no local of
    /// the spec's scope has (state, constants, binders, the spec language's names), and for a
    /// spec with no scope of locals (a contract invariant).
    pub(crate) fn spec_decl(&self, span: Span, name: &str) -> Option<Span> {
        let site = self.site_of(span)?;
        let scope = self.scopes.get(&site)?;
        scope.iter().rev().find(|(n, _)| n == name).map(|(_, d)| *d)
    }

    /// Whether the spec expression holding `span` has a site whose locals are known: then
    /// [`Names::spec_decl`]'s None means no local of its scope has the name.
    pub(crate) fn sees(&self, span: Span) -> bool {
        self.site_of(span).is_some_and(|s| self.scopes.contains_key(&s))
    }

    /// What `name` means, as the compiler resolves it, in the declarations of the contract named
    /// `contract` (None: at file level) of the source file that holds `at`. None when the
    /// compiler has no answer: no one source holds `at`, no one contract of that name is declared
    /// in it, or `name` is no word of that file.
    pub(crate) fn in_scope(
        &self,
        contract: Option<&str>,
        at: Span,
        name: &str,
    ) -> Option<&Meaning> {
        let mut files = self.sources.iter().filter(|f| f.contains(at));
        let file = *files.next()?;
        if files.next().is_some() {
            return None;
        }
        let key = match contract {
            None => file,
            Some(cn) => {
                let mut cs = self.type_decls.iter().filter(|(s, d)| {
                    d.kind == TypeKind::Contract && d.name == cn && file.contains(**s)
                });
                let (s, _) = cs.next()?;
                if cs.next().is_some() {
                    return None;
                }
                *s
            }
        };
        self.scope_names.get(&(key, name.to_string()))
    }

    /// The name and number of parameters of the function whose item has span `item`.
    pub(crate) fn fn_item(&self, item: Span) -> Option<(&str, usize)> {
        self.fn_items.get(&item).map(|(n, k)| (n.as_str(), *k))
    }

    /// What the identifier `name` written at `span` (in code, or in a spec) names, as an env
    /// key: for a local the compiler resolves, [`Names::key`] of its declaration; for a state or
    /// file-level variable, its name. None when the compiler resolves no variable there (a
    /// builtin, a function, a binder, a name of the spec language).
    pub(crate) fn resolve(&self, name: &str, span: Span) -> Option<String> {
        let d = self.decl_of(span).or_else(|| self.spec_decl(span, name))?;
        Some(match self.var(d) {
            Some(v) if !v.global => Self::key(name, d),
            _ => name.to_string(),
        })
    }

    /// The local of name `name` declared in the outermost block of the body of the function
    /// whose spec holds `span` (a function's postconditions read its body's outermost locals
    /// once it returns), or a parameter or return of that name.
    pub(crate) fn exit_decl(&self, span: Span, name: &str) -> Option<Span> {
        let Site::Func(item) = self.site_of(span)? else { return None };
        let body = self.bodies.get(&item)?;
        let scope = self.scopes.get(&Site::BlockEnd(*body))?;
        scope.iter().rev().find(|(n, _)| n == name).map(|(_, d)| *d)
    }

    /// The key of a local declared with name span `decl`: its name and position.
    pub(crate) fn key(name: &str, decl: Span) -> String {
        format!("{name}@{}", decl.lo().0)
    }

    /// The name part of a key that [`Names::key`] made (a bare name is its own).
    pub(crate) fn name_of(key: &str) -> &str {
        key.split('@').next().unwrap_or(key)
    }

    /// The source name of an env key: a key [`Names::key`] made without its position, and any
    /// other key (a state variable, `@host.x`, `msg.sender`) as it is.
    pub(crate) fn display(key: &str) -> &str {
        match key.rsplit_once('@') {
            Some((n, d))
                if !n.is_empty() && !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) =>
            {
                n
            }
            _ => key,
        }
    }

    /// `s` with the position of every key [`Names::key`] made in it dropped (`x@12.length` is
    /// `x.length`), for names shown to people or given to SMT symbols.
    pub(crate) fn strip_keys(s: &str) -> std::borrow::Cow<'_, str> {
        if !s.contains('@') {
            return s.into();
        }
        let b = s.as_bytes();
        let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'@' && i > 0 && word(b[i - 1]) {
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j > i + 1 && (j == b.len() || !word(b[j])) {
                    i = j;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8(out).map_or_else(|_| s.to_string().into(), Into::into)
    }

    /// Records the site of every spec of `prog`, whose scopes `read` computed.
    pub(crate) fn attach(&mut self, prog: &Program<'_>) {
        let mut specs = vec![];
        for c in &prog.contracts {
            for f in c.funcs.iter().chain(&c.overridden) {
                let site = Site::Func(f.span);
                for sp in f
                    .requires
                    .iter()
                    .chain(&f.ensures)
                    .chain(&f.succeeds)
                    .chain(&f.checks)
                    .chain(&f.decreases)
                {
                    specs.push((sp.expr.span, site));
                }
                for t in f.triggers.iter().flatten() {
                    specs.push((t.expr.span, site));
                }
            }
        }
        for (st, v) in &prog.stmt_specs {
            for (_, sp) in v {
                specs.push((sp.expr.span, Site::Stmt(*st)));
            }
        }
        for (st, v) in &prog.absint {
            for sp in v {
                specs.push((sp.expr.span, Site::Stmt(*st)));
            }
        }
        for (b, v) in &prog.block_tail {
            for (_, sp) in v {
                specs.push((sp.expr.span, Site::BlockEnd(*b)));
            }
        }
        // Each spec is a file of its own, so no two overlap; an expression two sites share
        // would have no one scope, and gets none.
        let mut count: FxHashMap<Span, usize> = FxHashMap::default();
        for (s, _) in &specs {
            *count.entry(*s).or_default() += 1;
        }
        specs.retain(|(s, _)| count[s] == 1);
        specs.sort_by_key(|(s, _)| s.lo());
        self.specs = specs;
    }

    /// The ERC-165 interface id of the interface the type name of code at `ty` names, as the
    /// compiler computes it.
    pub(crate) fn interface_id(&self, ty: Span) -> Option<u32> {
        self.iids.get(&self.type_ref(ty)?).copied()
    }
}

/// Runs Solar's semantic analysis over `files` (parsed into `sess`'s source map) and reads its
/// names: what `prog::build` needs to key types and take the linearization from, and the scope
/// of every statement and block, which `Names::attach` gives the program's specs. None when the
/// compiler reports an error.
///
/// The analysis must read exactly the sources the program was built from: it resolves imports
/// again, and a source it found anew (one the shared source map did not hold) would be bytes
/// read from disk after the program's were checked. That fails the run (exit 2).
pub(crate) fn read(
    sess: &Session,
    files: &[Arc<SourceFile>],
    graph: &[(usize, usize, usize)],
    imports: &crate::sources::ImportOpts,
) -> Option<Names> {
    let before = sess.source_map().files().len();
    let names = read_inner(sess, files, graph, imports);
    let after = sess.source_map().files().len();
    if after != before {
        eprintln!(
            "error: semantic analysis read {} sources besides the ones checked; nothing is verified",
            after - before
        );
        std::process::exit(2);
    }
    match names {
        Ok(names) => Some(names),
        Err(Some(why)) => {
            eprintln!(
                "error: semantic analysis did not read the checked sources: {why}; nothing is verified"
            );
            std::process::exit(2);
        }
        Err(None) => None,
    }
}

/// Why the sources the analysis parsed are not exactly `files` with the import graph
/// `graph` (by index in `files`), if they are not.
fn graph_mismatch(
    sources: &solar_sema::Sources<'_>,
    files: &[Arc<SourceFile>],
    graph: &[(usize, usize, usize)],
) -> Option<String> {
    let index = |f: &Arc<SourceFile>| files.iter().position(|g| g == f);
    let mut seen = FxHashSet::default();
    let mut got: Vec<(usize, usize, usize)> = vec![];
    for s in sources.iter() {
        let Some(i) = index(&s.file) else {
            return Some(format!(
                "it read {}, which the checked program does not hold",
                s.file.name.display()
            ));
        };
        seen.insert(i);
        for (item, id) in &s.imports {
            let Some(j) = sources.get(*id).and_then(|t| index(&t.file)) else {
                return Some(format!(
                    "an import of {} resolves outside the checked program",
                    s.file.name.display()
                ));
            };
            got.push((i, item.index(), j));
        }
    }
    if seen.len() != files.len() {
        return Some(format!("it read {} of the {} checked files", seen.len(), files.len()));
    }
    // Each directive, by its file and its place there, bound to the same file: the same pairs of
    // files are not enough, since two directives of one file may trade targets.
    let mut want = graph.to_vec();
    got.sort_unstable();
    want.sort_unstable();
    if got != want {
        return Some(format!(
            "its import bindings {got:?} are not the checked ones {want:?} (file, item, target)"
        ));
    }
    None
}

/// The analysis's names: Err(None) when the compiler reports an error, Err(Some(why)) when
/// it parsed other sources or another import graph than the checked ones.
fn read_inner(
    sess: &Session,
    files: &[Arc<SourceFile>],
    graph: &[(usize, usize, usize)],
    imports: &crate::sources::ImportOpts,
) -> Result<Names, Option<String>> {
    let source_map = sess.clone_source_map();
    let files = files.to_vec();
    let graph: Vec<(usize, usize, usize)> = graph.to_vec();
    let remappings = imports.parsed_remappings().map_err(|_| None)?;
    let base_path: Option<PathBuf> = imports.base_path.clone();
    let include_paths = imports.include_paths.clone();
    // The compiler gets a session (and thread) of its own over the shared source map: its
    // symbols and diagnostics stay its own, and only plain data comes back.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let opts = solar_sema::interface::config::CompileOpts {
                import_remappings: remappings,
                base_path,
                include_paths,
                ..Default::default()
            };
            // A test stands in for an import the analysis resolves anew: it names a file the
            // analysis reads from disk, which the check in `read` must refuse.
            let extra = std::env::var_os("SOLAR_VERIFY_HIR_EXTRA")
                .and_then(|p| source_map.load_file(std::path::Path::new(&p)).ok());
            let sess = Session::builder()
                .source_map(source_map)
                .opts(opts)
                .with_silent_emitter(None)
                .single_threaded()
                .build();
            let mut compiler = solar_sema::Compiler::new(sess);
            compiler.enter_mut(|c| -> Result<Names, Option<String>> {
                let checked = files.clone();
                let mut pcx = c.parse();
                pcx.add_files(files.into_iter().chain(extra));
                pcx.parse();
                // Exactly the checked files, with exactly the checked imports between them.
                if let Some(why) = graph_mismatch(c.sources(), &checked, &graph) {
                    return Err(Some(why));
                }
                if c.dcx().has_errors().is_err() {
                    return Err(None);
                }
                let lowered = c.lower_asts();
                if lowered.is_err() || c.dcx().has_errors().is_err() {
                    return Err(None);
                }
                let analysed = c.analysis();
                if analysed.is_err() || c.dcx().has_errors().is_err() {
                    return Err(None);
                }
                Ok(collect(c.gcx()))
            })
        })
        .map_err(|_| None)?
        .join()
        .map_err(|_| None)?
}

fn collect(gcx: solar_sema::Gcx<'_>) -> Names {
    let hir = &gcx.hir;
    let mut names = Names::default();
    for (_, v) in hir.variables_enumerated() {
        let Some(name) = v.name else { continue };
        let global = matches!(v.kind, hir::VarKind::Global | hir::VarKind::State);
        names.vars.insert(name.span, Var { global });
    }
    for (_, f) in hir.functions_enumerated() {
        if let Some(n) = f.name {
            names.fn_items.insert(f.span, (n.as_str().to_string(), f.parameters.len()));
        }
    }
    scope_names(gcx, &mut names);
    for (id, f) in hir.functions_enumerated() {
        let tys = gcx.item_parameter_types(hir::ItemId::Function(id));
        let sig: Vec<String> = tys.iter().map(|t| t.display(gcx).to_string()).collect();
        names.sigs.insert(f.span, sig.join(","));
        let param_names = |f: &hir::Function<'_>| -> Vec<Option<String>> {
            f.parameters
                .iter()
                .map(|&p| hir.variable(p).name.map(|n| n.as_str().to_string()))
                .collect()
        };
        names.params.insert(f.span, param_names(f));
        for m in f.modifiers {
            if let hir::ItemId::Function(target) = m.id {
                let target = hir.function(target);
                names.modifier_params.insert(m.span, param_names(target));
                names.modifier_decls.insert(m.span, target.span);
            }
        }
    }
    let cname = |c: Option<hir::ContractId>| c.map(|c| hir.contract(c).name.as_str().to_string());
    for (id, c) in hir.contracts_enumerated() {
        let d = TypeDecl {
            kind: TypeKind::Contract,
            name: c.name.as_str().to_string(),
            container: None,
        };
        names.type_decls.insert(c.name.span, d);
        if c.kind.is_interface() {
            names.iids.insert(c.name.span, u32::from_be_bytes(gcx.interface_id(id).0));
        }
        if !c.linearization_failed() {
            let lin = c.linearized_bases.iter().map(|&b| hir.contract(b).name.as_str().to_string());
            names.lins.insert(c.name.span, lin.collect());
        }
    }
    for (_, st) in hir.structs_enumerated() {
        let d = TypeDecl {
            kind: TypeKind::Struct,
            name: st.name.as_str().to_string(),
            container: cname(st.contract),
        };
        names.type_decls.insert(st.name.span, d);
    }
    for (_, e) in hir.enums_enumerated() {
        let d = TypeDecl {
            kind: TypeKind::Enum,
            name: e.name.as_str().to_string(),
            container: cname(e.contract),
        };
        names.type_decls.insert(e.name.span, d);
    }
    for (_, u) in hir.udvts_enumerated() {
        let d = TypeDecl {
            kind: TypeKind::Udvt,
            name: u.name.as_str().to_string(),
            container: cname(u.contract),
        };
        names.type_decls.insert(u.name.span, d);
    }
    let mut uses = Uses {
        gcx,
        uses: FxHashMap::default(),
        callees: FxHashMap::default(),
        types: FxHashMap::default(),
        type_refs: FxHashMap::default(),
    };
    for id in hir.function_ids() {
        let _ = uses.visit_nested_function(id);
    }
    for id in hir.variable_ids() {
        let _ = uses.visit_nested_var(id);
    }
    for id in hir.contract_ids() {
        for m in hir.contract(id).bases_args {
            let _ = uses.visit_modifier(m);
        }
    }
    names.uses = uses.uses;
    names.callees = uses.callees;
    names.types = uses.types;
    names.type_refs = uses.type_refs;
    let mut scopes = Scopes { found: FxHashMap::default(), stack: vec![] };
    for (_, f) in hir.functions_enumerated() {
        let mut outer = vec![];
        for &p in f.parameters.iter().chain(f.returns) {
            if let Some(n) = hir.variable(p).name {
                outer.push((n.as_str().to_string(), n.span));
            }
        }
        scopes.found.insert(Site::Func(f.span), outer.clone());
        let Some(body) = &f.body else { continue };
        names.bodies.insert(f.span, body.span);
        scopes.stack = vec![outer];
        scopes.block(hir, body.span, body.stmts);
    }
    names.scopes = scopes.found;
    names
}

/// Every identifier-like word of `src` (a spec's names are words of the file it is written in).
fn words(src: &str) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    let b = src.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut i = 0;
    while i < b.len() {
        if ident(b[i]) {
            let j = (i..b.len()).find(|&j| !ident(b[j])).unwrap_or(b.len());
            if !b[i].is_ascii_digit() {
                out.push(&src[i..j]);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// What each word of every source file means in that file's scope and in each of its contracts'
/// (`Names::in_scope`), by the compiler's own lookup of an unqualified name.
fn scope_names(gcx: solar_sema::Gcx<'_>, names: &mut Names) {
    use solar_parse::interface::{Ident, Symbol};
    let hir = &gcx.hir;
    for (sid, source) in hir.sources_enumerated() {
        let file = &source.file;
        let extent = Span::new(file.start_pos, file.end_position());
        names.sources.push(extent);
        let mut scopes: Vec<(Span, Option<hir::ContractId>)> = vec![(extent, None)];
        for &item in source.items {
            if let hir::ItemId::Contract(c) = item {
                scopes.push((hir.contract(c).name.span, Some(c)));
            }
        }
        for w in words(&file.src) {
            let ident = Ident::new(Symbol::intern(w), Span::DUMMY);
            for &(key, contract) in &scopes {
                let res = gcx.source_path_resolutions(&[ident], sid, contract);
                let m = match res.as_deref() {
                    None | Some([]) => Meaning::Nothing,
                    Some([decls]) => meaning(hir, decls),
                    Some(_) => Meaning::Other,
                };
                names.scope_names.insert((key, w.to_string()), m);
            }
        }
    }
}

/// What a name's declarations are, as one [`Meaning`].
fn meaning(hir: &hir::Hir<'_>, decls: &[hir::Res]) -> Meaning {
    let fns: Option<Vec<Span>> = decls
        .iter()
        .map(|r| match r {
            hir::Res::Item(hir::ItemId::Function(f)) => Some(hir.function(*f).span),
            _ => None,
        })
        .collect();
    match (decls, fns) {
        ([], _) => Meaning::Nothing,
        (_, Some(fs)) => Meaning::Fns(fs),
        ([hir::Res::Item(hir::ItemId::Variable(v))], _) => match hir.variable(*v).name {
            Some(n) => Meaning::Var(n.span),
            None => Meaning::Other,
        },
        ([hir::Res::Item(item)], _) => match type_item_name(hir, *item) {
            Some(d) => Meaning::Type(d),
            None => Meaning::Other,
        },
        ([hir::Res::Builtin(b)], _) => Meaning::Builtin(b.name().as_str().to_string()),
        _ => Meaning::Other,
    }
}

/// The declaration's name span of a user-defined type item.
fn type_item_name(hir: &hir::Hir<'_>, item: hir::ItemId) -> Option<Span> {
    Some(match item {
        hir::ItemId::Struct(id) => hir.strukt(id).name.span,
        hir::ItemId::Enum(id) => hir.enumm(id).name.span,
        hir::ItemId::Udvt(id) => hir.udvt(id).name.span,
        hir::ItemId::Contract(id) => hir.contract(id).name.span,
        _ => return None,
    })
}

/// Every identifier that names a variable, every resolved callee, and every type name.
struct Uses<'gcx> {
    gcx: solar_sema::Gcx<'gcx>,
    uses: FxHashMap<Span, Span>,
    callees: FxHashMap<Span, Callee>,
    types: FxHashMap<Span, TypeRef>,
    type_refs: FxHashMap<Span, Span>,
}

impl Uses<'_> {
    fn note_type(&mut self, span: Span, item: hir::ItemId) {
        let hir = &self.gcx.hir;
        if let Some(d) = type_item_name(hir, item) {
            self.type_refs.insert(span, d);
        }
        let contract_name =
            |c: Option<hir::ContractId>| c.map(|c| hir.contract(c).name.as_str().to_string());
        let (kind, name, container) = match item {
            hir::ItemId::Struct(id) => {
                let s = hir.strukt(id);
                (TypeItem::Struct, s.name, contract_name(s.contract))
            }
            hir::ItemId::Enum(id) => {
                let e = hir.enumm(id);
                (TypeItem::Enum, e.name, contract_name(e.contract))
            }
            hir::ItemId::Udvt(id) => {
                let u = hir.udvt(id);
                (TypeItem::Udvt, u.name, contract_name(u.contract))
            }
            hir::ItemId::Contract(id) => (TypeItem::Contract, hir.contract(id).name, None),
            _ => return,
        };
        self.types.insert(span, TypeRef { kind, name: name.as_str().to_string(), container });
    }
}

impl<'gcx> Visit<'gcx> for Uses<'gcx> {
    type BreakValue = ();

    fn hir(&self) -> &'gcx hir::Hir<'gcx> {
        &self.gcx.hir
    }

    fn visit_ty(&mut self, ty: &'gcx hir::Type<'gcx>) -> ControlFlow<()> {
        if let hir::TypeKind::Custom(item) = ty.kind {
            self.note_type(ty.span, item);
        }
        self.walk_ty(ty)
    }

    fn visit_expr(&mut self, expr: &'gcx hir::Expr<'gcx>) -> ControlFlow<()> {
        if matches!(expr.kind, hir::ExprKind::Ident(_) | hir::ExprKind::Member(..))
            && let Some(hir::Res::Item(item)) = self.gcx.resolved_expr(expr)
        {
            self.note_type(expr.span, item);
        }
        match &expr.kind {
            hir::ExprKind::Ident(_) | hir::ExprKind::Member(..) => {
                match self.gcx.resolved_expr(expr) {
                    Some(hir::Res::Item(hir::ItemId::Variable(v))) => {
                        if matches!(expr.kind, hir::ExprKind::Ident(_))
                            && let Some(n) = self.gcx.hir.variable(v).name
                        {
                            self.uses.insert(expr.span, n.span);
                        }
                    }
                    Some(hir::Res::Item(item)) => {
                        if let Some(d) = type_item_name(&self.gcx.hir, item) {
                            self.type_refs.insert(expr.span, d);
                        }
                    }
                    _ => {}
                }
            }
            hir::ExprKind::Call(callee, ..) => {
                if let Some(r) = self.gcx.resolved_call(expr)
                    && let hir::Res::Item(hir::ItemId::Function(f)) = r.res
                {
                    let callee = callee.split_call_options().0.peel_parens();
                    let item = self.gcx.hir.function(f).span;
                    self.callees.insert(callee.span, Callee { item, attached: r.attached });
                }
            }
            _ => {}
        }
        self.walk_expr(expr)
    }
}

/// The locals in scope at each statement and at each block's end, by a walk of each body.
struct Scopes {
    found: Found,
    /// The scopes open where the walk is, outermost (the parameters and returns) first.
    stack: Vec<Vec<(String, Span)>>,
}

impl Scopes {
    fn visible(&self) -> Vec<(String, Span)> {
        self.stack.iter().flatten().cloned().collect()
    }

    fn declare(&mut self, hir: &hir::Hir<'_>, v: hir::VariableId) {
        if let Some(n) = hir.variable(v).name
            && let Some(top) = self.stack.last_mut()
        {
            top.push((n.as_str().to_string(), n.span));
        }
    }

    fn block(&mut self, hir: &hir::Hir<'_>, span: Span, stmts: &[hir::Stmt<'_>]) {
        self.stack.push(vec![]);
        for s in stmts {
            self.stmt(hir, s);
        }
        self.found.insert(Site::BlockEnd(span), self.visible());
        self.stack.pop();
    }

    fn stmt(&mut self, hir: &hir::Hir<'_>, s: &hir::Stmt<'_>) {
        // Of the statements of one span, the last the walk meets is the one a spec of that span
        // sees: a lowered `for` is a block of its init and a loop of the same span, and the loop
        // sees the init's declaration.
        self.found.insert(Site::Stmt(s.span), self.visible());
        match &s.kind {
            hir::StmtKind::DeclSingle(v) => self.declare(hir, *v),
            hir::StmtKind::DeclMulti(vs, _) => {
                for v in vs.iter().flatten() {
                    self.declare(hir, *v);
                }
            }
            hir::StmtKind::Block(b)
            | hir::StmtKind::UncheckedBlock(b)
            | hir::StmtKind::AssemblyBlock(b, _)
            | hir::StmtKind::Loop(b, _) => self.block(hir, b.span, b.stmts),
            hir::StmtKind::If(_, a, b) => {
                self.stmt(hir, a);
                if let Some(b) = b {
                    self.stmt(hir, b);
                }
            }
            hir::StmtKind::Try(t) => {
                for c in t.clauses {
                    self.stack.push(vec![]);
                    for &a in c.args {
                        self.declare(hir, a);
                    }
                    self.block(hir, c.block.span, c.block.stmts);
                    self.stack.pop();
                }
            }
            _ => {}
        }
    }
}
