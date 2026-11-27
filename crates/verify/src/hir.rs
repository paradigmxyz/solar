//! Name resolution from the compiler's HIR.
//!
//! The verifier executes the AST, but which declaration a name stands for is the compiler's
//! answer, not the verifier's: [`resolve`] runs Solar's semantic analysis (name resolution, type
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
//! any other name is state or a constant, which stays keyed by its name.
//!
//! The VC generator keys a local by [`Names::key`]: its name and where it is declared. Two
//! locals of one name (a callee's and its caller's, an inner scope's and an outer one's) are two
//! keys, so a storage pointer of one never answers for the other.
//!
//! When the compiler reports an error for the program there is no HIR to read: [`resolve`]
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
    /// A state or file-level variable, keyed by its name.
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

/// A call's callee as the type checker resolved it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Callee {
    /// The span of the function's item.
    pub item: Span,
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
    /// The locals each site sees.
    scopes: Found,
    /// Every spec expression's span and site, ordered by position.
    specs: Vec<(Span, Site)>,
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

    /// The parameter types of the function whose item has span `item`.
    pub(crate) fn sig(&self, item: Span) -> Option<&str> {
        self.sigs.get(&item).map(String::as_str)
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

    /// The key of a local declared with name span `decl`: its name and position.
    pub(crate) fn key(name: &str, decl: Span) -> String {
        format!("{name}@{}", decl.lo().0)
    }

    /// The name part of a key that [`Names::key`] made (a bare name is its own).
    pub(crate) fn name_of(key: &str) -> &str {
        key.split('@').next().unwrap_or(key)
    }

    /// Records the site of every spec of `prog` and the scopes computed for them.
    fn attach(&mut self, prog: &Program<'_>, found: Found) {
        let mut specs = vec![];
        for c in &prog.contracts {
            for f in c.funcs.iter().chain(&c.overridden) {
                let site = Site::Func(f.span);
                for sp in f.requires.iter().chain(&f.ensures).chain(&f.succeeds).chain(&f.checks) {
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
        self.scopes = found;
    }
}

/// Runs Solar's semantic analysis over `files` (parsed into `sess`'s source map) and reads its
/// names for `prog`. None when the compiler reports an error.
pub(crate) fn resolve(
    sess: &Session,
    files: &[Arc<SourceFile>],
    imports: &crate::sources::ImportOpts,
    prog: &Program<'_>,
) -> Option<Names> {
    let source_map = sess.clone_source_map();
    let files = files.to_vec();
    let remappings = imports.parsed_remappings().ok()?;
    let base_path: Option<PathBuf> = imports.base_path.clone();
    let include_paths = imports.include_paths.clone();
    let mut want: FxHashSet<Site> = FxHashSet::default();
    for c in &prog.contracts {
        for f in c.funcs.iter().chain(&c.overridden) {
            want.insert(Site::Func(f.span));
        }
    }
    want.extend(prog.stmt_specs.keys().map(|s| Site::Stmt(*s)));
    want.extend(prog.absint.keys().map(|s| Site::Stmt(*s)));
    want.extend(prog.block_tail.keys().map(|s| Site::BlockEnd(*s)));
    // The compiler gets a session (and thread) of its own over the shared source map: its
    // symbols and diagnostics stay its own, and only plain data comes back.
    let out = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let opts = solar_sema::interface::config::CompileOpts {
                import_remappings: remappings,
                base_path,
                include_paths,
                ..Default::default()
            };
            let sess = Session::builder()
                .source_map(source_map)
                .opts(opts)
                .with_silent_emitter(None)
                .single_threaded()
                .build();
            let mut compiler = solar_sema::Compiler::new(sess);
            compiler.enter_mut(|c| -> Option<(Names, Found)> {
                let mut pcx = c.parse();
                pcx.add_files(files);
                pcx.parse();
                if c.dcx().has_errors().is_err() {
                    return None;
                }
                let lowered = c.lower_asts();
                if lowered.is_err() || c.dcx().has_errors().is_err() {
                    return None;
                }
                let analysed = c.analysis();
                if analysed.is_err() || c.dcx().has_errors().is_err() {
                    return None;
                }
                Some(collect(c.gcx(), want))
            })
        })
        .ok()?
        .join()
        .ok()??;
    let (mut names, found) = out;
    names.attach(prog, found);
    Some(names)
}

fn collect(gcx: solar_sema::Gcx<'_>, want: FxHashSet<Site>) -> (Names, Found) {
    let hir = &gcx.hir;
    let mut names = Names::default();
    for (_, v) in hir.variables_enumerated() {
        let Some(name) = v.name else { continue };
        let global = matches!(v.kind, hir::VarKind::Global | hir::VarKind::State);
        names.vars.insert(name.span, Var { global });
    }
    for (id, f) in hir.functions_enumerated() {
        let tys = gcx.item_parameter_types(hir::ItemId::Function(id));
        let sig: Vec<String> = tys.iter().map(|t| t.display(gcx).to_string()).collect();
        names.sigs.insert(f.span, sig.join(","));
    }
    let mut uses = Uses { gcx, uses: FxHashMap::default(), callees: FxHashMap::default() };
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
    let mut scopes = Scopes { want, found: FxHashMap::default(), stack: vec![] };
    for (_, f) in hir.functions_enumerated() {
        let mut outer = vec![];
        for &p in f.parameters.iter().chain(f.returns) {
            if let Some(n) = hir.variable(p).name {
                outer.push((n.as_str().to_string(), n.span));
            }
        }
        if scopes.want.contains(&Site::Func(f.span)) {
            scopes.found.insert(Site::Func(f.span), outer.clone());
        }
        let Some(body) = &f.body else { continue };
        scopes.stack = vec![outer];
        scopes.block(hir, body.span, body.stmts);
    }
    (names, scopes.found)
}

/// Every identifier that names a variable, and every resolved callee.
struct Uses<'gcx> {
    gcx: solar_sema::Gcx<'gcx>,
    uses: FxHashMap<Span, Span>,
    callees: FxHashMap<Span, Callee>,
}

impl<'gcx> Visit<'gcx> for Uses<'gcx> {
    type BreakValue = ();

    fn hir(&self) -> &'gcx hir::Hir<'gcx> {
        &self.gcx.hir
    }

    fn visit_expr(&mut self, expr: &'gcx hir::Expr<'gcx>) -> ControlFlow<()> {
        match &expr.kind {
            hir::ExprKind::Ident(_) => {
                if let Some(v) = self.gcx.resolved_variable(expr)
                    && let Some(n) = self.gcx.hir.variable(v).name
                {
                    self.uses.insert(expr.span, n.span);
                }
            }
            hir::ExprKind::Call(callee, ..) => {
                if let Some(r) = self.gcx.resolved_call(expr)
                    && let hir::Res::Item(hir::ItemId::Function(f)) = r.res
                {
                    let callee = callee.split_call_options().0.peel_parens();
                    let item = self.gcx.hir.function(f).span;
                    self.callees.insert(callee.span, Callee { item });
                }
            }
            _ => {}
        }
        self.walk_expr(expr)
    }
}

/// The locals in scope at each wanted site, by a walk of each function body.
struct Scopes {
    want: FxHashSet<Site>,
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
        if self.want.contains(&Site::BlockEnd(span)) {
            self.found.insert(Site::BlockEnd(span), self.visible());
        }
        self.stack.pop();
    }

    fn stmt(&mut self, hir: &hir::Hir<'_>, s: &hir::Stmt<'_>) {
        // Of the statements of one span, the last the walk meets is the one a spec of that span
        // sees: a lowered `for` is a block of its init and a loop of the same span, and the loop
        // sees the init's declaration.
        if self.want.contains(&Site::Stmt(s.span)) {
            self.found.insert(Site::Stmt(s.span), self.visible());
        }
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
