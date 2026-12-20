//! Frontend: collect contracts, flatten inheritance and parse NatSpec specs with Solar's parser.
use crate::{
    spec::{QInfo, preprocess},
    ty::{Ty, parse_ty_text_in},
};
use solar_parse::{
    Parser,
    ast::{
        self, ContractKind, ElementaryType, Expr, ItemFunction, ItemKind, NatSpecKind, SourceUnit,
        Stmt, StmtKind, Type, TypeKind,
    },
    interface::{
        Session, Span,
        data_structures::map::{FxHashMap, FxHashSet},
        source_map::FileName,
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
    /// The span of the function's item (`Span::DUMMY` for a synthetic one): the compiler's
    /// HIR knows the function by it (see `crate::hir`).
    pub span: Span,
    pub requires: Vec<Spec<'a>>,
    pub ensures: Vec<Spec<'a>>,
    /// `@custom:succeeds_if P`: from a pre-state where P (and the requires) hold, the function
    /// returns normally.
    pub succeeds: Vec<Spec<'a>>,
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
    /// The declaration: the variable's, or the `@custom:ghost` tag's; `Span::DUMMY` for the
    /// model's own state (`__balance` and the like). Two entries of one name are one variable
    /// only when their spans are equal (`spec_lean` checks a spec's names this way).
    pub span: Span,
}

/// `@custom:read-requires` on a state variable: every read of the variable (or of a part of
/// it) by code owes `body` where it happens, with `binders` bound to the read's index values,
/// outermost first (see `Vc::read_check`).
pub(crate) struct ReadHook<'a> {
    /// The declaration of the hooked variable (its `StateVar::span`).
    pub decl: Span,
    /// One binder per index level of the variable's type, outermost first: its name and type.
    pub binders: Vec<(String, Ty)>,
    pub body: Spec<'a>,
    /// `@custom:read-exempt f ...`: a read of field `f` of an element (`v[k].f`) is no read.
    pub exempt: Vec<String>,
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
    /// The names several declarations of `state` share (a base's private variable and a derived
    /// contract's of the same name, or a constant and a file-level one): which one a use means
    /// is the compiler's answer, not the spelling's. With the compiler's names each of them is
    /// keyed by its declaration (`hir::Names::key`, see `key_shared`); without them the
    /// verifier cannot tell them apart and refuses every function that runs in this contract.
    pub shared: Vec<String>,
    /// `@custom:read-requires` hooks of the state variables in the hierarchy.
    pub read_hooks: Vec<ReadHook<'a>>,
}

/// An enum declaration.
pub(crate) struct EnumDecl {
    pub name: String,
    /// The contract that declares it, or None for a file-level enum.
    pub container: Option<String>,
    /// Declared in a file the verified file imports.
    pub imported: bool,
    pub variants: Vec<String>,
}

/// What an enum member `E.m` written in some declaration scope is (see `Program::enum_member`).
pub(crate) enum EnumMember {
    /// `E` is an enum visible there, and `m` its member with this index.
    Index(usize),
    /// No enum `E` is visible there.
    NotVisible,
    /// `E` names an enum there, but not one member `m` of one enum: why.
    Refused(String),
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
    /// The name of every variable of the program's Solidity code (see `walk::variable_names`):
    /// a local or parameter of an error's or event's name may hold a function.
    pub variables: FxHashSet<String>,
    pub quants: Vec<QInfo>,
    /// statement span -> (tag, spec) for `@custom:invariant|decreases|assert|ghost`
    pub stmt_specs: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    /// `@custom:assert` / `@custom:assume` comments after the last statement of a block (Solar
    /// attaches them to nothing), keyed by the block's span: they run when the block ends.
    pub block_tail: FxHashMap<Span, Vec<(String, Spec<'a>)>>,
    pub enums: FxHashMap<String, usize>,
    pub enum_variants: FxHashMap<String, usize>,
    /// Every enum declaration, where it is declared and its members (see `Program::enum_member`).
    pub enum_decls: Vec<EnumDecl>,
    /// Each contract's declaration, by name: what a span inside one is written in.
    pub contract_spans: Vec<(String, Span)>,
    /// The contract each NatSpec tag of a contract's own doc comment (its invariants, its
    /// reentrancy guard) is written on, by the tag's span: the doc comment is outside the
    /// contract's declaration.
    pub doc_scopes: FxHashMap<Span, String>,
    pub structs: Vec<(String, Vec<(String, Ty)>)>,
    pub udvts: FxHashMap<String, Ty>,
    /// User-defined value types over a `bytesN` (left-aligned in their ABI word).
    pub udvt_bytes: FxHashSet<String>,
    /// spans of variable-declaration statements that carry specs (--instrument keeps their scope)
    pub decl_stmts: FxHashSet<Span>,
    /// Statements that carry `@custom:succeeds-to-here` (see `Vc::live_marks`).
    pub succeeds_marks: FxHashSet<Span>,
    /// `@custom:invariant` on a struct declaration, over its field names
    pub struct_invs: FxHashMap<String, Vec<Spec<'a>>>,
    /// constants with a literal integer value (to size fixed arrays)
    pub const_sizes: FxHashMap<String, u64>,
    pub errors: Vec<(Span, String)>,
    /// Ghost code that is not erasable (see `crate::ghost`): a program with any is not verified.
    pub ghost_errors: Vec<crate::ghost::Violation>,
    /// Why no proof about the file is attempted: a fixed array size no constant resolves, or a
    /// contract whose storage or invariants reach an ambiguous struct name.
    pub refused: Vec<(Span, String)>,
    /// Functions, by address of their item, that reach an ambiguous struct name (see
    /// `refuse_ambiguous`), with why each is not verified.
    pub refused_fns: FxHashMap<usize, String>,
    /// Loop invariant candidates the abstract interpreter found, keyed by the loop statement's
    /// span; inference checks them like any other candidate (`vc::infer`).
    pub absint: FxHashMap<Span, Vec<Spec<'a>>>,
    /// What `using` directives attach in each contract: a library's name (`using L for T`),
    /// or `L.f` for one of its functions (`using {L.f} for T`). Its own directives, its file's
    /// and every `global` one.
    pub using: FxHashMap<String, FxHashSet<String>>,
    /// `import {A as B}` renames: `B` stands for `A` everywhere (names are global).
    pub import_aliases: FxHashMap<String, String>,
    /// Struct names several contracts declare (`IOld.Item`, `INew.Item`): each such struct is
    /// keyed by its qualified name, and a bare use resolves in the contracts in scope.
    pub qualified_structs: FxHashSet<String>,
    /// The names of `qualified_structs` that are keyed by declaration only because the
    /// compiler resolves every use of them (see `build`): a lookup by the bare name is refused.
    pub hir_qualified: FxHashSet<String>,
    /// Of `qualified_structs`, those several contracts and no file declare, and no other kind of
    /// type: a bare use of one resolves among the contracts in scope (`struct_key`). The same
    /// set without the compiler's names.
    pub scoped_structs: FxHashSet<String>,
    /// User-defined types keyed by declaration (see `crate::tykeys`), with the compiler's
    /// names; then `qualified_structs` holds every name several declarations share.
    pub types: Option<crate::tykeys::TypeKeys>,
    /// Each spec's expression, which is parsed as a file of its own, with the NatSpec tag it
    /// was written in.
    pub spec_sites: Vec<(Span, Span)>,
    /// Interfaces several files declare alike (see `sources::same_interface`): one interface
    /// here, with the members of each.
    pub shared_interfaces: FxHashSet<String>,
    /// The compiler's names for the program (see `crate::hir`), once read; without them every
    /// local is keyed by its name.
    pub names: Option<crate::hir::Names>,
    /// The name of every declaration of the program's Solidity code (see
    /// `walk::declared_names`): a name of the spec language that one of them takes (`real`) may
    /// mean the declaration, so its spec meaning is refused (see `Program::declares`).
    pub declared: FxHashSet<String>,
    /// The name of every variable a spec passes to the builtin `sum` (`sum(balanceOf)`): the
    /// verifier relates each write to such a mapping to its sum (see `Vc::sum_facts`).
    pub sum_args: FxHashSet<String>,
}

impl<'a> Program<'a> {
    /// Whether the Solidity code declares something named `n` anywhere in the program.
    pub(crate) fn declares(&self, n: &str) -> bool {
        self.declared.contains(n)
    }

    /// Whether a use of `n`, the name of one of Solidity's globals (`abi`, `keccak256`,
    /// `require`, `msg`, ..), means that global: only where the program's code declares nothing
    /// named `n`. Solidity lets a function, a variable, a parameter, a type or an import alias
    /// shadow a global, and a declaration anywhere may be what a use means, so then no use of the
    /// name is taken for the global: it is resolved as code, or refused. Every recognizer of a
    /// global by its name asks this first, so a shadowed name never gets the global's meaning.
    pub(crate) fn global(&self, n: &str) -> bool {
        !self.declares(n)
    }

    /// The `@custom:succeeds-to-here` statement of `f`'s own body, if it has one: its
    /// succeeds-if then promises only that the statement is reached without a revert, so no
    /// caller (nor the Lean export) may take it as a promise that the call returns.
    pub(crate) fn succeeds_mark(&self, f: &Func<'_>) -> Option<Span> {
        if self.succeeds_marks.is_empty() {
            return None;
        }
        let mut found = None;
        for s in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
            crate::walk::all_stmts(s, &mut |x| {
                if found.is_none() && self.succeeds_marks.contains(&x.span) {
                    found = Some(x.span);
                }
            });
        }
        found
    }

    /// Why `f` is not verified, when it reaches an ambiguous struct name.
    pub(crate) fn refused_fn(&self, f: &Func<'_>) -> Option<&String> {
        self.refused_item(f.item)
    }

    /// Why the function, modifier or constructor `item` is not verified, when it reaches an
    /// ambiguous struct name.
    pub(crate) fn refused_item(&self, item: &ItemFunction<'_>) -> Option<&String> {
        self.refused_fns.get(&std::ptr::from_ref(item).addr())
    }

    pub(crate) fn struct_fields(&self, name: &str) -> Option<&Vec<(String, Ty)>> {
        self.structs.iter().find(|(n, _)| n == name).map(|(_, f)| f)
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
    /// The library functions `x.f(args)` may call in contract `scope`: those a `using`
    /// directive in force there attaches. Without one, `x.f` is a builtin member or an error.
    pub(crate) fn attached_fns(
        &self,
        scope: &str,
        f: &str,
        nargs: usize,
    ) -> Vec<(&Contract<'a>, &Func<'a>)> {
        let Some(att) = self.using.get(scope) else { return vec![] };
        self.using_fns(f, nargs)
            .into_iter()
            .filter(|(c, g)| {
                att.contains(&c.name) || att.contains(&format!("{}.{}", c.name, g.name))
            })
            .collect()
    }

    /// The key of struct `n` as written where the contracts `scope` (a linearization) are
    /// visible: its bare name, or for a name several contracts declare, the one declaration
    /// in scope (`C.n`), else a file-level one. None when that is not exactly one.
    pub(crate) fn struct_key(&self, scope: &[String], n: &str) -> Option<String> {
        // Only the compiler's names tell which declaration such a name means here.
        if self.hir_qualified.contains(n) {
            return None;
        }
        if !self.qualified_structs.contains(n) {
            return self.struct_fields(n).is_some().then(|| n.to_string());
        }
        // A name types share otherwise (a file-level declaration, or one of another kind) is
        // resolved only by the compiler (`type_at`).
        if !self.scoped_structs.contains(n) {
            return None;
        }
        let found: Vec<String> = scope
            .iter()
            .map(|c| format!("{c}.{n}"))
            .filter(|k| self.struct_fields(k).is_some())
            .collect();
        match &found[..] {
            [k] => Some(k.clone()),
            [] => self.struct_fields(n).is_some().then(|| n.to_string()),
            _ => None,
        }
    }

    /// The key of the struct the compiler resolves the type name of code at `span` to (see
    /// `crate::hir`): Some(None) when it names another kind of type, None without an answer.
    pub(crate) fn hir_struct(&self, span: Span) -> Option<Option<String>> {
        // Every type is keyed by declaration (`type_at`), or the names key types by name.
        if self.types.is_some() {
            return None;
        }
        let names = self.names.as_ref().filter(|n| !n.keys_types_by_name())?;
        let r = names.type_at(span)?;
        if r.kind != crate::hir::TypeItem::Struct {
            return Some(None);
        }
        let k = struct_key_of(
            &self.qualified_structs,
            &self.hir_qualified,
            r.container.as_deref(),
            &r.name,
        );
        Some(self.struct_fields(&k).is_some().then_some(k))
    }

    /// The key of struct `C.n` written with its contract's name.
    pub(crate) fn qualified_struct(&self, c: &str, n: &str) -> Option<String> {
        let c = self.import_aliases.get(c).map_or(c, String::as_str);
        let k = format!("{c}.{n}");
        if self.struct_fields(&k).is_some() {
            return Some(k);
        }
        // A struct only one declaration has keeps its bare name.
        (!self.qualified_structs.contains(n) && self.struct_fields(n).is_some())
            .then(|| n.to_string())
    }

    /// What the type name or type expression (an identifier or a member path such as
    /// `IEscrow.Deposit`) at `span` names, by the compiler, when types are keyed by declaration.
    pub(crate) fn type_at(&self, span: Span) -> Option<&crate::tykeys::TypeRef> {
        self.types.as_ref()?.at(span)
    }

    /// The type the type name or type expression at `span` names, by the compiler (see
    /// `type_at`): None without its answer, or for one the program does not model.
    pub(crate) fn type_named_at(&self, span: Span) -> Option<Ty> {
        use crate::hir::TypeKind as K;
        let r = self.type_at(span)?;
        match r.kind {
            K::Struct => self.struct_fields(&r.key).is_some().then(|| Ty::Struct(r.key.clone())),
            K::Enum => self.enums.get(&r.key).map(|&k| Ty::Enum(r.key.clone(), k)),
            K::Udvt => self.udvts.get(&r.key).cloned(),
            K::Contract => self.contract(&r.key).is_some().then(|| Ty::Contract(r.key.clone())),
        }
    }

    /// The key of the struct that the type expression `e` (a constructor's callee, `S` or
    /// `C.S`) names: the compiler's answer, else by name in the contracts `scope`.
    pub(crate) fn struct_named(&self, scope: &[String], e: &Expr<'_>) -> Option<String> {
        use crate::hir::TypeKind as K;
        if let Some(r) = self.type_at(e.span) {
            return (r.kind == K::Struct && self.struct_fields(&r.key).is_some())
                .then(|| r.key.clone());
        }
        match &e.kind {
            ast::ExprKind::Ident(i) => self.struct_key(scope, i.as_str()),
            ast::ExprKind::Member(b, m) => match &b.kind {
                ast::ExprKind::Ident(c) if self.contract(c.as_str()).is_some() => {
                    self.qualified_struct(c.as_str(), m.as_str())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The key of the enum that the type expression `e` (`E`, or `C.E`) names: the compiler's
    /// answer, else by its name (`C.E` only for an enum of a contract `C`).
    pub(crate) fn enum_named(&self, e: &Expr<'_>) -> Option<String> {
        if let Some(r) = self.type_at(e.span) {
            return (r.kind == crate::hir::TypeKind::Enum && self.enums.contains_key(&r.key))
                .then(|| r.key.clone());
        }
        match &e.kind {
            ast::ExprKind::Ident(i) => {
                self.enums.contains_key(i.as_str()).then(|| i.as_str().to_string())
            }
            _ => None,
        }
    }

    /// The key of the user-defined value type that the identifier `e` names: the compiler's
    /// answer, else by its name.
    pub(crate) fn udvt_named(&self, e: &Expr<'_>) -> Option<String> {
        if let Some(r) = self.type_at(e.span) {
            return (r.kind == crate::hir::TypeKind::Udvt && self.udvts.contains_key(&r.key))
                .then(|| r.key.clone());
        }
        match &e.kind {
            ast::ExprKind::Ident(i) => {
                self.udvts.contains_key(i.as_str()).then(|| i.as_str().to_string())
            }
            _ => None,
        }
    }

    /// Whether `n` is the name of a user-defined type, a struct or a contract (one several
    /// declarations share, with the compiler's names, included).
    pub(crate) fn is_type_name(&self, n: &str) -> bool {
        self.struct_fields(n).is_some()
            || self.contract(n).is_some()
            || self.enums.contains_key(n)
            || self.udvts.contains_key(n)
            || self.types.as_ref().is_some_and(|tk| tk.shared.contains(n))
    }

    /// What `e.m` names when written in the declarations of contract `scope` (None: at file
    /// level, as in a file-level struct's invariant), by Solidity's lookup: an enum that contract
    /// or one of its bases declares, else a file-level enum. A file-level enum of an imported
    /// file, an enum two bases both declare, or two file-level enums of one name are refused
    /// rather than guessed. (`enum_variants` is keyed by bare name over every contract, so it
    /// would also accept an enum another contract declares, which `scope` cannot see.)
    pub(crate) fn enum_member(&self, scope: Option<&str>, e: &str, m: &str) -> EnumMember {
        let decls = || self.enum_decls.iter().filter(move |d| d.name == e);
        let lin: &[String] = match scope {
            Some(c) => match self.contract(c) {
                Some(c) => &c.lin,
                None => {
                    return EnumMember::Refused(format!("no contract `{c}` to resolve `{e}` in"));
                }
            },
            None => &[],
        };
        let inner: Vec<&EnumDecl> =
            decls().filter(|d| d.container.as_ref().is_some_and(|c| lin.contains(c))).collect();
        let found: Vec<&EnumDecl> = if inner.is_empty() {
            decls().filter(|d| d.container.is_none()).collect()
        } else {
            inner
        };
        let d = match &found[..] {
            [] => return EnumMember::NotVisible,
            [d] => *d,
            _ => {
                return EnumMember::Refused(format!(
                    "enum `{e}` is declared more than once in scope"
                ));
            }
        };
        if d.imported {
            return EnumMember::Refused(format!("enum `{e}` is declared in an imported file"));
        }
        match d.variants.iter().position(|v| v == m) {
            Some(i) => EnumMember::Index(i),
            None => EnumMember::Refused(format!("enum `{e}` has no member `{m}`")),
        }
    }

    /// The contract whose declaration contains `sp`, such as a spec on one of its functions or
    /// structs: None at file level.
    pub(crate) fn scope_at(&self, sp: Span) -> Option<String> {
        self.contract_spans.iter().find(|(_, s)| s.contains(sp)).map(|(n, _)| n.clone())
    }

    /// The contract whose declarations the spec code at `span` is written in (`spec_site`):
    /// the contract that holds its NatSpec tag, or whose own doc comment does; None at file
    /// level, and for code that is no spec.
    pub(crate) fn spec_scope(&self, span: Span) -> Option<String> {
        let tag = self.spec_site(span);
        if tag == span {
            return None;
        }
        self.doc_scopes.get(&tag).cloned().or_else(|| self.scope_at(tag))
    }

    pub(crate) fn contract(&self, name: &str) -> Option<&Contract<'a>> {
        let name = self.import_aliases.get(name).map_or(name, String::as_str);
        self.contracts.iter().find(|c| c.name == name)
    }
    /// The contract whose modifiers `f`'s header names, when `f` runs for `c`: `c` itself
    /// for its own and inherited functions (a virtual modifier resolves in the most derived
    /// contract), else the library that declares `f`.
    pub(crate) fn mod_scope<'s>(&'s self, c: &'s Contract<'a>, f: &Func<'a>) -> &'s Contract<'a> {
        if c.lin.contains(&f.contract) { c } else { self.contract(&f.contract).unwrap_or(c) }
    }

    /// Where the spec code at `span` was written: its NatSpec tag, or `span` itself when it is
    /// not spec code.
    pub(crate) fn spec_site(&self, span: Span) -> Span {
        self.spec_sites.iter().find(|(e, _)| e.contains(span)).map_or(span, |&(_, tag)| tag)
    }
}

struct Builder<'s, 'a> {
    sess: &'s Session,
    arena: &'a ast::Arena,
    /// The compiler's names (see `crate::hir`), when it read the program.
    names: Option<&'s crate::hir::Names>,
    /// See `Program::hir_qualified`.
    hir_qualified: FxHashSet<String>,
    quants: Vec<QInfo>,
    errors: Vec<(Span, String)>,
    error_names: FxHashSet<String>,
    enums: FxHashMap<String, usize>,
    enum_variants: FxHashMap<String, usize>,
    enum_decls: Vec<EnumDecl>,
    udvts: FxHashMap<String, &'a Type<'a>>,
    struct_items: Vec<&'a ast::ItemStruct<'a>>,
    struct_names: FxHashSet<String>,
    struct_docs: Vec<(String, &'a ast::DocComments<'a>)>,
    /// Struct names that declarations with different fields share (such as `IOld.Item` and
    /// `INew.Item`): structs are keyed by bare name, so such a name stands for no one datatype
    /// and values of it stay opaque.
    ambiguous_structs: FxHashSet<String>,
    /// Every declaration of an enum, user-defined value type or contract, by bare name.
    type_spans: FxHashMap<String, FxHashSet<Span>>,
    /// `import {A as B}`: `B` to `A`.
    import_aliases: FxHashMap<String, String>,
    /// Each struct declaration with the contract that declares it, if any.
    struct_decls: Vec<(Option<String>, &'a ast::ItemStruct<'a>, &'a ast::DocComments<'a>)>,
    /// See `Program::qualified_structs`; `struct_keys` holds every struct's key.
    qualified_structs: FxHashSet<String>,
    struct_keys: FxHashSet<String>,
    /// See `Program::scoped_structs`.
    scoped_structs: FxHashSet<String>,
    /// Every struct, enum and user-defined value type declaration, with each enum's members
    /// and each user-defined value type's underlying type by its name's span.
    type_decls: Vec<crate::tykeys::Decl>,
    enum_members: Vec<(Span, Vec<String>)>,
    udvt_types: Vec<(Span, &'a Type<'a>)>,
    /// Types keyed by declaration (see `crate::tykeys`); None keys them by name.
    types: Option<crate::tykeys::TypeKeys>,
    /// See `Program::spec_sites`.
    spec_sites: Vec<(Span, Span)>,
    /// The contracts whose declarations are visible where types are being read.
    scope: Vec<String>,
    /// Constant names that several declarations give different sizes, and constants sized
    /// through another constant: sizes are keyed by bare name, so neither sizes an array.
    const_conflicts: FxHashSet<String>,
    const_derived: FxHashSet<String>,
    /// Fixed array sizes that no constant resolves.
    unknown_sizes: Vec<Span>,
    /// Hooks no proof can be about (see `Builder::read_hook`): the file is not verified.
    hook_refused: Vec<(Span, String)>,
    /// Whether the code declares something named `real` (see `Program::declared`).
    real_declared: bool,
    /// Whether the code declares something named `require`: a `@custom:check` is assumed as
    /// the builtin, but its `require` would call that declaration (see `Program::global`).
    require_declared: bool,
    /// Whether the code declares something named `sum` (see `Program::declared`).
    sum_declared: bool,
    /// See `Program::sum_args`.
    sum_args: FxHashSet<String>,
    /// See `Program::succeeds_marks`.
    succeeds_marks: FxHashSet<Span>,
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

/// Splits `@custom:read-requires` text into its binders (`T k, U j ::`, none when absent) and
/// its condition.
fn read_binders(text: &str) -> Result<(Vec<(String, String)>, String), String> {
    let Some((head, body)) = text.split_once("::") else {
        return Ok((vec![], text.trim().to_string()));
    };
    let word = |w: &str| head.split(|c: char| !c.is_alphanumeric() && c != '_').any(|x| x == w);
    // A condition that is itself a quantifier has no binders.
    if word("forall") || word("exists") {
        return Ok((vec![], text.trim().to_string()));
    }
    let mut binders = vec![];
    for part in head.split(',') {
        let part = part.trim();
        let Some((t, n)) = part.rsplit_once(char::is_whitespace) else {
            return Err(format!("binder `{part}` must be `<type> <name>`"));
        };
        let n = n.trim();
        if n.is_empty() || !n.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!("binder `{part}` must be `<type> <name>`"));
        }
        binders.push((t.trim().to_string(), n.to_string()));
    }
    Ok((binders, body.trim().to_string()))
}

impl<'s, 'a> Builder<'s, 'a> {
    /// The `@custom:read-requires [T k, ... ::] P` hook of state variable `v` (item `item`, of
    /// type `ty`), with its `@custom:read-exempt` fields. Binders, when given, name the index
    /// of each index level of `ty` (a mapping's key, an array's position), outermost first, and
    /// must have those types. A public variable's getter reads it at any key from any state,
    /// which no hook can be proved of: such a hook refuses the file.
    fn read_hook(
        &mut self,
        item: &'a ast::Item<'a>,
        v: &'a ast::VariableDefinition<'a>,
        ty: &Ty,
    ) -> Option<ReadHook<'a>> {
        let mut hook: Option<ReadHook<'a>> = None;
        let mut exempt = vec![];
        let mut exempt_span = None;
        for (tag, content, span) in custom_tags(&item.docs) {
            match tag.as_str() {
                "read-requires" | "read_requires" => {
                    // Names of this form are the spec parser's own (quantifiers, `==>`).
                    if content.contains("__") {
                        self.hook_refused.push((
                            span,
                            "a @custom:read-requires condition may not name anything starting with `__`, so this file is not verified".into(),
                        ));
                        continue;
                    }
                    if hook.is_some() {
                        self.errors.push((
                            span,
                            "a state variable takes one @custom:read-requires; join the conditions with &&".into(),
                        ));
                        continue;
                    }
                    let (binders, body) = match read_binders(&content) {
                        Ok(x) => x,
                        Err(e) => {
                            self.errors.push((span, format!("bad @custom:read-requires: {e}")));
                            continue;
                        }
                    };
                    // The index type of each index level, outermost first.
                    let mut keys = vec![];
                    let mut cur = ty;
                    loop {
                        match cur {
                            Ty::Map(k, val) => {
                                keys.push((**k).clone());
                                cur = val;
                            }
                            Ty::Arr(el, _) => {
                                keys.push(Ty::Uint(256));
                                cur = el;
                            }
                            _ => break,
                        }
                    }
                    if binders.len() > keys.len() {
                        self.errors.push((
                            span,
                            format!(
                                "@custom:read-requires names {} binders, but {} has {} index levels",
                                binders.len(),
                                ty.name(),
                                keys.len()
                            ),
                        ));
                        continue;
                    }
                    let mut typed = vec![];
                    let mut bad = false;
                    for ((t, n), k) in binders.iter().zip(&keys) {
                        match crate::ty::parse_ty_text(t) {
                            Some(bt) if &bt == k => typed.push((n.clone(), bt)),
                            _ => {
                                self.errors.push((
                                    span,
                                    format!(
                                        "@custom:read-requires binder `{t} {n}` must have the index type {}",
                                        k.name()
                                    ),
                                ));
                                bad = true;
                            }
                        }
                    }
                    if bad {
                        continue;
                    }
                    let Some(body) = self.parse_spec(&body, span) else { continue };
                    hook = Some(ReadHook { decl: v.span, binders: typed, body, exempt: vec![] });
                }
                "read-exempt" | "read_exempt" => {
                    exempt.extend(
                        content.split([',', ' ']).filter(|x| !x.is_empty()).map(str::to_string),
                    );
                    exempt_span = Some(span);
                }
                _ => {}
            }
        }
        if let Some(sp) = exempt_span
            && hook.is_none()
        {
            self.errors.push((
                sp,
                "@custom:read-exempt needs a @custom:read-requires on the same variable".into(),
            ));
        }
        let mut hook = hook?;
        hook.exempt = exempt;
        if v.mutability.is_some() {
            self.errors.push((
                hook.body.span,
                "@custom:read-requires on a constant or immutable variable".into(),
            ));
            return None;
        }
        if v.visibility == Some(ast::Visibility::Public) {
            self.hook_refused.push((
                hook.body.span,
                "@custom:read-requires on a public state variable: its getter reads it at any key from any state, so this file is not verified (make it internal and write the getter, whose reads are then checked)".into(),
            ));
        }
        Some(hook)
    }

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
        // The lexer reports a token it rejects and skips it, and the parser then reads the rest
        // as a whole expression: any error reported while reading the spec makes it a spec error,
        // or a spec other than the one written would be what is proved.
        let errors_before = self.sess.dcx.err_count();
        let Ok(mut p) = Parser::from_source_code(
            self.sess,
            self.arena,
            FileName::Custom(format!("spec#{n}")),
            pre,
        ) else {
            self.errors.push((span, format!("could not read spec `{text}`")));
            return None;
        };
        let parsed = p.parse_expr();
        if parsed.is_ok() && self.sess.dcx.err_count() > errors_before {
            self.errors.push((span, format!("could not read spec `{text}`: a token is not valid")));
            return None;
        }
        match parsed {
            Ok(_) if p.token.kind != solar_parse::token::TokenKind::Eof => {
                // never check a prefix of what was written: `a == b c` must not verify as `a == b`
                self.errors.push((
                    span,
                    format!("could not parse spec `{text}`: unexpected text after the expression"),
                ));
                None
            }
            Ok(e) => {
                self.spec_sites.push((e.span, span));
                if !self.sum_declared {
                    crate::walk::sub_exprs(e, &mut |x| {
                        if let Some(n) = sum_arg(x) {
                            self.sum_args.insert(n.to_string());
                        }
                    });
                }
                Some(Spec { expr: e, text: text.to_string(), span })
            }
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
            TypeKind::Array(a) => {
                let size = a.size.as_deref().and_then(|e| array_size(&self.const_sizes, e));
                // A fixed array whose size is not known would read as a dynamic one.
                if let Some(e) = a.size.as_deref()
                    && size.is_none()
                {
                    self.unknown_sizes.push(e.span);
                }
                Ty::Arr(Box::new(self.ty(&a.element)), size)
            }
            TypeKind::Function(f) if f.visibility() != Some(ast::Visibility::External) => {
                let params = f.parameters.iter().map(|v| self.ty(&v.ty)).collect();
                let rets = f.returns().iter().map(|v| self.ty(&v.ty)).collect();
                Ty::Fn(Box::new((params, rets)))
            }
            TypeKind::Function(_) => Ty::Opaque,
            TypeKind::Custom(p) => {
                // The declaration the compiler resolves the name to.
                if let Some(r) = self.types.as_ref().and_then(|tk| tk.at(t.span)).cloned() {
                    use crate::hir::TypeKind as K;
                    let enum_len = self.enums.get(&r.key).copied();
                    let udvt = self.udvts.get(&r.key).copied();
                    match (r.kind, enum_len, udvt) {
                        (K::Struct, ..) if self.struct_keys.contains(&r.key) => {
                            return Ty::Struct(r.key);
                        }
                        (K::Enum, Some(k), _) => return Ty::Enum(r.key, k),
                        (K::Udvt, _, Some(u)) => return self.ty(u),
                        (K::Contract, ..) if self.contract_names.contains(&r.key) => {
                            return Ty::Contract(r.key);
                        }
                        _ => {}
                    }
                }
                // The declaration the compiler resolves the name to, when it read the program.
                let hir = self.names.and_then(|names| names.type_at(t.span));
                if let Some(r) = hir
                    && r.kind == crate::hir::TypeItem::Struct
                {
                    let k = self.struct_key_of(r.container.as_deref(), &r.name);
                    if self.struct_keys.contains(&k) && !self.ambiguous_structs.contains(&r.name) {
                        return Ty::Struct(k);
                    }
                }
                let not_struct = hir.is_some_and(|r| r.kind != crate::hir::TypeItem::Struct);
                let mut n = p.last().as_str().to_string();
                if p.segments().len() == 1
                    && let Some(a) = self.import_aliases.get(&n)
                {
                    n = a.clone();
                }
                if self.hir_qualified.contains(&n) && hir.is_none() {
                    self.errors.push((
                        t.span,
                        format!("type name `{n}` names several declarations, and the compiler does not resolve it here"),
                    ));
                    return Ty::Opaque;
                }
                if self.qualified_structs.contains(&n) && !not_struct {
                    let segs = p.segments();
                    if segs.len() >= 2 {
                        let c = segs[segs.len() - 2].as_str();
                        let c = self.import_aliases.get(c).map_or(c, String::as_str);
                        let k = format!("{c}.{n}");
                        if self.struct_keys.contains(&k) {
                            return Ty::Struct(k);
                        }
                    }
                    // Without the compiler's answer, only a name several contracts (and no file)
                    // declare resolves by the contracts in scope.
                    if !self.scoped_structs.contains(&n) {
                        self.errors.push((
                            t.span,
                            format!("type name `{n}` does not name one declaration here"),
                        ));
                        return Ty::Opaque;
                    }
                    let found: Vec<String> = self
                        .scope
                        .iter()
                        .map(|c| format!("{c}.{n}"))
                        .filter(|k| self.struct_keys.contains(k))
                        .collect();
                    match &found[..] {
                        [k] => return Ty::Struct(k.clone()),
                        [] if self.struct_keys.contains(&n) => return Ty::Struct(n),
                        _ => {
                            self.errors.push((
                                t.span,
                                format!("struct name `{n}` does not name one declaration here"),
                            ));
                            return Ty::Opaque;
                        }
                    }
                }
                if self.ambiguous_structs.contains(&n) {
                    Ty::Opaque
                } else if let Some(k) = self.enums.get(&n) {
                    Ty::Enum(n, *k)
                } else if self.contract_names.contains(&n) {
                    Ty::Contract(n)
                } else if self.ambiguous_structs.contains(&n) {
                    Ty::Opaque
                } else if self.struct_names.contains(&n) {
                    Ty::Struct(n)
                } else if let Some(u) = self.udvts.get(&n).copied() {
                    self.ty(u)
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
                Some(b) if tag == "assert" || tag == "assume" => {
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
            if tag == "succeeds-to-here" || tag == "succeeds_to_here" {
                if !content.trim().is_empty() {
                    self.errors.push((span, "@custom:succeeds-to-here takes no expression".into()));
                }
                self.succeeds_marks.insert(s.span);
                continue;
            }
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
                if tag == "check" {
                    self.check_require(span, &content);
                }
                // Still parsed, so that the function, which assumes it, is refused too.
                let sp = self.parse_spec(&content, span);
                if tag == "check"
                    && !self.real_declared
                    && sp.as_ref().is_some_and(|sp| calls_real(sp.expr))
                {
                    self.errors.push((span, format!("@custom:check must be executable Solidity: real() is proof-only, and the check becomes a require: `{content}`")));
                }
                if tag == "check"
                    && !self.sum_declared
                    && sp.as_ref().is_some_and(|sp| calls_sum(sp.expr))
                {
                    self.errors.push((span, format!("@custom:check must be executable Solidity: sum() is proof-only, and the check becomes a require: `{content}`")));
                }
                if let Some(sp) = sp {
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
                "trusted" | "external_body" => trusted = true,
                "check" => {
                    self.check_require(span, &content);
                    // Still parsed, so that the function, which assumes it, is refused too.
                    let sp = self.parse_spec(&content, span);
                    if !self.real_declared && sp.as_ref().is_some_and(|sp| calls_real(sp.expr)) {
                        self.errors.push((span, format!("@custom:check must be executable Solidity: real() is proof-only, and the check becomes a require: `{content}`")));
                    }
                    if !self.sum_declared && sp.as_ref().is_some_and(|sp| calls_sum(sp.expr)) {
                        self.errors.push((span, format!("@custom:check must be executable Solidity: sum() is proof-only, and the check becomes a require: `{content}`")));
                    }
                    if executable(&content) {
                        checks.extend(sp)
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
            span: item.span,
            requires,
            ensures,
            succeeds,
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

    /// The key of struct `n` that contract `c` (None: file level) declares: see
    /// `Program::struct_key_of`.
    fn struct_key_of(&self, c: Option<&str>, n: &str) -> String {
        struct_key_of(&self.qualified_structs, &self.hir_qualified, c, n)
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

    /// Refuses a `@custom:check` where the code declares `require`. The proof assumes the check
    /// as the builtin would enforce it, but `--instrument` writes it as `require(P, "..")`, which
    /// a declaration of that name anywhere may capture: a `require` that does not revert leaves
    /// the deployed code without the check the proof assumed.
    fn check_require(&mut self, span: Span, content: &str) {
        if self.require_declared {
            self.errors.push((span, format!("@custom:check becomes a require, and the code declares `require`, which the check would call instead of the builtin: `{content}`")));
        }
    }
}

/// The program of the verified file, the last of `units`, and of the files it imports, which come
/// before it.
pub(crate) fn build<'s, 'a>(
    sess: &'s Session,
    arena: &'a ast::Arena,
    units: &[&'a SourceUnit<'a>],
    names: Option<&'s crate::hir::Names>,
) -> Program<'a> {
    let mut declared = FxHashSet::default();
    let mut variables: FxHashSet<String> = FxHashSet::default();
    for u in units {
        crate::walk::declared_names(u, &mut |n| {
            declared.insert(n.to_string());
        });
        crate::walk::variable_names(u, &mut |n| {
            variables.insert(n.to_string());
        });
    }
    let mut b = Builder {
        sess,
        arena,
        // The struct keys of the compiler's answers, unless the names key types by name.
        names: names.filter(|n| !n.keys_types_by_name()),
        hir_qualified: FxHashSet::default(),
        quants: vec![],
        errors: vec![],
        enums: FxHashMap::default(),
        enum_variants: FxHashMap::default(),
        enum_decls: vec![],
        udvts: FxHashMap::default(),
        struct_items: vec![],
        struct_names: FxHashSet::default(),
        struct_docs: vec![],
        ambiguous_structs: FxHashSet::default(),
        type_spans: FxHashMap::default(),
        import_aliases: FxHashMap::default(),
        struct_decls: vec![],
        qualified_structs: FxHashSet::default(),
        struct_keys: FxHashSet::default(),
        scoped_structs: FxHashSet::default(),
        type_decls: vec![],
        enum_members: vec![],
        udvt_types: vec![],
        types: None,
        spec_sites: vec![],
        scope: vec![],
        const_conflicts: FxHashSet::default(),
        const_derived: FxHashSet::default(),
        unknown_sizes: vec![],
        hook_refused: vec![],
        real_declared: declared.contains("real"),
        require_declared: declared.contains("require"),
        sum_declared: declared.contains("sum"),
        sum_args: FxHashSet::default(),
        succeeds_marks: FxHashSet::default(),
        decl_stmts: Default::default(),
        contract_names: vec![],
        stmt_specs: FxHashMap::default(),
        absint: FxHashMap::default(),
        block_tail: FxHashMap::default(),
        const_sizes: FxHashMap::default(),
        seen_docs: vec![],
        error_names: FxHashSet::default(),
    };
    // The later declarations of each interface several files declare alike.
    let mut shared_ifaces: FxHashMap<String, Vec<&'a ast::ItemContract<'a>>> = FxHashMap::default();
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
    // `import {A as B}`: names are global here, so `B` stands for `A` in every file.
    for u in units {
        for it in u.items.iter() {
            if let ItemKind::Import(imp) = &it.kind
                && let ast::ImportItems::Aliases(list) = &imp.items
            {
                for (orig, alias) in list.iter() {
                    let Some(a) = alias else { continue };
                    let (o, a) = (orig.as_str().to_string(), a.as_str().to_string());
                    match b.import_aliases.get(&a) {
                        Some(prev) if *prev != o => b.errors.push((
                            it.span,
                            format!("import alias `{a}` stands for both `{prev}` and `{o}`: names are resolved globally"),
                        )),
                        _ => {
                            b.import_aliases.insert(a, o);
                        }
                    }
                }
            }
        }
    }
    let collect_names =
        |b: &mut Builder<'_, 'a>, it: &'a ast::Item<'a>, container: Option<&str>| match &it.kind {
            ItemKind::Error(e) => {
                b.error_names.insert(e.name.as_str().to_string());
            }
            ItemKind::Event(e) => {
                b.error_names.insert(e.name.as_str().to_string());
            }
            ItemKind::Enum(e) => {
                b.enum_decls.push(EnumDecl {
                    name: e.name.as_str().to_string(),
                    container: container.map(str::to_string),
                    imported: false,
                    variants: e.variants.iter().map(|v| v.name.as_str().to_string()).collect(),
                });
                b.type_spans.entry(e.name.as_str().to_string()).or_default().insert(e.name.span);
                b.type_decls.push(crate::tykeys::Decl {
                    kind: crate::hir::TypeKind::Enum,
                    name: e.name.as_str().to_string(),
                    span: e.name.span,
                });
                b.enum_members.push((
                    e.name.span,
                    e.variants.iter().map(|v| v.name.as_str().to_string()).collect(),
                ));
                b.enums.insert(e.name.as_str().to_string(), e.variants.len());
                for (i, v) in e.variants.iter().enumerate() {
                    b.enum_variants.insert(format!("{}.{}", e.name.as_str(), v.name.as_str()), i);
                }
            }
            ItemKind::Udvt(u) => {
                b.type_spans.entry(u.name.as_str().to_string()).or_default().insert(u.name.span);
                b.type_decls.push(crate::tykeys::Decl {
                    kind: crate::hir::TypeKind::Udvt,
                    name: u.name.as_str().to_string(),
                    span: u.name.span,
                });
                b.udvt_types.push((u.name.span, &u.ty));
                b.udvts.insert(u.name.as_str().to_string(), &u.ty);
            }
            ItemKind::Struct(st) => {
                b.type_decls.push(crate::tykeys::Decl {
                    kind: crate::hir::TypeKind::Struct,
                    name: st.name.as_str().to_string(),
                    span: st.name.span,
                });
                b.struct_decls.push((container.map(str::to_string), st, &it.docs));
                b.struct_items.push(st);
                b.struct_names.insert(st.name.as_str().to_string());
                b.struct_docs.push((st.name.as_str().to_string(), &it.docs));
            }
            ItemKind::Variable(v) => {
                if let (Some(n), Some(init)) = (v.name, v.initializer.as_deref())
                    && let Some(k) = array_size(&b.const_sizes, init)
                {
                    let n = n.as_str().to_string();
                    if matches!(init.kind, ast::ExprKind::Ident(_)) {
                        b.const_derived.insert(n.clone());
                    }
                    if b.const_sizes.get(&n).is_some_and(|&old| old != k) {
                        b.const_conflicts.insert(n.clone());
                    }
                    if !b.const_conflicts.contains(&n) {
                        b.const_sizes.insert(n, k);
                    }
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
        let enums_before = b.enum_decls.len();
        collect_names(&mut b, it, None);
        for d in &mut b.enum_decls[enums_before..] {
            d.imported = from_import;
        }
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
            // An interface another file declares alike (see `sources::same_interface`): one
            // interface with the members of both.
            if let Some(&(first, _)) = items.get(&n)
                && first.span != it.span
                && crate::sources::same_interface(sess, first, it)
            {
                shared_ifaces.entry(n).or_default().push(c);
                continue;
            }
            b.type_spans.entry(n.clone()).or_default().insert(c.name.span);
            b.contract_names.push(n.clone());
            items.insert(n.clone(), (it, c));
            if from_import {
                imported.insert(n.clone());
            }
            order.push(n);
            for sub in c.body.iter() {
                collect_names(&mut b, sub, Some(c.name.as_str()));
            }
        }
    }
    for (a, o) in b.import_aliases.clone() {
        if a != o
            && (b.type_spans.contains_key(&a)
                || b.struct_names.contains(&a)
                || free_fns.iter().any(|(_, f, _)| f.header.name.is_some_and(|n| n.as_str() == a)))
        {
            b.errors.push((
                Span::DUMMY,
                format!("import alias `{a}` (for `{o}`) is also the name of a declaration: names are resolved globally"),
            ));
        }
    }
    // A name that several declarations share stays opaque, even when they read alike: types,
    // overloads and invariants here are keyed by the bare name, so two alike declarations would
    // make distinct overloads look like overrides and share either one's invariants. The same
    // declaration seen twice (one file imported by several) is one datatype.
    let mut spans: FxHashMap<&str, FxHashSet<Span>> = FxHashMap::default();
    for st in &b.struct_items {
        spans.entry(st.name.as_str()).or_default().insert(st.name.span);
    }
    // A struct named like an enum, contract or user-defined value type is ambiguous too: types
    // resolve by bare name, so the other declaration would give it the wrong size and layout.
    let other_kind = |n: &str| {
        b.enums.contains_key(n)
            || b.contract_names.iter().any(|c| c == n)
            || b.udvts.contains_key(n)
    };
    // Several declarations of a struct name, each in a different contract (and at most one at
    // file level), are told apart by qualified name: `INew.Item`.
    let mut qualified: FxHashSet<String> = FxHashSet::default();
    // With the compiler's names, every type name of code resolves to its declaration (see
    // `crate::hir`), so a struct named like a file-level struct, an enum, a contract or a
    // user-defined value type is keyed by its declaration too: a contract's by its qualified
    // name, a file-level one by `n@0`, which no name of the source spells. Spec text has no
    // HIR, so a name any NatSpec comment mentions stays refused.
    let hir_ok = |n: &str| b.names.is_some() && !natspec_mentions(sess, units, n);
    let mut hir_qualified: FxHashSet<String> = FxHashSet::default();
    for (n, s) in &spans {
        let by_hir = hir_ok(n);
        if !(s.len() >= 2 || other_kind(n)) || ((s.len() < 2 || other_kind(n)) && !by_hir) {
            continue;
        }
        let mut seen: FxHashMap<Option<String>, Span> = FxHashMap::default();
        let mut ok = true;
        for (c, st, _) in &b.struct_decls {
            if st.name.as_str() != *n {
                continue;
            }
            if let Some(sp) = seen.get(c)
                && *sp != st.name.span
            {
                ok = false;
            }
            seen.insert(c.clone(), st.name.span);
        }
        // A contract's struct shadows a file-level one of its name in its own code, but not in
        // a base's code, which is verified in the derived contract's scope: without the
        // compiler's names, keep those apart by refusing them, as before.
        let plain = ok && !seen.contains_key(&None) && !other_kind(n) && s.len() >= 2;
        if plain {
            qualified.insert(n.to_string());
        } else if ok && by_hir {
            qualified.insert(n.to_string());
            hir_qualified.insert(n.to_string());
        }
    }
    b.ambiguous_structs = spans
        .into_iter()
        .filter(|(n, s)| (s.len() > 1 || other_kind(n)) && !qualified.contains(*n))
        .map(|(n, _)| n.to_string())
        .collect();
    b.qualified_structs = qualified;
    b.hir_qualified = hir_qualified;
    for (c, st, _) in &b.struct_decls {
        let key = b.struct_key_of(c.as_deref(), st.name.as_str());
        b.struct_keys.insert(key);
    }
    let only_structs = b.ambiguous_structs.iter().all(|n| !other_kind(n));
    // Enums, user-defined value types and contracts are keyed by bare name too: two of them
    // (or one of each) sharing a name would give one the other's range, size or kind.
    let other_ambiguous: Vec<String> =
        b.type_spans.iter().filter(|(_, s)| s.len() > 1).map(|(n, _)| n.clone()).collect();
    let only_structs = only_structs && other_ambiguous.is_empty();
    b.ambiguous_structs.extend(other_ambiguous);
    // The struct names a use resolves by the contracts in scope where the compiler gives no
    // answer: those several contracts declare, as name mode keys them.
    b.scoped_structs = b.qualified_structs.difference(&b.hir_qualified).cloned().collect();
    // With the compiler's names, each type is keyed by its declaration (see `crate::tykeys`):
    // no name stands for several types, and nothing is refused for one.
    b.types = names.and_then(|n| crate::tykeys::TypeKeys::new(n, &b.type_decls));
    if let Some(tk) = &b.types {
        let key = |s: Span| tk.key(s).map(str::to_string);
        b.enums.clear();
        b.enum_variants.clear();
        for (s, members) in &b.enum_members {
            let Some(k) = key(*s) else { continue };
            b.enums.insert(k.clone(), members.len());
            for (i, m) in members.iter().enumerate() {
                b.enum_variants.insert(format!("{k}.{m}"), i);
            }
        }
        b.udvts = b.udvt_types.iter().filter_map(|(s, t)| Some((key(*s)?, *t))).collect();
        b.struct_names = b.struct_decls.iter().filter_map(|(_, st, _)| key(st.name.span)).collect();
        b.struct_keys = b.struct_names.clone();
        b.qualified_structs = tk.shared.clone();
        // Every type name is keyed by its declaration here: the struct-only keys of the
        // compiler's answers (`hir_qualified`, `n@0`) do not apply.
        b.hir_qualified.clear();
        b.ambiguous_structs.clear();
    }
    // An ambiguous type's values are opaque, so overloads, hashes and length writes on them
    // could prove false facts: nothing that reaches one is verified (see `refuse_ambiguous`).
    let (refused, refused_fns) = refuse_ambiguous(sess, units, &b.ambiguous_structs, only_structs);
    // A size another constant gave may be the conflicting name's other value.
    if !b.const_conflicts.is_empty() {
        for n in b.const_conflicts.iter().chain(&b.const_derived) {
            b.const_sizes.remove(n);
        }
    }
    // Every fixed-array size in the files, including those in function bodies and expressions,
    // which `vc::ty_of` would otherwise read as dynamic arrays.
    for u in units {
        crate::walk::all_types(u, &mut |site| {
            let size = match site {
                crate::walk::TypeSite::Type(t) => match &t.kind {
                    ast::TypeKind::Array(a) => a.size.as_deref(),
                    _ => None,
                },
                crate::walk::TypeSite::Size(e) => Some(e),
            };
            if let Some(e) = size
                && array_size(&b.const_sizes, e).is_none()
            {
                b.unknown_sizes.push(e.span);
            }
        });
    }
    let mut structs = vec![];
    let mut emitted = FxHashSet::default();
    let mut struct_docs = vec![];
    for (c, st, docs) in b.struct_decls.clone() {
        let name = st.name.as_str();
        if b.ambiguous_structs.contains(name) {
            continue;
        }
        let key = match (&b.types, &c) {
            (Some(tk), _) => match tk.key(st.name.span) {
                Some(k) => k.to_string(),
                None => continue,
            },
            _ => b.struct_key_of(c.as_deref(), name),
        };
        if !emitted.insert(key.clone()) {
            continue;
        }
        // Field types read in the declaring contract's scope.
        b.scope = c.iter().cloned().collect();
        let fields = st
            .fields
            .iter()
            .map(|f| (f.name.map(|n| n.as_str().to_string()).unwrap_or_default(), b.ty(&f.ty)))
            .collect();
        structs.push((key.clone(), fields));
        struct_docs.push((key, docs));
    }
    b.scope.clear();
    let mut struct_invs: FxHashMap<String, Vec<Spec<'a>>> = FxHashMap::default();
    for (n, docs) in struct_docs {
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
    for (n, t) in b.udvts.clone() {
        if matches!(t.kind, TypeKind::Elementary(ElementaryType::FixedBytes(_))) {
            udvt_bytes.insert(n.clone());
        }
        udvts.insert(n, b.ty(t));
    }
    let mut contracts = vec![];
    // The contract each of the hierarchy's doc comment tags is written on.
    let mut doc_scopes: FxHashMap<Span, String> = FxHashMap::default();
    for name in &order {
        // Solidity's C3 linearization, most base first; a depth-first order where it fails
        // (solc rejects such a hierarchy).
        let mut lin: Vec<String> = vec![];
        let aliases = b.import_aliases.clone();
        let base_name = |p: &ast::AstPath<'_>| -> String {
            let n = p.last().as_str();
            aliases.get(n).cloned().unwrap_or_else(|| n.to_string())
        };
        fn c3<'a>(
            n: &str,
            items: &FxHashMap<String, (&'a ast::Item<'a>, &'a ast::ItemContract<'a>)>,
            base_name: &dyn Fn(&ast::AstPath<'_>) -> String,
            depth: usize,
        ) -> Option<Vec<String>> {
            let (_, c) = items.get(n)?;
            if depth > 64 {
                return None;
            }
            // Bases are listed from the most base-like to the most derived.
            let bases: Vec<String> = c.bases.iter().rev().map(|b| base_name(&b.name)).collect();
            let mut seqs: Vec<Vec<String>> = vec![];
            for b in &bases {
                if items.contains_key(b) {
                    seqs.push(c3(b, items, base_name, depth + 1)?);
                }
            }
            seqs.push(bases.iter().filter(|b| items.contains_key(*b)).cloned().collect());
            let mut out = vec![n.to_string()];
            loop {
                seqs.retain(|s| !s.is_empty());
                if seqs.is_empty() {
                    return Some(out);
                }
                let head = seqs
                    .iter()
                    .map(|s| s[0].clone())
                    .find(|h| !seqs.iter().any(|s| s[1..].contains(h)))?;
                for s in &mut seqs {
                    if s[0] == head {
                        s.remove(0);
                    }
                }
                out.push(head);
            }
        }
        fn dfs<'a>(
            n: &str,
            items: &FxHashMap<String, (&'a ast::Item<'a>, &'a ast::ItemContract<'a>)>,
            base_name: &dyn Fn(&ast::AstPath<'_>) -> String,
            lin: &mut Vec<String>,
        ) {
            if lin.iter().any(|x| x == n) {
                return;
            }
            if let Some((_, c)) = items.get(n) {
                for base in c.bases.iter() {
                    dfs(&base_name(&base.name), items, base_name, lin);
                }
                lin.push(n.to_string());
            }
        }
        let (_, own) = items[name];
        // The compiler's linearization, where it has one that names contracts this program
        // holds, each once; else the verifier's own.
        let hir_lin = names.and_then(|n| n.lin(own.name.span)).filter(|l| {
            let mut seen = FxHashSet::default();
            l.iter().all(|c| items.contains_key(c) && seen.insert(c.as_str()))
        });
        match hir_lin {
            Some(l) => lin = l.iter().rev().cloned().collect(),
            None => match c3(name, &items, &base_name, 0) {
                Some(mut l) => {
                    l.reverse();
                    lin = l;
                }
                None => dfs(name, &items, &base_name, &mut lin),
            },
        }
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
            shared: vec![],
            read_hooks: vec![],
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
        // A struct name several contracts declare resolves among this hierarchy's.
        b.scope = lin.clone();
        for cn in &lin {
            let (item, c) = items[cn];
            for (tag, content, span) in custom_tags(&item.docs) {
                doc_scopes.insert(span, cn.clone());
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
                        // A struct, enum, contract or user-defined value type by its name, or by
                        // a qualified one (`I.Deposit`) whose last part names one declaration.
                        let named = |t: &str| -> Option<Ty> {
                            let n = t.rsplit('.').next()?.trim();
                            if b.ambiguous_structs.contains(n) {
                                return None;
                            }
                            if b.qualified_structs.contains(n) {
                                let q = t.trim();
                                let q = match q.rsplit_once('.') {
                                    Some((c, s)) => {
                                        let c = c.rsplit('.').next().unwrap_or(c);
                                        let c = b.import_aliases.get(c).map_or(c, String::as_str);
                                        format!("{c}.{s}")
                                    }
                                    None => return None,
                                };
                                return b.struct_keys.contains(&q).then_some(Ty::Struct(q));
                            }
                            if b.struct_names.contains(n) {
                                return Some(Ty::Struct(n.to_string()));
                            }
                            if let Some(k) = b.enums.get(n) {
                                return Some(Ty::Enum(n.to_string(), *k));
                            }
                            if b.contract_names.iter().any(|c| c == n) {
                                return Some(Ty::Contract(n.to_string()));
                            }
                            udvts.get(n).cloned()
                        };
                        if tag != "ghost"
                            && let Some((_, n)) = content.rsplit_once(char::is_whitespace)
                        {
                            con.frame_ghosts.push(n.to_string());
                        }
                        match content
                            .rsplit_once(char::is_whitespace)
                            .and_then(|(t, n)| Some((parse_ty_text_in(t, &named)?, n)))
                        {
                            // A real ghost is a real, or a mapping to reals, and only where the
                            // code declares nothing named `real`.
                            Some((ty, _)) if ty.has_real() && (!ty.real_ghost() || declared.contains("real")) => {
                                b.errors.push((
                                    span,
                                    if declared.contains("real") {
                                        format!("ghost `{content}`: `real` names a declaration of the code, so real ghosts are not supported")
                                    } else {
                                        format!("ghost `{content}`: a real ghost has type `real` or is a mapping to `real`")
                                    },
                                ))
                            }
                            Some((ty, n)) => con.state.push(StateVar {
                                name: n.to_string(),
                                ty,
                                init: None,
                                constant: false,
                                immutable: false,
                                ghost: true,
                                ghost_decl: Some(span),
                                transient: false,
                                span,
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
                    con.base_args.insert(base_name(&base.name), &base.arguments);
                }
            }
            // An interface several files declare alike has the members of every declaration,
            // each once.
            let copies = shared_ifaces.get(cn.as_str()).map_or(&[][..], |v| &v[..]);
            let mut shapes = FxHashSet::default();
            for sub in std::iter::once(c).chain(copies.iter().copied()).flat_map(|c| c.body.iter())
            {
                if !copies.is_empty()
                    && !shapes.insert(crate::sources::iface_member_shape(sess, sub))
                {
                    continue;
                }
                match &sub.kind {
                    ItemKind::Variable(v) => {
                        let ty = b.ty(&v.ty);
                        if let Some(h) = b.read_hook(sub, v, &ty) {
                            con.read_hooks.push(h);
                        }
                        con.state.push(StateVar {
                            name: v.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                            ty,
                            init: v.initializer.as_deref(),
                            constant: v.mutability == Some(ast::VarMut::Constant),
                            immutable: v.mutability == Some(ast::VarMut::Immutable),
                            ghost: false,
                            ghost_decl: None,
                            transient: v.data_location == Some(ast::DataLocation::Transient),
                            span: v.span,
                        });
                    }
                    ItemKind::Function(f) if f.kind.is_modifier() => {
                        if let Some(b2) = &f.body {
                            for s in b2.stmts.iter() {
                                b.walk_stmt_docs(s);
                            }
                            for (sp, t) in b.attach_tails(b2) {
                                b.errors.push((sp, format!("spec comment `{t}` is attached to no statement: only @custom:assert and @custom:assume may end a block; put a statement after it")));
                            }
                        }
                        con.modifiers.insert(
                            f.header.name.map(|n| n.as_str().to_string()).unwrap_or_default(),
                            f,
                        );
                    }
                    ItemKind::Function(f) => {
                        let func = b.func(cn, sub, f);
                        let sm = b.sess.source_map();
                        // A parameter type as written, and with types keyed by declaration, the
                        // declarations it names: `U` of two declarations is two types.
                        let tkeys = b.types.as_ref();
                        let texts = |it: &ItemFunction<'_>| -> Vec<String> {
                            it.header
                                .parameters
                                .iter()
                                .map(|p| {
                                    let mut s = sm
                                        .span_to_snippet(p.ty.span)
                                        .unwrap_or_default()
                                        .split_whitespace()
                                        .collect::<String>();
                                    if let Some(tk) = tkeys {
                                        s.push_str(&tk.keys_in(&p.ty));
                                    }
                                    s
                                })
                                .collect()
                        };
                        let mine = texts(f);
                        let overrides = |g: &Func<'a>| {
                            // an override comes from a base contract; one contract's own
                            // overloads (TransientSlot's tload per slot type) all stay, even
                            // when their parameter types erase to the same Ty
                            // A function of a base's name and erased parameter types overrides
                            // it only when it says `override` or implements a declaration
                            // without a body: otherwise it is an overload whose parameter
                            // types differ before erasure (`W` and `uint256`, `string` and
                            // `bytes`).
                            g.name == func.name
                                && g.contract != func.contract
                                && g.params
                                    .iter()
                                    .map(|p| &p.1)
                                    .eq(func.params.iter().map(|p| &p.1))
                                && (f.header.override_.is_some()
                                    || g.item.body.is_none()
                                    || texts(g.item) == mine)
                                && func.name != "constructor"
                        };
                        if let Some(i) = con.funcs.iter().position(overrides) {
                            // An override of several bases (`override(A, B)`) replaces them all.
                            let rest: Vec<usize> = con
                                .funcs
                                .iter()
                                .enumerate()
                                .skip(i + 1)
                                .filter(|(_, g)| overrides(g))
                                .map(|(j, _)| j)
                                .collect();
                            for j in rest.into_iter().rev() {
                                let old = con.funcs.remove(j);
                                con.overridden.push(old);
                            }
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
                    span: v.span,
                });
            }
        }
        con.shared = key_shared(&mut con.state, names.is_some());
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
                span: Span::DUMMY,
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
                span: Span::DUMMY,
            });
        }
        // an invariant holds across frames, a frame ghost is one frame's own.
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
                span: Span::DUMMY,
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
                span: Span::DUMMY,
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
                span: Span::DUMMY,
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
                    span: Span::DUMMY,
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
                    span: Span::DUMMY,
                    requires: vec![],
                    ensures: vec![],
                    succeeds: vec![],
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
            shared: vec![],
            read_hooks: vec![],
        };
        for (it, f, _) in &free_fns {
            con.funcs.push(b.func(FREE, it, f));
        }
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
                    span: v.span,
                });
            }
        }
        con.shared = key_shared(&mut con.state, names.is_some());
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
    // What `using` directives attach in each contract: its own, its file's and every global one.
    let mut using: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
    let mut global_using: FxHashSet<String> = FxHashSet::default();
    // Free functions are gathered from every file into one pseudo-library: each file's
    // directives count for all of them.
    let mut free_using: FxHashSet<String> = FxHashSet::default();
    let attach = |out: &mut FxHashSet<String>, d: &ast::UsingDirective<'_>| match &d.list {
        ast::UsingList::Single(p) => {
            out.insert(p.last().as_str().to_string());
        }
        ast::UsingList::Multiple(list) => {
            for (p, _) in list.iter() {
                let segs = p.segments();
                let n = segs.len();
                out.insert(if n >= 2 {
                    format!("{}.{}", segs[n - 2].as_str(), segs[n - 1].as_str())
                } else {
                    segs[0].as_str().to_string()
                });
            }
        }
    };
    for u in units {
        let mut file = FxHashSet::default();
        let mut own: Vec<(String, FxHashSet<String>)> = vec![];
        for it in u.items.iter() {
            match &it.kind {
                ItemKind::Using(d) => {
                    attach(&mut file, d);
                    if d.global {
                        attach(&mut global_using, d);
                    }
                }
                ItemKind::Contract(c) => {
                    let mut set = FxHashSet::default();
                    for sub in c.body.iter() {
                        if let ItemKind::Using(d) = &sub.kind {
                            attach(&mut set, d);
                        }
                    }
                    own.push((c.name.as_str().to_string(), set));
                }
                _ => {}
            }
        }
        free_using.extend(file.iter().cloned());
        for (n, set) in own {
            let e = using.entry(n).or_default();
            e.extend(set);
            e.extend(file.iter().cloned());
        }
    }
    using.entry(FREE.to_string()).or_default().extend(free_using);
    for c in &contracts {
        using.entry(c.name.clone()).or_default().extend(global_using.iter().cloned());
    }
    // Code may not call an unbounded spec function, however the call is written: by its name
    // (in its contract, a base or as a free function), through its library, or attached by a
    // `using` directive in force where the code is written. Bodies, modifiers, state variable
    // initializers and base constructor arguments are code.
    let unbounded: Vec<(String, String)> = contracts
        .iter()
        .flat_map(|c| c.funcs.iter().filter(|f| f.unbounded))
        .map(|f| (f.contract.clone(), f.name.clone()))
        .collect();
    if !unbounded.is_empty() {
        let mut hits: Vec<Span> = vec![];
        for c in &contracts {
            // The contracts whose functions a bare name may call here.
            let scope = |home: &str| -> Vec<String> {
                let mut v = c.lin.clone();
                v.push(home.to_string());
                v.push(FREE.to_string());
                v
            };
            let mut check = |e: &'a ast::Expr<'a>, home: &str| {
                let att = using.get(home);
                let names = scope(home);
                crate::walk::sub_exprs(e, &mut |x| {
                    let hit = match &x.kind {
                        ast::ExprKind::Ident(i) => {
                            unbounded.iter().any(|(oc, on)| on == i.as_str() && names.contains(oc))
                        }
                        ast::ExprKind::Member(base, m) => {
                            let via = match &base.peel_parens().kind {
                                ast::ExprKind::Ident(l) if l.as_str() == "super" => unbounded
                                    .iter()
                                    .any(|(oc, on)| on == m.as_str() && c.lin.contains(oc)),
                                ast::ExprKind::Ident(l) => unbounded
                                    .iter()
                                    .any(|(oc, on)| oc == l.as_str() && on == m.as_str()),
                                _ => false,
                            };
                            via || unbounded.iter().any(|(oc, on)| {
                                on == m.as_str()
                                    && att.is_some_and(|a| {
                                        a.contains(oc)
                                            || a.contains(&format!("{oc}.{on}"))
                                            || (oc == FREE && a.contains(on))
                                    })
                            })
                        }
                        _ => false,
                    };
                    if hit {
                        hits.push(x.span);
                    }
                })
            };
            for f in &c.funcs {
                let own = unbounded.iter().any(|(oc, on)| *oc == f.contract && *on == f.name);
                if own {
                    continue;
                }
                for st in f.item.body.iter().flat_map(|b| b.stmts.iter()) {
                    crate::walk::all_stmts(st, &mut |s| {
                        crate::walk::stmt_exprs(s, &mut |e| check(e, &f.contract))
                    });
                }
            }
            for m in c.modifiers.values() {
                for st in m.body.iter().flat_map(|b| b.stmts.iter()) {
                    crate::walk::all_stmts(st, &mut |s| {
                        crate::walk::stmt_exprs(s, &mut |e| check(e, &c.name))
                    });
                }
            }
            for sv in &c.state {
                if let Some(init) = sv.init {
                    check(init, &c.name);
                }
            }
            for args in c.base_args.values() {
                for e in args.exprs() {
                    check(e, &c.name);
                }
            }
        }
        for sp in hits {
            if !b.errors.iter().any(|(s, _)| *s == sp) {
                b.errors.push((
                    sp,
                    "a @custom:unbounded spec function is for specs only: code may not call it"
                        .into(),
                ));
            }
        }
    }
    let mut unknown_seen = FxHashSet::default();
    let mut program = Program {
        declared,
        sum_args: std::mem::take(&mut b.sum_args),
        contracts,
        quants: b.quants,
        stmt_specs: b.stmt_specs,
        block_tail: b.block_tail,
        enums: b.enums,
        enum_variants: b.enum_variants,
        enum_decls: std::mem::take(&mut b.enum_decls),
        contract_spans: items.iter().map(|(n, (it, _))| (n.clone(), it.span)).collect(),
        doc_scopes,
        structs,
        udvts,
        udvt_bytes,
        struct_invs,
        decl_stmts: b.decl_stmts.clone(),
        succeeds_marks: std::mem::take(&mut b.succeeds_marks),
        const_sizes: b.const_sizes.clone(),
        errors: b.errors,
        ghost_errors: vec![],
        refused: refused
            .into_iter()
            .chain(b.unknown_sizes.iter().filter(|&&sp| unknown_seen.insert(sp)).map(|&sp| {
                (
                    sp,
                    "fixed array size is not a known constant, so this file is not verified"
                        .to_string(),
                )
            }))
            .chain(std::mem::take(&mut b.hook_refused))
            .collect(),
        refused_fns,
        error_names: b.error_names.clone(),
        variables,
        absint: b.absint,
        using,
        import_aliases: b.import_aliases.clone(),
        qualified_structs: b.qualified_structs.clone(),
        hir_qualified: b.hir_qualified.clone(),
        scoped_structs: b.scoped_structs.clone(),
        types: b.types.take(),
        spec_sites: std::mem::take(&mut b.spec_sites),
        shared_interfaces: shared_ifaces.keys().cloned().collect(),
        names: None,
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

/// The names several Solidity declarations among `state` share (see `Contract::shared`), in
/// order of first declaration. With `keyed` (the compiler's names are read), each such variable
/// takes the key of its declaration in place of its name; every other keeps its name, so a
/// program without such names is modelled exactly as by name. The model's own variables
/// (`__balance` and the like) and `@custom:ghost` declarations are no Solidity declarations.
fn key_shared(state: &mut [StateVar<'_>], keyed: bool) -> Vec<String> {
    let decl = |s: &StateVar<'_>| s.ghost_decl.is_none() && !s.span.is_dummy();
    let mut count: FxHashMap<&str, usize> = FxHashMap::default();
    let mut order: Vec<String> = vec![];
    for s in state.iter().filter(|s| decl(s)) {
        let k = count.entry(s.name.as_str()).or_default();
        *k += 1;
        if *k == 2 {
            order.push(s.name.clone());
        }
    }
    if keyed {
        for s in state.iter_mut() {
            if decl(s) && order.contains(&s.name) {
                s.name = crate::hir::Names::key(&s.name, s.span);
            }
        }
    }
    order
}

/// The value of a fixed array's size expression: an integer literal, or a constant naming one.
/// The key of struct `n` declared in contract `c` (None: at file level): its bare name, or
/// for a name several declarations share, `c.n`, and `n@0` for the file-level one of a name
/// keyed by declaration only through the compiler's names.
fn struct_key_of(
    qualified: &FxHashSet<String>,
    hir_qualified: &FxHashSet<String>,
    c: Option<&str>,
    n: &str,
) -> String {
    match c {
        Some(c) if qualified.contains(n) => format!("{c}.{n}"),
        None if hir_qualified.contains(n) => format!("{n}@0"),
        _ => n.to_string(),
    }
}

/// Whether some NatSpec comment (`///` or `/** */`) of the program's files mentions the word
/// `n`: spec text has no HIR, so such a name cannot be resolved by declaration.
fn natspec_mentions(sess: &Session, units: &[&SourceUnit<'_>], n: &str) -> bool {
    let mut seen = FxHashSet::default();
    for u in units {
        let Some(first) = u.items.iter().next() else { continue };
        let file = sess.source_map().lookup_source_file(first.span.lo());
        if !seen.insert(file.name.clone()) {
            continue;
        }
        let src: &str = &file.src;
        let mut docs = String::new();
        let mut rest = src;
        while let Some(i) = rest.find('/') {
            let r = &rest[i..];
            if r.starts_with("///") {
                let end = r.find('\n').unwrap_or(r.len());
                docs.push_str(&r[..end]);
                docs.push('\n');
                rest = &r[end..];
            } else if r.starts_with("/**") {
                let end = r.find("*/").map_or(r.len(), |e| e + 2);
                docs.push_str(&r[..end]);
                docs.push('\n');
                rest = &r[end..];
            } else if r.starts_with("//") {
                rest = &r[r.find('\n').unwrap_or(r.len())..];
            } else {
                rest = &r[1..];
            }
        }
        if docs
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            .any(|w| w == n)
        {
            return true;
        }
    }
    false
}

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
/// Whether spec expression `e` uses `real`, at any depth: any identifier `real` counts, called
/// or not, so no wrapper of the callee (parentheses, call options such as `real{gas: 1}(x)`)
/// hides a call. It reads the parsed check, so a comment between the name and its `(` hides
/// none either, and a string literal that spells `real(` is no use. Where the code declares
/// nothing named `real`, the name means only the spec language's conversion.
fn calls_real<'a>(e: &'a ast::Expr<'a>) -> bool {
    let mut found = false;
    crate::walk::sub_exprs(e, &mut |x| {
        if matches!(&x.kind, ast::ExprKind::Ident(i) if i.as_str() == "real") {
            found = true;
        }
    });
    found
}

/// Whether spec expression `e` uses `sum`, at any depth, called or not (as `calls_real`).
fn calls_sum<'a>(e: &'a ast::Expr<'a>) -> bool {
    let mut found = false;
    crate::walk::sub_exprs(e, &mut |x| {
        if matches!(&x.kind, ast::ExprKind::Ident(i) if i.as_str() == "sum") {
            found = true;
        }
    });
    found
}

/// The variable a call of the spec builtin `sum` names (`balanceOf` in `sum(balanceOf)`), when
/// `e` is one whose argument is a bare name. Where the code declares something named `sum`,
/// the call means that instead (see `Program::declares`).
pub(crate) fn sum_arg<'a>(e: &'a ast::Expr<'a>) -> Option<&'a str> {
    let ast::ExprKind::Call(callee, args) = &e.kind else { return None };
    if !matches!(&callee.kind, ast::ExprKind::Ident(i) if i.as_str() == "sum") {
        return None;
    }
    let ast::CallArgsKind::Unnamed(xs) = &args.kind else { return None };
    match &xs[..] {
        [x] => match &x.peel_parens().kind {
            ast::ExprKind::Ident(i) => Some(i.as_str()),
            _ => None,
        },
        _ => None,
    }
}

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

/// Struct names that stand for several declarations (`ambiguous`) have no datatype, and an
/// opaque value in their place lets overloads, hashes and length writes prove false facts. This
/// finds what reaches such a name, by name: an item whose source or doc comments mention a
/// reached name (struct, event, error, function, modifier, variable) is reached, and its own name
/// then reaches further, to a fixed point. A name match stands for whatever it names, so this
/// over-approximates. A contract whose state variables or doc comments are reached cannot be
/// verified at all (its layout and invariants depend on the opaque value), so the file is
/// refused; otherwise only the reached functions are, by the address of their item.
#[allow(clippy::type_complexity)]
fn refuse_ambiguous(
    sess: &Session,
    units: &[&SourceUnit<'_>],
    ambiguous: &FxHashSet<String>,
    only_structs: bool,
) -> (Vec<(Span, String)>, FxHashMap<usize, String>) {
    enum Kind {
        Func(usize),
        Storage,
        Other,
    }
    struct Entry {
        name: Option<String>,
        words: FxHashSet<String>,
        span: Span,
        kind: Kind,
        hit: bool,
    }
    let mut refused = vec![];
    let mut fns = FxHashMap::default();
    if ambiguous.is_empty() {
        return (refused, fns);
    }
    let words = |text: &str| -> FxHashSet<String> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let docs_text = |docs: &ast::DocComments<'_>| -> String {
        docs.iter().map(|d| d.symbol.as_str().to_string()).collect::<Vec<_>>().join("\n")
    };
    let mut entries = vec![];
    let entry = |it: &ast::Item<'_>, kind: Kind| {
        let src = sess.source_map().span_to_snippet(it.span).unwrap_or_default();
        Entry {
            name: it.name().map(|n| n.as_str().to_string()),
            words: words(&format!("{src}\n{}", docs_text(&it.docs))),
            span: it.name().map_or(it.span, |n| n.span),
            kind,
            hit: false,
        }
    };
    for u in units {
        for it in u.items.iter() {
            match &it.kind {
                ItemKind::Contract(c) => {
                    // The contract's own doc comments (its invariants) and its state variables.
                    let holds_state = !c.kind.is_interface() && c.kind != ContractKind::Library;
                    entries.push(Entry {
                        name: None,
                        words: words(&docs_text(&it.docs)),
                        span: c.name.span,
                        kind: if holds_state { Kind::Storage } else { Kind::Other },
                        hit: false,
                    });
                    for sub in c.body.iter() {
                        match &sub.kind {
                            ItemKind::Function(f) => {
                                entries.push(entry(sub, Kind::Func(std::ptr::from_ref(f).addr())))
                            }
                            ItemKind::Variable(v) if v.mutability.is_none() => {
                                entries.push(entry(sub, Kind::Storage))
                            }
                            _ => entries.push(entry(sub, Kind::Other)),
                        }
                    }
                }
                ItemKind::Function(f) => {
                    entries.push(entry(it, Kind::Func(std::ptr::from_ref(f).addr())))
                }
                _ => entries.push(entry(it, Kind::Other)),
            }
        }
    }
    let mut reached: FxHashSet<String> = ambiguous.clone();
    loop {
        let mut grew = false;
        for e in entries.iter_mut().filter(|e| !e.hit) {
            if e.words.iter().any(|w| reached.contains(w)) {
                e.hit = true;
                if let Some(n) = &e.name {
                    grew |= reached.insert(n.clone());
                }
            }
        }
        if !grew {
            break;
        }
    }
    let mut names: Vec<&str> = ambiguous.iter().map(String::as_str).collect();
    names.sort_unstable();
    let names = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    let what = if only_structs { "structs" } else { "types" };
    let why = format!("several {what} share the name {names}: {what} are keyed by name");
    for e in entries.iter().filter(|e| e.hit) {
        match e.kind {
            Kind::Func(a) => {
                fns.insert(a, format!("this function reaches {names}, and {why}"));
            }
            Kind::Storage => {
                refused.push((e.span, format!("this contract's storage or invariants reach {names}, and {why}, so this file is not verified")));
            }
            Kind::Other => {}
        }
    }
    (refused, fns)
}

/// Parses `text`, a contract invariant the verifier inferred (see `vc::infer_ctor_fixed`), as
/// if `@custom:invariant text` were written at `span`. None when it does not parse as one
/// expression.
pub(crate) fn parse_inferred<'a>(
    sess: &Session,
    arena: &'a ast::Arena,
    program: &mut Program<'a>,
    text: &str,
    span: Span,
) -> Option<Spec<'a>> {
    let n = SPECS.fetch_add(1, Ordering::Relaxed) + 1;
    let mut p = Parser::from_source_code(
        sess,
        arena,
        FileName::Custom(format!("spec#{n}")),
        text.to_string(),
    )
    .ok()?;
    match p.parse_expr() {
        Ok(e) if p.token.kind == solar_parse::token::TokenKind::Eof => {
            program.spec_sites.push((e.span, span));
            Some(Spec { expr: e, text: text.to_string(), span })
        }
        Ok(_) => None,
        Err(d) => {
            d.emit();
            None
        }
    }
}
