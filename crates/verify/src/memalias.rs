//! Memory references that may share memory.
//!
//! The executor models memory structs and arrays as values: `b = a` copies. In Solidity they are
//! references, so after `b = a` (or passing `a` to an internal function, or storing it in
//! another memory value) a write through `b` changes what `a` reads. Rather than model memory
//! as a heap, [`check`] rejects every in-place write (`v[i] = x`, `v.f = x`, `delete v.f`,
//! `v.f++`) through a memory reference `v` that may share its memory with another reference.
//! A write through a reference that owns its memory gives the same results under both models.
//!
//! `v` owns its memory when every value it holds was freshly allocated (a struct constructor,
//! `new`, an array literal, `abi.decode`, no initializer, or a copy out of storage), and
//! no reference into it (`v`, `v.inner`, `v[i]` of a struct or array type) is used anywhere but
//! as the base of a further access, as an assignment target, as a returned value, or as an
//! argument that is copied (`abi.*`, hashing, events, a write to storage), at any point before
//! the write or in a loop around it. A container that receives such a reference shares too. The
//! analysis is over names, in source order, and counts every statement of a modifier as both
//! before and after the body, so it only ever rejects more.

use crate::{
    prog::{Contract, Func, Program},
    ty::Ty,
    vc::ty_of,
};
use solar_parse::{
    ast::{self, Expr, ExprKind, Stmt, StmtKind, UnOpKind},
    interface::{
        Ident, Span,
        data_structures::map::{FxHashMap, FxHashSet},
    },
};

type R<T> = Result<T, (Span, String)>;

struct Pass<'p, 'a> {
    prog: &'p Program<'a>,
    /// An identifier the compiler did not resolve while a variable of its name is declared
    /// here (HIR mode): which one it names is not known, so the function is refused.
    unknown: Option<(Span, String)>,
    /// The verified contract's linearization, where struct names resolve.
    scope: Vec<String>,
    /// Memory locals and parameters of a struct or array type.
    mem: FxHashMap<String, Ty>,
    /// Storage variables and storage pointers: writes to them copy.
    storage: FxHashSet<String>,
    /// Memory references that may hold memory not freshly allocated for them.
    borrowed: FxHashSet<String>,
    /// Memory references an assignment or initializer may have made share memory with another:
    /// what it assigned into and every reference it assigned.
    aliased: FxHashSet<String>,
    /// Names the body declares, and the contract's functions and state: none of them is a
    /// builtin when called.
    user_names: FxHashSet<String>,
    /// Where a reference into a memory reference escaped: the reference, the position, and the
    /// loops around it.
    shares: Vec<(String, usize, Vec<usize>)>,
    /// In-place writes: the reference written through, the position, the loops around it.
    writes: Vec<(String, usize, Vec<usize>, Span)>,
    /// The position of the statement being read (0 and usize::MAX for modifiers).
    pos: usize,
    loops: Vec<usize>,
    modifier: bool,
    /// Locals that are another name for a memory reference (see [`must_alias`]): keyed as it.
    rename: FxHashMap<String, String>,
}

/// A struct, an array, or (in memory) bytes or a string.
fn is_ref(t: &Ty) -> bool {
    matches!(t, Ty::Struct(_) | Ty::Arr(..) | Ty::Opaque)
}

/// Rejects in-place writes through memory references of `f`'s body and modifiers that may share
/// their memory. `params_own`: `f` runs as an entry point, whose memory parameters are fresh
/// copies of the call's arguments.
///
/// Returns the memory references an assignment may have made share memory with another: a
/// callee that writes one of them through its parameter changes what the others read, which
/// the caller must refuse (see `Vc::storage_arg_caps`).
pub(crate) fn check<'p, 'a>(
    prog: &'p Program<'a>,
    c: &'p Contract<'a>,
    f: &'p Func<'a>,
    params_own: bool,
    rename: FxHashMap<String, String>,
) -> R<FxHashSet<String>> {
    let mut user_names: FxHashSet<String> = c.funcs.iter().map(|f| f.name.clone()).collect();
    // State by its name (several variables of one name are one name here): the analysis keys
    // state as `Names::resolve` does.
    let shown = |s: &crate::prog::StateVar<'_>| crate::hir::Names::display(&s.name).to_string();
    user_names.extend(c.state.iter().map(shown));
    let mut p = Pass {
        prog,
        unknown: None,
        scope: c.lin.clone(),
        mem: FxHashMap::default(),
        storage: c.state.iter().map(shown).collect(),
        borrowed: FxHashSet::default(),
        aliased: FxHashSet::default(),
        user_names,
        shares: vec![],
        writes: vec![],
        pos: 1,
        loops: vec![],
        modifier: false,
        rename,
    };
    let mut bodies: Vec<(&'a ast::Block<'a>, bool)> = vec![];
    if let Some(b) = &f.item.body {
        bodies.push((b, false));
    }
    let mut params: Vec<(&'a ast::VariableDefinition<'a>, bool)> = vec![];
    // A function's own memory parameters are written back to the caller's argument after an
    // inlined call (see `Vc::write_back_storage_params`), so they count as owned here; two
    // arguments naming one object are refused at the call.
    let _ = params_own;
    for v in f.item.header.parameters.iter() {
        params.push((v, false));
    }
    for v in f.item.header.returns().iter() {
        params.push((v, false));
    }
    for m in f.item.header.modifiers.iter() {
        if let Some(md) = prog.mod_scope(c, f).modifiers.get(m.name.last().as_str()) {
            if let Some(b) = &md.body {
                bodies.push((b, true));
            }
            for v in md.header.parameters.iter() {
                params.push((v, true));
            }
        }
    }
    for (v, borrowed) in params {
        p.declare(v, borrowed);
    }
    let mut stmts: Vec<&'a Stmt<'a>> = vec![];
    for (b, _) in &bodies {
        for s in b.stmts.iter() {
            crate::walk::all_stmts(s, &mut |s| stmts.push(s));
        }
    }
    for s in &stmts {
        match &s.kind {
            // another name for its initializer's reference: not a new reference
            StmtKind::DeclSingle(v) if p.rename.contains_key(&p.dkey(v)) => {}
            StmtKind::DeclSingle(v) => {
                let fresh = v.initializer.as_deref().is_none_or(|i| p.fresh(i));
                p.declare(v, !fresh);
                if !fresh
                    && let (Some(_), Some(i)) = (v.name, v.initializer.as_deref())
                    && p.mem.contains_key(&p.dkey(v))
                {
                    p.aliased.insert(p.dkey(v));
                    p.note_alias(i);
                }
            }
            StmtKind::DeclMulti(vs, _) => {
                for v in vs.iter().filter_map(|v| v.as_ref().unspan()) {
                    p.declare(v, true);
                }
            }
            _ => {}
        }
    }
    for (b, modifier) in &bodies {
        for s in b.stmts.iter() {
            p.walk(s, *modifier);
        }
    }
    if let Some(e) = p.unknown.take() {
        return Err(e);
    }
    for (v, w, wl, span) in &p.writes {
        let shared = p
            .shares
            .iter()
            .any(|(r, at, sl)| r == v && (at < w || sl.iter().any(|l| wl.contains(l))));
        if p.borrowed.contains(v) || shared {
            let v = crate::hir::Names::display(v);
            return Err((
                *span,
                format!(
                    "write through memory reference `{v}`, which may share its memory with another reference (memory structs and arrays are modelled as values)"
                ),
            ));
        }
    }
    let mut out = p.aliased;
    out.extend(p.borrowed);
    Ok(out)
}

impl<'p, 'a> Pass<'p, 'a> {
    /// The key of the variable identifier `i` names (see `Vc::key`): its declaration's for a
    /// local the compiler resolves, else its name. A name the compiler did not resolve, while
    /// a local of that name is declared here, refuses the function.
    fn key(&mut self, i: &solar_parse::interface::Ident) -> String {
        let n = i.as_str();
        let Some(names) = &self.prog.names else { return n.to_string() };
        if let Some(k) = names.resolve(n, i.span) {
            return self.rename.get(&k).cloned().unwrap_or(k);
        }
        let local = |k: &String| k != n && crate::hir::Names::display(k) == n;
        if self.unknown.is_none() && (self.mem.keys().any(local) || self.storage.iter().any(local))
        {
            self.unknown = Some((i.span, format!("cannot tell which variable `{n}` names here")));
        }
        n.to_string()
    }

    /// `key` without recording a name the compiler did not resolve.
    fn key_ro(&self, i: &solar_parse::interface::Ident) -> String {
        let n = i.as_str();
        let k = self.prog.names.as_ref().and_then(|m| m.resolve(n, i.span));
        k.map(|k| self.rename.get(&k).cloned().unwrap_or(k)).unwrap_or_else(|| n.to_string())
    }

    /// The key of the variable `v` declares.
    fn dkey(&self, v: &ast::VariableDefinition<'_>) -> String {
        match (v.name, &self.prog.names) {
            (Some(n), Some(_)) => crate::hir::Names::key(n.as_str(), n.span),
            (Some(n), None) => n.as_str().to_string(),
            (None, _) => String::new(),
        }
    }

    /// The keys of the roots of `e` (see `walk::root`).
    fn roots(&mut self, e: &'a Expr<'a>) -> Vec<String> {
        crate::walk::root_idents(e).iter().map(|i| self.key(i)).collect()
    }

    /// Reads statement s and the statements nested in it, in source order, with the loops
    /// around each.
    fn walk(&mut self, s: &'a Stmt<'a>, modifier: bool) {
        self.pos += 1;
        self.stmt(s, modifier);
        let is_loop =
            matches!(s.kind, StmtKind::For { .. } | StmtKind::While(..) | StmtKind::DoWhile(..));
        if is_loop {
            self.loops.push(self.pos);
        }
        let mut subs = vec![];
        crate::walk::sub_stmts(s, &mut |x| subs.push(x));
        for x in subs {
            self.walk(x, modifier);
        }
        if is_loop {
            self.loops.pop();
        }
    }

    fn share(&mut self, r: String) {
        // A modifier's statements may run before the body.
        let at = if self.modifier { 0 } else { self.pos };
        self.shares.push((r, at, self.loops.clone()));
    }

    fn declare(&mut self, v: &'a ast::VariableDefinition<'a>, borrowed: bool) {
        let Some(shown) = v.name.map(|n| n.as_str().to_string()) else { return };
        self.user_names.insert(shown);
        let n = self.dkey(v);
        // A local of a state variable's name is that local wherever it is in scope: the name
        // no longer surely names storage (the analysis is over names, so it never does).
        if v.data_location != Some(ast::DataLocation::Storage) {
            self.storage.remove(&n);
        }
        match v.data_location {
            Some(ast::DataLocation::Storage) => {
                self.storage.insert(n);
            }
            Some(ast::DataLocation::Memory) => {
                let ty = ty_of(self.prog, &self.scope, &v.ty);
                if is_ref(&ty) {
                    self.mem.insert(n.clone(), ty);
                    if borrowed {
                        self.borrowed.insert(n);
                    }
                }
            }
            _ => {}
        }
    }

    /// The type of an access chain rooted at a memory reference, and that reference.
    fn chain(&self, e: &'a Expr<'a>) -> Option<(String, Ty)> {
        match &e.peel_parens().kind {
            ExprKind::Ident(i) => {
                let k = self.key_ro(i);
                self.mem.get(&k).map(|t| (k, t.clone()))
            }
            ExprKind::Member(b, m) => {
                let (r, t) = self.chain(b)?;
                let Ty::Struct(sn) = t else { return None };
                let ft = self.prog.struct_fields(&sn)?.iter().find(|(f, _)| f == m.as_str())?;
                Some((r, ft.1.clone()))
            }
            ExprKind::Index(b, ast::IndexKind::Index(_)) => {
                let (r, t) = self.chain(b)?;
                let Ty::Arr(el, _) = t else { return None };
                Some((r, *el))
            }
            _ => None,
        }
    }

    /// A reference into a memory reference: the reference it is rooted at.
    fn ref_root(&self, e: &'a Expr<'a>) -> Option<String> {
        self.chain(e).filter(|(_, t)| is_ref(t)).map(|(r, _)| r)
    }

    /// Every memory reference `e` holds may now be shared with what it was assigned into.
    fn note_alias(&mut self, e: &'a Expr<'a>) {
        let mut roots = vec![];
        crate::walk::sub_exprs(e, &mut |x| roots.extend(self.ref_root(x)));
        self.aliased.extend(roots);
    }

    fn is_storage(&self, e: &'a Expr<'a>) -> bool {
        crate::walk::root_idents(e).iter().any(|i| self.storage.contains(&self.key_ro(i)))
    }

    /// Whether a value of a struct or array type is freshly allocated: what a variable it
    /// initializes then owns.
    fn fresh(&self, e: &'a Expr<'a>) -> bool {
        match &e.peel_parens().kind {
            // A string or hex literal is copied into new memory.
            ExprKind::Lit(..) => return true,
            ExprKind::Call(callee, args) => match &callee.peel_parens().kind {
                // The bytes `abi.encode*` and `bytes.concat` build are new, their arguments
                // copied into them.
                ExprKind::Member(b, m)
                    if matches!(&b.kind, ExprKind::Ident(i) if i.as_str() == "abi" && !self.user_names.contains("abi") && self.prog.global("abi"))
                        && m.as_str().starts_with("encode") =>
                {
                    return true;
                }
                ExprKind::Member(b, m)
                    if matches!(b.peel_parens().kind, ExprKind::Type(_))
                        && m.as_str() == "concat" =>
                {
                    return true;
                }
                // `bytes(s)` and `string(b)` name the memory of their argument.
                ExprKind::Type(_) => {
                    let xs: Vec<_> = args.exprs().collect();
                    return xs.len() == 1 && self.fresh(xs[0]);
                }
                _ => {}
            },
            _ => {}
        }
        // `new T(n)` allocates whatever its length argument reads (`new bytes(b.length)`)
        if let ExprKind::Call(callee, _) = &e.peel_parens().kind
            && matches!(callee.peel_parens().kind, ExprKind::New(_))
        {
            return true;
        }
        let mut inner_ref = false;
        crate::walk::sub_exprs(e, &mut |x| inner_ref |= self.ref_root(x).is_some());
        if inner_ref {
            return false;
        }
        match &e.peel_parens().kind {
            ExprKind::Array(_) => true,
            ExprKind::Call(callee, _) => match &callee.peel_parens().kind {
                ExprKind::New(_) => true,
                ExprKind::Ident(_) => {
                    self.prog.struct_named(&self.scope, callee.peel_parens()).is_some()
                }
                ExprKind::Member(b, m) => match &b.kind {
                    ExprKind::Ident(i) if i.as_str() == "abi" && self.prog.global("abi") => {
                        m.as_str() == "decode"
                    }
                    // A struct constructor by its contract's name: `L.Item(..)`.
                    ExprKind::Ident(_) => {
                        self.prog.struct_named(&self.scope, callee.peel_parens()).is_some()
                    }
                    _ => false,
                },
                _ => false,
            },
            ExprKind::Ident(_) | ExprKind::Member(..) | ExprKind::Index(..) => self.is_storage(e),
            _ => false,
        }
    }

    fn stmt(&mut self, s: &'a Stmt<'a>, modifier: bool) {
        self.modifier = modifier;
        match &s.kind {
            StmtKind::Return(Some(e)) => match &e.peel_parens().kind {
                ExprKind::Tuple(xs) => {
                    for x in xs.iter().filter_map(|x| x.as_ref().unspan()) {
                        self.expr(x, true);
                    }
                }
                _ => self.expr(e, true),
            },
            StmtKind::Emit(_, args) => {
                for a in args.exprs() {
                    self.expr(a, true);
                }
            }
            StmtKind::Expr(e) => self.expr(e, true),
            // `b = a` naming `a` again (see `must_alias`): `a` does not escape
            StmtKind::DeclSingle(v) if self.rename.contains_key(&self.dkey(v)) => {}
            StmtKind::DeclSingle(v) => {
                if let Some(i) = &v.initializer {
                    let copy = v.data_location == Some(ast::DataLocation::Storage);
                    self.expr(i, copy);
                }
            }
            StmtKind::For { cond, next, .. } => {
                for e in [cond, next].into_iter().flatten() {
                    self.expr(e, false);
                }
            }
            StmtKind::DeclMulti(_, e) => self.expr(e, false),
            StmtKind::Assembly(a) => self.asm(&a.block, s.span),
            _ => crate::walk::stmt_exprs(s, &mut |e| self.expr(e, false)),
        }
    }

    /// Inline assembly: `mcopy` writes in place through the memory references its destination
    /// is built from, and an assignment to a memory reference may point it into another's
    /// memory.
    fn asm(&mut self, b: &'a ast::yul::Block<'a>, span: Span) {
        use ast::yul::{ExprKind as E, StmtKind as K};
        fn exprs<'a>(b: &'a ast::yul::Block<'a>, out: &mut Vec<&'a ast::yul::Expr<'a>>) {
            for s in b.stmts.iter() {
                match &s.kind {
                    K::Block(b) | K::FunctionDef(ast::yul::Function { body: b, .. }) => {
                        exprs(b, out)
                    }
                    K::AssignSingle(_, e) | K::AssignMulti(_, e) | K::Expr(e) => out.push(e),
                    K::VarDecl(_, e) => out.extend(e.iter()),
                    K::If(c, b) => {
                        out.push(c);
                        exprs(b, out);
                    }
                    K::Switch(sw) => {
                        out.push(&sw.selector);
                        sw.cases.iter().for_each(|c| exprs(&c.body, out));
                    }
                    K::For(f) => {
                        out.push(&f.cond);
                        [&f.init, &f.step, &f.body].into_iter().for_each(|b| exprs(b, out));
                    }
                    K::Leave | K::Break | K::Continue => {}
                }
            }
        }
        fn roots(e: &ast::yul::Expr<'_>, out: &mut Vec<Ident>) {
            match &e.kind {
                E::Path(p) => out.push(p.segments()[0]),
                E::Call(c) => c.arguments.iter().for_each(|a| roots(a, out)),
                E::Lit(_) => {}
            }
        }
        fn targets(b: &ast::yul::Block<'_>, out: &mut Vec<Ident>) {
            for s in b.stmts.iter() {
                match &s.kind {
                    K::Block(b) | K::If(_, b) => targets(b, out),
                    K::FunctionDef(f) => targets(&f.body, out),
                    K::Switch(sw) => sw.cases.iter().for_each(|c| targets(&c.body, out)),
                    K::For(f) => {
                        [&f.init, &f.step, &f.body].into_iter().for_each(|b| targets(b, out))
                    }
                    K::AssignSingle(p, _) => out.push(p.segments()[0]),
                    K::AssignMulti(ps, _) => out.extend(ps.iter().map(|p| p.segments()[0])),
                    _ => {}
                }
            }
        }
        let mut es = vec![];
        exprs(b, &mut es);
        let mut written = vec![];
        while let Some(e) = es.pop() {
            if let E::Call(c) = &e.kind {
                if c.name.as_str() == "mcopy"
                    && let Some(d) = c.arguments.first()
                {
                    roots(d, &mut written);
                }
                es.extend(c.arguments.iter());
            }
        }
        let at = if self.modifier { usize::MAX } else { self.pos };
        // Each root by its key (see `key`), as the references were recorded.
        let written: Vec<String> = written.iter().map(|i| self.key_ro(i)).collect();
        for r in written {
            if self.mem.contains_key(&r) {
                self.writes.push((r, at, self.loops.clone(), span));
            }
        }
        let mut assigned = vec![];
        targets(b, &mut assigned);
        let assigned: Vec<String> = assigned.iter().map(|i| self.key_ro(i)).collect();
        for r in assigned {
            if self.mem.contains_key(&r) {
                self.aliased.insert(r.clone());
                self.borrowed.insert(r);
            }
        }
    }

    /// `ok`: a reference here is copied (or only read), so it does not escape.
    fn expr(&mut self, e: &'a Expr<'a>, ok: bool) {
        if !ok && let Some(r) = self.ref_root(e) {
            self.share(r);
        }
        match &e.peel_parens().kind {
            ExprKind::Ident(i) => {
                // records a name the compiler did not resolve (see `key`)
                self.key(i);
            }
            ExprKind::Lit(..) => {}
            ExprKind::Member(b, _) => self.expr(b, true),
            ExprKind::Index(b, k) => {
                self.expr(b, true);
                match k {
                    ast::IndexKind::Index(Some(i)) => self.expr(i, false),
                    ast::IndexKind::Index(None) => {}
                    ast::IndexKind::Range(lo, hi) => {
                        for x in [lo, hi].into_iter().flatten() {
                            self.expr(x, false);
                        }
                    }
                }
            }
            ExprKind::Assign(l, op, r) => {
                self.target(l);
                if op.is_none()
                    && let ExprKind::Ident(i) = &l.peel_parens().kind
                    && let k = self.key(i)
                    && self.mem.contains_key(&k)
                    && !self.fresh(r)
                {
                    self.borrowed.insert(k);
                    self.note_alias(r);
                }
                let copy = self.is_storage(l);
                // A container that receives a reference shares it.
                if !copy
                    && !self.fresh(r)
                    && let Some(w) = self.ref_root(l)
                    && !matches!(l.peel_parens().kind, ExprKind::Ident(_))
                {
                    self.aliased.insert(w.clone());
                    self.note_alias(r);
                    self.share(w);
                }
                self.expr(r, copy);
            }
            ExprKind::Unary(op, x)
                if matches!(
                    op.kind,
                    UnOpKind::PreInc | UnOpKind::PostInc | UnOpKind::PreDec | UnOpKind::PostDec
                ) =>
            {
                self.target(x)
            }
            ExprKind::Delete(x) => self.target(x),
            ExprKind::Call(callee, args) => {
                let copies = self.copies(callee);
                match &callee.peel_parens().kind {
                    // `v.f(..)` through `using for` passes `v` along.
                    ExprKind::Member(b, _) => self.expr(b, false),
                    ExprKind::CallOptions(c, _) => {
                        if let ExprKind::Member(b, _) = &c.peel_parens().kind {
                            self.expr(b, false);
                        }
                    }
                    _ => {}
                }
                for a in args.exprs() {
                    self.expr(a, copies);
                }
            }
            _ => crate::walk::sub_exprs_direct(e, &mut |x| self.expr(x, false)),
        }
    }

    /// An assignment target: a write through a memory reference when it is an access into one.
    fn target(&mut self, l: &'a Expr<'a>) {
        match &l.peel_parens().kind {
            ExprKind::Tuple(xs) => {
                for x in xs.iter().filter_map(|x| x.as_ref().unspan()) {
                    self.target(x);
                }
            }
            ExprKind::Ident(_) => {}
            ExprKind::Member(..) | ExprKind::Index(..) => {
                if let Some(r) = self.roots(l).into_iter().next()
                    && self.mem.contains_key(&r)
                {
                    let at = if self.modifier { usize::MAX } else { self.pos };
                    self.writes.push((r, at, self.loops.clone(), l.span));
                }
                // Index expressions inside the target are reads.
                let mut cur = l.peel_parens();
                loop {
                    match &cur.kind {
                        ExprKind::Member(b, _) => cur = b.peel_parens(),
                        ExprKind::Index(b, k) => {
                            if let ast::IndexKind::Index(Some(i)) = k {
                                self.expr(i, false);
                            }
                            cur = b.peel_parens();
                        }
                        _ => break,
                    }
                }
            }
            _ => self.expr(l, false),
        }
    }

    /// Calls whose arguments are copied: ABI encoding and decoding, hashing, events.
    fn copies(&self, callee: &'a Expr<'a>) -> bool {
        match &callee.peel_parens().kind {
            ExprKind::Member(b, _) => {
                matches!(&b.kind, ExprKind::Ident(i) if i.as_str() == "abi" && !self.user_names.contains("abi") && self.prog.global("abi"))
            }
            // A local, parameter, function or state variable of a builtin's name is not it.
            ExprKind::Ident(i) => {
                matches!(i.as_str(), "keccak256" | "sha256" | "ripemd160" | "require" | "assert")
                    && !self.user_names.contains(i.as_str())
                    && self.prog.global(i.as_str())
            }
            _ => false,
        }
    }
}

/// Memory locals that are only another name for a memory reference of the same function:
/// `T memory b = a;` with `a` a memory struct or array of type `T` (a parameter, return or
/// local of `f`), where neither `a` nor `b` is ever assigned as a whole (no `a = ..`,
/// `b = ..`, `delete a`, tuple targets, assembly) and `b` is used only as the base of a
/// member or index access (`b.f`, `b[i]`, read or written; never as a value, a call
/// receiver or argument). Both names then hold one pointer wherever `b` is in scope (`a` is
/// in scope at `b`'s declaration, so its scope encloses `b`'s), so reading or writing
/// `b.f` is reading or writing `a.f`: the executor runs `b` as `a` (see `Vc::resolve_at`)
/// and the alias analyses key it as `a`. Returns the declaration key of each such `b` mapped
/// to `a`'s. HIR mode only: by name, another variable of either name could be meant.
pub(crate) fn must_alias<'p, 'a>(
    prog: &'p Program<'a>,
    c: &'p Contract<'a>,
    f: &'p Func<'a>,
) -> FxHashMap<String, String> {
    let mut out = FxHashMap::default();
    let Some(names) = &prog.names else { return out };
    let Some(body) = &f.item.body else { return out };
    let dkey = |v: &ast::VariableDefinition<'_>| {
        v.name.map(|n| crate::hir::Names::key(n.as_str(), n.span))
    };
    let resolve = |i: &solar_parse::interface::Ident| names.resolve(i.as_str(), i.span);
    // memory references of `f` by key, with their types
    let mut mem: FxHashMap<String, Ty> = FxHashMap::default();
    let note = |v: &'a ast::VariableDefinition<'a>, mem: &mut FxHashMap<String, Ty>| {
        if v.data_location != Some(ast::DataLocation::Memory) {
            return None;
        }
        let k = dkey(v)?;
        let t = ty_of(prog, &c.lin, &v.ty);
        // structs and arrays only: bytes and strings, which `is_ref` also tracks, keep their
        // own names (`Vc::bytes_share_check`)
        if !matches!(t, Ty::Struct(_) | Ty::Arr(..)) {
            return None;
        }
        mem.insert(k.clone(), t);
        Some(k)
    };
    for v in f.item.header.parameters.iter().chain(f.item.header.returns().iter()) {
        note(v, &mut mem);
    }
    let mut stmts: Vec<&'a Stmt<'a>> = vec![];
    for s in body.stmts.iter() {
        crate::walk::all_stmts(s, &mut |s| stmts.push(s));
    }
    let mut cands = vec![];
    for s in &stmts {
        match &s.kind {
            // assembly may assign either name
            StmtKind::Assembly(_) => return out,
            StmtKind::DeclSingle(v) => {
                if let Some(k) = note(v, &mut mem)
                    && let Some(i) = v.initializer.as_deref()
                    && let ExprKind::Ident(id) = &i.peel_parens().kind
                {
                    cands.push((k, *id));
                }
            }
            _ => {}
        }
    }
    // every expression of the body and of the modifier arguments (evaluated in its scope)
    let mut exprs: Vec<&'a Expr<'a>> = vec![];
    for s in &stmts {
        crate::walk::stmt_exprs(s, &mut |e| crate::walk::sub_exprs(e, &mut |x| exprs.push(x)));
    }
    for m in f.item.header.modifiers.iter() {
        for a in m.arguments.exprs() {
            crate::walk::sub_exprs(a, &mut |x| exprs.push(x));
        }
    }
    // uses of each name, uses as the base of an access, and names assigned as a whole
    let mut uses: FxHashMap<String, usize> = FxHashMap::default();
    let mut based: FxHashMap<String, usize> = FxHashMap::default();
    let mut whole: FxHashSet<String> = FxHashSet::default();
    let ident_key = |e: &'a Expr<'a>| match &e.peel_parens().kind {
        ExprKind::Ident(i) => resolve(i),
        _ => None,
    };
    let targets = |l: &'a Expr<'a>, whole: &mut FxHashSet<String>| {
        let mut stack = vec![l];
        while let Some(t) = stack.pop() {
            match &t.peel_parens().kind {
                ExprKind::Tuple(xs) => {
                    stack.extend(xs.iter().filter_map(|x| x.as_ref().unspan().map(|x| &**x)))
                }
                ExprKind::Ident(_) => whole.extend(ident_key(t)),
                _ => {}
            }
        }
    };
    for x in &exprs {
        match &x.kind {
            ExprKind::Ident(i) => {
                if let Some(k) = resolve(i) {
                    *uses.entry(k).or_default() += 1;
                }
            }
            ExprKind::Member(b, _) | ExprKind::Index(b, _) => {
                if let Some(k) = ident_key(b) {
                    *based.entry(k).or_default() += 1;
                }
            }
            ExprKind::Assign(l, ..) => targets(l, &mut whole),
            ExprKind::Delete(y) => targets(y, &mut whole),
            ExprKind::Unary(op, y) if op.kind.has_side_effects() => targets(y, &mut whole),
            // `b.m(..)` passes `b` along
            ExprKind::Call(callee, _) => {
                let callee = match &callee.peel_parens().kind {
                    ExprKind::CallOptions(c, _) => c,
                    _ => callee,
                };
                if let ExprKind::Member(b, _) = &callee.peel_parens().kind {
                    whole.extend(ident_key(b));
                }
            }
            _ => {}
        }
    }
    for (k, id) in cands {
        let Some(src) = resolve(&id) else { continue };
        let ok = src != k
            && mem.get(&src).is_some_and(|t| Some(t) == mem.get(&k))
            && !whole.contains(&src)
            && !whole.contains(&k)
            && uses.get(&k).copied().unwrap_or(0) == based.get(&k).copied().unwrap_or(0);
        if ok {
            out.insert(k, src);
        }
    }
    // a source that is itself renamed was used as a value (its initializer here): never
    let renamed: Vec<String> = out.keys().cloned().collect();
    out.retain(|_, s| !renamed.contains(s));
    out
}
