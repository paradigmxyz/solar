//! Frontend: collect contracts, flatten inheritance and parse NatSpec specs with Solar's parser.
use crate::{
    spec::{QInfo, preprocess},
    ty::{Ty, parse_ty_text, pow2},
};
use num_bigint::BigInt;
use solar_parse::{
    Parser,
    ast::{
        self, ContractKind, ElementaryType, Expr, ExprKind, ItemFunction, ItemKind, LitKind,
        NatSpecKind, SourceUnit, Stmt, StmtKind, Type, TypeKind, yul,
    },
    interface::{
        Session, Span, Symbol,
        data_structures::map::{FxHashMap, FxHashSet},
        source_map::FileName,
        sym,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The library that holds the file-level (free) functions of every file: they are called and
/// verified as internal library functions. The name is no Solidity identifier.
pub(crate) const FREE: &str = "<free>";

pub(crate) struct Spec<'a> {
    pub expr: &'a Expr<'a>,
    pub text: String,
    pub span: Span,
}

pub(crate) struct Func<'a> {
    pub name: String,
    pub contract: String,
    pub item: &'a ItemFunction<'a>,
    pub requires: Vec<Spec<'a>>,
    pub ensures: Vec<Spec<'a>>,
    /// `@custom:succeeds_if P`: from a pre-state where P (and the requires) hold, the function
    /// returns normally.
    pub succeeds: Vec<Spec<'a>>,
    /// `@custom:modifies p1, p2`: storage paths the function may write; every other storage
    /// location (and untouched mapping keys / struct fields) is proved unchanged on normal return.
    pub modifies: Vec<Spec<'a>>,
    pub params: Vec<(String, Ty)>,
    pub rets: Vec<(String, Ty)>,
    /// `@custom:spec` / pure-or-view single-expression body: usable inside specs.
    pub spec_body: Option<&'a Expr<'a>>,
    /// `@custom:check P`: a claim enforced at runtime (`--instrument` emits it as a require at
    /// the body's start) and then used as a fact; a failure blames the claim, not the caller.
    pub checks: Vec<Spec<'a>>,
    /// `@custom:opaque` on a spec function: specs see an uninterpreted function; its body is
    /// available only through `@custom:reveal f(args)`.
    pub opaque: bool,
    /// `@custom:unbounded` on an opaque spec function: its applications are mathematical
    /// integers, not values of its return type, so a reveal always equates them with the body;
    /// code may not call it.
    pub unbounded: bool,
    pub trusted: bool,
    pub synthetic: bool,
    /// `@custom:` statement specs in the body that no statement carries (a doc comment with no
    /// statement after it in its block): never silently dropped, verifying the function fails.
    pub orphans: Vec<(Span, String)>,
    /// Reached by `@custom:use` (a lemma, or a function a lemma runs): its ensures are assumed
    /// where it is used, so it must also return normally wherever its requires hold.
    pub ghost_fn: bool,
    /// `@custom:broadcast`: a lemma whose requires ==> ensures, over all its parameters, is an
    /// axiom wherever `@custom:broadcast-use` names it (see `crate::broadcast`).
    pub broadcast: bool,
    /// `@custom:trigger e1, e2` on a broadcast lemma: one multi-pattern per tag.
    pub triggers: Vec<Vec<Spec<'a>>>,
    /// `@custom:broadcast-use L|G` on the function: lemmas and groups its VCs assume.
    pub broadcast_use: Vec<(String, Span)>,
    /// Trusted at a built-in summary (`Math.mulDiv`) rather than at specs of its own.
    pub summary: bool,
    /// `@custom:decreases e` on a recursive opaque spec function: a measure that stays `>= 0`
    /// and decreases at each recursive application, so its definition is well founded.
    pub decreases: Option<Spec<'a>>,
}

impl Func<'_> {
    pub(crate) fn has_contract(&self) -> bool {
        !self.requires.is_empty()
            || !self.ensures.is_empty()
            || !self.succeeds.is_empty()
            || !self.modifies.is_empty()
            || self.item.body.is_none()
            || self.trusted
    }
    pub(crate) fn is_static(&self) -> bool {
        use ast::StateMutability::*;
        matches!(self.item.header.state_mutability(), Pure | View)
    }
    pub(crate) fn is_entry(&self) -> bool {
        use ast::Visibility::*;
        self.item.kind.is_constructor()
            || matches!(self.item.header.visibility(), None | Some(Public) | Some(External))
                && !self.item.kind.is_modifier()
    }
}

pub(crate) struct StateVar<'a> {
    pub name: String,
    pub ty: Ty,
    pub init: Option<&'a Expr<'a>>,
    pub constant: bool,
    pub immutable: bool,
    pub ghost: bool,
    /// The `@custom:ghost T name` tag that declared it: a user ghost variable, graded ghost by the
    /// non-interference check (the model's own ghosts, such as `__balance`, stand for real state).
    pub ghost_decl: Option<Span>,
    /// EIP-1153 transient storage (`transient` variables, and the ghost `__traw` behind
    /// tload/tstore): cleared at the end of every transaction.
    pub transient: bool,
    /// Fixed storage slot for ERC-7201 / constant-slot storage structs (`$.slot := CONST`).
    /// `None` for ordinary sequential state variables.
    pub slot: Option<BigInt>,
}

pub(crate) struct Contract<'a> {
    pub name: String,
    pub kind: ContractKind,
    pub state: Vec<StateVar<'a>>,
    pub funcs: Vec<Func<'a>>,
    pub modifiers: FxHashMap<String, &'a ItemFunction<'a>>,
    pub invariants: Vec<Spec<'a>>,
    /// `@custom:lock-stable P`: entry points callable under the reentrancy lock keep P true.
    pub lock_stable: Vec<Spec<'a>>,
    /// `@custom:call-stable R`: a two-state relation (old() is the state before) that every
    /// entry point keeps from entry to exit, so every external call that may reenter keeps it.
    pub call_stable: Vec<Spec<'a>>,
    /// `@custom:frame-ghost T name`: ghosts of one call frame, which reentrant frames do not
    /// see or write, so an external call keeps them.
    pub frame_ghosts: Vec<String>,
    pub lock: Option<(String, Span)>,
    /// `@custom:reentrancy-guard` given as a boolean expression (such as a transient slot):
    /// the lock holds when it is true.
    pub lock_expr: Option<Spec<'a>>,
    /// functions replaced by an override, kept for `super` calls
    pub overridden: Vec<Func<'a>>,
    /// linearization, bases first
    pub lin: Vec<String>,
    /// `@custom:group G L1 L2 ...`: named sets of broadcast lemmas and groups.
    pub groups: Vec<Group>,
    /// `@custom:broadcast-use L|G` on the contract: assumed by every function's VCs.
    pub broadcast_use: Vec<(String, Span)>,
    /// constructors of base contracts, in linearization order (bases first)
    pub base_ctors: Vec<(String, &'a ItemFunction<'a>)>,
    /// `is B(args)` arguments given anywhere in the hierarchy
    pub base_args: FxHashMap<String, &'a ast::CallArgs<'a>>,
    /// Defined in a file the verified file imports: not verified itself, though the functions a
    /// verified contract inherits from it are, as that contract's.
    pub imported: bool,
    /// A contract in the hierarchy gives a custom storage layout (`layout at S`): the declared
    /// state variables do not start at slot 0.
    pub custom_layout: bool,
    /// Synthetic ERC-7201 / constant-slot storage variables indexed by their constant slot:
    /// `slot -> (state_var_name, struct_ty, ident_expr)`.
    pub slot_vars: FxHashMap<BigInt, (String, Ty, &'a Expr<'a>)>,
}

/// `@custom:group G L1 L2 ...` on a contract.
pub(crate) struct Group {
    pub name: String,
    pub members: Vec<String>,
    pub span: Span,
}

pub(crate) struct Program<'a> {
    pub contracts: Vec<Contract<'a>>,
    /// Declared errors and events: calling one constructs a value, never a function pointer.
    pub error_names: FxHashSet<String>,
    pub quants: Vec<QInfo>,
    /// statement span -> (tag, spec) for `@custom:invariant|decreases|assert|ghost`
    pub stmt_specs: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    /// `@custom:assert` / `@custom:assume` comments after the last statement of a block (Solar
    /// attaches them to nothing), keyed by the block's span: they run when the block ends.
    pub block_tail: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    pub enums: FxHashMap<String, usize>,
    pub enum_variants: FxHashMap<String, usize>,
    pub structs: Vec<(String, Vec<(String, Ty)>)>,
    /// Struct AST definitions keyed by canonical struct name, with optional declaring contract.
    pub struct_items: FxHashMap<String, (Option<String>, &'a ast::ItemStruct<'a>)>,
    pub udvts: FxHashMap<String, Ty>,
    /// User-defined value types over a `bytesN` (left-aligned in their ABI word).
    pub udvt_bytes: FxHashSet<String>,
    /// spans of variable-declaration statements that carry specs (--instrument keeps their scope)
    pub decl_stmts: FxHashSet<Span>,
    /// `@custom:invariant` on a struct declaration, over its field names
    pub struct_invs: FxHashMap<String, Vec<Spec<'a>>>,
    /// constants with a literal integer value (to size fixed arrays)
    pub const_sizes: FxHashMap<String, u64>,
    pub errors: Vec<(Span, String)>,
    /// Ghost code that is not erasable (see `crate::ghost`): a program with any is not verified.
    pub ghost_errors: Vec<crate::ghost::Violation>,
    /// Loop invariant candidates the abstract interpreter found, keyed by the loop statement's
    /// span; inference checks them like any other candidate (`vc::infer`).
    pub absint: FxHashMap<Span, Vec<Spec<'a>>>,
}

impl<'a> Program<'a> {
    pub(crate) fn struct_fields(&self, name: &str) -> Option<&Vec<(String, Ty)>> {
        self.structs.iter().find(|(n, _)| n == name).map(|(_, f)| f)
    }

    /// Resolves a struct name (optional `Owner.` qualifier plus bare `name`) in `scope`'s
    /// linearization, returning its canonical key in `self.structs`.
    pub(crate) fn resolve_struct(
        &self,
        scope: Option<&Contract<'a>>,
        qual: Option<&str>,
        name: &str,
    ) -> Option<&str> {
        if let Some(q) = qual {
            let qualified = format!("{q}.{name}");
            if let Some((k, _)) = self.structs.iter().find(|(n, _)| n == &qualified) {
                return Some(k.as_str());
            }
        } else if let Some(c) = scope {
            for s in c.lin.iter().rev() {
                let qualified = format!("{s}.{name}");
                if let Some((k, _)) = self.structs.iter().find(|(n, _)| n == &qualified) {
                    return Some(k.as_str());
                }
            }
        }
        self.structs.iter().find(|(n, _)| n == name).map(|(k, _)| k.as_str())
    }

    /// Resolves an enum name (optional `Owner.` qualifier plus bare `name`) in `scope`'s
    /// linearization, returning `(canonical_key, variant_count)`.
    pub(crate) fn resolve_enum(
        &self,
        scope: Option<&Contract<'a>>,
        qual: Option<&str>,
        name: &str,
    ) -> Option<(&str, usize)> {
        if let Some(q) = qual {
            let qualified = format!("{q}.{name}");
            if let Some((k, &v)) = self.enums.get_key_value(&qualified) {
                return Some((k.as_str(), v));
            }
        } else if let Some(c) = scope {
            for s in c.lin.iter().rev() {
                let qualified = format!("{s}.{name}");
                if let Some((k, &v)) = self.enums.get_key_value(&qualified) {
                    return Some((k.as_str(), v));
                }
            }
        }
        self.enums.get_key_value(name).map(|(k, &v)| (k.as_str(), v))
    }

    /// Resolves a user-defined value type (optional `Owner.` qualifier plus bare `name`) in
    /// `scope`'s linearization, returning `(canonical_key, underlying_ty)`.
    pub(crate) fn resolve_udvt(
        &self,
        scope: Option<&Contract<'a>>,
        qual: Option<&str>,
        name: &str,
    ) -> Option<(&str, &Ty)> {
        if let Some(q) = qual {
            let qualified = format!("{q}.{name}");
            if let Some((k, v)) = self.udvts.get_key_value(&qualified) {
                return Some((k.as_str(), v));
            }
        } else if let Some(c) = scope {
            for s in c.lin.iter().rev() {
                let qualified = format!("{s}.{name}");
                if let Some((k, v)) = self.udvts.get_key_value(&qualified) {
                    return Some((k.as_str(), v));
                }
            }
        }
        self.udvts.get_key_value(name).map(|(k, v)| (k.as_str(), v))
    }
    /// A library function callable as `x.f(args)` (`using L for T`), with `nargs` explicit args.
    /// Every library function callable as `x.f(args)`: overloads (such as OpenZeppelin
    /// TransientSlot's `tload` per slot type) are told apart by the caller.
    pub(crate) fn using_fns(&self, f: &str, nargs: usize) -> Vec<(&Contract<'a>, &Func<'a>)> {
        self.contracts
            .iter()
            .filter(|c| c.kind == ContractKind::Library && c.name != FREE)
            .flat_map(|c| {
                c.funcs
                    .iter()
                    .filter(move |g| g.name == f && g.params.len() == nargs + 1)
                    .map(move |g| (c, g))
            })
            .collect()
    }
    pub(crate) fn using_fn(&self, f: &str, nargs: usize) -> Option<(&Contract<'a>, &Func<'a>)> {
        self.contracts
            .iter()
            .filter(|c| c.kind == ContractKind::Library && c.name != FREE)
            .find_map(|c| {
                c.funcs.iter().find(|g| g.name == f && g.params.len() == nargs + 1).map(|g| (c, g))
            })
    }
    pub(crate) fn contract(&self, name: &str) -> Option<&Contract<'a>> {
        self.contracts.iter().find(|c| c.name == name)
    }
}

struct Builder<'s, 'a> {
    sess: &'s Session,
    arena: &'a ast::Arena,
    quants: Vec<QInfo>,
    errors: Vec<(Span, String)>,
    error_names: FxHashSet<String>,
    enums: FxHashMap<String, usize>,
    enum_variants: FxHashMap<String, usize>,
    udvts: FxHashMap<String, (Option<String>, &'a Type<'a>)>,
    struct_items: Vec<(String, Option<String>, &'a ast::ItemStruct<'a>)>,
    struct_docs: Vec<(String, &'a ast::DocComments<'a>)>,
    cur_scopes: Vec<String>,
    decl_stmts: FxHashSet<Span>,
    contract_names: Vec<String>,
    stmt_specs: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    block_tail: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    absint: FxHashMap<Span, Vec<Spec<'a>>>,
    const_sizes: FxHashMap<String, u64>,
    /// Spans of the doc comments some statement carries.
    seen_docs: Vec<Span>,
}

pub(crate) fn custom_tags(docs: &ast::DocComments<'_>) -> Vec<(String, String, Span)> {
    let mut v = vec![];
    for d in docs.iter() {
        for it in d.natspec.iter() {
            if let NatSpecKind::Custom { name } = it.kind {
                let content: String = it
                    .content()
                    .lines()
                    .map(|l| l.trim().trim_start_matches('*').trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                v.push((name.as_str().to_string(), content.trim().to_string(), it.span));
            }
        }
    }
    v
}

impl<'s, 'a> Builder<'s, 'a> {
    fn parse_spec(&mut self, text: &str, span: Span) -> Option<Spec<'a>> {
        let pre = match preprocess(text, &mut self.quants) {
            Ok(p) => p,
            Err(e) => {
                self.errors.push((span, format!("bad spec `{text}`: {e}")));
                return None;
            }
        };
        // The source map returns the file it already has for a name, so a spec's name must be
        // unique across every program the session builds, not only this one: reusing `spec#1`
        // for a second input file would parse the first file's spec in its place.
        let n = SPECS.fetch_add(1, Ordering::Relaxed) + 1;
        let mut p = Parser::from_source_code(
            self.sess,
            self.arena,
            FileName::Custom(format!("spec#{n}")),
            pre,
        )
        .ok()?;
        match p.parse_expr() {
            Ok(_) if p.token.kind != solar_parse::token::TokenKind::Eof => {
                // never check a prefix of what was written: `a == b c` must not verify as `a == b`
                self.errors.push((
                    span,
                    format!("could not parse spec `{text}`: unexpected text after the expression"),
                ));
                None
            }
            Ok(e) => Some(Spec { expr: e, text: text.to_string(), span }),
            Err(d) => {
                d.emit();
                self.errors.push((span, format!("could not parse spec `{text}`")));
                None
            }
        }
    }

    pub(crate) fn ty(&mut self, t: &'a Type<'a>) -> Ty {
        match &t.kind {
            TypeKind::Elementary(e) => match e {
                ElementaryType::Bool => Ty::Bool,
                ElementaryType::Address(_) => Ty::Addr,
                ElementaryType::UInt(n) => Ty::Uint(n.bits()),
                ElementaryType::Int(n) => Ty::Int(n.bits()),
                ElementaryType::FixedBytes(n) => Ty::Bytes(n.bytes() as u16 * 8),
                ElementaryType::String | ElementaryType::Bytes => Ty::Opaque,
            },
            TypeKind::Mapping(m) => Ty::Map(Box::new(self.ty(&m.key)), Box::new(self.ty(&m.value))),
            TypeKind::Array(a) => Ty::Arr(
                Box::new(self.ty(&a.element)),
                a.size.as_deref().and_then(|e| array_size(&self.const_sizes, e)),
            ),
            TypeKind::Function(f) if f.visibility() != Some(ast::Visibility::External) => {
                let params = f.parameters.iter().map(|v| self.ty(&v.ty)).collect();
                let rets = f.returns().iter().map(|v| self.ty(&v.ty)).collect();
                Ty::Fn(Box::new((params, rets)))
            }
            TypeKind::Function(_) => Ty::Opaque,
            TypeKind::Custom(p) => {
                let segs: Vec<&str> = p.segments().iter().map(|s| s.as_str()).collect();
                let (qual, n) = match segs.as_slice() {
                    [.., q, n] => (Some(*q), *n),
                    [n] => (None, *n),
                    [] => (None, ""),
                };
                // Try scoped names first (qualified `Owner.Name`, or enclosing contracts in
                // derived-to-base order), then fall back to bare names.
                let mut candidates: Vec<String> = vec![];
                if let Some(q) = qual {
                    candidates.push(format!("{q}.{n}"));
                } else {
                    for s in &self.cur_scopes {
                        candidates.push(format!("{s}.{n}"));
                    }
                }
                for key in &candidates {
                    if let Some(k) = self.enums.get(key) {
                        return Ty::Enum(key.clone(), *k);
                    }
                    if self.struct_items.iter().any(|(cn, _, _)| cn == key) {
                        return Ty::Struct(key.clone());
                    }
                    if let Some((owner, u)) = self.udvts.get(key).cloned() {
                        let saved =
                            std::mem::replace(&mut self.cur_scopes, owner.into_iter().collect());
                        let res = self.ty(u);
                        self.cur_scopes = saved;
                        return res;
                    }
                }
                let n = n.to_string();
                if let Some(k) = self.enums.get(&n) {
                    Ty::Enum(n, *k)
                } else if qual.is_none() && self.contract_names.contains(&n) {
                    Ty::Contract(n)
                } else if self.struct_items.iter().any(|(cn, _, _)| cn == &n) {
                    Ty::Struct(n)
                } else if let Some((owner, u)) = self.udvts.get(&n).cloned() {
                    let saved =
                        std::mem::replace(&mut self.cur_scopes, owner.into_iter().collect());
                    let res = self.ty(u);
                    self.cur_scopes = saved;
                    res
                } else {
                    self.errors.push((
                        t.span,
                        format!("unsupported type `{n}` (structs are not supported yet)"),
                    ));
                    Ty::Opaque
                }
            }
        }
    }

    /// `@custom:` doc comments inside `body` that no statement carries.
    fn orphan_specs(&self, body: Span) -> Vec<(Span, String)> {
        let Ok(text) = self.sess.source_map().span_to_snippet(body) else {
            return vec![];
        };
        let lo = body.lo();
        let mut out = vec![];
        let mut pos = 0usize;
        while let Some(i) = text[pos..].find("@custom:") {
            let at = pos + i;
            pos = at + 8;
            // only inside a doc comment: a `///` line, or a `/** */` block
            let line_start = text[..at].rfind('\n').map(|k| k + 1).unwrap_or(0);
            let line = &text[line_start..at];
            let in_line_doc = line.trim_start().starts_with("///");
            let in_block_doc = match (text[..at].rfind("/**"), text[..at].rfind("*/")) {
                (Some(o), Some(c)) => o > c,
                (Some(_), None) => true,
                _ => false,
            };
            if !in_line_doc && !in_block_doc {
                continue;
            }
            let abs = lo + solar_parse::interface::BytePos(at as u32);
            if self.seen_docs.iter().any(|d| d.lo() <= abs && abs < d.hi()) {
                continue;
            }
            let end = text[at..].find('\n').map(|k| at + k).unwrap_or(text.len());
            let sp = Span::new(abs, lo + solar_parse::interface::BytePos(end as u32));
            out.push((sp, text[at..end].trim().to_string()));
        }
        out
    }

    /// Attaches the orphan specs of `body` that end a block (`@custom:assert` / `assume` after
    /// its last statement) to that block; returns the rest, which are errors.
    fn attach_tails(&mut self, body: &'a ast::Block<'a>) -> Vec<(Span, String)> {
        let orphans = self.orphan_specs(body.span);
        if orphans.is_empty() {
            return orphans;
        }
        let mut blocks: Vec<&'a ast::Block<'a>> = vec![body];
        for st in body.stmts.iter() {
            crate::walk::all_stmts(st, &mut |x| match &x.kind {
                StmtKind::Block(b) | StmtKind::UncheckedBlock(b) => blocks.push(b),
                StmtKind::Try(t) => t.clauses.iter().for_each(|c| blocks.push(&c.block)),
                _ => {}
            });
        }
        let mut rest = vec![];
        for (sp, text) in orphans {
            let p = sp.lo();
            let inner = blocks
                .iter()
                .filter(|b| b.span.lo() <= p && p < b.span.hi())
                .min_by_key(|b| b.span.hi().0 - b.span.lo().0);
            let tail = inner.filter(|b| b.stmts.last().is_none_or(|l| l.span.hi() <= p));
            let body_txt = text.trim_start_matches("@custom:");
            let (tag, content) = body_txt.split_once(char::is_whitespace).unwrap_or((body_txt, ""));
            match tail {
                Some(b) if tag == "assert" || tag == "assume" || tag == "ghost" => {
                    if let Some(spec) = self.parse_spec(content.trim(), sp) {
                        self.block_tail.entry(b.span).or_default().push((tag.to_string(), spec));
                    }
                }
                _ => rest.push((sp, text)),
            }
        }
        rest
    }

    fn walk_stmt_docs(&mut self, s: &'a Stmt<'a>) {
        for d in s.docs.iter() {
            self.seen_docs.push(d.span);
        }
        let tags = custom_tags(&s.docs);
        let mut v = vec![];
        for (tag, content, span) in tags {
            if tag == "broadcast-use" {
                // Names, one spec each, resolved by the verifier.
                for (n, _) in self.names(&content, span) {
                    v.extend(self.parse_spec(&n, span).map(|sp| (tag.clone(), sp)));
                }
                continue;
            }
            if ["invariant", "decreases", "assert", "ghost", "assume", "check", "use", "reveal"]
                .contains(&tag.as_str())
            {
                if tag == "check" && !executable(&content) {
                    self.errors.push((span, format!("@custom:check must be executable Solidity (no old(), quantifiers, ==> or <==>): it becomes a require: `{content}`")));
                    continue;
                }
                if let Some(sp) = self.parse_spec(&content, span) {
                    v.push((tag, sp));
                }
            }
        }
        if !v.is_empty() {
            if matches!(s.kind, StmtKind::DeclSingle(_) | StmtKind::DeclMulti(..)) {
                self.decl_stmts.insert(s.span);
            }
            self.stmt_specs.insert(s.span, v);
        }
        crate::walk::sub_stmts(s, &mut |c| self.walk_stmt_docs(c));
    }

    fn func(&mut self, cname: &str, item: &'a ast::Item<'a>, f: &'a ItemFunction<'a>) -> Func<'a> {
        let mut requires = vec![];
        let mut ensures = vec![];
        let mut succeeds = vec![];
        let mut modifies = vec![];
        let mut trusted = false;
        let mut is_spec = false;
        let mut checks = vec![];
        let mut opaque = false;
        let mut unbounded = false;
        let mut broadcast = false;
        let mut triggers = vec![];
        let mut broadcast_use = vec![];
        let mut summary = false;
        let mut decreases = None;
        for (tag, content, span) in custom_tags(&item.docs) {
            match tag.as_str() {
                "decreases" => decreases = self.parse_spec(&content, span),
                "broadcast" => broadcast = true,
                "trigger" => {
                    let terms: Vec<Spec<'a>> = crate::spec::split_top(&content, ",")
                        .into_iter()
                        .filter_map(|t| self.parse_spec(t.trim(), span))
                        .collect();
                    if terms.is_empty() {
                        self.errors.push((span, "@custom:trigger needs a term".into()));
                    } else {
                        triggers.push(terms);
                    }
                }
                "broadcast-use" => broadcast_use.extend(self.names(&content, span)),
                "requires" => requires.extend(self.parse_spec(&content, span)),
                "ensures" => ensures.extend(self.parse_spec(&content, span)),
                "succeeds_if" | "succeeds-if" => succeeds.extend(self.parse_spec(&content, span)),
                "modifies" => {
                    let terms: Vec<Spec<'a>> = crate::spec::split_top(&content, ",")
                        .into_iter()
                        .filter_map(|t| {
                            let t = t.trim();
                            (!t.is_empty()).then(|| self.parse_spec(t, span)).flatten()
                        })
                        .collect();
                    if terms.is_empty() {
                        self.errors.push((span, "@custom:modifies needs a storage path".into()));
                    } else {
                        modifies.extend(terms);
                    }
                }
                "trusted" | "external_body" => trusted = true,
                "check" => {
                    if executable(&content) {
                        checks.extend(self.parse_spec(&content, span))
                    } else {
                        self.errors.push((span, format!("@custom:check must be executable Solidity (no old(), quantifiers, ==> or <==>): it becomes a require: `{content}`")));
                    }
                }
                "opaque" => opaque = true,
                "unbounded" => unbounded = true,
                "spec" => is_spec = true,
                _ => {}
            }
        }
        if let Some((spec, live)) = builtin_summary(cname, f) {
            // a library whose behavior is documented but whose 512-bit assembly is out of reach:
            // trusted at that documented contract (listed in the README's trusted assumptions)
            trusted = true;
            summary = true;
            ensures.extend(self.parse_spec(spec, item.span));
            succeeds.extend(self.parse_spec(live, item.span));
        }
        let params = f
            .header
            .parameters
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    p.name.map(|n| n.as_str().to_string()).unwrap_or(format!("__arg{i}")),
                    self.ty(&p.ty),
                )
            })
            .collect();
        let rets = f
            .header
            .returns()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    p.name.map(|n| n.as_str().to_string()).unwrap_or(format!("__ret{i}")),
                    self.ty(&p.ty),
                )
            })
            .collect();
        let mut spec_body = None;
        let mut orphans = vec![];
        if let Some(b) = &f.body {
            for s in b.stmts.iter() {
                self.walk_stmt_docs(s);
            }
            orphans = self.attach_tails(b);
            // `--infer-absint`: the abstract interpreter's facts become inference candidates, which
            // `crate::vc::infer` checks like any other.
            if crate::absint::enabled() {
                let pre: Vec<&'a Expr<'a>> = requires.iter().map(|r: &Spec<'a>| r.expr).collect();
                let post: Vec<&str> = ensures.iter().map(|e: &Spec<'a>| e.text.as_str()).collect();
                let mut loops: Vec<_> =
                    crate::absint::infer_function(f, &pre, &post).into_iter().collect();
                loops.sort_by_key(|(sp, _)| sp.lo());
                for (sp, texts) in loops {
                    if std::env::var_os("SOLAR_VERIFY_DEBUG").is_some() {
                        let at = self.sess.source_map().span_to_snippet(sp).unwrap_or_default();
                        let head = at.lines().next().unwrap_or_default();
                        eprintln!("absint: {cname}: loop {head:?}: {texts:#?}");
                    }
                    let specs: Vec<Spec<'a>> =
                        texts.iter().filter_map(|t| self.parse_spec(t, sp)).collect();
                    self.absint.insert(sp, specs);
                }
            }
            use ast::StateMutability::*;
            if (is_spec || matches!(f.header.state_mutability(), Pure | View))
                && let [s] = &b.stmts[..]
                && let StmtKind::Return(Some(e)) = &s.kind
            {
                spec_body = Some(&**e);
            }
        }
        let name = match f.kind {
            ast::FunctionKind::Constructor => "constructor".to_string(),
            ast::FunctionKind::Fallback => "fallback".to_string(),
            ast::FunctionKind::Receive => "receive".to_string(),
            _ => f.header.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
        };
        Func {
            name,
            contract: cname.to_string(),
            item: f,
            requires,
            ensures,
            succeeds,
            modifies,
            params,
            rets,
            spec_body,
            checks,
            opaque,
            unbounded,
            trusted,
            synthetic: false,
            orphans,
            ghost_fn: false,
            broadcast,
            triggers,
            broadcast_use,
            summary,
            decreases,
        }
    }

    /// The lemma and group names of a `@custom:broadcast-use` or `@custom:group` tag: `L` or
    /// `C.L`, separated by spaces or commas.
    fn names(&mut self, content: &str, span: Span) -> Vec<(String, Span)> {
        let mut out = vec![];
        for n in content.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty()) {
            let ident = |p: &str| {
                p.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
                    && p.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
            };
            let parts: Vec<&str> = n.split('.').collect();
            if parts.len() > 2 || !parts.iter().all(|p| ident(p)) {
                self.errors.push((
                    span,
                    format!("`{n}` is not a lemma or group name (`L` or `Contract.L`)"),
                ));
                continue;
            }
            out.push((n.to_string(), span));
        }
        if out.is_empty() {
            self.errors.push((span, "a lemma or group name is missing".into()));
        }
        out
    }
}

/// The program of the verified file, the last of `units`, and of the files it imports, which come
/// before it.
/// The built-in per-frame call ghosts:
/// - `__calls`, `__staticcalls`, `__delegatecalls`, `__valuecalls`, `__callcodes`:
///   `mapping(address => uint256)` per-callee opcode call counts (CALLs, STATICCALLs,
///   DELEGATECALLs, nonzero-value CALLs/CALLCODEs, CALLCODEs).
/// - `__value_sent`: `mapping(address => uint256)` cumulative wei transferred out of this frame
///   per recipient on succeeding value-bearing calls and creations.
/// - `__selector_calls`: `mapping(address => mapping(bytes4 => uint256))` per-(callee, 4-byte
///   selector) call counts for calls carrying at least 4 bytes of calldata.
pub(crate) const CALL_GHOSTS: [&str; 7] = [
    "__calls",
    "__staticcalls",
    "__delegatecalls",
    "__valuecalls",
    "__callcodes",
    "__value_sent",
    "__selector_calls",
];

pub(crate) fn build<'a>(
    sess: &Session,
    arena: &'a ast::Arena,
    units: &[&'a SourceUnit<'a>],
) -> Program<'a> {
    let mut b = Builder {
        sess,
        arena,
        quants: vec![],
        errors: vec![],
        enums: FxHashMap::default(),
        enum_variants: FxHashMap::default(),
        udvts: FxHashMap::default(),
        struct_items: vec![],
        struct_docs: vec![],
        cur_scopes: vec![],
        decl_stmts: Default::default(),
        contract_names: vec![],
        stmt_specs: FxHashMap::default(),
        absint: FxHashMap::default(),
        block_tail: FxHashMap::default(),
        const_sizes: FxHashMap::default(),
        seen_docs: vec![],
        error_names: FxHashSet::default(),
    };
    let mut items: FxHashMap<String, (&'a ast::Item<'a>, &'a ast::ItemContract<'a>)> =
        FxHashMap::default();
    // file-level constants, visible in every contract
    let mut file_consts: Vec<(String, &'a ast::VariableDefinition<'a>)> = vec![];
    // inline assembly anywhere in a library (inlined into contracts that call it)
    let mut lib_asm = false;
    let mut order = vec![];
    let mut imported = FxHashSet::default();
    // file-level functions, and whether each comes from an imported file
    let mut free_fns: Vec<(&'a ast::Item<'a>, &'a ItemFunction<'a>, bool)> = vec![];
    // Count bare type name definitions so nested types whose bare name collides across containers
    // (such as `StorageSlot.AddressSlot` vs `TransientSlot.AddressSlot`, or `SetA.Set` vs
    // `SetB.Set`) get a qualified canonical key `Owner.Name`, while unique names stay bare.
    let mut bare_type_counts: FxHashMap<String, usize> = FxHashMap::default();
    for unit in units {
        for it in unit.items.iter() {
            match &it.kind {
                ItemKind::Contract(c) => {
                    *bare_type_counts.entry(c.name.as_str().to_string()).or_default() += 1;
                    for sub in c.body.iter() {
                        match &sub.kind {
                            ItemKind::Enum(e) => {
                                *bare_type_counts
                                    .entry(e.name.as_str().to_string())
                                    .or_default() += 1;
                            }
                            ItemKind::Udvt(u) => {
                                *bare_type_counts
                                    .entry(u.name.as_str().to_string())
                                    .or_default() += 1;
                            }
                            ItemKind::Struct(st) => {
                                *bare_type_counts
                                    .entry(st.name.as_str().to_string())
                                    .or_default() += 1;
                            }
                            _ => {}
                        }
                    }
                }
                ItemKind::Enum(e) => {
                    *bare_type_counts.entry(e.name.as_str().to_string()).or_default() += 1;
                }
                ItemKind::Udvt(u) => {
                    *bare_type_counts.entry(u.name.as_str().to_string()).or_default() += 1;
                }
                ItemKind::Struct(st) => {
                    *bare_type_counts.entry(st.name.as_str().to_string()).or_default() += 1;
                }
                _ => {}
            }
        }
    }
    let canon_name = |owner: Option<&str>, name: &str| -> String {
        if let Some(o) = owner
            && bare_type_counts.get(name).copied().unwrap_or(0) > 1
        {
            format!("{o}.{name}")
        } else {
            name.to_string()
        }
    };
    let collect_names =
        |b: &mut Builder<'_, 'a>, owner: Option<&str>, it: &'a ast::Item<'a>| match &it.kind {
            ItemKind::Error(e) => {
                b.error_names.insert(e.name.as_str().to_string());
            }
            ItemKind::Event(e) => {
                b.error_names.insert(e.name.as_str().to_string());
            }
            ItemKind::Enum(e) => {
                let cn = canon_name(owner, e.name.as_str());
                b.enums.insert(cn.clone(), e.variants.len());
                for (i, v) in e.variants.iter().enumerate() {
                    b.enum_variants.insert(format!("{cn}.{}", v.name.as_str()), i);
                }
            }
            ItemKind::Udvt(u) => {
                let cn = canon_name(owner, u.name.as_str());
                b.udvts.insert(cn, (owner.map(str::to_string), &u.ty));
            }
            ItemKind::Struct(st) => {
                let cn = canon_name(owner, st.name.as_str());
                b.struct_items.push((cn.clone(), owner.map(str::to_string), st));
                b.struct_docs.push((cn, &it.docs));
            }
            ItemKind::Variable(v) => {
                if let (Some(n), Some(init)) = (v.name, v.initializer.as_deref())
                    && let Some(k) = array_size(&b.const_sizes, init)
                {
                    b.const_sizes.insert(n.as_str().to_string(), k);
                }
            }
            _ => {}
        };
    let last = units.len().saturating_sub(1);
    let items_of = units
        .iter()
        .enumerate()
        .flat_map(|(index, unit)| unit.items.iter().map(move |item| (item, index != last)));
    for (it, from_import) in items_of {
        collect_names(&mut b, None, it);
        if let ItemKind::Function(f) = &it.kind {
            free_fns.push((it, f, from_import));
            for st in f.body.iter().flat_map(|b| b.stmts.iter()) {
                crate::walk::all_stmts(st, &mut |x| {
                    lib_asm |= matches!(x.kind, StmtKind::Assembly(_))
                });
            }
        }
        if let ItemKind::Variable(v) = &it.kind
            && let Some(n) = v.name
            // a constant two files repeat alike (the loader checked they read alike)
            && !file_consts.iter().any(|(m, _)| m == n.as_str())
        {
            file_consts.push((n.as_str().to_string(), v));
        }
        if let ItemKind::Contract(c) = &it.kind
            && c.kind == ContractKind::Library
        {
            for sub in c.body.iter() {
                if let ItemKind::Function(f) = &sub.kind {
                    for st in f.body.iter().flat_map(|b| b.stmts.iter()) {
                        crate::walk::all_stmts(st, &mut |x| {
                            lib_asm |= matches!(x.kind, StmtKind::Assembly(_))
                        });
                    }
                }
            }
        }
        if let ItemKind::Contract(c) = &it.kind {
            let n = c.name.as_str().to_string();
            if !items.contains_key(&n) {
                b.contract_names.push(n.clone());
                items.insert(n.clone(), (it, c));
                if from_import {
                    imported.insert(n.clone());
                }
                order.push(n.clone());
            }
            for sub in c.body.iter() {
                collect_names(&mut b, Some(&n), sub);
            }
        }
    }
    // Precompute contract linearizations (bases first) so scoped type resolution in struct fields,
    // UDVTs, and contract members can search enclosing bases derived-first.
    fn dfs_lin<'a>(
        n: &str,
        items: &FxHashMap<String, (&'a ast::Item<'a>, &'a ast::ItemContract<'a>)>,
        lin: &mut Vec<String>,
    ) {
        if lin.iter().any(|x| x == n) {
            return;
        }
        if let Some((_, c)) = items.get(n) {
            for base in c.bases.iter() {
                dfs_lin(base.name.last().as_str(), items, lin);
            }
            lin.push(n.to_string());
        }
    }
    let mut lins: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for name in &order {
        let mut lin = vec![];
        dfs_lin(name, &items, &mut lin);
        lins.insert(name.clone(), lin);
    }
    let mut structs = vec![];
    let mut struct_items_map = FxHashMap::default();
    for (cn, owner, st) in b.struct_items.clone() {
        struct_items_map.insert(cn.clone(), (owner.clone(), st));
        b.cur_scopes = owner
            .as_deref()
            .and_then(|o| lins.get(o))
            .map(|l| l.iter().rev().cloned().collect())
            .unwrap_or_default();
        let fields = st
            .fields
            .iter()
            .map(|f| (f.name.map(|n| n.as_str().to_string()).unwrap_or_default(), b.ty(&f.ty)))
            .collect();
        structs.push((cn, fields));
    }
    let mut struct_invs: FxHashMap<String, Vec<Spec<'a>>> = FxHashMap::default();
    for (n, docs) in b.struct_docs.clone() {
        for (tag, content, span) in custom_tags(docs) {
            if tag == "invariant"
                && let Some(sp) = b.parse_spec(&content, span)
            {
                struct_invs.entry(n.clone()).or_default().push(sp);
            }
        }
    }
    let mut udvts = FxHashMap::default();
    let mut udvt_bytes = FxHashSet::default();
    for (n, (owner, t)) in b.udvts.clone() {
        b.cur_scopes = owner
            .as_deref()
            .and_then(|o| lins.get(o))
            .map(|l| l.iter().rev().cloned().collect())
            .unwrap_or_default();
        if matches!(t.kind, TypeKind::Elementary(ElementaryType::FixedBytes(_))) {
            udvt_bytes.insert(n.clone());
        }
        udvts.insert(n, b.ty(t));
    }
    b.cur_scopes.clear();
    let mut contracts = vec![];
    for name in &order {
        let lin = lins[name].clone();
        let (_, own) = items[name];
        let mut con = Contract {
            name: name.clone(),
            kind: own.kind,
            state: vec![],
            funcs: vec![],
            modifiers: FxHashMap::default(),
            invariants: vec![],
            lock_stable: vec![],
            call_stable: vec![],
            frame_ghosts: vec![],
            lock: None,
            lock_expr: None,
            groups: vec![],
            broadcast_use: vec![],
            overridden: vec![],
            lin: lin.clone(),
            base_ctors: vec![],
            imported: imported.contains(name),
            base_args: FxHashMap::default(),
            custom_layout: lin.iter().any(|cn| items[cn].1.layout.is_some()),
            slot_vars: FxHashMap::default(),
        };
        let mut has_asm = false;
        // whether the contract's code creates contracts (`new C`; assembly may too)
        let mut creates = false;
        for cn in &lin {
            for sub in items[cn].1.body.iter() {
                if let ItemKind::Function(f) = &sub.kind {
                    for st in f.body.iter().flat_map(|b| b.stmts.iter()) {
                        crate::walk::all_stmts(st, &mut |x| {
                            has_asm |= matches!(x.kind, StmtKind::Assembly(_));
                            crate::walk::stmt_exprs(x, &mut |e| {
                                crate::walk::sub_exprs(e, &mut |e| {
                                    creates |= matches!(e.kind, ast::ExprKind::New(_))
                                })
                            });
                        });
                    }
                }
            }
        }
        for cn in &lin {
            b.cur_scopes = lins[cn].iter().rev().cloned().collect();
            let (item, c) = items[cn];
            for (tag, content, span) in custom_tags(&item.docs) {
                match tag.as_str() {
                    "invariant" => con.invariants.extend(b.parse_spec(&content, span)),
                    "broadcast-use" => con.broadcast_use.extend(b.names(&content, span)),
                    "group" => {
                        let mut names = b.names(&content, span).into_iter().map(|(n, _)| n);
                        match names.next() {
                            Some(name) if !name.contains('.') => {
                                con.groups.push(Group { name, members: names.collect(), span })
                            }
                            _ => b.errors.push((
                                span,
                                "@custom:group needs a name, then its lemmas and groups".into(),
                            )),
                        }
                    }
                    "lock-stable" | "lock_stable" => {
                        con.lock_stable.extend(b.parse_spec(&content, span))
                    }
                    "call-stable" | "call_stable" => {
                        // only this contract's own state: other accounts move ETH balances and
                        // code, and each frame has its own msg
                        let words: Vec<&str> =
                            content.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
                        let outside = ["msg", "balance", "__balance", "__code_epoch", "gasleft"];
                        if let Some(w) = outside.iter().find(|w| words.contains(w)) {
                            b.errors.push((
                                span,
                                format!("@custom:call-stable may name only the contract's own state, not `{w}`"),
                            ));
                        } else {
                            con.call_stable.extend(b.parse_spec(&content, span))
                        }
                    }
                    "reentrancy-guard" | "reentrancy_guard" => {
                        let t = content.trim().to_string();
                        let simple =
                            !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_');
                        con.lock_expr = if simple { None } else { b.parse_spec(&t, span) };
                        con.lock = Some((t, span))
                    }
                    "ghost" | "frame-ghost" | "frame_ghost" => {
                        let content = content.trim().trim_end_matches(';');
                        if tag != "ghost"
                            && let Some((_, n)) = content.rsplit_once(char::is_whitespace)
                        {
                            con.frame_ghosts.push(n.to_string());
                        }
                        match content
                            .rsplit_once(char::is_whitespace)
                            .and_then(|(t, n)| Some((parse_ty_text(t)?, n)))
                        {
                            Some((ty, n)) => con.state.push(StateVar {
                                name: n.to_string(),
                                ty,
                                init: None,
                                constant: false,
                                immutable: false,
                                ghost: true,
                                ghost_decl: Some(span),
                                transient: false,
                                slot: None,
                            }),
                            None => {
                                b.errors.push((span, format!("bad ghost declaration `{content}`")))
                            }
                        }
                    }
                    _ => {}
                }
            }
            for base in c.bases.iter() {
                if !base.arguments.is_empty() {
                    con.base_args.insert(base.name.last().as_str().to_string(), &base.arguments);
                }
            }
            for sub in c.body.iter() {
                match &sub.kind {
                    ItemKind::Variable(v) => {
                        let ty = b.ty(&v.ty);
                        con.state.push(StateVar {
                            name: v.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                            ty,
                            init: v.initializer.as_deref(),
                            constant: v.mutability == Some(ast::VarMut::Constant),
                            immutable: v.mutability == Some(ast::VarMut::Immutable),
                            ghost: false,
                            ghost_decl: None,
                            transient: v.data_location == Some(ast::DataLocation::Transient),
                            slot: None,
                        });
                    }
                    ItemKind::Function(f) if f.kind.is_modifier() => {
                        if let Some(b2) = &f.body {
                            for s in b2.stmts.iter() {
                                b.walk_stmt_docs(s);
                            }
                            for (sp, t) in b.attach_tails(b2) {
                                b.errors.push((sp, format!("spec comment `{t}` is attached to no statement: only @custom:assert, @custom:assume and @custom:ghost may end a block; put a statement after it")));
                            }
                        }
                        con.modifiers.insert(
                            f.header.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                            f,
                        );
                    }
                    ItemKind::Function(f) => {
                        let func = b.func(cn, sub, f);
                        if let Some(i) = con.funcs.iter().position(|g| {
                            // an override comes from a base contract; one contract's own
                            // overloads (TransientSlot's tload per slot type) all stay, even
                            // when their parameter types erase to the same Ty
                            g.name == func.name
                                && g.contract != func.contract
                                && g.params
                                    .iter()
                                    .map(|p| &p.1)
                                    .eq(func.params.iter().map(|p| &p.1))
                                && func.name != "constructor"
                        }) {
                            let old = std::mem::replace(&mut con.funcs[i], func);
                            con.overridden.push(old);
                        } else if func.name == "constructor" && cn != name {
                            con.base_ctors.push((cn.clone(), f));
                        } else {
                            con.funcs.push(func);
                        }
                    }
                    _ => {}
                }
            }
        }
        b.cur_scopes.clear();
        for (n, v) in &file_consts {
            if v.mutability == Some(ast::VarMut::Constant) {
                let ty = b.ty(&v.ty);
                con.state.push(StateVar {
                    name: n.clone(),
                    ty,
                    init: v.initializer.as_deref(),
                    constant: true,
                    immutable: false,
                    ghost: false,
                    ghost_decl: None,
                    transient: false,
                    slot: None,
                });
            }
        }
        if (con.kind == ContractKind::Contract || con.kind == ContractKind::AbstractContract)
            && (has_asm || lib_asm)
        {
            // transient storage (tload/tstore): arbitrary when a call starts (it may reenter
            // mid-transaction), kept within it, havocked at external calls like storage
            con.state.push(StateVar {
                name: "__traw".into(),
                ty: Ty::Map(Box::new(Ty::Uint(256)), Box::new(Ty::Uint(256))),
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: true,
                slot: None,
            });
            // raw storage slots that inline assembly reaches with sload/sstore (assumed disjoint
            // from the declared state variables)
            con.state.push(StateVar {
                name: "__raw".into(),
                ty: Ty::Map(Box::new(Ty::Uint(256)), Box::new(Ty::Uint(256))),
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: false,
                slot: None,
            });
        }
        // Built-in per-frame call ghosts, declared individually where the contract's source
        // (or any base in its linearization) names one.
        for k in CALL_GHOSTS {
            let named = lin.iter().any(|cn| {
                b.sess.source_map().span_to_snippet(items[cn].0.span).is_ok_and(|t| t.contains(k))
            });
            if !named || con.state.iter().any(|s| s.name == k) {
                continue;
            }
            let ty = if k == "__selector_calls" {
                Ty::Map(
                    Box::new(Ty::Addr),
                    Box::new(Ty::Map(Box::new(Ty::Bytes(32)), Box::new(Ty::Uint(256)))),
                )
            } else {
                Ty::Map(Box::new(Ty::Addr), Box::new(Ty::Uint(256)))
            };
            con.frame_ghosts.push(k.to_string());
            con.state.push(StateVar {
                name: k.into(),
                ty,
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: false,
                slot: None,
            });
        }
        // an invariant holds across frames, a frame ghost is one frame's own
        for inv in con.invariants.iter().chain(&con.lock_stable).chain(&con.call_stable) {
            let words: Vec<&str> =
                inv.text.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
            for g in &con.frame_ghosts {
                if words.contains(&g.as_str()) {
                    b.errors.push((
                        inv.span,
                        format!("a contract invariant cannot name frame ghost `{g}`: each call frame has its own"),
                    ));
                }
            }
        }
        let uses_time = con.invariants.iter().any(|s| s.text.contains("__time"))
            || con
                .funcs
                .iter()
                .any(|f| f.requires.iter().chain(&f.ensures).any(|s| s.text.contains("__time")));
        if (con.kind == ContractKind::Contract || con.kind == ContractKind::AbstractContract)
            && uses_time
        {
            // the latest block.timestamp this contract has seen: block time never goes backwards,
            // so every call starts at or after it (added only when a spec mentions it)
            con.state.push(StateVar {
                name: "__time".into(),
                ty: Ty::Uint(256),
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: false,
                slot: None,
            });
        }
        if con.kind == ContractKind::Contract || con.kind == ContractKind::AbstractContract {
            // ETH balances, as a ghost mapping every contract carries
            con.state.push(StateVar {
                name: "__balance".into(),
                ty: Ty::Map(Box::new(Ty::Addr), Box::new(Ty::Uint(256))),
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: false,
                slot: None,
            });
            // which code each address holds: a value of this epoch, which every external call and
            // contract creation moves on (code changes only through outside code), so code read
            // twice between calls (in the body and in a spec) is the same code
            con.state.push(StateVar {
                name: "__code_epoch".into(),
                ty: Ty::Uint(256),
                init: None,
                constant: false,
                immutable: false,
                ghost: true,
                ghost_decl: None,
                transient: false,
                slot: None,
            });
            if creates || has_asm || lib_asm {
                // the addresses this contract deployed with code that can never be removed
                // (see `Vc::created`): each holds code, so no later creation lands there
                con.state.push(StateVar {
                    name: "__created".into(),
                    ty: Ty::Map(Box::new(Ty::Addr), Box::new(Ty::Bool)),
                    init: None,
                    constant: false,
                    immutable: false,
                    ghost: true,
                    ghost_decl: None,
                    transient: false,
                    slot: None,
                });
            }
            if con.kind == ContractKind::Contract
                && !con.funcs.iter().any(|f| f.name == "constructor")
            {
                // deployment must establish the invariants even without an explicit constructor
                let (item, _) = items[name];
                let fake: &'a ItemFunction<'a> = arena.alloc(ItemFunction {
                    kind: ast::FunctionKind::Constructor,
                    header: ast::FunctionHeader { span: item.span, ..Default::default() },
                    body: None,
                    body_span: item.span,
                });
                con.funcs.push(Func {
                    name: "constructor".into(),
                    contract: name.clone(),
                    item: fake,
                    requires: vec![],
                    ensures: vec![],
                    succeeds: vec![],
                    modifies: vec![],
                    params: vec![],
                    rets: vec![],
                    spec_body: None,
                    checks: vec![],
                    opaque: false,
                    unbounded: false,
                    trusted: false,
                    synthetic: true,
                    orphans: vec![],
                    ghost_fn: false,
                    broadcast: false,
                    triggers: vec![],
                    broadcast_use: vec![],
                    summary: false,
                    decreases: None,
                });
            }
        }
        // An implementation of an interface function inherits its exported contract: the
        // interface's ensures (under its requires, as old(..) ==> ..) are proved of the body, so
        // what callers through the interface trust is checked wherever the implementation is here.
        let mut inherit: Vec<(usize, Spec<'a>)> = vec![];
        for old in &con.overridden {
            if old.item.body.is_some() || old.ensures.is_empty() {
                continue;
            }
            if !items.get(&old.contract).is_some_and(|(_, c)| c.kind == ContractKind::Interface) {
                continue;
            }
            let Some(i) = con.funcs.iter().position(|g| {
                g.name == old.name
                    && g.params.iter().map(|p| &p.1).eq(old.params.iter().map(|p| &p.1))
            }) else {
                continue;
            };
            let imp = &con.funcs[i];
            if imp.item.body.is_none() {
                continue;
            }
            let pn = |f: &Func<'_>| f.params.iter().map(|p| p.0.clone()).collect::<Vec<_>>();
            let rn = |f: &Func<'_>| f.rets.iter().map(|p| p.0.clone()).collect::<Vec<_>>();
            let named_ret = old.rets.iter().any(|r| !r.0.starts_with("__ret"));
            if pn(imp) != pn(old) || (named_ret && rn(imp) != rn(old)) {
                b.errors.push((
                    old.ensures[0].span,
                    format!(
                        "{}.{} implements {}.{} with other parameter or return names: use the interface's names so its contract can be checked",
                        imp.contract, imp.name, old.contract, old.name
                    ),
                ));
                continue;
            }
            let pre = if old.requires.is_empty() {
                None
            } else {
                Some(
                    old.requires
                        .iter()
                        .map(|r| format!("({})", r.text))
                        .collect::<Vec<_>>()
                        .join(" && "),
                )
            };
            for e in &old.ensures {
                let text = match &pre {
                    Some(p) => format!("old({p}) ==> ({})", e.text),
                    None => e.text.clone(),
                };
                if let Some(sp) = b.parse_spec(&text, e.span) {
                    inherit.push((i, sp));
                }
            }
        }
        for (i, sp) in inherit {
            con.funcs[i].ensures.push(sp);
        }
        contracts.push(con);
    }
    if !free_fns.is_empty() {
        let mut con = Contract {
            name: FREE.into(),
            kind: ContractKind::Library,
            state: vec![],
            funcs: vec![],
            modifiers: FxHashMap::default(),
            invariants: vec![],
            lock_stable: vec![],
            call_stable: vec![],
            frame_ghosts: vec![],
            lock: None,
            lock_expr: None,
            groups: vec![],
            broadcast_use: vec![],
            overridden: vec![],
            lin: vec![FREE.into()],
            base_ctors: vec![],
            imported: free_fns.iter().all(|(_, _, imp)| *imp),
            base_args: FxHashMap::default(),
            custom_layout: false,
            slot_vars: FxHashMap::default(),
        };
        for (it, f, _) in &free_fns {
            con.funcs.push(b.func(FREE, it, f));
        }
        b.cur_scopes.clear();
        for (n, v) in &file_consts {
            if v.mutability == Some(ast::VarMut::Constant) {
                let ty = b.ty(&v.ty);
                con.state.push(StateVar {
                    name: n.clone(),
                    ty,
                    init: v.initializer.as_deref(),
                    constant: true,
                    immutable: false,
                    ghost: false,
                    ghost_decl: None,
                    transient: false,
                    slot: None,
                });
            }
        }
        contracts.push(con);
    }
    // An unbounded spec function's applications are mathematical integers: code that called it
    // would compute a machine word instead.
    for c in &contracts {
        for f in c.funcs.iter().filter(|f| f.unbounded) {
            if !f.opaque || f.spec_body.is_none() {
                b.errors.push((
                    f.item.header.span,
                    format!("@custom:unbounded `{}` must be an opaque spec function (a single `return e;`)", f.name),
                ));
            }
        }
    }
    let unbounded: Vec<(String, String)> = contracts
        .iter()
        .flat_map(|c| c.funcs.iter().filter(|f| f.unbounded))
        .map(|f| (f.contract.clone(), f.name.clone()))
        .collect();
    if !unbounded.is_empty() {
        for c in &contracts {
            for f in &c.funcs {
                let own = unbounded.iter().any(|(oc, on)| *oc == f.contract && *on == f.name);
                if own {
                    continue;
                }
                for st in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
                    crate::walk::all_stmts(st, &mut |s| {
                        crate::walk::stmt_exprs(s, &mut |e| {
                            crate::walk::sub_exprs(e, &mut |x| {
                                let ast::ExprKind::Call(callee, _) = &x.kind else { return };
                                let hit = match &callee.peel_parens().kind {
                                    ast::ExprKind::Ident(i) => unbounded
                                        .iter()
                                        .any(|(oc, on)| *oc == c.name && on == i.as_str()),
                                    ast::ExprKind::Member(base, m) => {
                                        match &base.peel_parens().kind {
                                            ast::ExprKind::Ident(l) => {
                                                unbounded.iter().any(|(oc, on)| {
                                                    oc == l.as_str() && on == m.as_str()
                                                })
                                            }
                                            _ => false,
                                        }
                                    }
                                    _ => false,
                                };
                                if hit && !b.errors.iter().any(|(sp, _)| *sp == x.span) {
                                    b.errors.push((
                                        x.span,
                                        "a @custom:unbounded spec function is for specs only: code may not call it".into(),
                                    ));
                                }
                            })
                        })
                    });
                }
            }
        }
    }
    collect_constant_slot_vars(&mut contracts, &structs, arena, &mut b.errors);
    let mut program = Program {
        contracts,
        quants: b.quants,
        stmt_specs: b.stmt_specs,
        block_tail: b.block_tail,
        enums: b.enums,
        enum_variants: b.enum_variants,
        structs,
        struct_items: struct_items_map,
        udvts,
        udvt_bytes,
        struct_invs,
        decl_stmts: b.decl_stmts.clone(),
        const_sizes: b.const_sizes.clone(),
        errors: b.errors,
        ghost_errors: vec![],
        error_names: b.error_names.clone(),
        absint: b.absint,
    };
    let (ghost_errors, lemmas) = crate::ghost::check(&program);
    for c in &mut program.contracts {
        for f in c.funcs.iter_mut().chain(&mut c.overridden) {
            f.ghost_fn = lemmas.contains(&(f.contract.clone(), f.name.clone(), f.params.len()));
        }
    }
    program.ghost_errors = ghost_errors;
    program
}

/// The value of a fixed array's size expression: an integer literal, or a constant naming one.
pub(crate) fn array_size(consts: &FxHashMap<String, u64>, e: &ast::Expr<'_>) -> Option<u64> {
    use solar_parse::ast::{ExprKind, LitKind};
    match &e.kind {
        ExprKind::Lit(l, None) => match &l.kind {
            LitKind::Number(n) => u64::try_from(*n).ok(),
            _ => None,
        },
        ExprKind::Ident(i) => consts.get(i.as_str()).copied(),
        _ => None,
    }
}

/// A spec text that also runs as Solidity (it becomes a require under --instrument).
pub(crate) fn executable(text: &str) -> bool {
    !(text.contains("old(")
        || text.contains("==>")
        || text.contains("<==>")
        || text.contains("forall")
        || text.contains("exists"))
}

/// Summaries solar-verify trusts for well-known library functions it cannot verify itself, applied
/// only when the function carries no specs of its own and its parameters are named as upstream.
/// OpenZeppelin `Math.mulDiv`: the exact quotient of the 512-bit product, rounded as asked; it
/// reverts when `denominator` is zero or the result does not fit in `uint256`.
fn builtin_summary(cname: &str, f: &ItemFunction<'_>) -> Option<(&'static str, &'static str)> {
    if cname != "Math"
        || f.header.name.map(|n| n.as_str() != "mulDiv").unwrap_or(true)
        || f.header.returns().len() != 1
    {
        return None;
    }
    let names: Vec<String> = f
        .header
        .parameters
        .iter()
        .map(|p| p.name.map(|n| n.as_str().to_string()).unwrap_or_default())
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    match names.as_slice() {
        ["x", "y", "denominator"] => Some((
            "denominator > 0 && result == x * y / denominator",
            "denominator > 0 && x * y / denominator <= type(uint256).max",
        )),
        ["x", "y", "denominator", "rounding"] => Some((
            "denominator > 0 && result == ((rounding == Rounding.Ceil || rounding == Rounding.Expand) ? (x * y + denominator - 1) / denominator : x * y / denominator)",
            "denominator > 0 && (x * y + denominator - 1) / denominator <= type(uint256).max",
        )),
        _ => None,
    }
}

/// Specs parsed in this process, which names each one's source file.
static SPECS: AtomicUsize = AtomicUsize::new(0);

/// Evaluates a compile-time integer/bytes32 constant expression for ERC-7201 / fixed-slot storage.
pub(crate) fn eval_const_slot<'a>(
    e: &'a Expr<'a>,
    con: &Contract<'a>,
    all: &[Contract<'a>],
    depth: usize,
) -> Option<BigInt> {
    if depth > 16 {
        return None;
    }
    let e = e.peel_parens();
    match &e.kind {
        ExprKind::Lit(l, None) => match &l.kind {
            LitKind::Number(n) => n.to_string().parse::<BigInt>().ok(),
            _ => None,
        },
        ExprKind::Ident(id) => {
            let sv = con.state.iter().find(|s| s.constant && s.name == id.as_str())?;
            eval_const_slot(sv.init?, con, all, depth + 1)
        }
        ExprKind::Member(base, m) => {
            let ExprKind::Ident(lib_id) = &base.peel_parens().kind else { return None };
            let lib = all.iter().find(|c| c.name == lib_id.as_str())?;
            let sv = lib.state.iter().find(|s| s.constant && s.name == m.as_str())?;
            eval_const_slot(sv.init?, lib, all, depth + 1)
        }
        ExprKind::Call(callee, args) => {
            let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
            match &callee.peel_parens().kind {
                // Type cast such as `bytes32(x)` or `uint256(x)`.
                ExprKind::Type(_) if argv.len() == 1 => {
                    eval_const_slot(argv[0], con, all, depth + 1)
                }
                // Zero-arg pure helper returning a constant slot (e.g.
                // `_initializableStorageSlot()`).
                ExprKind::Ident(id) if argv.is_empty() => {
                    let f = con
                        .funcs
                        .iter()
                        .find(|f| f.name == id.as_str() && f.params.is_empty() && f.is_static())?;
                    eval_const_slot(f.spec_body?, con, all, depth + 1)
                }
                _ => None,
            }
        }
        ExprKind::Binary(l, op, r) => {
            let a = eval_const_slot(l, con, all, depth + 1)?;
            let b = eval_const_slot(r, con, all, depth + 1)?;
            let mask256 = pow2(256) - BigInt::from(1);
            match op.kind {
                ast::BinOpKind::Add => Some((a + b) & mask256),
                ast::BinOpKind::Sub => Some((a - b) & mask256),
                ast::BinOpKind::BitAnd => Some(a & b),
                ast::BinOpKind::BitOr => Some(a | b),
                ast::BinOpKind::BitXor => Some(a ^ b),
                _ => None,
            }
        }
        ExprKind::Unary(op, x) if matches!(op.kind, ast::UnOpKind::BitNot) => {
            let a = eval_const_slot(x, con, all, depth + 1)?;
            let mask256 = pow2(256) - BigInt::from(1);
            Some(&mask256 - (a & &mask256))
        }
        _ => None,
    }
}

/// If `f` is a pure ERC-7201 storage getter returning `Struct storage $` whose body only binds
/// constant locals and assigns `$.slot := CONST`, returns `(slot_val, struct_ty, span)`.
fn extract_erc7201_getter<'a>(
    f: &Func<'a>,
    con: &Contract<'a>,
    all: &[Contract<'a>],
) -> Option<(BigInt, Ty, Span)> {
    if !f.params.is_empty() {
        return None;
    }
    let body = f.item.body.as_ref()?;
    let ret_params = f.item.header.returns();
    if ret_params.len() != 1 || ret_params[0].data_location != Some(ast::DataLocation::Storage) {
        return None;
    }
    let ret_name = ret_params[0].name?.name;
    let ret_ty = f.rets.first()?.1.clone();
    let Ty::Struct(_) = &ret_ty else { return None };

    let mut local_consts: FxHashMap<Symbol, BigInt> = FxHashMap::default();
    let mut found: Option<(BigInt, Span)> = None;
    for st in body.stmts.iter() {
        match &st.kind {
            StmtKind::DeclSingle(v) => {
                let n = v.name?.name;
                let init = v.initializer.as_deref()?;
                let val = eval_const_slot(init, con, all, 0)?;
                local_consts.insert(n, val);
            }
            StmtKind::Assembly(a) if a.block.stmts.len() == 1 => {
                let yul::StmtKind::AssignSingle(p, e) = &a.block.stmts[0].kind else {
                    return None;
                };
                let [v, field] = p.segments() else { return None };
                if v.name != ret_name || field.name != sym::slot {
                    return None;
                }
                let val = match &e.kind {
                    yul::ExprKind::Lit(l) => match &l.kind {
                        LitKind::Number(n) => n.to_string().parse::<BigInt>().ok()?,
                        _ => return None,
                    },
                    yul::ExprKind::Path(rp) => {
                        let [id] = rp.segments() else { return None };
                        if let Some(val) = local_consts.get(&id.name) {
                            val.clone()
                        } else {
                            let sv =
                                con.state.iter().find(|s| s.constant && s.name == id.as_str())?;
                            eval_const_slot(sv.init?, con, all, 0)?
                        }
                    }
                    _ => return None,
                };
                if found.is_some() {
                    return None;
                }
                found = Some((val, st.span));
            }
            _ => return None,
        }
    }
    let (val, sp) = found?;
    Some((val, ret_ty, sp))
}

/// If library function `f` has a single `Struct storage r` return and its body is `assembly {
/// r.slot := param_i }`, returns `(param_index, struct_ty)`. Covers OZ
/// `StorageSlot.get*Slot(bytes32 slot)`.
pub(crate) fn extract_lib_slot_accessor<'a>(f: &Func<'a>) -> Option<(usize, Ty)> {
    let body = f.item.body.as_ref()?;
    let ret_params = f.item.header.returns();
    if ret_params.len() != 1 || ret_params[0].data_location != Some(ast::DataLocation::Storage) {
        return None;
    }
    let ret_name = ret_params[0].name?.name;
    let ret_ty = f.rets.first()?.1.clone();
    let Ty::Struct(_) = &ret_ty else { return None };
    if body.stmts.len() != 1 {
        return None;
    }
    let StmtKind::Assembly(a) = &body.stmts[0].kind else { return None };
    if a.block.stmts.len() != 1 {
        return None;
    }
    let yul::StmtKind::AssignSingle(p, e) = &a.block.stmts[0].kind else { return None };
    let [v, field] = p.segments() else { return None };
    if v.name != ret_name || field.name != sym::slot {
        return None;
    }
    let yul::ExprKind::Path(rp) = &e.kind else { return None };
    let [param_id] = rp.segments() else { return None };
    let idx = f.params.iter().position(|(n, _)| n == param_id.as_str())?;
    Some((idx, ret_ty))
}

/// Discovers ERC-7201 and constant-slot storage structs (`$.slot := CONST`) across contracts and
/// libraries, registers a synthetic state variable for each constant slot on every contract that
/// uses it, and sets `spec_body` on pure ERC-7201 getters so specs can call them directly.
fn collect_constant_slot_vars<'a>(
    contracts: &mut [Contract<'a>],
    structs: &[(String, Vec<(String, Ty)>)],
    arena: &'a ast::Arena,
    errors: &mut Vec<(Span, String)>,
) {
    // 1. Catalog library slot accessors such as `StorageSlot.getAddressSlot(slot)`.
    let mut lib_accessors: FxHashMap<(String, String, usize), (usize, Ty)> = FxHashMap::default();
    for c in contracts.iter().filter(|c| c.kind == ContractKind::Library) {
        for f in &c.funcs {
            if let Some((pidx, ty)) = extract_lib_slot_accessor(f) {
                lib_accessors.insert((c.name.clone(), f.name.clone(), f.params.len()), (pidx, ty));
            }
        }
    }

    // 2. Discover constant slots used inside library functions — both direct ERC-7201 getters (e.g.
    //    `AccessManagedLib._getAccessManagedStorage`) and `StorageSlot` calls (e.g. `ERC1967Utils`
    //    calling `StorageSlot.getAddressSlot(IMPLEMENTATION_SLOT)`) — and propagate them
    //    transitively across library-to-library calls so contracts calling those libraries inherit
    //    the slot variables.
    let mut lib_slots: FxHashMap<String, Vec<(BigInt, Ty, Span)>> = FxHashMap::default();
    let mut lib_getters: Vec<(usize, usize, BigInt)> = vec![];
    let mut lib_deps: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for (ci, c) in contracts.iter().enumerate() {
        if c.kind != ContractKind::Library {
            continue;
        }
        let mut found = vec![];
        let mut deps = vec![];
        for (fi, f) in c.funcs.iter().enumerate() {
            if let Some((val, ty, sp)) = extract_erc7201_getter(f, c, contracts) {
                found.push((val.clone(), ty, sp));
                lib_getters.push((ci, fi, val));
            }
            for st in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
                crate::walk::all_stmts(st, &mut |s| {
                    crate::walk::stmt_exprs(s, &mut |e| {
                        crate::walk::sub_exprs(e, &mut |x| {
                            let ExprKind::Call(callee, args) = &x.kind else { return };
                            let ExprKind::Member(base, m) = &callee.peel_parens().kind else {
                                return;
                            };
                            let ExprKind::Ident(lib_id) = &base.peel_parens().kind else { return };
                            let lib_name = lib_id.as_str().to_string();
                            let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                            let key = (lib_name.clone(), m.as_str().to_string(), argv.len());
                            if let Some((pidx, ty)) = lib_accessors.get(&key)
                                && let Some(arg) = argv.get(*pidx)
                                && let Some(val) = eval_const_slot(arg, c, contracts, 0)
                            {
                                found.push((val, ty.clone(), x.span));
                            }
                            if lib_name != c.name
                                && contracts
                                    .iter()
                                    .any(|o| o.kind == ContractKind::Library && o.name == lib_name)
                                && !deps.contains(&lib_name)
                            {
                                deps.push(lib_name);
                            }
                        })
                    })
                });
            }
        }
        if !found.is_empty() {
            lib_slots.insert(c.name.clone(), found);
        }
        if !deps.is_empty() {
            lib_deps.insert(c.name.clone(), deps);
        }
    }
    loop {
        let mut changed = false;
        for (lib, deps) in &lib_deps {
            let mut add = vec![];
            for dep in deps {
                if let Some(ds) = lib_slots.get(dep) {
                    let cur = lib_slots.get(lib);
                    for item in ds {
                        if !cur.is_some_and(|v| {
                            v.iter().any(|(val, t, _)| val == &item.0 && t == &item.1)
                        }) && !add.iter().any(|(val, t, _)| val == &item.0 && t == &item.1)
                        {
                            add.push(item.clone());
                        }
                    }
                }
            }
            if !add.is_empty() {
                lib_slots.entry(lib.clone()).or_default().extend(add);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let min_slot = pow2(128);
    // 3. For each contract, collect direct ERC-7201 getters and constant-slot library calls.
    //    Compute discoveries first while holding an immutable view of `contracts`.
    struct Discovered {
        ci: usize,
        slots: Vec<(BigInt, Ty, Span)>,
        getters: Vec<(usize, BigInt)>,
    }
    let mut all_disc = vec![];
    for (ci, c) in contracts.iter().enumerate() {
        if c.kind != ContractKind::Contract && c.kind != ContractKind::AbstractContract {
            continue;
        }
        let mut slots = vec![];
        let mut getters = vec![];
        for (fi, f) in c.funcs.iter().enumerate() {
            if let Some((val, ty, sp)) = extract_erc7201_getter(f, c, contracts) {
                slots.push((val.clone(), ty, sp));
                getters.push((fi, val));
            }
            for st in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
                crate::walk::all_stmts(st, &mut |s| {
                    crate::walk::stmt_exprs(s, &mut |e| {
                        crate::walk::sub_exprs(e, &mut |x| {
                            let ExprKind::Call(callee, args) = &x.kind else { return };
                            let ExprKind::Member(base, m) = &callee.peel_parens().kind else {
                                return;
                            };
                            let ExprKind::Ident(lib_id) = &base.peel_parens().kind else { return };
                            let argv: Vec<&'a Expr<'a>> = args.exprs().collect();
                            let key =
                                (lib_id.as_str().to_string(), m.as_str().to_string(), argv.len());
                            if let Some((pidx, ty)) = lib_accessors.get(&key)
                                && let Some(arg) = argv.get(*pidx)
                                && let Some(val) = eval_const_slot(arg, c, contracts, 0)
                            {
                                slots.push((val, ty.clone(), x.span));
                            }
                            if let Some(ls) = lib_slots.get(lib_id.as_str()) {
                                slots.extend(ls.iter().cloned());
                            }
                        })
                    })
                });
            }
        }
        // Also scan modifiers for library calls.
        for md in c.modifiers.values() {
            for st in md.body.iter().flat_map(|b| b.stmts.iter()) {
                crate::walk::all_stmts(st, &mut |s| {
                    crate::walk::stmt_exprs(s, &mut |e| {
                        crate::walk::sub_exprs(e, &mut |x| {
                            let ExprKind::Call(callee, _) = &x.kind else { return };
                            let ExprKind::Member(base, _) = &callee.peel_parens().kind else {
                                return;
                            };
                            let ExprKind::Ident(lib_id) = &base.peel_parens().kind else { return };
                            if let Some(ls) = lib_slots.get(lib_id.as_str()) {
                                slots.extend(ls.iter().cloned());
                            }
                        })
                    })
                });
            }
        }
        if !slots.is_empty() {
            all_disc.push(Discovered { ci, slots, getters });
        }
    }

    fn slot_span(ty: &Ty, structs: &[(String, Vec<(String, Ty)>)]) -> BigInt {
        match ty {
            Ty::Struct(sn) => structs
                .iter()
                .find(|(n, _)| n == sn)
                .map(|(_, fs)| {
                    let sum: BigInt = fs.iter().map(|(_, t)| slot_span(t, structs)).sum();
                    if sum == BigInt::from(0) { BigInt::from(1) } else { sum }
                })
                .unwrap_or_else(|| BigInt::from(1)),
            Ty::Arr(elem, Some(n)) => slot_span(elem, structs) * BigInt::from(*n),
            _ => BigInt::from(1),
        }
    }

    // 4. Register synthetic StateVars and attach `spec_body` to pure ERC-7201 getters.
    for d in all_disc {
        let c = &mut contracts[d.ci];
        for (val, ty, sp) in d.slots {
            if val < min_slot {
                continue;
            }
            if let Some((_, existing_ty, _)) = c.slot_vars.get(&val) {
                if existing_ty != &ty {
                    errors.push((
                        sp,
                        format!(
                            "storage slot 0x{val:x} used with incompatible types `{}` and `{}`",
                            existing_ty.name(),
                            ty.name()
                        ),
                    ));
                }
                continue;
            }
            let end = &val + slot_span(&ty, structs);
            if let Some((other_val, _)) = c.slot_vars.iter().find(|(ov, (_, oty, _))| {
                let oend = *ov + slot_span(oty, structs);
                val < oend && **ov < end
            }) {
                errors.push((
                    sp,
                    format!("storage slot 0x{val:x} overlaps fixed storage slot 0x{other_val:x}"),
                ));
                continue;
            }
            let sv_name = format!("__erc7201_{val:x}");
            let ident_expr: &'a Expr<'a> = arena.alloc(Expr {
                span: Span::DUMMY,
                kind: ExprKind::Ident(ast::Ident::new(Symbol::intern(&sv_name), Span::DUMMY)),
            });
            c.state.push(StateVar {
                name: sv_name.clone(),
                ty: ty.clone(),
                init: None,
                constant: false,
                immutable: false,
                ghost: false,
                ghost_decl: None,
                transient: false,
                slot: Some(val.clone()),
            });
            c.slot_vars.insert(val, (sv_name, ty, ident_expr));
        }
        for (fi, val) in d.getters {
            if let Some((_, _, expr)) = c.slot_vars.get(&val) {
                c.funcs[fi].spec_body = Some(*expr);
            }
        }
    }
    for (ci, fi, val) in lib_getters {
        if val < min_slot {
            continue;
        }
        let sv_name = format!("__erc7201_{val:x}");
        let ident_expr: &'a Expr<'a> = arena.alloc(Expr {
            span: Span::DUMMY,
            kind: ExprKind::Ident(ast::Ident::new(Symbol::intern(&sv_name), Span::DUMMY)),
        });
        contracts[ci].funcs[fi].spec_body = Some(ident_expr);
    }
}
